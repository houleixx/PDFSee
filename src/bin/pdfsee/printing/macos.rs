use super::{message, Document, Progress};
use crate::localization::tr;
use pdfium_render::prelude::*;
use std::{fs, os::unix::fs::PermissionsExt, process::Command};

const HELPER: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/pdfsee-print"));

pub(super) fn print(
    engine: &Pdfium,
    snapshot: Vec<u8>,
    password: Option<&str>,
    dpi: u16,
    pages: &[usize],
    native_snapshot: bool,
    title: &str,
    language: &str,
    progress: &Progress,
) -> Result<bool, String> {
    let directory = tempfile::tempdir().map_err(message)?;
    let path = directory.path().join("print.pdf");
    progress.check()?;
    if native_snapshot {
        fs::write(&path, snapshot).map_err(message)?;
    } else {
        let source = Document::from_snapshot(engine, snapshot, password).map_err(message)?;
        prepare_raster_pdf(engine, &source, dpi, pages, progress, &path)?;
    }

    let bundled_helper = std::env::current_exe()
        .ok()
        .and_then(|exe| {
            let executable_dir = exe.parent()?;
            let contents = executable_dir.parent()?;
            (executable_dir.ends_with("MacOS")
                && contents.ends_with("Contents")
                && contents
                    .parent()?
                    .extension()
                    .is_some_and(|ext| ext == "app"))
            .then(|| contents.join("Helpers/pdfsee-print"))
        })
        .filter(|helper| helper.is_file());
    let helper = if let Some(helper) = bundled_helper {
        helper
    } else {
        let helper = directory.path().join("pdfsee-print");
        fs::write(&helper, HELPER).map_err(message)?;
        fs::set_permissions(&helper, fs::Permissions::from_mode(0o700)).map_err(message)?;
        helper
    };
    progress.start_commit()?;
    let apple_languages = if language == "zh-CN" {
        "(zh-Hans)"
    } else {
        "(en)"
    };
    let status = Command::new(&helper)
        .arg(&path)
        .arg(title)
        .arg(language)
        .args(["-AppleLanguages", apple_languages])
        .status()
        .map_err(message)?;
    match status.code() {
        Some(0) => Ok(true),
        Some(2) => Ok(false),
        _ => Err(tr(
            "Could not open the macOS print dialog.",
            "无法打开 macOS 打印对话框。",
        )
        .into()),
    }
}

fn prepare_raster_pdf(
    engine: &Pdfium,
    source: &Document<'_>,
    dpi: u16,
    pages: &[usize],
    progress: &Progress,
    path: &std::path::Path,
) -> Result<(), String> {
    let mut output = engine.create_new_pdf().map_err(message)?;
    for &index in pages {
        progress.check()?;
        let (width, height) = source.page_size(index as u16).map_err(message)?;
        let image = source
            .print_raster(index as u16, f64::from(dpi))
            .map_err(message)?;
        let width = PdfPoints::new(width as f32);
        let height = PdfPoints::new(height as f32);
        let mut page = output
            .pages_mut()
            .create_page_at_end(PdfPagePaperSize::from_points(width, height))
            .map_err(message)?;
        page.objects_mut()
            .create_image_object(
                PdfPoints::ZERO,
                PdfPoints::ZERO,
                &image,
                Some(width),
                Some(height),
            )
            .map_err(message)?;
        progress.advance();
    }
    output.save_to_file(path).map_err(message)?;
    Ok(())
}
