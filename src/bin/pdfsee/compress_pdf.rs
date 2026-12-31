use super::{
    background::{Job, Progress},
    localization::tr,
    pdf::{self, SourceVersion},
};
use eframe::egui;
use image::{
    codecs::jpeg::{JpegDecoder, JpegEncoder},
    DynamicImage, ImageDecoder,
};
use lopdf::{Object, Stream};
use pdfium_render::prelude::Pdfium;
use std::{
    io::{BufWriter, Cursor, Read, Seek, Write},
    path::PathBuf,
    sync::Arc,
};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Level {
    Original,
    Balanced,
    Small,
}

impl Level {
    pub const ALL: [Self; 3] = [Self::Original, Self::Balanced, Self::Small];
    pub fn label(self) -> &'static str {
        match self {
            Self::Original => tr("Keep original images", "保留原图"),
            Self::Balanced => tr("Balanced", "均衡"),
            Self::Small => tr("Smaller file", "更小文件"),
        }
    }
    pub fn description(self) -> &'static str {
        match self {
            Self::Original => tr(
                "Compress data without reducing image quality.",
                "仅优化文档数据，不降低图片质量。",
            ),
            Self::Balanced => tr(
                "Recompress images for everyday reading.",
                "适度降低图片质量，适合日常阅读。",
            ),
            Self::Small => tr(
                "Reduce image resolution and quality. Fine details may blur.",
                "降低大图分辨率和图片质量，细节可能变模糊。",
            ),
        }
    }
}

pub fn output_name(source: &std::path::Path) -> String {
    let stem = source.file_stem().unwrap_or_default().to_string_lossy();
    format!("{stem}_压缩.pdf")
}

pub fn start(
    engine: Arc<Pdfium>,
    source: PathBuf,
    version: SourceVersion,
    level: Level,
    destination: PathBuf,
    context: egui::Context,
) -> Result<Job, String> {
    Job::start(
        tr("Compressing PDF", "正在压缩 PDF"),
        Some(destination.clone()),
        None,
        context,
        move |progress| {
            let bytes = pdf::read_input(&source).map_err(message)?;
            if SourceVersion::from_reader(bytes.as_slice()).map_err(message)? != version {
                return Err(tr(
                    "The PDF changed. Reopen it first.",
                    "文件已发生变化，请重新打开。",
                )
                .into());
            }
            let original_len = bytes.len() as u64;
            let mut staged = pdf::stage_output(&destination)?;
            let output_len = compress(&engine, bytes, level, progress, staged.as_file_mut())?;
            progress.start_commit()?;
            staged.persist(&destination).map_err(message)?;
            let saved = 100.0 * (original_len - output_len) as f64 / original_len as f64;
            let _ = progress.success_message.set(format!(
                "{} {:.1} KB → {:.1} KB  (−{saved:.1}%)",
                tr("Compressed", "压缩完成"),
                original_len as f64 / 1024.,
                output_len as f64 / 1024.
            ));
            Ok(())
        },
    )
}

fn message(error: impl std::fmt::Display) -> String {
    error.to_string()
}

fn compress(
    engine: &Pdfium,
    bytes: Vec<u8>,
    level: Level,
    progress: &Progress,
    file: &mut std::fs::File,
) -> Result<u64, String> {
    progress.check()?;
    let original = engine
        .load_pdf_from_byte_slice(&bytes, None)
        .map_err(message)?;
    let pages = original.pages().len();
    drop(original);
    let original_len = bytes.len() as u64;
    let mut pdf = lopdf::Document::load_mem(&bytes).map_err(message)?;
    drop(bytes);
    pdf.prune_objects();
    compress_streams(&mut pdf, level, progress)?;
    progress.check()?;
    let mut output = BufWriter::new(&mut *file);
    // Object streams compact tagged PDFs without removing their structure tree.
    if pdf.version.as_str() >= "1.5" && (100..=8192).contains(&pdf.objects.len()) {
        // lopdf 0.40 only indexes the first new object stream. Keep a single
        // bounded stream and use the ordinary writer for larger documents.
        let options = lopdf::SaveOptions::builder()
            .use_object_streams(true)
            .use_xref_streams(true)
            .max_objects_per_stream(pdf.objects.len())
            .compression_level(9)
            .build();
        pdf.save_with_options(&mut output, options)
            .map_err(message)?;
    } else {
        pdf.save_to(&mut output).map_err(message)?;
    }
    output.flush().map_err(message)?;
    drop(output);
    drop(pdf);
    let output_len = file.stream_position().map_err(message)?;
    if output_len >= original_len {
        return Err(tr(
            "No size reduction. No file was written.",
            "文件没有变小，未写入副本。",
        )
        .into());
    }
    file.rewind().map_err(message)?;
    let check = engine.load_pdf_from_reader(file, None).map_err(message)?;
    if check.pages().len() != pages {
        return Err(tr("Page count changed.", "压缩后页数不一致。").into());
    }
    for index in 0..pages {
        progress.check()?;
        check.pages().get(index).map_err(message)?;
    }
    drop(check);
    Ok(output_len)
}

// Pull disjoint mutable streams directly from the document. Keep at most two
// decoders active because a single RGB image can occupy 96 MB before resizing.
fn compress_streams(
    pdf: &mut lopdf::Document,
    level: Level,
    progress: &Progress,
) -> Result<(), String> {
    let streams =
        std::sync::Mutex::new(pdf.objects.values_mut().filter_map(|object| match object {
            Object::Stream(s) if s.allows_compression => Some(s),
            _ => None,
        }));
    let process = || -> Result<(), String> {
        loop {
            progress.check()?;
            let next = streams.lock().unwrap().next();
            let Some(stream) = next else { return Ok(()) };
            stream.compress().map_err(message)?;
            if level != Level::Original {
                shrink_image(stream, level);
            }
        }
    };
    if std::thread::available_parallelism().map_or(1, usize::from) < 2 {
        return process();
    }
    std::thread::scope(|scope| {
        let worker = std::thread::Builder::new()
            .spawn_scoped(scope, &process)
            .map_err(message)?;
        let result = process();
        worker
            .join()
            .map_err(|_| "PDF compression worker failed.")??;
        result
    })
}

// Only rewrite plain 8-bit images. Masks, predictors and custom color spaces
// need their own decoding rules and must stay paired with the original pixels.
fn shrink_image(stream: &mut Stream, level: Level) -> Option<()> {
    let d = &stream.dict;
    if d.get(b"Subtype").ok()?.as_name().ok()? != b"Image"
        || d.get(b"BitsPerComponent").ok()?.as_i64().ok()? != 8
        || [
            "SMask",
            "Mask",
            "ImageMask",
            "Decode",
            "DecodeParms",
            "F",
            "Alternates",
        ]
        .iter()
        .any(|k| d.has(k.as_bytes()))
    {
        return None;
    }
    let channels = match d.get(b"ColorSpace").ok()?.as_name().ok()? {
        b"DeviceRGB" => 3,
        b"DeviceGray" => 1,
        _ => return None,
    };
    let dim = |key: &[u8]| u32::try_from(d.get(key).ok()?.as_i64().ok()?).ok();
    let (w, h) = (dim(b"Width")?, dim(b"Height")?);
    let pixels = u64::from(w) * u64::from(h);
    if !(65536..=32000000).contains(&pixels) || w.max(h) > 32768 {
        return None;
    }
    let size = pixels * channels;
    let image = match d
        .get(b"Filter")
        .ok()
        .map(|f| f.as_name())
        .transpose()
        .ok()?
    {
        Some(b"DCTDecode") => {
            let decoder = JpegDecoder::new(Cursor::new(&stream.content)).ok()?;
            if decoder.dimensions() != (w, h) || decoder.total_bytes() != size {
                return None;
            }
            DynamicImage::from_decoder(decoder).ok()?
        }
        filter @ (None | Some(b"FlateDecode")) => {
            let data = if filter.is_some() {
                let mut data = Vec::new();
                flate2::read::ZlibDecoder::new(stream.content.as_slice())
                    .take(size + 1)
                    .read_to_end(&mut data)
                    .ok()?;
                data
            } else {
                if stream.content.len() as u64 != size {
                    return None;
                }
                stream.content.clone()
            };
            if data.len() as u64 != size {
                return None;
            }
            if channels == 1 {
                DynamicImage::ImageLuma8(image::GrayImage::from_raw(w, h, data)?)
            } else {
                DynamicImage::ImageRgb8(image::RgbImage::from_raw(w, h, data)?)
            }
        }
        _ => return None,
    };
    let (limit, quality) = match level {
        Level::Original => return None,
        Level::Balanced => (2560, 82),
        Level::Small => ((w.max(h) * 3 / 4).clamp(640, 1600), 45),
    };
    let image = if w.max(h) > limit {
        image.resize(limit, limit, image::imageops::FilterType::Triangle)
    } else {
        image
    };
    let mut data = Vec::new();
    JpegEncoder::new_with_quality(&mut data, quality)
        .encode_image(&image)
        .ok()?;
    if data.len() >= stream.content.len() {
        return None;
    }
    stream.dict.set("Width", image.width() as i64);
    stream.dict.set("Height", image.height() as i64);
    stream.dict.set("Filter", "DCTDecode");
    stream.set_content(data);
    Some(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use lopdf::dictionary;

    #[test]
    fn output_name_preserves_the_stem_without_the_directory_or_extension() {
        assert_eq!(
            output_name("文件夹/报告.v2_副本.PDF".as_ref()),
            "报告.v2_副本_压缩.pdf"
        );
    }

    fn image_stream() -> Stream {
        let data = (0..512 * 512)
            .flat_map(|i| [180, (i % 256) as u8, 25])
            .collect();
        Stream::new(
            dictionary! {"Type"=>"XObject","Subtype"=>"Image","ColorSpace"=>"DeviceRGB","BitsPerComponent"=>8,"Width"=>512,"Height"=>512},
            data,
        )
    }

    #[test]
    fn preserves_masks_and_rejects_invalid_image_lengths() {
        let mut stream = image_stream();
        stream.dict.set("SMask", (99, 0));
        assert!(shrink_image(&mut stream, Level::Small).is_none());
        stream.dict.remove(b"SMask");
        stream.content.pop();
        assert!(shrink_image(&mut stream, Level::Balanced).is_none());
        assert!(!stream.dict.has(b"Filter"));
    }

    #[test]
    fn reduces_large_jpegs_and_preserves_aspect_ratio() {
        let image = image::RgbImage::from_fn(1800, 450, |x, y| {
            image::Rgb([x as u8, y as u8, (x * y) as u8])
        });
        let mut jpeg = Vec::new();
        JpegEncoder::new_with_quality(&mut jpeg, 96)
            .encode_image(&image)
            .unwrap();
        let mut stream = image_stream();
        stream.dict.set("Width", 1800);
        stream.dict.set("Height", 450);
        stream.dict.set("Filter", "DCTDecode");
        stream.set_content(jpeg);
        shrink_image(&mut stream, Level::Small).unwrap();
        assert_eq!(
            JpegDecoder::new(Cursor::new(&stream.content))
                .unwrap()
                .dimensions(),
            (1350, 338)
        );
    }

    #[test]
    #[ignore = "requires PDFium"]
    fn compresses_searchable_pdf_in_all_modes() {
        let engine = pdf::test_engine();
        let dir = tempfile::tempdir().unwrap();
        let input = dir.path().join("样本.pdf");
        let output = dir.path().join("副本.pdf");
        let mut doc = lopdf::Document::with_version("1.5");
        let pages = doc.new_object_id();
        let font =
            doc.add_object(dictionary! {"Type"=>"Font","Subtype"=>"Type1","BaseFont"=>"Helvetica"});
        let image = doc.add_object(image_stream());
        let contents = doc.add_object(Stream::new(
            dictionary! {},
            b"q 250 0 0 250 0 0 cm /Im Do Q BT /F 20 Tf 20 270 Td (Searchable) Tj ET".to_vec(),
        ));
        let page=doc.add_object(dictionary!{"Type"=>"Page","Parent"=>pages,"MediaBox"=>vec![0.into(),0.into(),300.into(),300.into()],"Contents"=>contents,"Resources"=>dictionary!{"Font"=>dictionary!{"F"=>font},"XObject"=>dictionary!{"Im"=>image}}});
        doc.objects.insert(
            pages,
            dictionary! {"Type"=>"Pages","Kids"=>vec![page.into()],"Count"=>1}.into(),
        );
        // More than lopdf's default 100 objects per stream. Verify that even
        // the last reference resolves without relying on PDFium's repair.
        let entries = (0..350)
            .map(|i| Object::Reference(doc.add_object(dictionary! {"Index"=>i})))
            .collect::<Vec<_>>();
        let root =
            doc.add_object(dictionary! {"Type"=>"Catalog","Pages"=>pages,"TestEntries"=>entries});
        doc.trailer.set("Root", root);
        doc.save(&input).unwrap();
        let original = std::fs::read(&input).unwrap();
        let version = SourceVersion::read(&input).unwrap();
        let source = pdf::Document::open(engine, &input, None).unwrap();
        source.check_compression().unwrap();
        let mut lossless_size = 0;
        for level in Level::ALL {
            let mut job = start(
                engine.clone(),
                input.clone(),
                version,
                level,
                output.clone(),
                egui::Context::default(),
            )
            .unwrap();
            job.wait().unwrap();
            eprintln!("{}", job.success_message().unwrap());
            assert_eq!(original, std::fs::read(&input).unwrap());
            let size = std::fs::read(&output).unwrap().len();
            assert!(size < original.len());
            if level == Level::Original {
                lossless_size = size;
                let packed = lopdf::Document::load(&output).unwrap();
                let entries = packed
                    .catalog()
                    .unwrap()
                    .get(b"TestEntries")
                    .unwrap()
                    .as_array()
                    .unwrap();
                assert_eq!(entries.len(), 350);
                for (i, entry) in entries.iter().enumerate() {
                    let item = packed
                        .get_dictionary(entry.as_reference().unwrap())
                        .unwrap();
                    assert_eq!(item.get(b"Index").unwrap().as_i64().unwrap(), i as i64);
                }
                assert_eq!(
                    packed
                        .objects
                        .values()
                        .filter(|o| o.type_name().ok() == Some(b"ObjStm"))
                        .count(),
                    1
                );
            }
            assert!(size <= lossless_size);
            let result = pdf::Document::open(engine, &output, None).unwrap();
            assert!(result.page_contains(0, "Searchable").unwrap());
            let bitmap = result.render_image(0).unwrap().to_rgb8();
            let color = bitmap.get_pixel(bitmap.width() / 2, bitmap.height() / 2);
            assert!(color[0] > 140 && color[2] < 65);
        }
        let existing = dir.path().join("existing.pdf");
        std::fs::write(&existing, b"unchanged").unwrap();
        let mut job = start(
            engine.clone(),
            output.clone(),
            SourceVersion::read(&output).unwrap(),
            Level::Original,
            existing.clone(),
            egui::Context::default(),
        )
        .unwrap();
        assert!(job.wait().is_err());
        assert_eq!(std::fs::read(existing).unwrap(), b"unchanged");
    }
}
