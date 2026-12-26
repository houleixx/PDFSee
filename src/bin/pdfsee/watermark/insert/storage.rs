// Each seal has a separate drawing stream. Moving it replaces only that stream,
// preserving the original image, transparency mask and stacking order.
use super::*;
use crate::text_box::storage::{checked_contents, page_id, resources, save_page};
use lopdf::{dictionary, Document, ObjectId, Stream};
use std::io::Read;
type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;
const KEY: &[u8] = b"PDFSeeSealV1";

fn invocation(name: &str, m: [f32; 6], blend: &str) -> Vec<u8> {
    let [a, b, c, d, x, y] = m;
    format!("\nq {blend}{a:.6} {b:.6} {c:.6} {d:.6} {x:.6} {y:.6} cm /{name} Do Q\n").into_bytes()
}

fn metadata(doc: &Document, id: ObjectId) -> Option<(String, [f32; 6])> {
    let stream = doc.get_object(id).ok()?.as_stream().ok()?;
    let raw = stream.dict.get(KEY).ok()?.as_str().ok()?;
    if raw.len() > 512 || stream.content.len() > 512 {
        return None;
    }
    let (name, m): (String, [f32; 6]) = serde_json::from_slice(raw).ok()?;
    let drawing = unpack(stream, 512).ok()?;
    let blend = format!("/{name}Blend gs ");
    if !name.starts_with("PSSeal")
        || !name.bytes().all(|c| c.is_ascii_alphanumeric())
        || !m.iter().all(|x| x.is_finite())
        || (drawing != invocation(&name, m, &blend) && drawing != invocation(&name, m, ""))
    {
        return None;
    }
    Some((name, m))
}

fn unpack(stream: &Stream, limit: usize) -> Result<Vec<u8>> {
    let mut data = Vec::new();
    if stream.dict.has(b"Filter") {
        if stream.dict.get(b"Filter")?.as_name()? != b"FlateDecode" {
            return Err("Unsupported seal encoding".into());
        }
        flate2::read::ZlibDecoder::new(&stream.content[..])
            .take(limit as u64 + 1)
            .read_to_end(&mut data)?;
    } else if stream.content.len() <= limit {
        data.extend_from_slice(&stream.content);
    }
    Ok(data)
}

fn image_stream(image: &RgbaImage, alpha: bool) -> Result<Stream> {
    let mut data = Vec::new();
    for p in image.pixels() {
        if alpha {
            data.push(p[3]);
        } else {
            data.extend_from_slice(&p.0[..3]);
        }
    }
    let color = if alpha { "DeviceGray" } else { "DeviceRGB" };
    let mut stream = Stream::new(
        dictionary! {"Type"=>"XObject","Subtype"=>"Image","Width"=>image.width() as i64,"Height"=>image.height() as i64,"BitsPerComponent"=>8,"ColorSpace"=>color},
        data,
    );
    stream.compress()?;
    Ok(stream)
}

fn read_image(doc: &Document, stream: &Stream) -> Result<RgbaImage> {
    let w = stream.dict.get(b"Width")?.as_i64()?;
    let h = stream.dict.get(b"Height")?.as_i64()?;
    if !(1..=1024).contains(&w) || !(1..=1024).contains(&h) {
        return Err("Invalid seal dimensions".into());
    }
    let count = (w * h) as usize;
    let rgb = unpack(stream, count * 3)?;
    let alpha = unpack(stream.dict.get_deref(b"SMask", doc)?.as_stream()?, count)?;
    if rgb.len() != count * 3 || alpha.len() != count {
        return Err("Invalid seal image".into());
    }
    Ok(RgbaImage::from_fn(w as u32, h as u32, |x, y| {
        let i = y as usize * w as usize + x as usize;
        Rgba([rgb[i * 3], rgb[i * 3 + 1], rgb[i * 3 + 2], alpha[i]])
    }))
}

// Basis of the displayed page in PDF coordinates, including crop and rotation.
fn basis(doc: &pdf::Document, page: u16) -> Result<[Vec2; 3]> {
    let page = doc.raw().pages().get(page.into())?;
    let size = egui::vec2(page.width().value, page.height().value);
    let pixels = (size * (2048. / size.max_elem()))
        .round()
        .max(Vec2::splat(1.));
    let config = PdfRenderConfig::new().set_target_size(pixels.x as i32, pixels.y as i32);
    let point = |x, y| {
        page.pixels_to_points(x, y, &config)
            .map(|(x, y)| egui::vec2(x.value, y.value))
    };
    let origin = point(0, 0)?;
    Ok([
        origin,
        (point(pixels.x as i32, 0)? - origin) / size.x,
        (point(0, pixels.y as i32)? - origin) / size.y,
    ])
}

impl InsertSeal {
    pub(crate) fn has_seals(bytes: &[u8]) -> bool {
        bytes.split(|&b| b == b'/').any(|s| s.starts_with(KEY))
    }

    pub(crate) fn write(
        &self,
        pdf: &pdf::Document,
        bytes: &[u8],
        password: Option<&str>,
        index: u16,
    ) -> Result<Vec<u8>> {
        if index != self.page {
            return Err("Seal page changed".into());
        }
        let mut doc = Document::load_mem_with_password(bytes, password.unwrap_or_default())?;
        let page = page_id(&doc, index)?;
        let (mut res, mut objects) = resources(&doc, page)?;
        // Copy inherited graphics states so other pages keep their blend settings.
        let mut states = if res.has(b"ExtGState") {
            res.get_deref(b"ExtGState", &doc)?.as_dict()?.clone()
        } else {
            lopdf::Dictionary::new()
        };
        let mut contents = checked_contents(&doc, page)?;
        let (name, pos) = if let Some((name, ..)) = &self.original {
            let pos = contents
                .iter()
                .position(|&id| metadata(&doc, id).is_some_and(|(key, _)| key == *name))
                .ok_or("Missing seal")?;
            contents.remove(pos);
            (name.clone(), pos)
        } else {
            let Ink::Image(image) = &self.stamp.ink else {
                return Err("Missing seal image".into());
            };
            let mask = doc.add_object(image_stream(image, true)?);
            let mut rgb = image_stream(image, false)?;
            rgb.dict.set("SMask", mask);
            let id = doc.add_object(rgb);
            let mut name = format!("PSSeal{}", id.0);
            while objects.has(name.as_bytes()) || states.has(format!("{name}Blend").as_bytes()) {
                name.push('a');
            }
            objects.set(name.clone(), id);
            if !contents.is_empty() && !contents.iter().any(|&id| metadata(&doc, id).is_some()) {
                contents.insert(
                    0,
                    doc.add_object(Stream::new(Default::default(), b"q\n".to_vec())),
                );
                contents.push(doc.add_object(Stream::new(Default::default(), b"\nQ\n".to_vec())));
            }
            (name, contents.len())
        };
        let state = format!("{name}Blend");
        states.set(
            state.clone(),
            dictionary! {"Type"=>"ExtGState","BM"=>"Multiply","ca"=>f32::from(self.stamp.opacity)/100.},
        );
        res.set("ExtGState", states);
        let [origin, h, v] = basis(pdf, index)?;
        let size = self.orientation.displayed_size(self.points);
        let [tl, _, bl, br] = self
            .stamp
            .corners(size, self.angle - self.rotation(), false)
            .map(|p| {
                let p = p + size * 0.5;
                origin + h * p.x + v * p.y
            });
        let right = br - bl;
        let up = tl - bl;
        let m = [right.x, right.y, up.x, up.y, bl.x, bl.y];
        let meta = serde_json::to_vec(&(&name, m))?;
        contents.insert(
            pos,
            doc.add_object(Stream::new(
                dictionary! {KEY=>lopdf::Object::string_literal(meta)},
                invocation(&name, m, &format!("/{state} gs ")),
            )),
        );
        save_page(doc, page, res, objects, contents, self.original.is_some())
    }

    pub(crate) fn reopen(
        ctx: &Context,
        pdf: &pdf::Document,
        password: Option<&str>,
        index: u16,
        size: Vec2,
        orientation: Orientation,
        point: Vec2,
    ) -> Result<Option<(Self, Vec<u8>)>> {
        let bytes = pdf.reader_snapshot()?;
        let doc = Document::load_mem_with_password(&bytes, password.unwrap_or_default())?;
        let page = page_id(&doc, index)?;
        let mut contents = checked_contents(&doc, page)?;
        let [origin, h, v] = basis(pdf, index)?;
        let points = orientation.displayed_size(size);
        let rotation =
            egui::emath::Rot2::from_angle(f32::from(Self::rotation_for(orientation)).to_radians());
        let project =
            |p: Vec2| rotation * (egui::vec2(p.dot(h) / h.length_sq(), p.dot(v) / v.length_sq()));
        for pos in (0..contents.len()).rev() {
            let Some((name, [a, b, c, d, x, y])) = metadata(&doc, contents[pos]) else {
                continue;
            };
            let right = project(egui::vec2(a, b));
            let up = project(egui::vec2(c, d));
            let offset = project(egui::vec2(x, y) - origin - size.x * 0.5 * h - size.y * 0.5 * v)
                + (right + up) * 0.5;
            let delta = point - offset;
            if !offset.is_finite()
                || right.length() < 0.001
                || up.length() < 0.001
                || delta.dot(right).abs() > right.length_sq() * 0.5
                || delta.dot(up).abs() > up.length_sq() * 0.5
            {
                continue;
            }
            let (res, objects) = resources(&doc, page)?;
            // Keep the source alpha mask intact across repeated edits.
            let opacity = res
                .get_deref(b"ExtGState", &doc)
                .and_then(|v| v.as_dict())
                .and_then(|states| states.get_deref(format!("{name}Blend").as_bytes(), &doc))
                .and_then(|v| v.as_dict())
                .and_then(|state| state.get(b"ca"))
                .and_then(|v| v.as_float())
                .map(|value| (value * 100.).round().clamp(5., 100.) as u8)
                .unwrap_or(100);
            let image = read_image(&doc, objects.get_deref(name.as_bytes(), &doc)?.as_stream()?)?;
            let texture = preview_texture(ctx, &image);
            let width = right.length() / POINTS_PER_MM;
            let angle = right.angle().to_degrees().round() as i16;
            let mut seal = Self {
                original: None,
                preview: None,
                paper: None,
                blend: None,
                page: index,
                points,
                orientation,
                signed: pdf.signed(),
                stamp: Stamp::from_image(DynamicImage::ImageRgba8(image), 40, opacity),
                texture,
                width,
                angle,
                offset,
                drag: None,
                last_handle_click: None,
                viewport: None,
            };
            seal.place(offset);
            seal.original = Some((name, seal.offset, seal.width, angle, opacity));
            contents.remove(pos);
            let preview = save_page(doc, page, res, objects, contents, false)?;
            return Ok(Some((seal, preview)));
        }
        Ok(None)
    }
}
