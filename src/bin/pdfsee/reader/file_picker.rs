use super::{tr, workspace, Reader};
use eframe::egui;
use std::{
    future::Future,
    path::PathBuf,
    pin::Pin,
    sync::Arc,
    task::{Context, Poll, Wake, Waker},
    time::{Duration, Instant},
};

#[cfg(target_os = "linux")]
#[path = "../platform/linux_picker.rs"]
mod linux;

type Selection = Result<Vec<PathBuf>, String>;
type Response = Pin<Box<dyn Future<Output = Selection>>>;
type OnSelect =
    Box<dyn FnOnce(&mut Reader<'_>, &egui::Context, Vec<PathBuf>) -> Result<(), String>>;

#[derive(Default)]
pub(super) struct Dialog {
    filter: Option<(String, Vec<String>)>,
    filename: Option<String>,
    multiple: bool,
    folder: bool,
}

impl Dialog {
    pub(super) fn files(label: &str, extensions: &[&str]) -> Self {
        Self {
            filter: Some((
                label.into(),
                extensions.iter().map(|s| s.to_string()).collect(),
            )),
            ..Self::default()
        }
    }

    pub(super) fn pdf() -> Self {
        Self::files("PDF", &["pdf"])
    }
    pub(super) fn folder() -> Self {
        Self {
            folder: true,
            ..Self::default()
        }
    }
    pub(super) fn save(mut self, name: impl Into<String>) -> Self {
        self.filename = Some(name.into());
        self
    }
    pub(super) fn multiple(mut self) -> Self {
        self.multiple = true;
        self
    }

    fn start(self, frame: &eframe::Frame) -> Response {
        let mut native = rfd::AsyncFileDialog::new().set_parent(frame);
        if let Some((label, extensions)) = &self.filter {
            native = native.add_filter(label, extensions);
        }
        #[cfg(target_os = "linux")]
        let parent = linux::parent(frame);
        Box::pin(async move {
            #[cfg(target_os = "linux")]
            if let Some(result) = linux::choose(&self, parent.await).await {
                return result;
            }
            // Includes rfd's Zenity fallback on desktops without a portal.
            let files = if let Some(name) = self.filename {
                native
                    .set_file_name(name)
                    .save_file()
                    .await
                    .into_iter()
                    .collect()
            } else if self.folder {
                native.pick_folder().await.into_iter().collect()
            } else if self.multiple {
                native.pick_files().await.unwrap_or_default()
            } else {
                native.pick_file().await.into_iter().collect()
            };
            Ok(files.into_iter().map(PathBuf::from).collect())
        })
    }
}

struct Repaint(egui::Context);

impl Wake for Repaint {
    fn wake(self: Arc<Self>) {
        self.0.request_repaint();
    }
}

pub(super) struct Picker {
    started: Instant,
    dialog: Option<Dialog>,
    response: Option<Response>,
    selected: OnSelect,
}

impl Reader<'_> {
    pub(super) fn choose_files(
        &mut self,
        dialog: Dialog,
        selected: impl FnOnce(&mut Reader<'_>, &egui::Context, Vec<PathBuf>) -> Result<(), String>
            + 'static,
    ) {
        if self.picker.is_none() && self.opening.is_none() {
            self.picker = Some(Picker {
                started: Instant::now(),
                dialog: Some(dialog),
                response: None,
                selected: Box::new(selected),
            });
        }
    }

    pub(super) fn choose_file(
        &mut self,
        dialog: Dialog,
        selected: impl FnOnce(&mut Reader<'_>, &egui::Context, PathBuf) -> Result<(), String> + 'static,
    ) {
        self.choose_files(dialog, move |reader, ctx, mut paths| {
            if let Some(path) = paths.pop() {
                selected(reader, ctx, path)?;
            }
            Ok(())
        });
    }

    pub(super) fn show_picker(&mut self, ctx: &egui::Context, frame: &eframe::Frame) {
        let Some(picker) = &mut self.picker else {
            return;
        };
        if let Some(dialog) = picker.dialog.take() {
            picker.response = Some(dialog.start(frame));
        }
        let started = picker.started;
        let cancel = std::mem::take(&mut self.cancel_picker);
        self.poll_picker(ctx, cancel);
        if self.picker.is_some() && waiting(ctx, started.elapsed(), None, None) {
            self.poll_picker(ctx, true);
        }
    }

    fn poll_picker(&mut self, ctx: &egui::Context, cancel: bool) {
        let Some(mut picker) = self.picker.take() else {
            return;
        };
        if !cancel {
            let response = picker.response.as_mut().unwrap();
            let waker = Waker::from(Arc::new(Repaint(ctx.clone())));
            match response.as_mut().poll(&mut Context::from_waker(&waker)) {
                Poll::Pending => {
                    self.picker = Some(picker);
                    return;
                }
                Poll::Ready(Ok(paths)) if paths.is_empty() => {}
                Poll::Ready(result) => {
                    if let Err(error) = result.and_then(|paths| (picker.selected)(self, ctx, paths))
                    {
                        self.error = Some(error);
                    }
                }
            }
        }
        ctx.request_repaint();
    }
}

const WAIT_DELAY: Duration = Duration::from_millis(500);

pub(super) fn waiting(
    ctx: &egui::Context,
    elapsed: Duration,
    name: Option<&str>,
    preview: Option<&egui::TextureHandle>,
) -> bool {
    // Windows and macOS own the modal chooser. Painting behind it leaves a
    // stale frame when the OS dismisses it. Linux uses a non-modal portal
    // and relies on our dialog for cancellation and input protection.
    if name.is_none() && !cfg!(target_os = "linux") {
        return false;
    }
    if elapsed < WAIT_DELAY {
        ctx.request_repaint_after(WAIT_DELAY - elapsed);
        return false;
    }
    let palette = workspace::Palette::new(ctx);
    let id = if name.is_some() {
        "opening-pdf"
    } else {
        "file-picker"
    };
    let dialog = workspace::show_dialog(ctx, id, |ui| {
        ui.set_width(300.0);
        ui.horizontal(|ui| {
            ui.add(egui::Spinner::new().size(18.0).color(palette.icon_accent));
            ui.add_space(4.0);
            workspace::dialog_heading(
                ui,
                if name.is_some() {
                    tr("Opening PDF", "正在打开 PDF")
                } else {
                    tr("Waiting for file dialog", "等待系统文件窗口")
                },
            );
        });
        ui.add_space(8.0);
        let detail = name.unwrap_or_else(|| {
            tr(
                "Complete your selection in the system dialog.",
                "请在系统窗口中完成选择。",
            )
        });
        ui.add(
            egui::Label::new(egui::RichText::new(detail).color(palette.secondary_label)).truncate(),
        )
        .on_hover_text(detail);
        if let Some(texture) = preview {
            ui.add_space(10.0);
            ui.vertical_centered(|ui| {
                ui.add(egui::Image::new(texture).max_size(egui::vec2(280., 160.)));
            });
        }
        ui.add_space(16.0);
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            workspace::form_button(ui, tr("Cancel", "取消"), 72.0, true)
        })
        .inner
    });
    dialog.inner || dialog.dismissed
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn pdf_loading_timer_is_independent_of_time_in_native_picker() {
        let ctx = egui::Context::default();
        crate::localization::install_fonts(&ctx);
        let frame = |elapsed, name| {
            ctx.run(egui::RawInput::default(), |ctx| {
                assert!(!waiting(ctx, elapsed, name, None));
            })
        };
        let long_wait = Duration::from_secs(5);
        frame(long_wait, None);
        assert_eq!(
            frame(long_wait, None).shapes.is_empty(),
            !cfg!(target_os = "linux")
        );
        let pdf = Some("sample.pdf");
        assert!(frame(Duration::ZERO, pdf).shapes.is_empty());
        assert!(frame(WAIT_DELAY - Duration::from_millis(1), pdf)
            .shapes
            .is_empty());
        frame(WAIT_DELAY, pdf);
        assert!(!frame(WAIT_DELAY, pdf).shapes.is_empty());
    }

    #[test]
    fn picker_consumes_escape_but_keeps_open_key_release() {
        let ctx = egui::Context::default();
        let mut reader = Reader::new(Err("test"), Default::default(), None, &ctx);
        reader.choose_document();
        let key = |key, pressed| egui::Event::Key {
            key,
            pressed,
            modifiers: egui::Modifiers::NONE,
            physical_key: None,
            repeat: false,
        };
        let mut input = egui::RawInput {
            events: vec![
                key(egui::Key::O, false),
                key(egui::Key::O, true),
                key(egui::Key::Escape, true),
            ],
            ..Default::default()
        };
        eframe::App::raw_input_hook(&mut reader, &ctx, &mut input);
        assert_eq!(input.events, vec![key(egui::Key::O, false)]);
        assert!(reader.cancel_picker);
    }

    #[test]
    fn pending_picker_ignores_duplicates_and_cancel_discards_result() {
        let ctx = egui::Context::default();
        let mut reader = Reader::new(Err("test"), Default::default(), None, &ctx);
        reader.choose_document();
        reader.picker.as_mut().unwrap().response = Some(Box::pin(std::future::pending()));
        reader.choose_document();
        reader.poll_picker(&ctx, false);
        assert!(reader.picker.is_some());
        reader.poll_picker(&ctx, true);
        assert!(reader.picker.is_none());
        reader.choose_file(Dialog::pdf(), |r, _, path| {
            r.office_source = Some(path);
            Ok(())
        });
        reader.picker.as_mut().unwrap().response =
            Some(Box::pin(async { Ok(vec!["selected.pdf".into()]) }));
        reader.poll_picker(&ctx, false);
        assert_eq!(reader.office_source, Some("selected.pdf".into()));
        assert!(reader.picker.is_none());
    }
}
