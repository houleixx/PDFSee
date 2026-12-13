use super::{tr, Reader};
use eframe::egui;
use std::{
    future::Future,
    path::PathBuf,
    pin::Pin,
    sync::Arc,
    task::{Context, Poll, Wake, Waker},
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
        if self.picker.is_none() {
            self.picker = Some(Picker {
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
        let cancel = egui::Modal::new("file-picker".into())
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label(tr("Waiting for the file dialog…", "正在等待系统文件窗口…"));
                });
                ui.button(tr("Cancel", "取消")).clicked()
            })
            .inner;
        self.poll_picker(ctx, cancel || self.cancel_picker);
        self.cancel_picker = false;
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

#[cfg(test)]
mod tests {
    use super::*;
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
