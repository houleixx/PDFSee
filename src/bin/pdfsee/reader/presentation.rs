mod transition;
use super::{egui, tr, workspace, OpenDocument, Reader, RenderRequest, RenderSize, Tool};
use egui::{vec2, Color32, Key};
use std::time::Duration;
use transition::{Direction, Slides};

const INTERVAL: &str = "pdfsee.presentation.seconds";
const LOOP: &str = "pdfsee.presentation.loop";
const PRESETS: [u32; 6] = [3, 5, 10, 15, 30, 60];
const MAX_SECONDS: u32 = 86400;

pub(super) struct Presentation {
    seconds: u32,
    looping: bool,
    session: Option<Session>,
}

impl Presentation {
    pub(super) fn load(storage: Option<&dyn eframe::Storage>) -> Self {
        Self {
            seconds: storage
                .and_then(|s| eframe::get_value::<u32>(s, INTERVAL))
                .unwrap_or(5)
                .clamp(1, MAX_SECONDS),
            looping: storage
                .and_then(|s| eframe::get_value(s, LOOP))
                .unwrap_or(false),
            session: None,
        }
    }

    pub(super) fn save(&self, storage: &mut dyn eframe::Storage) {
        eframe::set_value(storage, INTERVAL, &self.seconds);
        eframe::set_value(storage, LOOP, &self.looping);
    }
}

struct Session {
    page: u16,
    last: u16,
    was_fullscreen: bool,
    playing: bool,
    deadline: Option<f64>,
    hide_at: f64,
    settings: bool,
    slides: Slides,
}

impl Session {
    fn new(page: u16, last: u16, was_fullscreen: bool, now: f64) -> Self {
        Self {
            page,
            last,
            was_fullscreen,
            playing: false,
            deadline: None,
            hide_at: now + 3.0,
            settings: false,
            slides: Slides::default(),
        }
    }

    fn turn(&mut self, direction: Direction, looping: bool) {
        let page = match direction {
            Direction::Forward => self.next(looping),
            Direction::Backward => self.page.saturating_sub(1),
        };
        if page == self.page {
            return;
        }
        self.slides.turn(direction);
        self.page = page;
        self.deadline = None;
        if self.page == self.last && !looping {
            self.playing = false;
        }
    }

    fn next(&self, looping: bool) -> u16 {
        if looping && self.page == self.last {
            0
        } else {
            (self.page + 1).min(self.last)
        }
    }

    // Start the countdown only once the full page is on screen.
    fn tick(&mut self, now: f64, seconds: u32, looping: bool) {
        if !looping && self.page == self.last {
            self.playing = false;
        }
        if !self.playing {
            self.deadline = None;
        } else if self.deadline.is_some_and(|end| now >= end) {
            self.turn(Direction::Forward, looping);
        } else {
            self.deadline.get_or_insert(now + f64::from(seconds));
        }
    }

    fn controls(
        &mut self,
        ctx: &egui::Context,
        now: f64,
        seconds: &mut u32,
        looping: &mut bool,
    ) -> bool {
        if ctx.input(|i| i.pointer.delta() != egui::Vec2::ZERO || i.pointer.any_down()) {
            self.hide_at = now + 3.0;
        }
        if now >= self.hide_at && !self.settings {
            ctx.set_cursor_icon(egui::CursorIcon::None);
            return false;
        }
        let palette = workspace::Palette::for_dark_mode(false);
        let frame = egui::Frame::new()
            .fill(palette.paper)
            .stroke(palette.toolbar_stroke)
            .shadow(egui::epaint::Shadow {
                offset: [0, 4],
                blur: 16,
                spread: 0,
                color: Color32::from_black_alpha(52),
            });
        let mut exit = false;
        let mut interval_center = ctx.screen_rect().center().x;
        egui::Area::new("presentation-controls".into())
            .order(egui::Order::Foreground)
            .anchor(egui::Align2::CENTER_BOTTOM, [0.0, -32.0])
            .show(ctx, |ui| {
                *ui.visuals_mut() = egui::Visuals::light();
                ui.spacing_mut().item_spacing.x = 4.;
                frame
                    .corner_radius(22)
                    .inner_margin(egui::Margin::symmetric(11, 3))
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.set_height(36.);
                            ui.add_sized(
                                [50., 36.],
                                egui::Label::new(
                                    egui::RichText::new(format!(
                                        "{} / {}",
                                        self.page + 1,
                                        self.last + 1
                                    ))
                                    .size(14.)
                                    .color(palette.label),
                                )
                                .extend(),
                            );
                            bar_divider(ui, &palette);
                            if control(ui, &palette, Icon::Previous, self.page > 0, false).clicked()
                            {
                                self.turn(Direction::Backward, *looping);
                            }
                            let icon = if self.playing {
                                Icon::Pause
                            } else {
                                Icon::Play
                            };
                            if control(ui, &palette, icon, self.last > 0, false).clicked() {
                                self.playing = !self.playing;
                                if self.playing && self.page == self.last && !*looping {
                                    self.turn(Direction::Forward, true);
                                }
                                self.deadline = None;
                                self.settings = false;
                            }
                            if control(
                                ui,
                                &palette,
                                Icon::Next,
                                self.page < self.last || *looping,
                                false,
                            )
                            .clicked()
                            {
                                self.turn(Direction::Forward, *looping);
                            }
                            bar_divider(ui, &palette);
                            let interval = format!("{seconds} {}    ", tr("s", "秒"));
                            let button = egui::Button::new(
                                egui::RichText::new(interval).size(14.).color(palette.label),
                            )
                            .min_size(vec2(68., workspace::READER_CONTROL_WIDTH));
                            let fill = if self.settings {
                                palette.selected
                            } else {
                                Color32::TRANSPARENT
                            };
                            let response = ui
                                .add(workspace::button_surface(button, fill, egui::Stroke::NONE))
                                .on_hover_text(tr("Interval", "播放间隔"));
                            interval_center = response.rect.center().x;
                            workspace::paint_combo_arrow(
                                ui,
                                response
                                    .rect
                                    .translate(vec2(response.rect.width() / 2. - 10., 0.)),
                                ui.style().interact(&response),
                                self.settings,
                                3.,
                            );
                            if response.clicked() {
                                self.settings = !self.settings;
                            }
                            if control(ui, &palette, Icon::Loop, self.last > 0, *looping).clicked()
                            {
                                *looping = !*looping;
                            }
                            exit = control(ui, &palette, Icon::Exit, true, false).clicked();
                        });
                    });
            });
        if self.settings {
            egui::Area::new("presentation-interval".into())
                .order(egui::Order::Foreground)
                .anchor(
                    egui::Align2::CENTER_BOTTOM,
                    [interval_center - ctx.screen_rect().center().x, -86.],
                )
                .show(ctx, |ui| {
                    *ui.visuals_mut() = egui::Visuals::light();
                    frame.corner_radius(14).inner_margin(13).show(ui, |ui| {
                        self.interval_controls(ui, seconds, &palette);
                    });
                });
        }
        if !self.settings {
            ctx.request_repaint_after(Duration::from_secs_f64((self.hide_at - now).max(0.0)));
        }
        exit
    }

    fn interval_controls(
        &mut self,
        ui: &mut egui::Ui,
        seconds: &mut u32,
        palette: &workspace::Palette,
    ) {
        const WIDTH: f32 = 294.;
        ui.set_width(WIDTH);
        ui.spacing_mut().item_spacing = vec2(6., 10.);
        ui.spacing_mut().button_padding = vec2(3., 2.);
        ui.visuals_mut().override_text_color = Some(palette.label);
        ui.label(
            egui::RichText::new(tr("Time per page", "每页停留时间"))
                .size(14.)
                .strong(),
        );
        ui.horizontal(|ui| {
            for value in PRESETS {
                let selected = *seconds == value;
                let (fill, ink) = if selected {
                    (palette.selected, palette.accent)
                } else {
                    (palette.rail, palette.label)
                };
                let text = format!("{value}{}", tr("s", " 秒"));
                let button = egui::Button::new(egui::RichText::new(text).size(13.).color(ink))
                    .min_size(vec2(44., 30.));
                if ui
                    .add(workspace::button_surface(button, fill, egui::Stroke::NONE))
                    .clicked()
                {
                    *seconds = value;
                    self.settings = false;
                    self.deadline = None;
                }
            }
        });
        let (line, _) = ui.allocate_exact_size(vec2(WIDTH, 1.), egui::Sense::hover());
        ui.painter()
            .hline(line.x_range(), line.center().y, palette.toolbar_stroke);
        let previous = *seconds;
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 10.;
            ui.allocate_ui_with_layout(
                vec2(60., 32.),
                egui::Layout::left_to_right(egui::Align::Center),
                |ui| {
                    ui.set_min_width(60.);
                    ui.label(tr("Custom", "自定义"));
                },
            );
            egui::Frame::new()
                .fill(Color32::WHITE)
                .stroke(egui::Stroke::new(1., palette.rule))
                .corner_radius(8)
                .show(ui, |ui| {
                    ui.spacing_mut().item_spacing.x = 0.;
                    // DragValue uses a button until editing starts. Keep all three
                    // segments inside the single outline drawn by the frame.
                    let (hover, press) =
                        workspace::button_feedback(Color32::TRANSPARENT, palette.rail_hover, false);
                    let widgets = &mut ui.visuals_mut().widgets;
                    for (state, fill) in [
                        (&mut widgets.inactive, Color32::TRANSPARENT),
                        (&mut widgets.hovered, hover),
                        (&mut widgets.active, press),
                    ] {
                        state.weak_bg_fill = fill;
                        state.bg_stroke = egui::Stroke::NONE;
                        state.expansion = 0.;
                        state.corner_radius = workspace::BUTTON_CORNER_RADIUS.into();
                    }
                    let step = |ui: &mut egui::Ui, plus: bool, enabled: bool| {
                        let (symbol, label) = if plus {
                            ("+", tr("Add one second", "增加一秒"))
                        } else {
                            ("−", tr("Subtract one second", "减少一秒"))
                        };
                        ui.add_enabled(
                            enabled,
                            egui::Button::new(egui::RichText::new(symbol).size(17.))
                                .min_size(vec2(32., 30.)),
                        )
                        .on_hover_text(label)
                        .clicked()
                    };
                    if step(ui, false, *seconds > 1) {
                        *seconds -= 1;
                    }
                    ui.scope(|ui| {
                        ui.spacing_mut().interact_size = vec2(76., 30.);
                        ui.spacing_mut().button_padding = vec2(0., 0.);
                        ui.visuals_mut().selection.bg_fill = palette.selected;
                        ui.visuals_mut().selection.stroke.color = palette.accent;
                        let input = ui.add(
                            egui::DragValue::new(seconds)
                                .range(1..=MAX_SECONDS)
                                .suffix(tr(" s", " 秒")),
                        );
                        if input.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
                            self.settings = false;
                        }
                    });
                    if step(ui, true, *seconds < MAX_SECONDS) {
                        *seconds += 1;
                    }
                });
            let done = egui::Button::new(
                egui::RichText::new(tr("Done", "完成"))
                    .font(workspace::action_font(ui, true))
                    .color(Color32::WHITE),
            )
            .min_size(vec2(72., 32.));
            if ui
                .add(workspace::button_surface(
                    done,
                    palette.primary,
                    egui::Stroke::NONE,
                ))
                .clicked()
            {
                self.settings = false;
            }
        });
        if *seconds != previous {
            self.deadline = None;
        }
    }
}

fn bar_divider(ui: &mut egui::Ui, palette: &workspace::Palette) {
    let (rect, _) = ui.allocate_exact_size(vec2(8., 18.), egui::Sense::hover());
    ui.painter().vline(
        rect.center().x,
        rect.y_range(),
        egui::Stroke::new(1., palette.rule),
    );
}

#[derive(Clone, Copy)]
enum Icon {
    Previous,
    Play,
    Pause,
    Next,
    Loop,
    Exit,
}

fn control(
    ui: &mut egui::Ui,
    palette: &workspace::Palette,
    icon: Icon,
    enabled: bool,
    active: bool,
) -> egui::Response {
    let label = match icon {
        Icon::Previous => tr("Previous", "上一页"),
        Icon::Next => tr("Next", "下一页"),
        Icon::Play => tr("Autoplay", "自动播放"),
        Icon::Pause => tr("Pause", "暂停"),
        Icon::Loop if active => tr("Turn off loop", "关闭循环播放"),
        Icon::Loop => tr("Loop", "循环播放"),
        Icon::Exit => tr("Exit presentation", "退出放映"),
    };
    let response = ui.add_enabled(
        enabled,
        egui::Button::new("").min_size(vec2(36., 36.)).frame(false),
    );
    response.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, enabled, label));
    let c = response.rect.center();
    let mut painter = ui.painter().clone();
    if !enabled {
        painter.multiply_opacity(0.38);
    }
    let primary = matches!(icon, Icon::Play | Icon::Pause);
    let fill = if primary {
        palette.primary
    } else if active {
        palette.selected
    } else {
        Color32::TRANSPARENT
    };
    let (hover, press) = workspace::button_feedback(fill, palette.rail_hover, primary);
    let background = if response.is_pointer_button_down_on() {
        press
    } else if response.hovered() || response.has_focus() {
        hover
    } else {
        fill
    };
    if primary {
        painter.circle_filled(c, 18., background);
    } else {
        // Match the reader controls without shrinking the 36-point click target.
        let rect =
            egui::Rect::from_center_size(c, egui::Vec2::splat(workspace::READER_CONTROL_WIDTH));
        painter.rect_filled(rect, workspace::BUTTON_CORNER_RADIUS, background);
    }
    let ink = if primary {
        Color32::WHITE
    } else if active {
        palette.accent
    } else {
        palette.label
    };
    let stroke = egui::Stroke::new(1.7, ink);
    let line = |points: &[(f32, f32)]| {
        painter.add(egui::Shape::line(
            points.iter().map(|&(x, y)| c + vec2(x, y)).collect(),
            stroke,
        ));
    };
    match icon {
        Icon::Previous | Icon::Next => {
            let x = if matches!(icon, Icon::Previous) {
                2.5
            } else {
                -2.5
            };
            line(&[(x, -5.), (-x, 0.), (x, 5.)]);
        }
        Icon::Play => {
            painter.add(egui::Shape::convex_polygon(
                vec![c + vec2(-4., -7.), c + vec2(7.5, 0.), c + vec2(-4., 7.)],
                ink,
                egui::Stroke::NONE,
            ));
        }
        Icon::Pause => {
            for x in [-3.5, 3.5] {
                painter.rect_filled(
                    egui::Rect::from_center_size(c + vec2(x, 0.), vec2(4., 13.)),
                    1.,
                    ink,
                );
            }
        }
        Icon::Loop => {
            for d in [-1., 1.] {
                line(&[
                    (-7. * d, 0.),
                    (-7. * d, -2. * d),
                    (-6. * d, -4. * d),
                    (-4. * d, -5. * d),
                    (7. * d, -5. * d),
                ]);
                line(&[(4. * d, -8. * d), (7. * d, -5. * d), (4. * d, -2. * d)]);
            }
        }
        Icon::Exit => {
            for x in [-1., 1.] {
                for y in [-1., 1.] {
                    line(&[(7. * x, 2.5 * y), (2.5 * x, 2.5 * y), (2.5 * x, 7. * y)]);
                }
            }
        }
    }
    response.on_hover_text(label)
}

impl Reader<'_> {
    pub(super) fn can_present(&self) -> bool {
        self.workspace == Tool::Reader
            && self.editing_allowed()
            && self.edit_dialog.is_none()
            && !self.about.visible
            && self
                .active_document()
                .is_some_and(|open| open.page_count() > 0)
    }

    pub(super) fn start_presentation(&mut self, ctx: &egui::Context, current: bool) {
        let Some(open) = self.active.and_then(|i| self.documents.get_mut(i)) else {
            return;
        };
        if open.selection_bounds.is_some() {
            open.selection.clear();
            open.update_selection_texture(ctx);
        }
        let (now, fullscreen) = ctx.input(|i| (i.time, i.viewport().fullscreen.unwrap_or(false)));
        self.presentation.session = Some(Session::new(
            if current { open.page } else { 0 },
            open.document.page_count() - 1,
            fullscreen,
            now,
        ));
        ctx.memory_mut(|m| {
            m.close_popup();
            if let Some(id) = m.focused() {
                m.surrender_focus(id);
            }
        });
        if !fullscreen {
            ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(true));
        }
        ctx.request_repaint();
    }

    pub(super) fn show_presentation(&mut self, ctx: &egui::Context) -> bool {
        let Presentation {
            seconds,
            looping,
            session,
        } = &mut self.presentation;
        let Some(show) = session else { return false };
        let (now, escape, closing) = ctx.input(|i| {
            (
                i.time,
                i.key_pressed(Key::Escape),
                i.viewport().close_requested(),
            )
        });
        #[cfg(target_os = "macos")]
        let commands = super::super::macos_open::take_commands();
        #[cfg(target_os = "macos")]
        let closing = closing || !commands.is_empty();
        if closing || escape || show.controls(ctx, now, seconds, looping) {
            self.end_presentation(ctx);
            #[cfg(target_os = "macos")]
            for command in commands {
                self.handle_native_menu_command(ctx, command);
            }
            return !closing;
        }
        let Some(open) = self.active.and_then(|i| self.documents.get_mut(i)) else {
            self.end_presentation(ctx);
            return false;
        };
        let result = egui::CentralPanel::default()
            .frame(egui::Frame::new().fill(Color32::BLACK))
            .show(ctx, |ui| {
                let bounds = ui.max_rect();
                let click = ui.allocate_rect(bounds, egui::Sense::click()).clicked();
                if click && show.settings {
                    show.settings = false;
                } else if !ctx.wants_keyboard_input() {
                    let (back, forward) = ctx.input(|i| {
                        (
                            i.key_pressed(Key::ArrowLeft) || i.key_pressed(Key::PageUp),
                            i.key_pressed(Key::ArrowRight)
                                || i.key_pressed(Key::PageDown)
                                || i.key_pressed(Key::Space),
                        )
                    });
                    if back {
                        show.turn(Direction::Backward, *looping);
                    } else if click || forward {
                        show.turn(Direction::Forward, *looping);
                    }
                }
                let page = show.page;
                // Only prefetch pages inside the contiguous reader cache.
                let next = show.next(false);
                let engine = self.engine.map_err(str::to_owned)?;
                let texture = open.slide_texture(ctx, engine, page, next)?;
                let ready = texture.is_some();
                if let Some(texture) = texture {
                    show.slides.display(page, texture, now);
                }
                if show.slides.paint(ui, bounds, open.orientation, now) && ready {
                    show.tick(now, *seconds, *looping);
                    if show.page != page {
                        ctx.request_repaint();
                    } else if let Some(end) = show.deadline {
                        ctx.request_repaint_after(Duration::from_secs_f64(end - now));
                    }
                }
                Ok::<_, String>(())
            })
            .inner;
        if let Err(error) = result {
            self.error_notice = Some(error);
            self.end_presentation(ctx);
        }
        true
    }

    fn end_presentation(&mut self, ctx: &egui::Context) {
        if let Some(session) = self.presentation.session.take() {
            if !session.was_fullscreen {
                ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(false));
            }
            ctx.request_repaint();
        }
    }
}

impl OpenDocument<'_> {
    fn slide_texture(
        &mut self,
        ctx: &egui::Context,
        engine: &std::sync::Arc<super::Pdfium>,
        page: u16,
        next: u16,
    ) -> Result<Option<egui::TextureHandle>, String> {
        self.nearby_pages = usize::from(page.saturating_sub(1))..usize::from(page) + 2;
        self.adjacent_pages
            .retain(|&p, _| self.nearby_pages.contains(&usize::from(p)));
        let mut requests = Vec::new();
        let mut current = None;
        for p in [page, next] {
            let cached = if p == self.page {
                if self.full_render_failed {
                    Some(None)
                } else {
                    self.texture.clone().map(Some)
                }
            } else {
                self.adjacent_pages.get_mut(&p).and_then(|(size, bitmap)| {
                    (*size == RenderSize::Full).then(|| bitmap.as_mut().map(|b| b.texture(ctx)))
                })
            };
            match cached {
                Some(Some(texture)) if p == page => current = Some(texture),
                Some(None) if p == page => {
                    return Err(format!(
                        "{} {}",
                        tr("Cannot display page", "无法显示页面"),
                        page + 1
                    ))
                }
                None => requests.push(RenderRequest {
                    page: p,
                    size: RenderSize::Full,
                }),
                _ => {}
            }
            if page == next {
                break;
            }
        }
        self.submit_render(ctx, engine, requests)?;
        Ok(current)
    }
}

pub(super) fn toolbar_button(ui: &mut egui::Ui) -> egui::Response {
    let button = egui::Button::new("").min_size(egui::Vec2::splat(workspace::READER_CONTROL_WIDTH));
    let response = ui.add(workspace::button_surface(
        button,
        Color32::TRANSPARENT,
        egui::Stroke::NONE,
    ));
    let center = response.rect.center();
    let color = ui.visuals().text_color();
    let stroke = egui::Stroke::new(1.4, color);
    let painter = ui.painter();
    painter.rect_stroke(
        egui::Rect::from_center_size(center - vec2(0., 1.5), vec2(14., 10.)),
        2.,
        stroke,
        egui::StrokeKind::Middle,
    );
    painter.line_segment([center + vec2(0., 3.5), center + vec2(0., 6.5)], stroke);
    painter.line_segment([center + vec2(-3., 6.5), center + vec2(3., 6.5)], stroke);
    painter.add(egui::Shape::convex_polygon(
        vec![
            center + vec2(-1.5, -4.),
            center + vec2(-1.5, 1.),
            center + vec2(2.5, -1.5),
        ],
        color,
        egui::Stroke::NONE,
    ));
    response.on_hover_text(tr(
        "Present from current page (Shift + F5)",
        "从当前页放映 (Shift + F5)",
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn manual_turn_resets_timer_and_last_page_stops() {
        let mut show = Session::new(0, 2, false, 0.0);
        show.tick(10.0, 5, false);
        assert_eq!(show.deadline, None);
        show.playing = true;
        show.tick(11.0, 5, false);
        show.turn(Direction::Forward, false);
        show.tick(14.0, 5, false);
        show.tick(16.0, 5, false);
        assert_eq!(show.page, 1);
        show.tick(19.0, 5, false);
        assert_eq!(show.page, 2);
        assert!(!show.playing);
        assert_eq!(show.deadline, None);
    }

    #[test]
    fn disabling_loop_at_the_deadline_stops_on_the_last_page() {
        let mut show = Session::new(2, 2, false, 0.);
        show.playing = true;
        show.tick(0., 5, true);
        show.tick(5.1, 5, false);
        assert_eq!(show.page, 2);
        assert!(!show.playing);
        assert_eq!(show.deadline, None);
    }

    #[test]
    fn loop_waits_for_render_and_pause_cancels_deadline() {
        let mut show = Session::new(2, 2, false, 0.0);
        show.playing = true;
        show.tick(0.0, 7, true);
        show.tick(7.0, 7, true);
        assert_eq!(show.page, 0);
        assert_eq!(show.deadline, None);
        show.tick(20.0, 7, true);
        assert_eq!(show.deadline, Some(27.0));
        show.playing = false;
        show.tick(21.0, 7, true);
        show.tick(50.0, 7, true);
        assert_eq!(show.page, 0);
        assert_eq!(show.deadline, None);
    }

    #[test]
    fn preferences_restore_without_starting_a_session() {
        #[derive(Default)]
        struct Storage(std::collections::HashMap<String, String>);
        impl eframe::Storage for Storage {
            fn get_string(&self, key: &str) -> Option<String> {
                self.0.get(key).cloned()
            }
            fn set_string(&mut self, key: &str, value: String) {
                self.0.insert(key.into(), value);
            }
            fn flush(&mut self) {}
        }
        let mut storage = Storage::default();
        let mut prefs = Presentation::load(None);
        assert_eq!(prefs.seconds, 5);
        assert!(!prefs.looping);
        prefs.seconds = 17;
        prefs.looping = true;
        prefs.session = Some(Session::new(1, 3, false, 0.0));
        prefs.save(&mut storage);
        let restored = Presentation::load(Some(&storage));
        assert_eq!(restored.seconds, 17);
        assert!(restored.looping);
        assert!(restored.session.is_none());
    }

    #[test]
    fn floating_controls_start_pause_and_hide_after_inactivity() {
        let ctx = egui::Context::default();
        let mut show = Session::new(0, 2, false, 0.0);
        let mut prefs = Presentation::load(None);
        let frame = |show: &mut Session, prefs: &mut Presentation, now, events| {
            let raw = egui::RawInput {
                time: Some(now),
                events,
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    vec2(960., 540.),
                )),
                ..Default::default()
            };
            ctx.run(raw, |ctx| {
                show.controls(ctx, now, &mut prefs.seconds, &mut prefs.looping);
            })
        };
        frame(&mut show, &mut prefs, 0.0, vec![]);
        for now in [0.5, 1.0] {
            let output = frame(&mut show, &mut prefs, now, vec![]);
            let palette = workspace::Palette::for_dark_mode(false);
            let bar = ctx
                .memory(|m| m.area_rect("presentation-controls"))
                .unwrap();
            assert_eq!(bar.height(), 44.);
            // The shadow and the capsule are painted together by egui.
            assert!(output.shapes.iter().any(|shape| {
                matches!(&shape.shape, egui::Shape::Vec(parts) if parts.iter().any(|part|
                    matches!(part, egui::Shape::Rect(r) if r.fill == palette.paper
                        && r.stroke == egui::Stroke::new(1.0, Color32::from_gray(0xEA))
                        && r.rect == bar)))
            }));
            let pos = output
                .shapes
                .iter()
                .find_map(|s| match &s.shape {
                    egui::Shape::Circle(circle) if circle.radius == 18. => Some(circle.center),
                    _ => None,
                })
                .unwrap();
            let button = |pressed| egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            };
            frame(
                &mut show,
                &mut prefs,
                now + 0.1,
                vec![egui::Event::PointerMoved(pos), button(true)],
            );
            frame(&mut show, &mut prefs, now + 0.2, vec![button(false)]);
            assert_eq!(show.playing, now == 0.5);
            assert_eq!(show.page, 0);
        }
        show.settings = true;
        prefs.seconds = MAX_SECONDS;
        frame(&mut show, &mut prefs, 1.5, vec![]);
        frame(&mut show, &mut prefs, 1.6, vec![]);
        let bar = ctx
            .memory(|m| m.area_rect("presentation-controls"))
            .unwrap();
        let popup = ctx
            .memory(|m| m.area_rect("presentation-interval"))
            .unwrap();
        assert_eq!(bar.height(), 44.);
        assert!(popup.bottom() < bar.top());
        show.settings = false;
        let hidden = frame(&mut show, &mut prefs, 5.0, vec![]);
        assert_eq!(hidden.platform_output.cursor_icon, egui::CursorIcon::None);
    }

    #[test]
    fn interval_and_navigation_hover_match_reader_tools() {
        let ctx = egui::Context::default();
        ctx.set_theme(egui::Theme::Dark);
        ctx.style_mut(|style| style.animation_time = 0.);
        let mut show = Session::new(1, 2, false, 0.);
        let mut frame = |events| {
            ctx.run(
                egui::RawInput {
                    events,
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        vec2(960., 540.),
                    )),
                    ..Default::default()
                },
                |ctx| {
                    show.controls(ctx, 0., &mut 7, &mut false);
                },
            )
        };
        frame(vec![]);
        let output = frame(vec![]);
        let seconds = output
            .shapes
            .iter()
            .find_map(|s| match &s.shape {
                egui::Shape::Text(t) if t.galley.text().starts_with("7 ") => {
                    Some(t.pos + t.galley.size() * 0.5)
                }
                _ => None,
            })
            .unwrap();
        let play = output
            .shapes
            .iter()
            .find_map(|s| match &s.shape {
                egui::Shape::Circle(c) if c.radius == 18. => Some(c.center),
                _ => None,
            })
            .unwrap();
        for pos in [seconds, play + vec2(40., 0.)] {
            let hover = frame(vec![egui::Event::PointerMoved(pos)]);
            assert!(hover.shapes.iter().any(|s| matches!(&s.shape,
                egui::Shape::Rect(r) if r.rect.contains(pos)
                    && r.fill==workspace::Palette::for_dark_mode(false).rail_hover
                    && r.rect.height()==workspace::READER_CONTROL_WIDTH
                    && r.corner_radius==egui::CornerRadius::same(workspace::BUTTON_CORNER_RADIUS)
                    && r.stroke==egui::Stroke::NONE)));
        }
    }

    #[test]
    fn interval_buttons_and_text_entry_reset_the_timer() {
        let ctx = egui::Context::default();
        ctx.style_mut(|style| style.animation_time = 0.);
        let mut show = Session::new(1, 2, false, 0.);
        show.settings = true;
        show.playing = true;
        show.deadline = Some(5.);
        let mut seconds = 5;
        let frame = |show: &mut Session, seconds: &mut u32, events| {
            ctx.run(
                egui::RawInput {
                    events,
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        vec2(960., 540.),
                    )),
                    ..Default::default()
                },
                |ctx| {
                    show.controls(ctx, 0., seconds, &mut false);
                },
            )
        };
        frame(&mut show, &mut seconds, vec![]);
        frame(&mut show, &mut seconds, vec![]);
        let click = |show: &mut Session, seconds: &mut u32, label: &str| {
            let output = frame(show, seconds, vec![]);
            let pos = output
                .shapes
                .iter()
                .find_map(|shape| match &shape.shape {
                    egui::Shape::Text(t) if t.galley.text() == label => {
                        Some(t.pos + t.galley.size() * 0.5)
                    }
                    _ => None,
                })
                .unwrap();
            let hover = frame(show, seconds, vec![egui::Event::PointerMoved(pos)]);
            let palette = workspace::Palette::for_dark_mode(false);
            assert!(
                hover.shapes.iter().any(|shape| {
                    matches!(&shape.shape, egui::Shape::Rect(r) if r.rect.contains(pos)
                    && r.rect.height() == 30. && r.fill == palette.rail_hover
                    && r.stroke == egui::Stroke::NONE)
                }),
                "Unexpected hover style for {label}"
            );
            for pressed in [true, false] {
                frame(
                    show,
                    seconds,
                    vec![
                        egui::Event::PointerMoved(pos),
                        egui::Event::PointerButton {
                            pos,
                            button: egui::PointerButton::Primary,
                            pressed,
                            modifiers: egui::Modifiers::NONE,
                        },
                    ],
                );
            }
        };
        click(&mut show, &mut seconds, "+");
        assert_eq!(seconds, 6);
        assert_eq!(show.deadline, None);
        click(&mut show, &mut seconds, "−");
        assert_eq!(seconds, 5);
        seconds = 7;
        click(&mut show, &mut seconds, tr("7 s", "7 秒"));
        frame(
            &mut show,
            &mut seconds,
            vec![egui::Event::Text("17".into())],
        );
        frame(
            &mut show,
            &mut seconds,
            vec![egui::Event::Key {
                key: Key::Enter,
                physical_key: None,
                modifiers: egui::Modifiers::NONE,
                pressed: true,
                repeat: false,
            }],
        );
        assert_eq!(seconds, 17);
        assert!(!show.settings);
        assert_eq!(show.page, 1);
    }

    #[test]
    #[ignore = "requires the PDFium 7350 shared library"]
    fn presents_pdf_pages_without_moving_the_reader() {
        use crate::pdf::test_engine;
        use pdfium_render::prelude::PdfPagePaperSize;
        let engine = test_engine();
        let directory = tempfile::tempdir().unwrap();
        let file = directory.path().join("slides.pdf");
        let mut pdf = engine.create_new_pdf().unwrap();
        for _ in 0..3 {
            pdf.pages_mut()
                .create_page_at_end(PdfPagePaperSize::a4())
                .unwrap();
        }
        pdf.save_to_file(&file).unwrap();
        let ctx = egui::Context::default();
        let input = || egui::RawInput {
            max_texture_side: Some(4096),
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                vec2(960., 540.),
            )),
            ..Default::default()
        };
        let _ = ctx.run(input(), |_| {});
        let mut reader = Reader::new(Ok(engine), [file].into(), None, &ctx);
        reader.open_pending_inputs(&ctx);
        reader.change_page(&ctx, 1);
        let frame = |reader: &mut Reader<'_>, key, modifiers| {
            let mut raw = input();
            for pressed in [true, false] {
                raw.events.push(egui::Event::Key {
                    key,
                    modifiers,
                    physical_key: None,
                    pressed,
                    repeat: false,
                });
            }
            let _ = ctx.run(raw, |ctx| {
                if !reader.show_presentation(ctx) {
                    reader.handle_shortcut(ctx);
                }
            });
        };
        let page = |r: &Reader<'_>| r.presentation.session.as_ref().map(|show| show.page);
        frame(&mut reader, Key::F5, egui::Modifiers::SHIFT);
        assert_eq!(page(&reader), Some(1));
        frame(&mut reader, Key::ArrowRight, egui::Modifiers::NONE);
        assert_eq!(page(&reader), Some(2));
        frame(&mut reader, Key::Escape, egui::Modifiers::NONE);
        assert_eq!(page(&reader), None);
        frame(&mut reader, Key::F5, egui::Modifiers::NONE);
        assert_eq!(page(&reader), Some(0));
        frame(&mut reader, Key::Space, egui::Modifiers::NONE);
        assert_eq!(page(&reader), Some(1));
        assert_eq!(reader.active_document().unwrap().page, 1);
    }
}
