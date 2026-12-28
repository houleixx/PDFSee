use super::*;
use eframe::App;
use egui::{ViewportCommand as Command, ViewportId};

// All reader windows run on the same UI thread and share PDFium and egui's
// textures. Moving the document also moves undo history and unsaved changes.
pub(crate) struct Desktop<'a> {
    main: Reader<'a>,
    windows: Vec<Window<'a>>,
    sequence: u64,
    viewport: egui::ViewportBuilder,
    root_theme: egui::ThemePreference,
}
struct Window<'a> {
    id: ViewportId,
    theme: Option<egui::ThemePreference>,
    position: egui::Pos2,
    reader: Reader<'a>,
}

// A fast drag can deliver both button events in the same frame, after
// egui has already cleared the pointer's press origin.
pub(super) fn primary_event(ctx: &egui::Context, down: bool) -> Option<egui::Pos2> {
    ctx.input(|i| {
        i.events.iter().rev().find_map(|e| match e {
            egui::Event::PointerButton {
                pos,
                pressed,
                button: egui::PointerButton::Primary,
                ..
            } if *pressed == down => Some(*pos),
            _ => None,
        })
    })
}

impl Reader<'_> {
    pub(super) fn dragged_window(
        &mut self,
        ctx: &egui::Context,
        strip: egui::Rect,
        enabled: bool,
    ) -> Option<(usize, egui::Pos2)> {
        let tab = self.drag_tab.as_ref()?;
        let release = primary_event(ctx, false);
        let (down, cancelled) =
            ctx.input(|i| (i.pointer.primary_down(), i.key_pressed(egui::Key::Escape)));
        let position = release.or_else(|| ctx.pointer_interact_pos());
        let target = self.documents.iter().position(|doc| doc.path == *tab);
        if !down || !enabled || cancelled {
            self.drag_tab = None;
        }
        if !enabled || cancelled {
            return None;
        }
        let pos = position.filter(|p| !strip.expand(24.).contains(*p))?;
        let index = target?;
        paint_drag(ctx, pos, &Palette::new(ctx));
        release.map(|_| {
            (
                index,
                window_origin(ctx) + pos.to_vec2() - egui::vec2(90., 36.),
            )
        })
    }

    pub(super) fn take_detached(
        &mut self,
        ctx: &egui::Context,
        storage: Option<&dyn eframe::Storage>,
    ) -> Option<(Self, egui::Pos2)> {
        let (index, pos) = self.detach.take()?;
        if self.documents.len() < 2
            || index >= self.documents.len()
            || !self.workspace_can_switch()
            || self.workspace != Tool::Reader
        {
            return None;
        }
        let mut next = Self::create(self.engine, VecDeque::new(), storage, ctx, Some(self));
        next.opener = self.opener.clone();
        next.preferred_rail_visible = self.preferred_rail_visible;
        next.rail_visible = self.rail_visible;
        next.page_layout = self.page_layout;
        next.active = Some(0);
        let mut doc = self.documents.remove(index);
        doc.scroll_to_page = true;
        next.documents.push(doc);
        self.set_active_tab(
            ctx,
            self.active.map(|current| {
                if current > index {
                    current - 1
                } else {
                    current.min(self.documents.len() - 1)
                }
            }),
        );
        Some((next, pos))
    }
}

impl<'a> Desktop<'a> {
    pub(crate) fn new(main: Reader<'a>, viewport: egui::ViewportBuilder) -> Self {
        Self {
            viewport,
            root_theme: main.appearance,
            main,
            windows: vec![],
            sequence: 0,
        }
    }

    fn add(&mut self, (reader, position): (Reader<'a>, egui::Pos2)) {
        self.sequence += 1;
        self.windows.push(Window {
            theme: None,
            id: ViewportId::from_hash_of(("document", self.sequence)),
            position,
            reader,
        });
    }
    fn external_requests(&mut self, ctx: &egui::Context) {
        #[cfg(target_os = "macos")]
        {
            let empty = self.main.documents.is_empty()
                && self.main.pending_inputs.is_empty()
                && self.main.opening.is_none();
            let paths = crate::macos_open::take_paths(empty);
            if !paths.is_empty() {
                self.route(ctx, paths);
            }
        }
        while let Some(Ok(paths)) = self
            .main
            .inbox
            .as_ref()
            .map(|inbox| inbox.requests.try_recv())
        {
            self.route(ctx, paths);
        }
    }

    fn route(&mut self, ctx: &egui::Context, paths: Vec<PathBuf>) {
        // A launch without files also requests activation of the main window.
        let mut show_main = paths.is_empty();
        for path in paths {
            if !self.windows.is_empty() {
                let canonical = path.canonicalize().unwrap_or_else(|_| path.clone());
                if let Some(window) = self
                    .windows
                    .iter_mut()
                    .find(|w| w.reader.documents.iter().any(|doc| doc.path == canonical))
                {
                    window.reader.pending_inputs.push_back(path);
                    show_window(ctx, window.id);
                    continue;
                }
            }
            self.main.pending_inputs.push_back(path);
            show_main = true;
        }
        if show_main {
            show_window(ctx, ViewportId::ROOT);
        }
    }
}

fn show_window(ctx: &egui::Context, id: ViewportId) {
    ctx.send_viewport_cmd_to(id, Command::Minimized(false));
    ctx.send_viewport_cmd_to(id, Command::Focus);
}

impl App for Desktop<'_> {
    fn save(&mut self, storage: &mut dyn eframe::Storage) {
        self.main.save(storage)
    }
    fn persist_egui_memory(&self) -> bool {
        false
    }
    fn raw_input_hook(&mut self, ctx: &egui::Context, input: &mut egui::RawInput) {
        self.main.raw_input_hook(ctx, input);
    }
    fn update(&mut self, ctx: &egui::Context, frame: &mut eframe::Frame) {
        self.external_requests(ctx);
        let closing = ctx.input(|i| i.viewport().close_requested());
        let multiple = !self.windows.is_empty();
        if multiple && closing {
            ctx.send_viewport_cmd(Command::CancelClose);
        }
        // Protect open documents in sibling windows from Save As operations.
        if multiple {
            let paths = self
                .main
                .documents
                .iter()
                .chain(self.windows.iter().flat_map(|w| &w.reader.documents))
                .map(|d| &d.path);
            if !self.main.window_paths.iter().eq(paths.clone()) {
                self.main.window_paths = paths.cloned().collect();
            }
        } else if self.main.other_windows {
            self.main.window_paths = Arc::default();
        }
        self.main.other_windows = multiple;
        self.main.update(ctx, frame);
        if let Some(tab) = self.main.take_detached(ctx, frame.storage()) {
            self.add(tab)
        }
        let mut pending = vec![];
        self.windows.retain_mut(|window| {
            let reader = &mut window.reader;
            let builder = self
                .viewport
                .clone()
                .with_title(reader.window_title())
                .with_position(window.position)
                .with_inner_size([960., 720.]);
            reader.appearance = self.main.appearance;
            reader.language = self.main.language.clone();
            reader.page_layout = self.main.page_layout;
            reader.other_windows = true;
            reader.window_paths = self.main.window_paths.clone();
            ctx.show_viewport_immediate(window.id, builder, |ctx, _| {
                if window.theme != Some(reader.appearance) {
                    appearance::apply_window(ctx, reader.appearance);
                    window.theme = Some(reader.appearance);
                }
                let requested = ctx.input(|i| i.viewport().close_requested());
                reader.update(ctx, frame);
                if requested
                    && reader.text_editor.is_none()
                    && reader.close_request.is_none()
                    && !reader.documents.iter().any(OpenDocument::dirty)
                {
                    reader.allow_close = true;
                }
                if let Some(tab) = reader.take_detached(ctx, frame.storage()) {
                    pending.push(tab)
                }
            });
            self.main.appearance = reader.appearance;
            self.main.page_layout = reader.page_layout;
            if self.main.language.current() != reader.language.current() {
                self.main.select_language(ctx, reader.language.current().0);
            }
            if reader.allow_close {
                ctx.request_repaint();
            }
            !reader.allow_close
        });
        if self.root_theme != self.main.appearance {
            appearance::apply_window(ctx, self.main.appearance);
            self.root_theme = self.main.appearance;
            ctx.request_repaint();
        }
        for tab in pending {
            self.add(tab);
        }
        // eframe exits with the root viewport. If it closes first, promote
        // a remaining window rather than terminating its document session.
        if multiple
            && (self.main.allow_close
                || (closing
                    && self.main.close_request.is_none()
                    && self.main.text_editor.is_none()
                    && !self.main.documents.iter().any(OpenDocument::dirty)))
        {
            if let Some(mut promoted) = self.windows.pop() {
                promoted.reader.inbox = self.main.inbox.take();
                #[cfg(target_os = "macos")]
                {
                    promoted.reader.native_menu = self.main.native_menu.take();
                }
                self.main = promoted.reader;
                ctx.send_viewport_cmd(Command::Title(self.main.window_title()));
                ctx.request_repaint();
            } else {
                ctx.send_viewport_cmd(Command::Close);
            }
        }
    }
}

pub(super) fn window_origin(ctx: &egui::Context) -> egui::Pos2 {
    ctx.input(|i| i.viewport().inner_rect.map_or(egui::Pos2::ZERO, |r| r.min))
}

fn paint_drag(ctx: &egui::Context, pos: egui::Pos2, palette: &Palette) {
    ctx.set_cursor_icon(egui::CursorIcon::Grabbing);
    let painter = ctx.layer_painter(egui::LayerId::new(
        egui::Order::Tooltip,
        "detach-tip".into(),
    ));
    let size = egui::vec2(172., 34.);
    let origin = (pos + egui::vec2(12., 12.)).clamp(
        egui::Pos2::ZERO,
        (ctx.screen_rect().max - size).max(egui::Pos2::ZERO),
    );
    let badge = egui::Rect::from_min_size(origin, size);
    painter.rect_filled(badge, 7, palette.primary);
    painter.text(
        badge.center(),
        egui::Align2::CENTER_CENTER,
        tr("Move to new window", "松开以移至新窗口"),
        egui::FontId::proportional(13.),
        egui::Color32::WHITE,
    );
}

#[test]
fn external_open_restores_main_window_before_focusing_it() {
    let ctx = egui::Context::default();
    let main = Reader::new(Err("test"), VecDeque::new(), None, &ctx);
    let mut desktop = Desktop::new(main, Default::default());
    let path = PathBuf::from("sample.pdf");
    let output = ctx.run(Default::default(), |ctx| {
        desktop.route(ctx, vec![path.clone()]);
    });
    assert_eq!(desktop.main.pending_inputs, [path]);
    assert!(output.viewport_output[&ViewportId::ROOT]
        .commands
        .windows(2)
        .any(|pair| matches!(pair, [Command::Minimized(false), Command::Focus])));
}
