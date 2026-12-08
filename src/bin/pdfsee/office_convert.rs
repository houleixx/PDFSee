use super::{background::Job, pdf};
use eframe::egui;
use pdfium_render::prelude::Pdfium;
use std::{io::Write, path::PathBuf, sync::Arc};

pub fn start(
    engine: Arc<Pdfium>,
    executable: PathBuf,
    input: PathBuf,
    destination: PathBuf,
    context: egui::Context,
) -> Result<Job, String> {
    Job::start(
        "Converting Office document",
        Some(destination.clone()),
        None,
        context,
        move |progress| {
            let bytes =
                pdfsee::office::convert_controlled(&executable, &input, || progress.is_canceled())
                    .map_err(|error| error.to_string())?;
            progress.check()?;
            let mut staged = pdf::stage_output(&destination)?;
            staged
                .write_all(&bytes)
                .map_err(|error| error.to_string())?;
            let document = pdf::Document::from_snapshot(&engine, bytes, None)
                .map_err(|error| format!("LibreOffice returned an invalid PDF: {error}"))?;
            if document.page_count() == 0 {
                return Err("LibreOffice returned a PDF with no pages.".into());
            }
            progress.start_commit()?;
            staged
                .persist(destination)
                .map_err(|error| error.to_string())?;
            Ok(())
        },
    )
}

#[cfg(test)]
pub fn verify_samples(engine: &Arc<Pdfium>, samples: &std::path::Path, output: &std::path::Path) {
    let executable = pdfsee::office::find().expect("LibreOffice is required for these samples");
    for (extension, expected_pages, expected_text) in [
        ("docx", 2, "PDFSee Word first page"),
        ("xlsx", 1, "PDFSee spreadsheet test"),
        ("pptx", 2, ""),
        ("txt", 1, "PDFSee text test"),
    ] {
        let source = samples.join(format!("sample.{extension}"));
        let before = std::fs::read(&source).unwrap();
        let destination = output.join(format!("office-{extension}.pdf"));
        let mut job = start(
            Arc::clone(engine),
            executable.clone(),
            source.clone(),
            destination.clone(),
            egui::Context::default(),
        )
        .unwrap();
        job.wait().unwrap();
        let pdf = pdf::Document::open(engine, &destination, None).unwrap();
        assert_eq!(pdf.page_count(), expected_pages, "{extension}");
        if !expected_text.is_empty() {
            assert!(
                (0..pdf.page_count())
                    .any(|page| pdf.page_text(page).unwrap().contains(expected_text)),
                "{extension}"
            );
        }
        assert_eq!(std::fs::read(source).unwrap(), before);
    }
}
