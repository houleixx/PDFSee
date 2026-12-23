use super::localization::tr;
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
    #[cfg(any(windows, target_os = "linux", test))]
    Verify,
}

#[derive(Debug, PartialEq)]
enum Status {
    Confirmed,
    #[cfg(any(windows, target_os = "linux", test))]
    SettingsOpened,
    #[cfg(any(windows, target_os = "linux", test))]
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

pub(super) struct Request {
    receiver: Receiver<Outcome<Status>>,
    #[cfg(any(windows, target_os = "linux", test))]
    settings_opened: Option<std::time::Instant>,
    #[cfg(any(windows, target_os = "linux", test))]
    left_app: bool,
}

impl Request {
    fn channel(context: &egui::Context) -> (Self, Completion) {
        let (result, receiver) = mpsc::sync_channel(1);
        (
            Self {
                receiver,
                #[cfg(any(windows, target_os = "linux", test))]
                settings_opened: None,
                #[cfg(any(windows, target_os = "linux", test))]
                left_app: false,
            },
            Completion {
                result,
                context: context.clone(),
            },
        )
    }

    #[cfg(test)]
    pub(super) fn pending_for_test(context: &egui::Context) -> (Self, impl FnOnce()) {
        let (pending, completion) = Self::channel(context);
        (pending, move || completion.finish(Ok(Status::Confirmed)))
    }

    pub(super) fn start(context: &egui::Context) -> Outcome<Self> {
        Self::begin(context, Action::Set)
    }

    fn begin(context: &egui::Context, action: Action) -> Outcome<Self> {
        let (pending, completion) = Self::channel(context);
        request(completion, action)?;
        Ok(pending)
    }

    pub(super) fn poll(&mut self, context: &egui::Context) -> Option<Outcome> {
        // Keep the result queued until the toast can be seen.
        if !context.input(|i| i.focused) {
            #[cfg(any(windows, target_os = "linux", test))]
            {
                self.left_app = true;
            }
            return None;
        }
        #[cfg(any(windows, target_os = "linux", test))]
        if let Some(opened) = self.settings_opened {
            // Some desktops launch settings without transferring focus.
            let timeout = std::time::Duration::from_secs(5);
            if !self.left_app && opened.elapsed() < timeout {
                context.request_repaint_after(timeout.saturating_sub(opened.elapsed()));
                return None;
            }
            return match Self::begin(context, Action::Verify) {
                Ok(check) => {
                    *self = check;
                    None
                }
                Err(error) => Some(Err(error)),
            };
        }
        match self.receiver.try_recv() {
            Ok(Ok(Status::Confirmed)) => Some(Ok(())),
            #[cfg(any(windows, target_os = "linux", test))]
            Ok(Ok(Status::SettingsOpened)) => {
                self.settings_opened = Some(std::time::Instant::now());
                context.request_repaint();
                None
            }
            #[cfg(any(windows, target_os = "linux", test))]
            Ok(Ok(Status::Unchanged)) => Some(Err(tr(
                "PDFSee is still not the default. Choose PDFSee for .pdf under Open With or Default Apps.",
                "PDFSee 尚未设为默认。请在「打开方式」或「默认应用」中为 .pdf 选择 PDFSee。",
            ).into())),
            Ok(Err(error)) => Some(Err(error)),
            Err(TryRecvError::Empty) => None,
            Err(TryRecvError::Disconnected) => Some(Err(tr(
                "Could not complete the association request.",
                "无法完成文件关联请求。",
            )
            .into())),
        }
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
            let result = linux::request(_action);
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
                            .add(super::workspace::button_surface(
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
    let ctx = egui::Context::default();
    let (mut pending, completion) = Request::channel(&ctx);
    completion.finish(Ok(opened));
    let _ = ctx.run(Default::default(), |ctx| {
        assert!(pending.poll(ctx).is_none())
    });
    assert!(pending.settings_opened.is_some());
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
