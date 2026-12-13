use super::*;
use crate::workspace::{self, Palette};
use egui::{pos2, vec2, Align, Context, Rect, RichText, Sense, Stroke, Ui};

pub fn tool_button(ui: &mut Ui, active: bool) -> egui::Response {
    let p = Palette::new(ui.ctx());
    let r = button(ui, &p, "", active, 27.);
    let c = r.rect.center();
    let s = Stroke::new(
        1.6,
        if active {
            p.icon_accent
        } else {
            ui.visuals().text_color()
        },
    );
    let at = |x, y| c + vec2(x, y);
    ui.painter().add(egui::Shape::line(
        vec![at(-5., -3.), at(-5., -6.), at(5., -6.), at(5., -3.)],
        s,
    ));
    ui.painter().line_segment([at(0., -6.), at(0., 6.)], s);
    ui.painter().line_segment([at(-2.5, 6.), at(2.5, 6.)], s);
    r.on_hover_text(tr("Add text", "添加文字"))
}
fn button(ui: &mut Ui, p: &Palette, label: &str, on: bool, width: f32) -> egui::Response {
    let mut text = RichText::new(label)
        .color(if on { p.icon_accent } else { p.label })
        .size(13.);
    if label == "I" {
        text = text.italics().size(16.)
    }
    if label == "B" {
        text = text
            .family(egui::FontFamily::Name("ui-bold".into()))
            .size(16.)
    }
    ui.add(workspace::button_surface(
        egui::Button::new(text).min_size(vec2(width, 27.)),
        if on { p.selected } else { Color32::TRANSPARENT },
        Stroke::NONE,
    ))
}
fn separator(ui: &mut Ui, p: &Palette) {
    let (r, _) = ui.allocate_exact_size(vec2(7., 16.), Sense::hover());
    ui.painter()
        .vline(r.center().x, r.y_range(), Stroke::new(1., p.rule));
}
fn combo(ui: &mut Ui, id: &str, w: f32, label: &str, items: impl FnOnce(&mut Ui)) {
    egui::ComboBox::from_id_salt(id)
        .width(w)
        .selected_text(RichText::new(label).size(13.))
        .icon(|ui, r, v, open, _| workspace::paint_combo_arrow(ui, r, v, open, 3.))
        .show_ui(ui, items);
}
#[derive(PartialEq)]
pub enum Outcome {
    Keep,
    Done,
    Delete,
}

impl Style {
    fn controls(&mut self, ui: &mut Ui) -> Outcome {
        let p = Palette::new(ui.ctx());
        ui.spacing_mut().item_spacing.x = 3.;
        ui.spacing_mut().button_padding = vec2(4., 3.);
        ui.spacing_mut().interact_size = vec2(24., 27.);
        ui.spacing_mut().icon_width = 12.;
        ui.visuals_mut().widgets.inactive.weak_bg_fill = Color32::TRANSPARENT;
        ui.visuals_mut().widgets.inactive.bg_stroke = Stroke::NONE;
        combo(ui, "face", 54., self.face.label(), |ui| {
            for f in [
                Face::System,
                Face::Serif,
                Face::Sans,
                Face::Arial,
                Face::Mono,
            ] {
                ui.selectable_value(&mut self.face, f, f.label());
            }
        });
        separator(ui, &p);
        combo(ui, "size", 42., &self.size.to_string(), |ui| {
            for n in [
                6, 8, 9, 10, 11, 12, 14, 16, 18, 20, 22, 24, 28, 32, 36, 48, 60, 72, 96,
            ] {
                ui.selectable_value(&mut self.size, n, n.to_string());
            }
        });
        separator(ui, &p);
        if button(ui, &p, "B", self.bold, 27.)
            .on_hover_text(tr("Bold", "加粗"))
            .clicked()
        {
            self.bold ^= true
        }
        if button(ui, &p, "I", self.italic, 27.)
            .on_hover_text(tr("Italic", "斜体"))
            .clicked()
        {
            self.italic ^= true
        }
        let color = button(ui, &p, "", false, 27.).on_hover_text(tr("Text color", "文字颜色"));
        ui.painter()
            .circle(color.rect.center(), 8., self.ink(), Stroke::new(1., p.rule));
        let id = color.id.with("ink");
        if color.clicked() {
            ui.memory_mut(|m| m.toggle_popup(id))
        }
        egui::popup_below_widget(
            ui,
            id,
            &color,
            egui::PopupCloseBehavior::CloseOnClickOutside,
            |ui| {
                ui.vertical(|ui| {
                    ui.horizontal(|ui| {
                        for rgb in [
                            [25, 26, 29],
                            [182, 36, 29],
                            [222, 105, 12],
                            [5, 126, 86],
                            [31, 93, 192],
                            [122, 66, 177],
                        ] {
                            let (r, h) = ui.allocate_exact_size(vec2(27., 26.), Sense::click());
                            ui.painter().circle_filled(
                                r.center(),
                                9.,
                                Color32::from_rgb(rgb[0], rgb[1], rgb[2]),
                            );
                            if h.clicked() {
                                self.color = rgb;
                                ui.memory_mut(|m| m.close_popup())
                            }
                        }
                    });
                    let mut ink = self.ink();
                    if egui::color_picker::color_picker_color32(
                        ui,
                        &mut ink,
                        egui::color_picker::Alpha::Opaque,
                    ) {
                        self.color = [ink.r(), ink.g(), ink.b()];
                    }
                });
            },
        );
        separator(ui, &p);
        for (align, label) in [
            (Align::Min, tr("Left", "左对齐")),
            (Align::Center, tr("Center", "居中")),
            (Align::Max, tr("Right", "右对齐")),
        ] {
            let on = self.align == align;
            let r = button(ui, &p, "", on, 27.).on_hover_text(label);
            let c = r.rect.center();
            for (row, w) in [13., 9., 13., 7.].into_iter().enumerate() {
                let x = c.x - 6.5 + (13. - w) * align.to_factor();
                ui.painter().hline(
                    x..=x + w,
                    c.y - 5. + row as f32 * 3.3,
                    Stroke::new(1.35, if on { p.icon_accent } else { p.label }),
                );
            }
            if r.clicked() {
                self.align = align
            }
        }
        separator(ui, &p);
        let del = button(ui, &p, "", false, 27.).on_hover_text(tr("Delete text", "删除文字"));
        let c = del.rect.center();
        let s = Stroke::new(1.35, p.label);
        let at = |x, y| c + vec2(x, y);
        for (a, b) in [
            ((-6., -4.), (6., -4.)),
            ((-2., -6.), (2., -6.)),
            ((-1.5, -1.), (-1.5, 3.)),
            ((1.5, -1.), (1.5, 3.)),
        ] {
            ui.painter().line_segment([at(a.0, a.1), at(b.0, b.1)], s);
        }
        ui.painter().add(egui::Shape::line(
            vec![at(-4.5, -4.), at(-4., 6.), at(4., 6.), at(4.5, -4.)],
            s,
        ));
        if del.clicked() {
            return Outcome::Delete;
        }
        if button(ui, &p, tr("Done", "完成"), true, 45.).clicked() {
            return Outcome::Done;
        }
        Outcome::Keep
    }
}

pub struct Editor {
    pub preview: Option<egui::TextureHandle>,
    pub item: TextBox,
    original: Option<(String, TextBox)>,
    basis: [f32; 6],
    points: Vec2,
    bounds: [Rect; 2],
    focus: bool,
    id: egui::Id,
}
impl Editor {
    pub fn new(
        ctx: &Context,
        style: Style,
        point: Vec2,
        points: Vec2,
        basis: [f32; 6],
        original: Option<(String, TextBox)>,
        preview: Option<egui::TextureHandle>,
    ) -> Self {
        let item = original
            .as_ref()
            .map(|(_, item)| item.clone())
            .unwrap_or(TextBox {
                text: String::new(),
                style,
                origin: [point.x, point.y - style.size as f32 * 0.7],
                height: style.size as f32 * 1.4,
                width: 108.,
                matrix: basis,
            });
        Self {
            item,
            original,
            preview,
            points,
            basis,
            bounds: [Rect::NOTHING; 2],
            focus: true,
            id: egui::Id::new(("page-text", ctx.cumulative_pass_nr())),
        }
    }
    pub fn should_finish(&self, ctx: &Context) -> bool {
        let popup = ctx.memory(|m| m.any_popup_open());
        ctx.input(|i| {
            (!popup && i.key_pressed(egui::Key::Escape))
                || (i.modifiers.command
                    && [
                        egui::Key::S,
                        egui::Key::W,
                        egui::Key::O,
                        egui::Key::P,
                        egui::Key::Tab,
                    ]
                    .iter()
                    .any(|k| i.key_pressed(*k)))
                || !popup
                    && i.pointer.any_pressed()
                    && i.pointer
                        .interact_pos()
                        .is_some_and(|p| !self.bounds.iter().any(|r| r.contains(p)))
        })
    }
    pub fn fits_page(&self) -> bool {
        self.item.text.trim().is_empty() || self.item.height <= self.points.y
    }
    pub fn change<'a>(&'a self, ctx: &'a Context, delete: bool) -> Option<Change<'a>> {
        let original = self.original.as_ref().map(|(key, _)| key.as_str());
        let replacement = (!delete && !self.item.text.trim().is_empty()).then_some(&self.item);
        if replacement == self.original.as_ref().map(|(_, item)| item) {
            return None;
        }
        Some(Change {
            ctx,
            original,
            replacement,
        })
    }
    fn constrain(&mut self, ctx: &Context) {
        let item = &mut self.item;
        item.width = item.width.max(32.).min(self.points.x);
        item.height = item
            .style
            .layout(ctx, &item.text, 2., item.width * 2.)
            .size()
            .y
            / 2.;
        let pos = item
            .pos()
            .max(Vec2::ZERO)
            .min((self.points - vec2(item.width, item.height)).max(Vec2::ZERO));
        item.origin = pos.into();
        let [a, b, c, d, x, y] = self.basis;
        item.matrix = [
            a,
            b,
            c,
            d,
            x + a * pos.x - c * pos.y,
            y + b * pos.x - d * pos.y,
        ];
    }
    pub fn show(&mut self, ctx: &Context, page: Rect, viewport: Rect) -> Outcome {
        self.item.style.face.prepare(ctx);
        self.constrain(ctx);
        let scale = page.width() / self.points.x;
        let style = self.item.style;
        let width = self.item.width * scale;
        let inner = Rect::from_min_size(
            page.min + self.item.pos() * scale,
            vec2(width, self.item.height * scale),
        );
        let rect = inner.expand2(vec2(7., 3.));
        let red = Color32::from_rgb(209, 49, 40);
        self.bounds[0] = rect.expand2(vec2(23., 5.));
        let area = |name: &str, pos| {
            egui::Area::new(self.id.with(name))
                .order(egui::Order::Foreground)
                .movable(false)
                .fixed_pos(pos)
                .constrain(false)
                .fade_in(false)
        };
        area("edit", self.bounds[0].min)
            .default_size(self.bounds[0].size())
            .show(ctx, |ui| {
                ui.set_min_size(self.bounds[0].size());
                ui.painter().rect(
                    rect,
                    1.,
                    Color32::WHITE,
                    Stroke::new(1.25, red),
                    egui::StrokeKind::Outside,
                );
                let grip =
                    Rect::from_center_size(rect.left_center() - vec2(13., 0.), vec2(16., 24.));
                let handle = Rect::from_center_size(rect.right_center(), Vec2::splat(7.));
                ui.painter().rect(
                    grip,
                    4.,
                    Color32::WHITE,
                    Stroke::new(1., red.gamma_multiply(0.5)),
                    egui::StrokeKind::Inside,
                );
                ui.painter().rect(
                    handle,
                    2.,
                    Color32::WHITE,
                    Stroke::new(1., red),
                    egui::StrokeKind::Inside,
                );
                for y in [-4., 0., 4.] {
                    for x in [-2., 2.] {
                        ui.painter()
                            .circle_filled(grip.center() + vec2(x, y), 1.1, red);
                    }
                }
                let drag = ui
                    .interact(grip.expand(2.), self.id.with("drag"), Sense::drag())
                    .on_hover_cursor(egui::CursorIcon::Move);
                let resize = ui
                    .interact(handle.expand(4.), self.id.with("resize"), Sense::drag())
                    .on_hover_cursor(egui::CursorIcon::ResizeHorizontal);
                if drag.dragged() && !drag.drag_started() {
                    self.item.origin = (self.item.pos() + drag.drag_delta() / scale).into();
                }
                if resize.dragged() && !resize.drag_started() {
                    self.item.width = (self.item.width + resize.drag_delta().x / scale)
                        .min(self.points.x - self.item.origin[0]);
                }
                ui.scope_builder(
                    egui::UiBuilder::new()
                        .max_rect(inner)
                        .layout(egui::Layout::top_down(Align::Min)),
                    |ui| {
                        ui.visuals_mut().text_cursor.stroke = Stroke::new(1.4, red);
                        ui.spacing_mut().interact_size = Vec2::splat(1.);
                        let mut layout = |ui: &Ui, s: &str, _: f32| {
                            let mut g = style.layout(ui.ctx(), s, scale, width);
                            // TextEdit expects a left-based galley even when individual lines are centered.
                            let dx = style.align.to_factor() * width;
                            if dx != 0. {
                                let galley = std::sync::Arc::make_mut(&mut g);
                                let delta = vec2(dx, 0.);
                                for row in &mut galley.rows {
                                    row.rect = row.rect.translate(delta);
                                    for glyph in &mut row.glyphs {
                                        glyph.pos += delta;
                                    }
                                    row.visuals.mesh.translate(delta);
                                    row.visuals.mesh_bounds =
                                        row.visuals.mesh_bounds.translate(delta);
                                }
                                galley.rect.set_left(0.);
                                galley.rect.set_right(width);
                                galley.mesh_bounds = galley.mesh_bounds.translate(delta);
                            }
                            g
                        };
                        let output = egui::TextEdit::multiline(&mut self.item.text)
                            .id(self.id)
                            .frame(false)
                            .margin(egui::Margin::ZERO)
                            .desired_width(width)
                            .desired_rows(1)
                            .char_limit(4096)
                            .font(FontId::new(style.size as f32 * scale, style.face.family()))
                            .layouter(&mut layout)
                            .show(ui);
                        if style.bold {
                            ui.painter().galley(
                                output.galley_pos + vec2(style.size as f32 * scale * 0.025, 0.),
                                output.galley,
                                style.ink(),
                            );
                        }
                        if ui.is_visible()
                            && (self.focus
                                || (!ctx.memory(|m| m.any_popup_open())
                                    && !ctx.input(|i| i.pointer.any_down())
                                    && !ctx.wants_keyboard_input()))
                        {
                            output.response.request_focus();
                            self.focus = false;
                        }
                    },
                );
            });
        let screen = ctx.screen_rect().shrink(5.);
        let w = self.bounds[1].width().max(410.);
        let x = rect.left().min(screen.right() - w).max(screen.left());
        let y = if rect.top() - 52. >= viewport.top() {
            rect.top() - 52.
        } else {
            rect.bottom() + 12.
        };
        let bar = area(
            "format",
            pos2(x, y.min(screen.bottom() - 40.).max(screen.top())),
        )
        .default_size(vec2(410., 39.))
        .show(ctx, |ui| {
            let p = Palette::new(ctx);
            egui::Frame::popup(ui.style())
                .shadow(egui::epaint::Shadow {
                    offset: [0, 4],
                    blur: 14,
                    spread: 0,
                    color: Color32::from_black_alpha(42),
                })
                .corner_radius(9)
                .fill(if ui.visuals().dark_mode {
                    p.panel
                } else {
                    Color32::WHITE
                })
                .stroke(Stroke::new(1., p.rule))
                .inner_margin(5)
                .show(ui, |ui| {
                    ui.horizontal(|ui| self.item.style.controls(ui)).inner
                })
                .inner
        });
        self.bounds[1] = bar.response.rect;
        self.constrain(ctx);
        bar.inner
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::{Event, Pos2};
    #[test]
    fn edit_chinese_drag_resize_format_and_finish() {
        let ctx = Context::default();
        crate::localization::install_fonts(&ctx);
        let page = Rect::from_min_size(Pos2::ZERO, vec2(595., 842.));
        let mut editor = Editor::new(
            &ctx,
            Style::default(),
            vec2(140., 180.),
            page.size(),
            [1., 0., 0., 1., 0., 842.],
            None,
            None,
        );
        let draw = |e: &mut Editor, events| {
            let mut outcome = Outcome::Keep;
            let frame = ctx.run(
                egui::RawInput {
                    screen_rect: Some(page),
                    events,
                    ..Default::default()
                },
                |ctx| {
                    assert!(!e.should_finish(ctx));
                    outcome = e.show(ctx, page, page);
                },
            );
            (frame, outcome)
        };
        for _ in 0..4 {
            draw(&mut editor, vec![]);
        }
        let (frame, _) = draw(&mut editor, vec![Event::Text("林予安".into())]);
        assert_eq!(editor.item.text, "林予安");
        let [bounds, bar] = editor.bounds;
        assert!(
            bar.bottom() < bounds.top() && bar.height() < 45. && bar.width() < 440.,
            "{bar:?}"
        );
        let label = |s: &str| {
            frame
                .shapes
                .iter()
                .find_map(|shape| match &shape.shape {
                    egui::Shape::Text(t) if t.galley.job.text == s => {
                        Some(t.pos + t.galley.size() * 0.5)
                    }
                    _ => None,
                })
                .unwrap()
        };
        let interact = |e: &mut Editor, at: Pos2, by: Vec2| {
            let pointer = |pressed, pos| Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            };
            draw(e, vec![Event::PointerMoved(at), pointer(true, at)]);
            if by != Vec2::ZERO {
                draw(e, vec![Event::PointerMoved(at + by)]);
            }
            draw(e, vec![pointer(false, at + by)]).1
        };
        interact(&mut editor, label("B"), Vec2::ZERO);
        assert!(editor.item.style.bold);
        interact(
            &mut editor,
            bounds.left_center() + vec2(10., 0.),
            vec2(20., 32.),
        );
        assert_eq!(editor.item.origin[0], 160.);
        let handle = editor.bounds[0].right_center() - vec2(23., 0.);
        interact(&mut editor, handle, vec2(50., 0.));
        assert_eq!(editor.item.width, 158.);
        let done = label(tr("Done", "完成")) + vec2(20., 32.);
        assert!(interact(&mut editor, done, Vec2::ZERO) == Outcome::Done);
    }

    #[test]
    fn blank_box_is_a_noop_and_overflow_is_detected() {
        let ctx = Context::default();
        crate::localization::install_fonts(&ctx);
        let _ = ctx.run(egui::RawInput::default(), |_| {});
        let mut e = Editor::new(
            &ctx,
            Style::default(),
            vec2(290., 190.),
            vec2(300., 200.),
            [1., 0., 0., 1., 0., 200.],
            None,
            None,
        );
        e.constrain(&ctx);
        assert!(e.change(&ctx, false).is_none());
        assert!(e.fits_page());
        assert!(e.item.origin[0] + e.item.width <= 300.);
        assert!(e.item.origin[1] + e.item.height <= 200.);
        e.item.text = "一行文字\n".repeat(24);
        e.constrain(&ctx);
        assert!(!e.fits_page());
        assert!(e.change(&ctx, true).is_none());
    }

    #[test]
    fn rotated_placement_uses_page_space_and_unmodified_text_is_not_rewritten() {
        let ctx = Context::default();
        crate::localization::install_fonts(&ctx);
        let _ = ctx.run(egui::RawInput::default(), |_| {});
        let points = vec2(842., 595.);
        let basis = [0., 1., -1., 0., 0., 0.];
        let mut e = Editor::new(
            &ctx,
            Style::default(),
            vec2(100., 110.),
            points,
            basis,
            None,
            None,
        );
        e.item.text = "PDF".into();
        e.constrain(&ctx);
        assert_eq!(e.item.matrix, [0., 1., -1., 0., e.item.origin[1], 100.]);
        let mut reopened = Editor::new(
            &ctx,
            Style::default(),
            Vec2::ZERO,
            points,
            basis,
            Some(("PSText10".into(), e.item)),
            None,
        );
        reopened.constrain(&ctx);
        assert!(reopened.change(&ctx, false).is_none());
        let deletion = reopened.change(&ctx, true).unwrap();
        assert_eq!(deletion.original, Some("PSText10"));
        assert!(deletion.replacement.is_none());
    }
}
