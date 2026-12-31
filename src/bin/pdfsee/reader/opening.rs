use super::*;
use std::sync::{
    atomic::{AtomicBool, Ordering},
    mpsc,
};
use std::time::Instant;

pub(super) struct Task<'a> {
    path: PathBuf,
    password: Option<crate::pdf::Password>,
    existing: Vec<PathBuf>,
    context: egui::Context,
    cancelled: Arc<AtomicBool>,
    reply: mpsc::Sender<Event<'a>>,
}

pub(super) struct Pending<'a> {
    target: OpenTarget,
    started: Instant,
    name: String,
    cancelled: Arc<AtomicBool>,
    events: mpsc::Receiver<Event<'a>>,
    preview: Option<egui::TextureHandle>,
}

impl Drop for Pending<'_> {
    fn drop(&mut self) {
        self.cancelled.store(true, Ordering::Relaxed);
    }
}

enum Event<'a> {
    Preview(egui::TextureHandle),
    Ready(Box<OpenDocument<'a>>),
    Existing(PathBuf),
    Password(PathBuf, bool),
    Failed(PathBuf, String),
}

impl<'a> Task<'a> {
    fn run(self, engine: &'a Arc<Pdfium>) {
        let context = &self.context;
        let cancelled = || self.cancelled.load(Ordering::Relaxed);
        if cancelled() {
            return;
        }
        let path = self.path.canonicalize().unwrap_or(self.path);
        let password = self.password;
        let load = || -> Result<_, PdfiumError> {
            if self.existing.contains(&path) {
                return Ok(Some(Event::Existing(path.clone())));
            }
            let (bytes, source_version) = pdf::Document::read_tracked(&path)?;
            if cancelled() {
                return Ok(None);
            }
            // The render worker needs an independent PDFium document. Reuse the source
            // bytes instead of serializing the entire PDF again on the UI thread.
            let bytes = pdf::SharedBytes::from(bytes);
            let document = pdf::Document::from_shared(engine, bytes.clone(), password.as_deref())?;
            if cancelled() {
                return Ok(None);
            }
            let page_image = Arc::new(reader_render::texture_image(document.render_reader(0)?));
            if cancelled() {
                return Ok(None);
            }
            let texture = texture_from_image(context, Arc::clone(&page_image));
            if document.page_count() > 128 {
                let _ = self.reply.send(Event::Preview(texture.clone()));
                context.request_repaint();
            }
            let page_sizes = document.reader_sizes_until(cancelled);
            if cancelled() {
                return Ok(None);
            }
            let has_seals = crate::watermark::InsertSeal::has_seals(bytes.as_ref());
            let renderer = reader_render::Worker::start(
                Arc::clone(engine),
                bytes.clone(),
                password.clone(),
                context.clone(),
            )
            .ok();
            Ok(Some(Event::Ready(Box::new(OpenDocument {
                document,
                has_seals,
                tool_drafts: HashMap::new(),
                path: path.clone(),
                page: 0,
                texture: Some(texture),
                page_image: Some(page_image),
                selection_bounds: None,
                page_sizes,
                adjacent_pages: HashMap::new(),
                screen_pages: HashMap::new(),
                nearby_pages: 0..0,
                pending_bookmark: None,
                renderer,
                render_bytes: bytes.into(),
                full_render_failed: false,
                last_scroll_time: f64::NEG_INFINITY,
                last_fast_scroll: f64::NEG_INFINITY,
                scroll_forward: true,
                motion: reader_render::Motion::default(),
                scroll_to_page: true,
                scroll_position: None,
                scroll_anchor: None,
                scroll_layout: None,
                zoom: Zoom::default(),
                orientation: Orientation::default(),
                search: Search::default(),
                navigation: Navigation::default(),
                selection: Selection::default(),
                ocr: ocr::Cache::default(),
                password: password.clone(),
                source_version,
                revision: 0,
                saved_revision: 0,
                next_revision: 1,
                undo: VecDeque::new(),
                organize_base: None,
                page_tool: None,
                note_hits: HashMap::new(),
                note_drag: editing::NoteDrag::default(),
            }))))
        };
        let result = match load() {
            Ok(Some(result)) => result,
            Ok(None) => return,
            Err(PdfiumError::PdfiumLibraryInternalError(PdfiumInternalError::PasswordError)) => {
                Event::Password(path, password.is_some())
            }
            Err(error) => {
                let reason = match error {
                    PdfiumError::IoError(error) => error.to_string(),
                    PdfiumError::PdfiumLibraryInternalError(error) => format!("{error:?}"),
                    error => error.to_string(),
                };
                Event::Failed(path, reason)
            }
        };
        if !cancelled() && self.reply.send(result).is_ok() {
            context.request_repaint();
        }
    }
}

impl<'a> Reader<'a> {
    // A scoped thread can return owned PDFium documents borrowing the same engine
    // as the reader. Serialize opens to bound memory and preserve input order.
    pub(crate) fn enable_background_open(&mut self, scope: &'a std::thread::Scope<'a, '_>) {
        let Ok(engine) = self.engine else { return };
        let (tx, rx) = mpsc::channel::<Task<'a>>();
        scope.spawn(move || {
            for task in rx {
                task.run(engine);
            }
        });
        self.opener = Some(tx);
    }

    pub(super) fn open(&mut self, context: &egui::Context, path: PathBuf, password: Option<&str>) {
        self.open_for(context, path, password, OpenTarget::CurrentWorkspace);
    }

    pub(super) fn open_for(
        &mut self,
        context: &egui::Context,
        path: PathBuf,
        password: Option<&str>,
        target: OpenTarget,
    ) {
        let Ok(engine) = self.engine else { return };
        if self.opening.is_some() {
            return;
        }
        let (reply, events) = mpsc::channel();
        let cancelled = Arc::new(AtomicBool::new(false));
        self.opening = Some(Pending {
            target,
            started: Instant::now(),
            name: path
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned(),
            cancelled: Arc::clone(&cancelled),
            events,
            preview: None,
        });
        let task = Task {
            path,
            password: password.map(crate::pdf::Password::from),
            existing: self.documents.iter().map(|d| d.path.clone()).collect(),
            context: context.clone(),
            cancelled,
            reply,
        };
        if let Some(sender) = &self.opener {
            let _ = sender.send(task);
            context.request_repaint();
        } else {
            task.run(engine);
            self.poll_open(context);
        }
    }

    pub(super) fn poll_open(&mut self, context: &egui::Context) {
        let Some(mut pending) = self.opening.take() else {
            return;
        };
        if std::mem::take(&mut self.cancel_picker) {
            context.request_repaint();
            return;
        }
        loop {
            match pending.events.try_recv() {
                Ok(Event::Preview(texture)) => {
                    pending.preview = Some(texture);
                    continue;
                }
                Ok(Event::Ready(document)) => {
                    self.documents.push(*document);
                    self.activate_opened_pdf(context, self.documents.len() - 1, pending.target);
                }
                Ok(Event::Existing(path)) => {
                    if let Some(index) = self.documents.iter().position(|d| d.path == path) {
                        self.activate_opened_pdf(context, index, pending.target);
                        self.notify_success(tr("File already open", "文件已打开"));
                    }
                }
                Ok(Event::Password(path, incorrect)) => {
                    self.error = None;
                    self.password_prompt = Some(PasswordPrompt {
                        path,
                        incorrect,
                        password: Default::default(),
                        target: pending.target,
                    });
                }
                Ok(Event::Failed(path, reason)) => {
                    self.error = Some(format!(
                        "{} {}: {reason}",
                        tr("Could not open", "无法打开"),
                        path.display()
                    ))
                }
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.error = Some(tr("Could not open PDF", "无法打开 PDF").into())
                }
                Err(mpsc::TryRecvError::Empty) => {
                    if !file_picker::waiting(
                        context,
                        pending.started.elapsed(),
                        Some(&pending.name),
                        pending.preview.as_ref(),
                    ) {
                        self.opening = Some(pending);
                        return;
                    }
                }
            }
            context.request_repaint();
            return;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore = "requires the PDFium 7350 shared library"]
    fn background_open_cancels_and_keeps_long_document_layout() {
        let engine = pdf::test_engine();
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("long.pdf");
        let mut sample = engine.create_new_pdf().unwrap();
        for _ in 0..257 {
            sample
                .pages_mut()
                .create_page_at_end(pdfium_render::prelude::PdfPagePaperSize::a4())
                .unwrap();
        }
        sample.save_to_file(&path).unwrap();
        drop(sample);
        let ctx = egui::Context::default();
        crate::localization::install_fonts(&ctx);
        let _ = ctx.run(
            egui::RawInput {
                max_texture_side: Some(4096),
                ..Default::default()
            },
            |_| {},
        );
        std::thread::scope(|scope| {
            let mut reader = Reader::new(Ok(engine), VecDeque::new(), None, &ctx);
            reader.enable_background_open(scope);
            reader.open(&ctx, path.clone(), None);
            assert!(!reader.editing_allowed());
            reader.cancel_picker = true;
            reader.poll_open(&ctx);
            assert!(reader.documents.is_empty() && reader.editing_allowed());
            for _ in 0..2 {
                reader.open(&ctx, path.clone(), None);
                let start = Instant::now();
                while reader.opening.is_some() {
                    assert!(start.elapsed().as_secs() < 15);
                    let _ = ctx.run(
                        egui::RawInput {
                            max_texture_side: Some(4096),
                            ..Default::default()
                        },
                        |ctx| reader.poll_open(ctx),
                    );
                    std::thread::sleep(std::time::Duration::from_millis(5));
                }
                assert!(reader.error.is_none(), "{:?}", reader.error);
                assert_eq!(reader.documents.len(), 1);
                let doc = reader.active_document().unwrap();
                assert_eq!(doc.page_sizes.len(), 257);
                assert!(doc.renderer.is_some() && doc.texture.is_some());
            }
        });
    }
}
