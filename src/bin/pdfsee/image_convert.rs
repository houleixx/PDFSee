use super::{
    background::{Job, Progress},
    pdf,
};
use eframe::egui;
use image::{DynamicImage, ImageDecoder, ImageFormat, ImageReader};
use pdfium_render::prelude::*;
use std::{
    path::{Path, PathBuf},
    sync::Arc,
};

pub use pdfsee::image_layout::{InsertPaper, Paper};

pub const EXTENSIONS: &[&str] = &["png", "jpg", "jpeg"];

pub fn supports(path: &Path) -> bool {
    path.extension()
        .and_then(|value| value.to_str())
        .is_some_and(|value| EXTENSIONS.iter().any(|ext| value.eq_ignore_ascii_case(ext)))
}

pub fn start(
    engine: Arc<Pdfium>,
    inputs: Vec<PathBuf>,
    paper: Paper,
    destination: PathBuf,
    context: egui::Context,
) -> Result<Job, String> {
    if inputs.is_empty() {
        return Err("Choose at least one PNG or JPEG image.".into());
    }
    Job::start(
        "Converting images to PDF",
        Some(destination.clone()),
        Some(inputs.len()),
        context,
        move |progress| export(&engine, &inputs, paper, &destination, progress),
    )
}

fn export(
    engine: &Pdfium,
    inputs: &[PathBuf],
    paper: Paper,
    destination: &Path,
    progress: &Progress,
) -> Result<(), String> {
    progress.check()?;
    let mut result = engine.create_new_pdf().map_err(|error| error.to_string())?;
    insert(
        &mut result,
        0,
        inputs,
        paper,
        || progress.check(),
        || progress.advance(),
    )?;
    progress.check()?;
    let mut staged = pdf::stage_output(destination)?;
    result
        .save_to_writer(staged.as_file_mut())
        .map_err(|error| error.to_string())?;
    progress.start_commit()?;
    staged
        .persist(destination)
        .map_err(|error| error.to_string())?;
    Ok(())
}

pub fn insert(
    document: &mut PdfDocument<'_>,
    index: u16,
    inputs: &[PathBuf],
    paper: impl Into<InsertPaper>,
    mut check: impl FnMut() -> Result<(), String>,
    mut advance: impl FnMut(),
) -> Result<(), String> {
    let count = u16::try_from(inputs.len()).map_err(|_| "Too many images for a single PDF.")?;
    let pages =
        u16::try_from(document.pages().len()).map_err(|_| "Too many pages for a single PDF.")?;
    if index > pages {
        return Err("The image insertion position is outside the PDF.".into());
    }
    if pages.checked_add(count).is_none() {
        return Err("Too many pages for a single PDF.".into());
    }
    let paper = paper.into();
    for (offset, path) in (0..count).zip(inputs) {
        check()?;
        insert_one(document, index + offset, path, paper)
            .map_err(|error| format!("{}: {error}", path.display()))?;
        advance();
    }
    Ok(())
}

fn insert_one(
    document: &mut PdfDocument<'_>,
    index: u16,
    path: &Path,
    paper: InsertPaper,
) -> Result<(), String> {
    let raster = decode(path)?;
    let layout = paper.layout(f64::from(raster.width()), f64::from(raster.height()));
    let point = |value: f64| PdfPoints::new(value as f32);
    let paper = PdfPagePaperSize::from_points(point(layout.page_width), point(layout.page_height));
    let mut page = document
        .pages_mut()
        .create_page_at_index(paper, index.into())
        .map_err(|error| error.to_string())?;
    page.objects_mut()
        .create_image_object(
            point(layout.x),
            point(layout.y),
            &raster,
            Some(point(layout.width)),
            Some(point(layout.height)),
        )
        .map_err(|error| error.to_string())?;
    Ok(())
}

pub(super) fn decode(path: &Path) -> Result<DynamicImage, String> {
    let message = |error: image::ImageError| error.to_string();
    let mut reader = ImageReader::open(path)
        .and_then(ImageReader::with_guessed_format)
        .map_err(|error| error.to_string())?;
    if !matches!(reader.format(), Some(ImageFormat::Png | ImageFormat::Jpeg)) {
        return Err("Unsupported image format. Choose a PNG or JPEG.".into());
    }
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(20_000);
    limits.max_image_height = Some(20_000);
    limits.max_alloc = Some(128 * 1024 * 1024);
    reader.limits(limits);
    let mut decoder = reader.into_decoder().map_err(message)?;
    let (width, height) = decoder.dimensions();
    if width == 0 || height == 0 || u64::from(width) * u64::from(height) > 32_000_000 {
        return Err("Image dimensions are outside the supported range.".into());
    }
    let orientation = decoder.orientation().map_err(message)?;
    let mut raster = DynamicImage::from_decoder(decoder).map_err(message)?;
    raster.apply_orientation(orientation);
    Ok(raster)
}

#[cfg(test)]
pub fn verify_conversion<'engine>(
    engine: &'engine Arc<Pdfium>,
    directory: &Path,
    source_pdf: &pdf::Document<'engine>,
) {
    use image::{Rgb, RgbImage, Rgba, RgbaImage};

    let png = directory.join("透明图.png");
    let jpeg = directory.join("宽图.jpeg");
    RgbaImage::from_fn(80, 120, |x, _| {
        if x < 40 {
            Rgba([255, 0, 0, 0])
        } else {
            Rgba([20, 20, 210, 255])
        }
    })
    .save(&png)
    .unwrap();
    let mut jpeg_bytes = std::io::Cursor::new(Vec::new());
    DynamicImage::ImageRgb8(RgbImage::from_pixel(160, 100, Rgb([190, 20, 10])))
        .write_to(&mut jpeg_bytes, ImageFormat::Jpeg)
        .unwrap();
    let jpeg_bytes = jpeg_bytes.into_inner();
    std::fs::write(&jpeg, &jpeg_bytes).unwrap();
    let sources = vec![jpeg.clone(), png.clone()];

    for (paper, expected) in [
        (Paper::Original, [(120.0, 75.0), (60.0, 90.0)]),
        (Paper::A4, [(595.28, 841.89); 2]),
        (Paper::Letter, [(612.0, 792.0); 2]),
    ] {
        let output = directory.join(format!("images-{}.pdf", paper.label()));
        let mut job = start(
            Arc::clone(engine),
            sources.clone(),
            paper,
            output.clone(),
            egui::Context::default(),
        )
        .unwrap();
        job.wait().unwrap();
        assert_eq!(job.completed(), 2);
        let converted = pdf::Document::open(engine, &output, None).unwrap();
        assert_eq!(converted.page_count(), 2);
        for (index, (width, height)) in expected.into_iter().enumerate() {
            let size = converted.page_size(index as u16).unwrap();
            assert!((size.0 - width).abs() < 0.02);
            assert!((size.1 - height).abs() < 0.02);
        }
        let raster = converted.render_image(1).unwrap().into_rgb8();
        let y = raster.height() / 2;
        let white = raster.get_pixel(raster.width() * 2 / 5, y);
        let blue = raster.get_pixel(raster.width() * 3 / 5, y);
        assert!(white.0.iter().all(|&value| value >= 245));
        assert!(blue[2] > 160 && blue[0] < 80);
    }

    // EXIF orientation 6 rotates a landscape JPEG clockwise before choosing its paper dimensions.
    let rotated_jpeg = directory.join("oriented.jpg");
    let exif: &[u8] = b"\xff\xe1\x00\x22Exif\0\0II\x2a\x00\x08\x00\x00\x00\x01\x00\x12\x01\x03\x00\x01\x00\x00\x00\x06\x00\x00\x00\x00\x00\x00\x00";
    std::fs::write(
        &rotated_jpeg,
        [&jpeg_bytes[..2], exif, &jpeg_bytes[2..]].concat(),
    )
    .unwrap();
    let oriented = decode(&rotated_jpeg).unwrap();
    assert_eq!((oriented.width(), oriented.height()), (100, 160));

    let (inserted, _) = source_pdf
        .edited(
            engine,
            None,
            0,
            pdf::Edit::InsertFiles {
                gap: 1,
                paths: &sources,
            },
        )
        .unwrap();
    assert_eq!(inserted.page_count(), source_pdf.page_count() + 2);
    assert_eq!(inserted.page_size(1).unwrap(), (120.0, 75.0));
    assert_eq!(inserted.page_size(2).unwrap(), (60.0, 90.0));
    assert_eq!(source_pdf.page_count(), 2);

    let output = directory.join("existing-image-output.pdf");
    std::fs::write(&output, b"previous output").unwrap();
    let canceled = Progress::default();
    canceled.cancel();
    assert!(export(engine, &sources, Paper::A4, &output, &canceled).is_err());
    let invalid = directory.join("corrupt.png");
    std::fs::write(&invalid, b"not an image").unwrap();
    assert!(export(
        engine,
        &[jpeg, invalid],
        Paper::A4,
        &output,
        &Progress::default()
    )
    .is_err());
    assert_eq!(std::fs::read(output).unwrap(), b"previous output");
}
