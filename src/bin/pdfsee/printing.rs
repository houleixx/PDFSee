#[cfg(all(unix, not(target_os = "macos")))]
mod cups;
#[cfg(target_os = "macos")]
#[path = "printing/macos.rs"]
mod macos;
#[cfg(all(unix, not(target_os = "macos")))]
pub use cups::QueuePicker;
#[cfg(windows)]
pub(crate) mod windows;
use super::{
    background::{Job, Progress},
    pdf::{self, Document},
};
use eframe::egui;
use image::{imageops, DynamicImage, Rgba, RgbaImage};
use pdfium_render::prelude::*;
#[cfg(all(unix, not(target_os = "macos")))]
use std::io::Write;
use std::{
    path::{Path, PathBuf},
    sync::Arc,
};

use pdfsee::print_layout::{self, Rect, Size};
pub use pdfsee::print_layout::{Mode, Options};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Paper {
    A4,
    Letter,
    A3,
    A5,
    B5,
}

impl Paper {
    pub const ALL: [Self; 5] = [Self::A4, Self::Letter, Self::A3, Self::A5, Self::B5];

    pub const fn label(self) -> &'static str {
        match self {
            Self::A4 => "A4",
            Self::Letter => "US Letter",
            Self::A3 => "A3",
            Self::A5 => "A5",
            Self::B5 => "B5 (JIS)",
        }
    }

    #[cfg(all(unix, not(target_os = "macos")))]
    const fn cups_media(self) -> &'static str {
        match self {
            Self::A4 => "a4",
            Self::Letter => "letter",
            Self::A3 => "a3",
            Self::A5 => "a5",
            Self::B5 => "jis_b5_182x257mm",
        }
    }

    fn size(self, landscape: bool) -> Size {
        let (width, height) = match self {
            Self::A4 => (595.28, 841.89),
            Self::Letter => (612.0, 792.0),
            Self::A3 => (841.89, 1190.55),
            Self::A5 => (419.53, 595.28),
            Self::B5 => (515.91, 728.50),
        };
        let (width, height) = if landscape {
            (height, width)
        } else {
            (width, height)
        };
        Size { width, height }
    }
}

pub struct Request {
    pub output: print_layout::Output,
    pub pages: Vec<usize>,
    pub paper: Paper,
    pub landscape: bool,
    pub options: Options,
}

pub enum Destination {
    File(PathBuf),
    Printer {
        title: String,
        #[cfg(windows)]
        device: Option<windows::Device>,
        #[cfg(all(unix, not(target_os = "macos")))]
        queue: String,
        #[cfg(target_os = "macos")]
        completed: std::sync::mpsc::SyncSender<bool>,
        #[cfg(target_os = "macos")]
        language: &'static str,
    },
}

pub fn start(
    engine: Arc<Pdfium>,
    source: &Document<'_>,
    password: Option<crate::pdf::Password>,
    request: Request,
    destination: Destination,
    context: egui::Context,
) -> Result<Job, String> {
    if request.pages.is_empty() {
        return Err("Choose at least one page to print.".into());
    }
    let (bytes, dpi) = source.snapshot_for_printing()?;
    #[cfg(target_os = "macos")]
    let native_snapshot = source.can_print_native_snapshot()
        && request
            .pages
            .iter()
            .copied()
            .eq(0..usize::from(source.page_count()));
    let is_file = matches!(&destination, Destination::File(_));
    let label = if is_file {
        super::localization::tr("Preparing print-ready PDF", "正在准备打印版 PDF")
    } else {
        super::localization::tr("Preparing PDF for printing", "正在准备打印")
    };
    let result_path = match &destination {
        Destination::File(path) => Some(path.clone()),
        Destination::Printer { .. } => None,
    };
    Job::start(
        label,
        result_path,
        Some(request.output.sequence(request.pages.len()).count()),
        context,
        move |progress| {
            #[cfg(target_os = "macos")]
            let destination = match destination {
                Destination::Printer {
                    title,
                    completed,
                    language,
                } => {
                    let submitted = macos::print(
                        &engine,
                        bytes,
                        password.as_deref(),
                        dpi,
                        &request.pages,
                        native_snapshot,
                        &title,
                        language,
                        progress,
                    )?;
                    return completed.send(submitted).map_err(message);
                }
                file => file,
            };
            let document =
                Document::from_snapshot(&engine, bytes, password.as_deref()).map_err(message)?;
            match destination {
                Destination::File(path) => {
                    save_layout(&engine, &document, dpi, &request, &path, progress)
                }
                #[cfg(all(unix, not(target_os = "macos")))]
                Destination::Printer { title, queue } => {
                    let directory = tempfile::tempdir().map_err(message)?;
                    let path = directory.path().join("print.pdf");
                    let output = layout_pdf(&engine, &document, dpi, &request, progress)?;
                    let mut file = std::fs::File::create(&path).map_err(message)?;
                    output.save_to_writer(&mut file).map_err(message)?;
                    file.flush().map_err(message)?;
                    drop(file);
                    progress.start_commit()?;
                    cups::submit(&title, &queue, &request, &path)
                }
                #[cfg(target_os = "macos")]
                Destination::Printer { .. } => unreachable!(),
                #[cfg(windows)]
                Destination::Printer { title, device } => {
                    windows::submit(&document, dpi, &request, &title, device, progress)
                }
            }
        },
    )
}

fn save_layout(
    engine: &Pdfium,
    source: &Document<'_>,
    dpi: u16,
    request: &Request,
    destination: &Path,
    progress: &Progress,
) -> Result<(), String> {
    let result = layout_pdf(engine, source, dpi, request, progress)?;
    progress.check()?;
    let mut staged = pdf::stage_output(destination)?;
    result
        .save_to_writer(staged.as_file_mut())
        .map_err(message)?;
    progress.start_commit()?;
    staged.persist(destination).map_err(message)?;
    Ok(())
}

fn export_printable_area(sheet: Size) -> Rect {
    Rect {
        x: 24.0,
        y: 24.0,
        size: Size {
            width: sheet.width - 48.0,
            height: sheet.height - 48.0,
        },
    }
}

#[cfg(any(windows, target_os = "linux"))]
pub(super) fn preview(
    ui: &mut egui::Ui,
    paper: Paper,
    landscape: bool,
    options: Options,
    pages: &[(&egui::TextureHandle, Size)],
    per_side: usize,
    printable: Option<Rect>,
    preview_size: egui::Vec2,
) {
    use super::page_view::Orientation;

    let sheet = paper.size(landscape);
    let area = if options.mode == Mode::Fill {
        Rect {
            x: 0.0,
            y: 0.0,
            size: sheet,
        }
    } else {
        printable.unwrap_or_else(|| export_printable_area(sheet))
    };
    let paper_size = egui::vec2(sheet.width as f32, sheet.height as f32);
    let (slot, _) = ui.allocate_exact_size(preview_size, egui::Sense::hover());
    let ratio = ((slot.size() - egui::Vec2::splat(24.0)) / paper_size).min_elem();
    let paper = egui::Rect::from_center_size(slot.center(), paper_size * ratio);
    ui.painter().rect_filled(
        paper.translate(egui::vec2(1.0, 3.0)),
        0.0,
        egui::Color32::from_black_alpha(35),
    );
    ui.painter().rect_filled(paper, 0.0, egui::Color32::WHITE);
    for (&(texture, page), area) in pages.iter().zip(print_layout::slots(area, per_side)) {
        let layout = print_layout::layout(page, area.size, options);
        let orientation = if layout.rotate {
            Orientation::Left
        } else {
            Orientation::Original
        };
        let size = orientation.displayed_size(egui::vec2(page.width as f32, page.height as f32))
            * (layout.scale as f32 * ratio);
        for cell in layout.cells {
            let top = sheet.height - area.y - cell.y - cell.size.height;
            let cell_rect = egui::Rect::from_min_size(
                paper.min + egui::vec2((area.x + cell.x) as f32, top as f32) * ratio,
                egui::vec2(cell.size.width as f32, cell.size.height as f32) * ratio,
            );
            let mut preview = ui.new_child(egui::UiBuilder::new().max_rect(cell_rect));
            preview.set_clip_rect(cell_rect.intersect(paper).intersect(ui.clip_rect()));
            orientation.paint(
                preview.painter(),
                egui::Rect::from_center_size(cell_rect.center(), size),
                texture.id(),
            );
        }
    }
}

fn layout_pdf<'engine>(
    engine: &'engine Pdfium,
    source: &Document<'_>,
    dpi: u16,
    request: &Request,
    progress: &Progress,
) -> Result<PdfDocument<'engine>, String> {
    let sheet = request.paper.size(request.landscape);
    let area = export_printable_area(sheet);
    let mut result = engine.create_new_pdf().map_err(message)?;
    let width = PdfPoints::new(sheet.width as f32);
    let height = PdfPoints::new(sheet.height as f32);
    for face in request.output.sequence(request.pages.len()) {
        progress.check()?;
        let raster = compose(
            source,
            request.output.face(&request.pages, face),
            sheet,
            area,
            dpi,
            request.options,
            request.output,
        )?;
        let mut page = result
            .pages_mut()
            .create_page_at_end(PdfPagePaperSize::from_points(width, height))
            .map_err(message)?;
        page.objects_mut()
            .create_image_object(
                PdfPoints::ZERO,
                PdfPoints::ZERO,
                &DynamicImage::ImageRgba8(raster),
                Some(width),
                Some(height),
            )
            .map_err(message)?;
        progress.advance();
    }
    Ok(result)
}

fn compose(
    source: &Document<'_>,
    indices: &[usize],
    sheet: Size,
    area: Rect,
    dpi: u16,
    options: Options,
    output: print_layout::Output,
) -> Result<RgbaImage, String> {
    let pixels_per_point = (f64::from(dpi) / 72.0)
        .min(5000.0 / sheet.width.max(sheet.height))
        .min((16_000_000.0 / (sheet.width * sheet.height)).sqrt());
    if !pixels_per_point.is_finite() || pixels_per_point <= 0.0 {
        return Err("The printer reported an invalid paper size.".into());
    }
    let area = if options.mode == Mode::Fill {
        Rect {
            x: 0.0,
            y: 0.0,
            size: sheet,
        }
    } else {
        area
    };
    let mut canvas = RgbaImage::from_pixel(
        (sheet.width * pixels_per_point).floor().max(1.0) as u32,
        (sheet.height * pixels_per_point).floor().max(1.0) as u32,
        Rgba([255; 4]),
    );
    let canvas_height = canvas.height() as f64;
    for (&index, area) in indices
        .iter()
        .zip(print_layout::slots(area, output.per_side))
    {
        let index = u16::try_from(index).map_err(message)?;
        let (width, height) = source.page_size(index).map_err(message)?;
        if !width.is_finite() || !height.is_finite() || width <= 0.0 || height <= 0.0 {
            return Err("The PDF contains an invalid page size.".into());
        }
        let layout = print_layout::layout(Size { width, height }, area.size, options);
        let (width, height) = if layout.rotate {
            (height, width)
        } else {
            (width, height)
        };
        let mut bitmap = source
            .print_raster(index, f64::from(dpi) * layout.scale.min(1.0))
            .map_err(message)?
            .into_rgba8();
        if layout.rotate {
            bitmap = imageops::rotate270(&bitmap);
        }
        for cell in layout.cells {
            let cell_x = (cell.x + area.x) * pixels_per_point;
            let cell_top = canvas_height - (cell.y + area.y + cell.size.height) * pixels_per_point;
            let cell_width = cell.size.width * pixels_per_point;
            let cell_height = cell.size.height * pixels_per_point;
            let draw_width = width * layout.scale * pixels_per_point;
            let draw_height = height * layout.scale * pixels_per_point;
            blit(
                &mut canvas,
                &bitmap,
                [
                    cell_x + (cell_width - draw_width) / 2.0,
                    cell_top + (cell_height - draw_height) / 2.0,
                    draw_width,
                    draw_height,
                ],
                [cell_x, cell_top, cell_width, cell_height],
            );
        }
    }
    if output.gray {
        grayscale(canvas.as_mut());
    }
    Ok(canvas)
}

pub(super) fn grayscale(bytes: &mut [u8]) {
    for p in bytes.chunks_exact_mut(4) {
        let gray = ((77 * p[0] as u32 + 150 * p[1] as u32 + 29 * p[2] as u32) >> 8) as u8;
        p[..3].fill(gray);
    }
}

fn blit(canvas: &mut RgbaImage, image: &RgbaImage, draw: [f64; 4], clip: [f64; 4]) {
    let [x, y, w, h] = draw;
    let [cx, cy, cw, ch] = clip;
    let left = x.max(cx).max(0.0).ceil() as u32;
    let top = y.max(cy).max(0.0).ceil() as u32;
    let right = (x + w).min(cx + cw).min(f64::from(canvas.width())).floor() as u32;
    let bottom = (y + h).min(cy + ch).min(f64::from(canvas.height())).floor() as u32;
    if right <= left || bottom <= top {
        return;
    }
    let source_w = f64::from(image.width());
    let source_h = f64::from(image.height());
    let sx = ((f64::from(left) - x) / w * source_w).floor().max(0.0) as u32;
    let sy = ((f64::from(top) - y) / h * source_h).floor().max(0.0) as u32;
    let sr = ((f64::from(right) - x) / w * source_w).ceil().min(source_w) as u32;
    let sb = ((f64::from(bottom) - y) / h * source_h)
        .ceil()
        .min(source_h) as u32;
    if sr <= sx || sb <= sy {
        return;
    }
    let region = imageops::crop_imm(image, sx, sy, sr - sx, sb - sy);
    let raster = imageops::resize(
        &*region,
        right - left,
        bottom - top,
        imageops::FilterType::Triangle,
    );
    imageops::overlay(canvas, &raster, i64::from(left), i64::from(top));
}

fn message(error: impl std::fmt::Display) -> String {
    error.to_string()
}

#[cfg(test)]
pub fn verify_layout(engine: &Arc<Pdfium>, source: &Document<'_>, input: &Path, folder: &Path) {
    let target = folder.join("print-ready.pdf");
    let request = Request {
        pages: vec![1, 0],
        output: Default::default(),
        paper: Paper::Letter,
        landscape: true,
        options: Options {
            rotate: false,
            mode: Mode::Fit,
            percent: 100.0,
            copies: 4,
        },
    };
    let mut job = start(
        Arc::clone(engine),
        source,
        None,
        request,
        Destination::File(target.clone()),
        egui::Context::default(),
    )
    .unwrap();
    job.wait().unwrap();
    assert_eq!(job.completed(), 2);
    let layout = Document::open(engine, &target, None).unwrap();
    assert_eq!(layout.page_count(), 2);
    assert_eq!(layout.page_size(0).unwrap(), (792.0, 612.0));
    assert!(layout.page_text(0).unwrap().is_empty());
    let raster = layout.render_image(0).unwrap().into_rgb8();
    for (left, top) in [
        (0, 0),
        (raster.width() / 2, 0),
        (0, raster.height() / 2),
        (raster.width() / 2, raster.height() / 2),
    ] {
        assert!((top..top + raster.height() / 2).any(|y| {
            (left..left + raster.width() / 2).any(|x| raster.get_pixel(x, y)[0] < 100)
        }));
    }

    // Multiple pages on a side must not reuse the first raster, and the
    // remaining slots of a partial sheet must stay white.
    let sheet = Size {
        width: 600.,
        height: 800.,
    };
    let area = export_printable_area(sheet);
    let output = print_layout::Output {
        per_side: 2,
        gray: true,
        ..Default::default()
    };
    let bitmap = compose(source, &[0], sheet, area, 72, Options::default(), output).unwrap();
    assert!(bitmap.rows().take(400).flatten().any(|p| p[0] < 100));
    assert!(bitmap.rows().skip(400).flatten().all(|p| p.0 == [255; 4]));
    assert!(bitmap.pixels().all(|p| p[0] == p[1] && p[1] == p[2]));
    let blank = compose(source, &[], sheet, area, 72, Options::default(), output).unwrap();
    assert!(blank.pixels().all(|p| p.0 == [255; 4]));
    use lopdf::{
        encryption::crypt_filters::{Aes128CryptFilter, Aes256CryptFilter, CryptFilter},
        EncryptionState, EncryptionVersion, Permissions,
    };
    use std::collections::BTreeMap;
    for (name, aes256, permissions, expected_dpi) in [
        ("low", false, Permissions::PRINTABLE, Some(150)),
        ("denied", false, Permissions::empty(), None),
        ("aes256-low", true, Permissions::PRINTABLE, Some(150)),
        ("aes256-denied", true, Permissions::empty(), None),
    ] {
        let mut protected = lopdf::Document::load(input).unwrap();
        protected.trailer.set(
            "ID",
            vec![lopdf::Object::string_literal("pdfsee-print-test"); 2],
        );
        let key = [0x42_u8; 32];
        let version = if aes256 {
            let filter: Arc<dyn CryptFilter> = Arc::new(Aes256CryptFilter);
            EncryptionVersion::V5 {
                encrypt_metadata: true,
                crypt_filters: BTreeMap::from([(b"StdCF".to_vec(), filter)]),
                file_encryption_key: &key,
                stream_filter: b"StdCF".to_vec(),
                string_filter: b"StdCF".to_vec(),
                owner_password: "owner",
                user_password: "reader",
                permissions,
            }
        } else {
            let filter: Arc<dyn CryptFilter> = Arc::new(Aes128CryptFilter);
            EncryptionVersion::V4 {
                document: &protected,
                encrypt_metadata: true,
                crypt_filters: BTreeMap::from([(b"StdCF".to_vec(), filter)]),
                stream_filter: b"StdCF".to_vec(),
                string_filter: b"StdCF".to_vec(),
                owner_password: "owner",
                user_password: "reader",
                permissions,
            }
        };
        protected
            .encrypt(&EncryptionState::try_from(version).unwrap())
            .unwrap();
        let encrypted = folder.join(format!("{name}-print.pdf"));
        protected.save(&encrypted).unwrap();
        let opened = Document::open(engine, &encrypted, Some("reader")).unwrap();
        assert_eq!(
            opened.snapshot_for_printing().ok().map(|(_, dpi)| dpi),
            expected_dpi,
            "{name}"
        );
        if let Some(dpi) = expected_dpi {
            let raster = compose(
                &opened,
                &[0],
                Size {
                    width: 612.0,
                    height: 792.0,
                },
                Rect {
                    x: 0.0,
                    y: 0.0,
                    size: Size {
                        width: 612.0,
                        height: 792.0,
                    },
                },
                dpi,
                Options::default(),
                Default::default(),
            )
            .unwrap();
            assert_eq!(raster.dimensions(), (1275, 1650));
        }
    }
}
