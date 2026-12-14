use super::{localization::tr, workspace};
use eframe::egui;
use std::sync::mpsc::{self, Receiver, SyncSender, TryRecvError};

#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "macos")]
mod macos;
#[cfg(windows)]
mod windows;

type Outcome = Result<(), String>;
const DISMISSED_KEY: &str = "pdfsee.default_pdf_prompt.dismissed";

pub(super) const PROMPT_BUTTON_SIZE: egui::Vec2 = egui::vec2(76.0, 24.0);

pub(super) fn prompt_button(ui: &egui::Ui, label: egui::RichText) -> egui::Button<'static> {
    let mut text = egui::WidgetText::from(label.size(13.0)).into_galley(
        ui,
        Some(egui::TextWrapMode::Extend),
        f32::INFINITY,
        egui::TextStyle::Button,
    );
    // egui centers the line box. Give it the same vertical midpoint as the visible glyphs.
    let center = text.mesh_bounds.center().y;
    if center.is_finite() && center > 0.0 {
        std::sync::Arc::make_mut(&mut text).rect.max.y = 2.0 * center;
    }
    egui::Button::new(text).min_size(PROMPT_BUTTON_SIZE)
}

pub(super) struct Prompt {
    dismissed: bool,
    pub visible: bool,
    #[cfg(any(windows, target_os = "linux"))]
    pending: Option<Receiver<bool>>,
    focused: bool,
}

impl Prompt {
    pub fn new(context: &egui::Context, storage: Option<&dyn eframe::Storage>) -> Self {
        let mut prompt = Self {
            dismissed: storage
                .and_then(|storage| storage.get_string(DISMISSED_KEY))
                .as_deref()
                == Some("1"),
            visible: false,
            #[cfg(any(windows, target_os = "linux"))]
            pending: None,
            focused: false,
        };
        prompt.refresh(context);
        prompt
    }

    pub fn dismiss(&mut self) {
        self.dismissed = true;
        self.hide();
    }

    pub fn hide(&mut self) -> bool {
        #[cfg(any(windows, target_os = "linux"))]
        {
            self.pending = None;
        }
        std::mem::take(&mut self.visible)
    }

    pub fn save(&self, storage: &mut dyn eframe::Storage) {
        if self.dismissed {
            storage.set_string(DISMISSED_KEY, "1".into());
        }
    }

    pub fn poll(&mut self, context: &egui::Context) {
        #[cfg(any(windows, target_os = "linux"))]
        if let Some(result) = &self.pending {
            match result.try_recv() {
                Ok(show) => {
                    self.visible = show && !self.dismissed;
                    self.pending = None;
                }
                Err(TryRecvError::Disconnected) => self.pending = None,
                Err(TryRecvError::Empty) => {}
            }
        }
        let focused = context.input(|input| input.focused);
        if focused && !self.focused && self.visible {
            self.refresh(context);
        }
        self.focused = focused;
    }

    pub fn refresh(&mut self, context: &egui::Context) {
        if self.dismissed {
            return;
        }
        #[cfg(target_os = "macos")]
        {
            let _ = context;
            self.visible = macos::should_prompt();
        }
        #[cfg(any(windows, target_os = "linux"))]
        if self.pending.is_none() {
            let (send, receive) = mpsc::sync_channel(1);
            let context = context.clone();
            if std::thread::Builder::new()
                .name("pdfsee-association-check".into())
                .spawn(move || {
                    #[cfg(windows)]
                    let show = windows::should_prompt();
                    #[cfg(target_os = "linux")]
                    let show = linux::should_prompt();
                    let _ = send.send(show);
                    context.request_repaint();
                })
                .is_ok()
            {
                self.pending = Some(receive);
            }
        }
    }
}

pub struct Completion {
    result: SyncSender<Outcome>,
    context: egui::Context,
}

impl Completion {
    fn finish(self, outcome: Outcome) {
        let _ = self.result.send(outcome);
        self.context.request_repaint();
    }
}

enum State {
    Ready,
    Pending(Receiver<Outcome>),
    Finished(Outcome),
}

pub struct Dialog(State);

impl Default for Dialog {
    fn default() -> Self {
        Self(State::Ready)
    }
}

impl Dialog {
    pub(super) fn confirmed_default(&self) -> bool {
        // On Windows, success means Settings opened. The user still has to select PDFSee.
        !cfg!(windows) && matches!(self.0, State::Finished(Ok(())))
    }

    pub(super) fn start(context: &egui::Context) -> Self {
        let (result, receiver) = mpsc::sync_channel(1);
        let completion = Completion {
            result,
            context: context.clone(),
        };
        let state = match request(completion) {
            Ok(()) => State::Pending(receiver),
            Err(error) => State::Finished(Err(error)),
        };
        context.request_repaint();
        Self(state)
    }

    pub fn show(&mut self, context: &egui::Context) -> bool {
        if let State::Pending(receiver) = &self.0 {
            match receiver.try_recv() {
                Ok(outcome) => self.0 = State::Finished(outcome),
                Err(TryRecvError::Disconnected) => {
                    self.0 = State::Finished(Err(tr(
                        "Could not complete the association request.",
                        "无法完成文件关联请求。",
                    )
                    .into()));
                }
                Err(TryRecvError::Empty) => {}
            }
        }
        let mut start = false;
        let modal = workspace::dialog_card(context, "default-pdf-reader");
        let card = modal.show(context, |ui| {
            ui.set_width(390.0);
            workspace::dialog_heading(ui, tr("Default PDF reader", "默认 PDF 阅读器"));
            ui.add_space(5.0);
            match &self.0 {
                State::Ready => {
                    ui.label(tr(
                        "Use PDFSee when you open PDF files from your file manager.",
                        "从文件管理器打开 PDF 文件时使用 PDFSee。",
                    ));
                }
                State::Pending(_) => {
                    ui.horizontal(|ui| {
                        ui.spinner();
                        ui.label(tr("Opening system settings…", "正在打开系统设置…"));
                    });
                }
                State::Finished(Ok(())) => {
                    #[cfg(windows)]
                    ui.label(tr(
                        "In Windows Settings, choose PDFSee for .pdf files.",
                        "请在 Windows 设置中将 .pdf 文件设为使用 PDFSee 打开。",
                    ));
                    #[cfg(not(windows))]
                    ui.label(tr(
                        "PDFSee is your default PDF reader.",
                        "PDFSee 已设为默认 PDF 阅读器。",
                    ));
                }
                State::Finished(Err(error)) => {
                    ui.colored_label(ui.visuals().error_fg_color, error);
                }
            }
            ui.add_space(12.0);
            ui.horizontal(|ui| {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let hover = &mut ui.visuals_mut().widgets.hovered;
                    hover.bg_stroke = egui::Stroke::NONE;
                    hover.expansion = 0.0;
                    if matches!(self.0, State::Ready) {
                        start = workspace::form_button(
                            ui,
                            tr("Set up association", "设置文件关联"),
                            145.0,
                            true,
                        );
                    }
                    workspace::form_button(ui, tr("Close", "关闭"), 72.0, true)
                })
                .inner
            })
            .inner
        });
        let open = !card.inner && !card.should_close();
        if start {
            *self = Self::start(context);
        }
        open
    }
}

#[cfg(target_os = "macos")]
fn request(completion: Completion) -> Outcome {
    macos::request(completion)
}

#[cfg(not(target_os = "macos"))]
fn request(completion: Completion) -> Outcome {
    std::thread::Builder::new()
        .name("pdfsee-association".into())
        .spawn(move || {
            #[cfg(windows)]
            let result = windows::register_and_open_settings().map_err(|error| error.to_string());
            #[cfg(target_os = "linux")]
            let result = linux::set_default();
            #[cfg(not(any(windows, target_os = "linux")))]
            let result = Err("File association is unavailable on this operating system.".into());
            completion.finish(result);
        })
        .map(|_| ())
        .map_err(|error| error.to_string())
}

#[test]
fn prompt_buttons_center_visible_glyphs() {
    let ctx = egui::Context::default();
    super::localization::install_fonts(&ctx);
    for scale in [1.0, 1.5, 2.0] {
        ctx.set_pixels_per_point(scale);
        for (label, primary) in [
            ("设为默认", true),
            ("不再提示", false),
            ("Set as default", true),
            ("Don’t ask again", false),
        ] {
            let mut bounds = egui::Rect::NOTHING;
            let output = ctx.run(Default::default(), |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let text = egui::RichText::new(label);
                        let button = prompt_button(ui, if primary { text.strong() } else { text });
                        bounds = ui
                            .add(workspace::button_surface(
                                button,
                                egui::Color32::WHITE,
                                egui::Stroke::NONE,
                            ))
                            .rect;
                    });
                });
            });
            let center = output
                .shapes
                .iter()
                .find_map(|shape| match &shape.shape {
                    egui::Shape::Text(t) if t.galley.text() == label => {
                        Some(t.pos.y + t.galley.mesh_bounds.center().y)
                    }
                    _ => None,
                })
                .unwrap();
            assert!(
                (center - bounds.center().y).abs() * scale <= 0.51,
                "{label} at {scale}x"
            );
            if matches!(label, "设为默认" | "不再提示") {
                assert_eq!(bounds.size(), PROMPT_BUTTON_SIZE);
            }
        }
    }
}
