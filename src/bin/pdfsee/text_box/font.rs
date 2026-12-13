//! Type 3 glyphs keep the selected outlines portable, including TTC/CFF fonts.
//! A ToUnicode map makes the text selectable without installing the source font.
use super::*;
use lopdf::{dictionary, Dictionary, Document, Object, Stream};
use std::{collections::BTreeMap, fmt::Write};
use ttf_parser::{Face as Font, OutlineBuilder, Permissions};

#[derive(Default)]
struct Outline {
    path: String,
    last: (f32, f32),
}
impl OutlineBuilder for Outline {
    fn move_to(&mut self, x: f32, y: f32) {
        self.last = (x, y);
        writeln!(self.path, "{x} {y} m").unwrap();
    }
    fn line_to(&mut self, x: f32, y: f32) {
        self.last = (x, y);
        writeln!(self.path, "{x} {y} l").unwrap();
    }
    fn quad_to(&mut self, cx: f32, cy: f32, x: f32, y: f32) {
        let (u, v) = self.last;
        self.curve_to(
            (u + 2. * cx) / 3.,
            (v + 2. * cy) / 3.,
            (x + 2. * cx) / 3.,
            (y + 2. * cy) / 3.,
            x,
            y,
        );
    }
    fn curve_to(&mut self, a: f32, b: f32, c: f32, d: f32, x: f32, y: f32) {
        self.last = (x, y);
        writeln!(self.path, "{a:.2} {b:.2} {c:.2} {d:.2} {x} {y} c").unwrap();
    }
    fn close(&mut self) {
        self.path.push_str("h\n");
    }
}
fn glyph(faces: &[Font], ch: char, bold: bool) -> Result<(i32, Vec<u8>), String> {
    let (face, id) = faces
        .iter()
        .find_map(|face| {
            if matches!(
                face.permissions(),
                Some(Permissions::Restricted | Permissions::PreviewAndPrint)
            ) || !face.is_outline_embedding_allowed()
                || !face.is_subsetting_allowed()
            {
                return None;
            }
            face.glyph_index(ch).map(|id| (face, id))
        })
        .ok_or_else(|| {
            format!(
                "{} {ch}",
                tr(
                    "Cannot embed this character. Try another font:",
                    "当前字体无法嵌入此字符，请换用其他字体："
                )
            )
        })?;
    let scale = 1000. / face.units_per_em() as f32;
    let width = (face.glyph_hor_advance(id).unwrap_or_default() as f32 * scale).round() as i32;
    let mut outline = Outline::default();
    let mut data = format!("{width} 0 -1500 -1500 3000 3000 d1\n");
    if face.outline_glyph(id, &mut outline).is_some() {
        writeln!(data, "{scale:.7} 0 0 {scale:.7} 0 0 cm").unwrap();
        data.push_str(&outline.path);
        if bold {
            writeln!(data, "1 j {:.2} w B", 28. / scale).unwrap();
        } else {
            data.push_str("f\n");
        }
    } else if !ch.is_whitespace() {
        return Err(format!("{} {ch}", tr("Missing glyph:", "无法绘制字符：")));
    }
    Ok((width, data.into_bytes()))
}

fn subset(
    doc: &mut Document,
    faces: &[Font],
    chars: &[char],
    bold: bool,
) -> Result<Object, String> {
    let mut procedures = Dictionary::new();
    let mut widths = Vec::new();
    let mut differences = vec![Object::Integer(1)];
    let mut map=String::from("/CIDInit /ProcSet findresource begin\n12 dict begin\nbegincmap\n/CIDSystemInfo << /Registry (Adobe) /Ordering (UCS) /Supplement 0 >> def\n/CMapName /PDFSee-UCS def\n/CMapType 2 def\n1 begincodespacerange\n<00> <FF>\nendcodespacerange\n");
    writeln!(map, "{} beginbfchar", chars.len()).unwrap();
    for (i, &ch) in chars.iter().enumerate() {
        let (width, path) = glyph(faces, ch, bold)?;
        let name = format!("g{}", i + 1);
        let mut stream = Stream::new(Dictionary::new(), path);
        stream.compress().map_err(|e| e.to_string())?;
        procedures.set(name.clone(), doc.add_object(stream));
        differences.push(Object::Name(name.into_bytes()));
        widths.push(Object::Integer(width.into()));
        write!(map, "<{:02X}> <", i + 1).unwrap();
        for unit in ch.encode_utf16(&mut [0; 2]) {
            write!(map, "{unit:04X}").unwrap();
        }
        map.push_str(">\n");
    }
    map.push_str("endbfchar\nendcmap\nCMapName currentdict /CMap defineresource pop\nend end\n");
    let cmap = doc.add_object(Stream::new(Dictionary::new(), map.into_bytes()));
    Ok(doc.add_object(dictionary!{
        "Type"=>"Font","Subtype"=>"Type3","FontBBox"=>vec![(-1500).into(),(-1500).into(),3000.into(),3000.into()],
        "FontMatrix"=>vec![0.001.into(),0.into(),0.into(),0.001.into(),0.into(),0.into()],
        "Encoding"=>dictionary!{"Type"=>"Encoding","Differences"=>differences},
        "FirstChar"=>1,"LastChar"=>chars.len() as i64,"Widths"=>widths,
        "Resources"=>Dictionary::new(),"CharProcs"=>procedures,"ToUnicode"=>cmap
    }).into())
}

pub(super) fn render(
    ctx: &egui::Context,
    doc: &mut Document,
    item: &TextBox,
) -> Result<(Dictionary, Vec<u8>), String> {
    let style = item.style;
    let data = ctx.fonts(|f| {
        let locked = f.lock();
        let defs = locked.fonts.definitions();
        defs.families[&style.face.family()]
            .iter()
            .map(|name| defs.font_data[name].clone())
            .collect::<Vec<_>>()
    });
    let faces = data
        .iter()
        .filter_map(|font| Font::parse(&font.font, font.index).ok())
        .collect::<Vec<_>>();
    let mut fonts = Dictionary::new();
    let mut codes = BTreeMap::new();
    let chars: Vec<_> = item
        .text
        .chars()
        .filter(|c| *c != '\n')
        .collect::<std::collections::BTreeSet<_>>()
        .into_iter()
        .collect();
    // PDF CMap bfchar groups have at most 100 entries.
    for (i, group) in chars.chunks(100).enumerate() {
        fonts.set(format!("F{i}"), subset(doc, &faces, group, style.bold)?);
        for (code, ch) in group.iter().enumerate() {
            codes.insert(*ch, (i, code + 1));
        }
    }
    let [r, g, b] = style.color.map(|v| v as f32 / 255.);
    let mut output = format!("{r:.5} {g:.5} {b:.5} rg\n{r:.5} {g:.5} {b:.5} RG\nBT\n");
    let skew = if style.italic { 0.22 } else { 0. };
    let mut last = None;
    let scale = 2.;
    let galley = style.layout(ctx, &item.text, scale, item.width * scale);
    let offset = style.align.to_factor() * item.width;
    for glyph in galley.rows.iter().flat_map(|row| &row.glyphs) {
        let &(font, code) = codes.get(&glyph.chr).ok_or("Invalid PDF text glyph")?;
        if last != Some(font) {
            writeln!(output, "/F{font} {} Tf", style.size).unwrap();
            last = Some(font);
        }
        let x = glyph.pos.x / scale + offset;
        let y = -glyph.pos.y / scale;
        writeln!(output, "1 0 {skew} 1 {x:.3} {y:.3} Tm <{code:02X}> Tj").unwrap();
    }
    output.push_str("ET\n");
    Ok((fonts, output.into_bytes()))
}
