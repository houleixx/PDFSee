use super::{
    background::{Job, Progress},
    pdf::{self, Document},
};
use eframe::egui;
use image::{imageops, DynamicImage, ImageFormat, Rgba, RgbaImage};
use pdfium_render::prelude::*;
use std::{
    collections::HashSet,
    io::{Cursor, Write},
    path::{Path, PathBuf},
    sync::Arc,
};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Format {
    Pages,
    LongImage,
    ImagePdf,
    Slides,
    Word,
}

impl Format {
    pub fn label(self) -> &'static str {
        match self {
            Self::Pages => "Separate PNGs",
            Self::LongImage => "Long PNG",
            Self::ImagePdf => "Image-only PDF",
            Self::Slides => "Image slides (PPTX)",
            Self::Word => "Text (DOCX)",
        }
    }

    pub fn extension(self) -> Option<&'static str> {
        match self {
            Self::Pages => None,
            Self::LongImage => Some("png"),
            Self::ImagePdf => Some("pdf"),
            Self::Slides => Some("pptx"),
            Self::Word => Some("docx"),
        }
    }
}

pub struct Request {
    pub format: Format,
    pub pages: Vec<u16>,
    pub destination: PathBuf,
}

impl Request {
    pub fn new(
        format: Format,
        range: &str,
        count: u16,
        destination: PathBuf,
    ) -> Result<Self, String> {
        let mut seen = HashSet::new();
        let pages = pdfsee::pages::parse(range, usize::from(count))?
            .into_iter()
            .filter(|page| seen.insert(*page))
            .map(|page| page as u16)
            .collect();
        Ok(Self {
            format,
            pages,
            destination,
        })
    }
}

pub fn start(
    engine: Arc<Pdfium>,
    snapshot: Vec<u8>,
    password: Option<crate::pdf::Password>,
    request: Request,
    context: egui::Context,
) -> Result<Job, String> {
    Job::start(
        "Exporting pages",
        Some(request.destination.clone()),
        Some(request.pages.len()),
        context,
        move |progress| {
            let document =
                Document::from_snapshot(&engine, snapshot, password.as_deref()).map_err(message)?;
            run(&engine, &document, &request, progress)
        },
    )
}

fn run(
    engine: &Pdfium,
    document: &Document<'_>,
    request: &Request,
    progress: &Progress,
) -> Result<(), String> {
    progress.check()?;
    let path = &request.destination;
    if request.format == Format::Pages {
        return export_directory(document, request, progress);
    }
    let mut staged = pdf::stage_output(path)?;
    let file = staged.as_file_mut();
    match request.format {
        Format::Pages => unreachable!(),
        Format::LongImage => long_image(document, request, progress)?
            .write_to(file, ImageFormat::Png)
            .map_err(message)?,
        Format::ImagePdf => image_pdf(engine, document, request, progress)?
            .save_to_writer(file)
            .map_err(message)?,
        Format::Slides => {
            let dimensions = dimensions(document, request)?;
            let bytes = pdfsee::ooxml::pptx(&dimensions, |index| {
                render_one(document, request.pages[index], progress).and_then(|image| {
                    let mut png = Cursor::new(Vec::new());
                    image
                        .write_to(&mut png, ImageFormat::Png)
                        .map_err(message)?;
                    progress.advance();
                    Ok(png.into_inner())
                })
            })?;
            file.write_all(&bytes).map_err(message)?;
        }
        Format::Word => {
            let mut text = Vec::new();
            let mut bytes = 0usize;
            for &index in &request.pages {
                progress.check()?;
                let page = document.page_text(index).map_err(message)?;
                bytes = bytes.saturating_add(page.len());
                if page.len() > 2_000_000 || bytes > 256 * 1024 * 1024 {
                    return Err("The selected pages exceed the Word export text limit.".into());
                }
                text.push(page);
                progress.advance();
            }
            progress.check()?;
            file.write_all(&pdfsee::ooxml::docx(&text)?)
                .map_err(message)?;
        }
    }
    progress.start_commit()?;
    staged.persist(path).map_err(message)?;
    Ok(())
}

fn export_directory(
    document: &Document<'_>,
    request: &Request,
    progress: &Progress,
) -> Result<(), String> {
    let destination = &request.destination;
    let staging = stage_directory(destination)?;
    let max_page = request
        .pages
        .iter()
        .copied()
        .max()
        .ok_or("Select at least one page.")?;
    let digits = (max_page + 1).to_string().len().max(2);
    // No queued rasters. At most three encoders plus the render thread each
    // hold one page (render_image caps the bitmap at 1800 x 2400).
    let workers = std::thread::available_parallelism()
        .map_or(1, usize::from)
        .min(3)
        .min(request.pages.len());
    std::thread::scope(|scope| -> Result<(), String> {
        let mut encoders = Vec::new();
        for _ in 0..workers {
            let (send, receive) = std::sync::mpsc::sync_channel::<(DynamicImage, PathBuf)>(0);
            let worker = std::thread::Builder::new()
                .spawn_scoped(scope, move || -> Result<(), String> {
                    for (image, path) in receive {
                        progress.check()?;
                        image
                            .save_with_format(path, ImageFormat::Png)
                            .map_err(message)?;
                        progress.advance();
                    }
                    Ok(())
                })
                .map_err(message)?;
            encoders.push((send, worker));
        }
        for (index, &page) in request.pages.iter().enumerate() {
            let image = render_one(document, page, progress)?;
            let path = staging
                .path()
                .join(format!("page-{:0digits$}.png", page + 1));
            if encoders[index % workers].0.send((image, path)).is_err() {
                break; // Join below to propagate the encoder's actual error.
            }
        }
        for (send, worker) in encoders {
            drop(send);
            worker.join().map_err(|_| "PNG encoder failed.")??;
        }
        Ok(())
    })?;
    progress.start_commit()?;
    publish_directory(staging.path(), destination).map_err(message)
}

fn stage_directory(destination: &Path) -> Result<tempfile::TempDir, String> {
    if destination.symlink_metadata().is_ok() {
        return Err(
            "The export folder already exists. Choose a different parent folder or rename it."
                .into(),
        );
    }
    let parent = destination
        .parent()
        .ok_or("Choose a parent folder for the export.")?;
    tempfile::Builder::new()
        .prefix(".pdfsee-output-")
        .tempdir_in(parent)
        .map_err(message)
}

pub struct PageExport {
    pub source: PathBuf,
    pub destination: PathBuf,
    pub pages: Vec<usize>,
    pub rotation: PdfPageRenderRotation,
}

pub fn start_page_export(
    engine: Arc<Pdfium>,
    snapshot: Vec<u8>,
    password: Option<crate::pdf::Password>,
    request: PageExport,
    context: egui::Context,
) -> Result<Job, String> {
    Job::start(
        super::localization::tr("Exporting PDF pages", "正在导出 PDF 页面"),
        Some(request.destination.clone()),
        Some(request.pages.len()),
        context,
        move |progress| {
            let document =
                Document::from_snapshot(&engine, snapshot, password.as_deref()).map_err(message)?;
            export_pages(&engine, &document, &request, progress)
        },
    )
}

fn export_pages(
    engine: &Pdfium,
    document: &Document<'_>,
    request: &PageExport,
    progress: &Progress,
) -> Result<(), String> {
    progress.check()?;
    if request
        .destination
        .canonicalize()
        .ok()
        .is_some_and(|destination| {
            request
                .source
                .canonicalize()
                .is_ok_and(|source| source == destination)
        })
    {
        return Err("Choose a destination other than the input PDF.".into());
    }
    document.check_extraction()?;
    // Import together to preserve destinations between copied pages.
    let output = document.copy_pages(engine, &request.pages)?;
    if request.rotation == PdfPageRenderRotation::None {
        progress.advance_by(request.pages.len());
    } else {
        for mut page in output.pages().iter() {
            progress.check()?;
            pdf::rotate_page(&mut page, request.rotation)?;
            progress.advance();
        }
    }
    progress.check()?;
    let mut staged = pdf::stage_output(&request.destination)?;
    output
        .save_to_writer(staged.as_file_mut())
        .map_err(message)?;
    progress.start_commit()?;
    staged.persist(&request.destination).map_err(message)?;
    Ok(())
}

#[cfg(test)]
pub(super) fn verify_page_export_protection(
    engine: &Pdfium,
    document: &Document<'_>,
    source: &Path,
    output: &Path,
) {
    let mut request = PageExport {
        source: source.into(),
        destination: source.into(),
        pages: vec![0],
        rotation: PdfPageRenderRotation::Degrees180,
    };
    assert!(export_pages(engine, document, &request, &Progress::default()).is_err());
    request.destination = output.into();
    let before = std::fs::read(output).unwrap();
    let canceled = Progress::default();
    canceled.cancel();
    assert_eq!(
        export_pages(engine, document, &request, &canceled).unwrap_err(),
        super::background::CANCELED_MESSAGE,
    );
    assert_eq!(std::fs::read(output).unwrap(), before);
}

pub struct SplitRequest {
    pub titles: Vec<String>,
    pub pages: Vec<usize>,
    /// Exclusive offsets in the ordered page list, one per output file.
    pub ends: Vec<usize>,
    pub destination: PathBuf,
}

pub fn start_split(
    engine: Arc<Pdfium>,
    snapshot: Vec<u8>,
    password: Option<crate::pdf::Password>,
    request: SplitRequest,
    context: egui::Context,
) -> Result<Job, String> {
    Job::start(
        "Splitting PDF",
        Some(request.destination.clone()),
        Some(request.pages.len()),
        context,
        move |progress| {
            let document =
                Document::from_snapshot(&engine, snapshot, password.as_deref()).map_err(message)?;
            split(&engine, &document, &request, progress)
        },
    )
}

fn part_filename(index: usize, digits: usize, title: Option<&str>) -> String {
    let title: String = title
        .into_iter()
        .flat_map(|s| s.trim().chars())
        .take(56)
        .map(|c| {
            if c.is_control() || r#"\/:*?"<>|"#.contains(c) {
                '_'
            } else {
                c
            }
        })
        .collect();
    let title = title.trim_end_matches([' ', '.']);
    if title.is_empty() {
        format!("part-{index:0digits$}.pdf")
    } else {
        format!("{index:0digits$}-{title}.pdf")
    }
}

#[test]
fn bookmark_names_are_portable() {
    assert_eq!(
        part_filename(1, 2, Some("../../A:B? ")),
        "01-.._.._A_B_.pdf"
    );
    assert_eq!(part_filename(2, 2, None), "part-02.pdf");
}

fn split(
    engine: &Pdfium,
    document: &Document<'_>,
    request: &SplitRequest,
    progress: &Progress,
) -> Result<(), String> {
    progress.check()?;
    let parts = request.ends.len();
    if request.ends.first().copied().unwrap_or(0) == 0
        || request.ends.last() != Some(&request.pages.len())
        || request.ends.windows(2).any(|pair| pair[0] >= pair[1])
    {
        return Err("Invalid PDF split boundaries.".into());
    }
    let digits = parts.to_string().len().max(2);
    let staged = stage_directory(&request.destination)?;
    let mut start = 0;
    for (index, &end) in request.ends.iter().enumerate() {
        let chunk = &request.pages[start..end];
        start = end;
        progress.check()?;
        let output = document.copy_pages(engine, chunk)?;
        progress.check()?;
        let path = staged.path().join(part_filename(
            index + 1,
            digits,
            request.titles.get(index).map(String::as_str),
        ));
        let mut file = std::fs::File::create(path).map_err(message)?;
        output.save_to_writer(&mut file).map_err(message)?;
        progress.advance_by(chunk.len());
    }
    progress.start_commit()?;
    publish_directory(staged.path(), &request.destination).map_err(message)
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
fn publish_directory(source: &Path, destination: &Path) -> std::io::Result<()> {
    rustix::fs::renameat_with(
        rustix::fs::CWD,
        source,
        rustix::fs::CWD,
        destination,
        rustix::fs::RenameFlags::NOREPLACE,
    )?;
    Ok(())
}

#[cfg(not(any(target_os = "macos", target_os = "linux")))]
fn publish_directory(source: &Path, destination: &Path) -> std::io::Result<()> {
    std::fs::rename(source, destination)
}

fn render_one(
    document: &Document<'_>,
    page: u16,
    progress: &Progress,
) -> Result<DynamicImage, String> {
    progress.check()?;
    document.render_image(page).map_err(message)
}

fn dimensions(document: &Document<'_>, request: &Request) -> Result<Vec<(f64, f64)>, String> {
    request
        .pages
        .iter()
        .map(|&index| {
            let (width, height) = document.page_size(index).map_err(message)?;
            if width.is_finite() && height.is_finite() && width > 0.0 && height > 0.0 {
                Ok((width, height))
            } else {
                Err("The PDF contains an invalid page size.".into())
            }
        })
        .collect()
}

fn long_image(
    document: &Document<'_>,
    request: &Request,
    progress: &Progress,
) -> Result<DynamicImage, String> {
    let sizes = dimensions(document, request)?;
    let width = sizes.iter().map(|&(width, _)| width).fold(0.0, f64::max);
    let height = sizes.iter().map(|&(_, height)| height).sum::<f64>();
    let scale = 2.0_f64
        .min(5000.0 / width)
        .min((30_000.0 - sizes.len() as f64) / height)
        .min((23_800_000.0 / (width * height)).sqrt());
    if scale <= 0.0 || (sizes.len() > 1 && width * scale < 320.0) {
        return Err("The long image would be too narrow. Select fewer pages.".into());
    }
    let pixels = |points: f64| (points * scale).round().max(1.0) as u32;
    let width = pixels(width);
    let height = sizes.iter().map(|&(_, height)| pixels(height)).sum::<u32>();
    if u64::from(width) * u64::from(height) > 24_000_000 || height > 30_000 {
        return Err("The long image exceeds the output limits. Select fewer pages.".into());
    }
    let mut canvas = RgbaImage::from_pixel(width, height, Rgba([255; 4]));
    let mut top = 0;
    for (&page, (page_width, page_height)) in request.pages.iter().zip(sizes) {
        let (w, h) = (pixels(page_width), pixels(page_height));
        let image = render_one(document, page, progress)?
            .resize_exact(w, h, imageops::FilterType::Triangle)
            .into_rgba8();
        imageops::overlay(
            &mut canvas,
            &image,
            i64::from((width - w) / 2),
            i64::from(top),
        );
        top += h;
        progress.advance();
    }
    Ok(DynamicImage::ImageRgba8(canvas))
}

fn image_pdf<'engine>(
    engine: &'engine Pdfium,
    document: &Document<'_>,
    request: &Request,
    progress: &Progress,
) -> Result<PdfDocument<'engine>, String> {
    let mut result = engine.create_new_pdf().map_err(message)?;
    for (&index, (width, height)) in request.pages.iter().zip(dimensions(document, request)?) {
        let (width, height) = (PdfPoints::new(width as f32), PdfPoints::new(height as f32));
        let raster = render_one(document, index, progress)?;
        let mut page = result
            .pages_mut()
            .create_page_at_end(PdfPagePaperSize::from_points(width, height))
            .map_err(message)?;
        page.objects_mut()
            .create_image_object(
                PdfPoints::ZERO,
                PdfPoints::ZERO,
                &raster,
                Some(width),
                Some(height),
            )
            .map_err(message)?;
        progress.advance();
    }
    Ok(result)
}

fn message(error: impl std::fmt::Display) -> String {
    error.to_string()
}

#[cfg(test)]
pub fn verify_formats(engine: &Arc<Pdfium>, document: &Document<'_>, folder: &Path) {
    use std::{fs::File, io::Read};

    for (format, filename) in [
        (Format::Pages, "separate"),
        (Format::LongImage, "long.png"),
        (Format::ImagePdf, "flat.pdf"),
        (Format::Slides, "slides.pptx"),
        (Format::Word, "text.docx"),
    ] {
        let destination = folder.join(filename);
        let request =
            Request::new(format, "2,1,2", document.page_count(), destination.clone()).unwrap();
        assert_eq!(request.pages, [1, 0]);
        let mut job = start(
            Arc::clone(engine),
            document.export_snapshot().unwrap(),
            None,
            request,
            egui::Context::default(),
        )
        .unwrap();
        job.wait().unwrap();
        assert_eq!(job.completed(), 2);
        match format {
            Format::Pages => {
                assert!(destination.join("page-01.png").is_file());
                assert!(destination.join("page-02.png").is_file());
                let existing =
                    Request::new(format, "", document.page_count(), destination.clone()).unwrap();
                assert!(run(engine, document, &existing, &Progress::default()).is_err());
                assert!(destination.join("page-01.png").is_file());
            }
            Format::LongImage => {
                let image = image::open(&destination).unwrap();
                assert!(image.height() > image.width() * 2);
            }
            Format::ImagePdf => {
                let flat = Document::open(engine, &destination, None).unwrap();
                assert_eq!(flat.page_count(), 2);
                assert!(flat.page_text(0).unwrap().trim().is_empty());
                assert!(flat
                    .render(0)
                    .unwrap()
                    .pixels
                    .chunks_exact(4)
                    .any(|pixel| pixel[0] < 128));
            }
            Format::Slides => {
                let mut zip = zip::ZipArchive::new(File::open(&destination).unwrap()).unwrap();
                assert!(zip.by_name("ppt/slides/slide1.xml").is_ok());
                assert!(zip.by_name("ppt/slides/slide2.xml").is_ok());
                assert!(zip.by_name("ppt/slides/slide3.xml").is_err());
            }
            Format::Word => {
                let mut zip = zip::ZipArchive::new(File::open(&destination).unwrap()).unwrap();
                let mut xml = String::new();
                zip.by_name("word/document.xml")
                    .unwrap()
                    .read_to_string(&mut xml)
                    .unwrap();
                assert!(xml.find("Second page").unwrap() < xml.find("First page").unwrap());
            }
        }
    }
    let split_destination = folder.join("split");
    let request = SplitRequest {
        titles: vec![],
        pages: pdfsee::pages::parse("2,1,2,1,2", usize::from(document.page_count())).unwrap(),
        ends: vec![2, 4, 5],
        destination: split_destination.clone(),
    };
    let mut split_job = start_split(
        Arc::clone(engine),
        document.export_snapshot().unwrap(),
        None,
        request,
        egui::Context::default(),
    )
    .unwrap();
    split_job.wait().unwrap();
    assert_eq!(split_job.completed(), 5);
    for (name, pages) in [("part-01.pdf", 2), ("part-02.pdf", 2), ("part-03.pdf", 1)] {
        let part = Document::open(engine, &split_destination.join(name), None).unwrap();
        assert_eq!(part.page_count(), pages);
        assert!(part.page_text(0).unwrap().contains("Second page"));
        if pages == 2 {
            assert!(part.page_text(1).unwrap().contains("First page"));
        }
    }
    let occupied = SplitRequest {
        titles: vec![],
        pages: vec![0, 1],
        ends: vec![1, 2],
        destination: split_destination.clone(),
    };
    assert!(split(engine, document, &occupied, &Progress::default()).is_err());
    let preserved = Document::open(engine, &split_destination.join("part-01.pdf"), None).unwrap();
    assert_eq!(preserved.page_count(), 2);

    let destination = folder.join("canceled.png");
    let canceled = Request::new(
        Format::LongImage,
        "",
        document.page_count(),
        destination.clone(),
    )
    .unwrap();
    let progress = Progress::default();
    progress.cancel();
    assert_eq!(
        run(engine, document, &canceled, &progress),
        Err(super::background::CANCELED_MESSAGE.into())
    );
    assert!(!destination.exists());
}
