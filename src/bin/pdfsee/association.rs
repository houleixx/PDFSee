use super::{localization::tr, workspace};
use eframe::egui;
use std::sync::mpsc::{self, Receiver, SyncSender, TryRecvError};

#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "macos")]
mod macos;
#[cfg(windows)]
mod windows;

type Outcome<T = ()> = Result<T, String>;

#[derive(Clone, Copy)]
enum Action {
    Set,
    #[cfg(any(windows, test))]
    Verify,
}

#[derive(Debug, PartialEq)]
enum Status {
    Confirmed,
    #[cfg(any(windows, test))]
    SettingsOpened,
    #[cfg(any(windows, test))]
    Unchanged,
}

#[cfg(any(windows, test))]
fn resolve_windows(
    action: Action,
    current: std::io::Result<bool>,
    open: impl FnOnce() -> std::io::Result<()>,
) -> std::io::Result<Status> {
    match (action, current) {
        (_, Ok(true)) => Ok(Status::Confirmed),
        (Action::Verify, Ok(false)) => Ok(Status::Unchanged),
        (Action::Verify, Err(error)) => Err(error),
        (Action::Set, _) => open().map(|_| Status::SettingsOpened),
    }
}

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
    result: SyncSender<Outcome<Status>>,
    context: egui::Context,
}

impl Completion {
    fn finish(self, outcome: Outcome<Status>) {
        let _ = self.result.send(outcome);
        self.context.request_repaint();
    }
}

enum State {
    Ready,
    Pending(Receiver<Outcome<Status>>),
    Finished(Outcome<Status>),
}

pub struct Dialog(State);

impl Default for Dialog {
    fn default() -> Self {
        Self(State::Ready)
    }
}

impl Dialog {
    pub(super) fn confirmed_default(&self) -> bool {
        matches!(self.0, State::Finished(Ok(Status::Confirmed)))
    }

    pub(super) fn start(context: &egui::Context) -> Self {
        Self::begin(context, Action::Set)
    }

    fn begin(context: &egui::Context, action: Action) -> Self {
        let (result, receiver) = mpsc::sync_channel(1);
        let completion = Completion {
            result,
            context: context.clone(),
        };
        let state = match request(completion, action) {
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
        #[cfg(windows)]
        if matches!(
            self.0,
            State::Finished(Ok(Status::SettingsOpened | Status::Unchanged))
        ) && context.input(|i| i.events.contains(&egui::Event::WindowFocused(true)))
        {
            *self = Self::begin(context, Action::Verify);
        }
        let mut start = false;
        let modal = workspace::dialog_card(context, "default-pdf-reader");
        let card = modal.show(context, |ui| {
            ui.set_width(390.0);
            workspace::dialog_heading(ui, tr("Default PDF reader", "默认 PDF 阅读器"));
            ui.add_space(5.0);
            match &self.0 {
                State::Ready => {
                    #[cfg(windows)]
                    ui.label(tr("In Windows Settings, select .pdf and choose PDFSee. Return here to check the result.", "请在 Windows 设置中选择 .pdf，设为 PDFSee。返回后将自动检查结果。"));
                    #[cfg(not(windows))]
                    ui.label(tr(
                        "Use PDFSee when you open PDF files from your file manager.",
                        "从文件管理器打开 PDF 文件时使用 PDFSee。",
                    ));
                }
                State::Pending(_) => {
                    ui.horizontal(|ui| {
                        ui.spinner();
                        #[cfg(windows)]
                        ui.label(tr("Checking the default PDF reader…", "正在检查默认 PDF 阅读器…"));
                        #[cfg(not(windows))]
                        ui.label(tr("Opening system settings…", "正在打开系统设置…"));
                    });
                }
                #[cfg(any(windows, test))]
                State::Finished(Ok(Status::SettingsOpened)) => {
                    ui.label(tr("Choose PDFSee for .pdf in Windows Settings. If needed, search for .pdf in Default apps.", "请在 Windows 设置中将 .pdf 设为使用 PDFSee 打开。找不到时，可在「默认应用」中搜索 .pdf。"));
                }
                #[cfg(any(windows, test))]
                State::Finished(Ok(Status::Unchanged)) => {
                    ui.label(tr("PDFSee is still not the default. Choose PDFSee for .pdf in Windows Settings.", "PDFSee 尚未设为默认。请在 Windows 设置中为 .pdf 选择 PDFSee。"));
                }
                State::Finished(Ok(Status::Confirmed)) => {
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
                    #[cfg(windows)]
                    let can_start = !matches!(self.0, State::Pending(_)) && !self.confirmed_default();
                    #[cfg(not(windows))]
                    let can_start = matches!(self.0, State::Ready);
                    if can_start {
                        start = workspace::form_button(
                            ui,
                            #[cfg(windows)]
                            tr("Open Settings", "打开设置"),
                            #[cfg(not(windows))]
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
        let open = !card.inner && !workspace::dialog_escape(&card);
        if start {
            *self = Self::start(context);
        }
        open
    }
}

#[cfg(target_os = "macos")]
fn request(completion: Completion, _: Action) -> Outcome {
    macos::request(completion)
}

#[cfg(not(target_os = "macos"))]
fn request(completion: Completion, _action: Action) -> Outcome {
    std::thread::Builder::new()
        .name("pdfsee-association".into())
        .spawn(move || {
            #[cfg(windows)]
            let result = windows::request(_action).map_err(|error| error.to_string());
            #[cfg(target_os = "linux")]
            let result = linux::set_default().map(|_| Status::Confirmed);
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

#[test]
fn windows_settings_require_confirmation() {
    use Status::*;
    let never_open = || panic!("unexpected settings launch");
    assert_eq!(
        resolve_windows(Action::Set, Ok(true), never_open).unwrap(),
        Confirmed
    );
    let opened = resolve_windows(Action::Set, Ok(false), || Ok(())).unwrap();
    assert_eq!(opened, SettingsOpened);
    assert!(!Dialog(State::Finished(Ok(opened))).confirmed_default());
    assert_eq!(
        resolve_windows(Action::Verify, Ok(false), never_open).unwrap(),
        Unchanged
    );
    assert_eq!(
        resolve_windows(Action::Verify, Ok(true), never_open).unwrap(),
        Confirmed
    );
    assert!(resolve_windows(
        Action::Verify,
        Err(std::io::Error::other("query")),
        never_open
    )
    .is_err());
    assert!(
        resolve_windows(Action::Set, Ok(false), || Err(std::io::Error::other(
            "launch"
        )))
        .is_err()
    );
}
