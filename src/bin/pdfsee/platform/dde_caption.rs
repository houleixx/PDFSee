//! DDE's X11 decoration ignores _GTK_THEME_VARIANT. Keep the native
//! frame unless the reader explicitly requests a conflicting theme.
use crate::{localization::tr, workspace::Palette};
use eframe::egui::{self, pos2, vec2, Context, CursorIcon, Rect, Sense, ViewportCommand as Cmd};

#[derive(Default)]
pub struct Caption {
    custom: bool,
}

impl Caption {
    pub fn sync(
        &mut self,
        ctx: &Context,
        system: Option<egui::Theme>,
        preference: egui::ThemePreference,
    ) -> bool {
        let custom = match preference {
            egui::ThemePreference::System => false,
            egui::ThemePreference::Dark => system == Some(egui::Theme::Light),
            egui::ThemePreference::Light => system == Some(egui::Theme::Dark),
        };
        if custom != self.custom {
            ctx.send_viewport_cmd(Cmd::Decorations(!custom));
            self.custom = custom;
        }
        custom && !ctx.input(|i| i.viewport().fullscreen.unwrap_or(false))
    }
}

pub fn show(ctx: &Context, palette: &Palette, title: &str) -> bool {
    let maximized = ctx.input(|i| i.viewport().maximized.unwrap_or(false));
    let mut close = false;
    egui::TopBottomPanel::top("dde-caption")
        .exact_height(40.)
        // The DDE menu draws its top rule for both native and custom captions.
        .show_separator_line(false)
        .frame(egui::Frame::new().fill(palette.panel))
        .show(ctx, |ui| {
            let bounds = ui.max_rect();
            let mut drag_area = bounds;
            drag_area.max.x -= 150.;
            let drag = ui.interact(drag_area, ui.id().with("move"), Sense::click_and_drag());
            if drag.double_clicked() {
                ctx.send_viewport_cmd(Cmd::Maximized(!maximized));
            } else if drag.drag_started_by(egui::PointerButton::Primary) {
                ctx.send_viewport_cmd(Cmd::StartDrag);
            }
            let mut text = egui::text::LayoutJob::simple_singleline(
                title.to_owned(),
                egui::FontId::proportional(14.),
                palette.label,
            );
            text.wrap =
                egui::text::TextWrapping::truncate_at_width((bounds.width() - 308.).max(1.));
            let galley = ui.painter().layout_job(text);
            ui.painter()
                .galley(bounds.center() - galley.size() * 0.5, galley, palette.label);
            for (index, label) in [
                tr("Close window", "关闭窗口"),
                if maximized {
                    tr("Restore", "还原")
                } else {
                    tr("Maximize", "最大化")
                },
                tr("Minimize", "最小化"),
            ]
            .into_iter()
            .enumerate()
            {
                let center = pos2(bounds.right() - 25. - 50. * index as f32, bounds.center().y);
                let rect = Rect::from_center_size(center, vec2(50., 40.));
                let response = ui.interact(rect, ui.id().with(index), Sense::click());
                response.widget_info(|| {
                    egui::WidgetInfo::labeled(egui::WidgetType::Button, true, label)
                });
                let painter = ui.painter();
                let mut color = palette.label;
                if response.hovered() || response.has_focus() {
                    let fill = if index == 0 {
                        color = egui::Color32::WHITE;
                        palette.primary
                    } else {
                        palette.rail_hover
                    };
                    painter.rect_filled(rect, 0, fill);
                }
                let stroke = egui::Stroke::new(1.3, color);
                let icon = Rect::from_center_size(center, vec2(11., 11.));
                match index {
                    0 => {
                        painter.line_segment([icon.left_top(), icon.right_bottom()], stroke);
                        painter.line_segment([icon.left_bottom(), icon.right_top()], stroke);
                    }
                    1 => {
                        let mut front = icon;
                        if maximized {
                            front.min.y += 2.5;
                            front.max.x -= 2.5;
                            painter.add(egui::Shape::line(
                                vec![
                                    icon.min + vec2(2.5, 2.5),
                                    icon.min + vec2(2.5, 0.),
                                    icon.right_top(),
                                    icon.max - vec2(0., 2.5),
                                    icon.max - vec2(2.5, 2.5),
                                ],
                                stroke,
                            ));
                        }
                        painter.rect_stroke(front, 1, stroke, egui::StrokeKind::Middle);
                    }
                    _ => {
                        painter.hline(icon.x_range(), center.y, stroke);
                    }
                }
                if response.on_hover_text(label).clicked() {
                    match index {
                        0 => close = true,
                        1 => ctx.send_viewport_cmd(Cmd::Maximized(!maximized)),
                        _ => ctx.send_viewport_cmd(Cmd::Minimized(true)),
                    }
                }
            }
        });
    if !maximized && !ctx.memory(|m| m.top_modal_layer().is_some() || m.any_popup_open()) {
        resize(ctx);
    }
    close
}

fn resize(ctx: &Context) {
    use egui::viewport::ResizeDirection as D;
    let Some(pos) = ctx.pointer_hover_pos() else {
        return;
    };
    let bounds = ctx.screen_rect().shrink(5.);
    let side = |v, lo, hi| {
        if v < lo {
            -1
        } else if v > hi {
            1
        } else {
            0
        }
    };
    let (direction, cursor) = match (
        side(pos.x, bounds.left(), bounds.right()),
        side(pos.y, bounds.top(), bounds.bottom()),
    ) {
        (-1, -1) => (D::NorthWest, CursorIcon::ResizeNorthWest),
        (0, -1) => (D::North, CursorIcon::ResizeNorth),
        (1, -1) => (D::NorthEast, CursorIcon::ResizeNorthEast),
        (1, 0) => (D::East, CursorIcon::ResizeEast),
        (1, 1) => (D::SouthEast, CursorIcon::ResizeSouthEast),
        (0, 1) => (D::South, CursorIcon::ResizeSouth),
        (-1, 1) => (D::SouthWest, CursorIcon::ResizeSouthWest),
        (-1, 0) => (D::West, CursorIcon::ResizeWest),
        _ => return,
    };
    ctx.set_cursor_icon(cursor);
    if ctx.input(|i| i.pointer.primary_pressed()) {
        ctx.send_viewport_cmd(Cmd::BeginResize(direction));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::{Theme, ThemePreference as Preference};

    #[test]
    fn caption_leaves_the_separator_to_the_menu() {
        let ctx = Context::default();
        let output = ctx.run(Default::default(), |ctx| {
            show(ctx, &Palette::new(ctx), "document.pdf");
        });
        assert!(!output.shapes.iter().any(|shape| matches!(
            &shape.shape,
            egui::Shape::LineSegment { points: [a, b], stroke }
                if stroke.width > 0. && a.y == b.y && (b.x - a.x).abs() >= ctx.screen_rect().width()
        )));
    }

    #[test]
    fn native_frame_returns_when_themes_match() {
        let ctx = Context::default();
        let mut caption = Caption::default();
        let mut draw = |system, preference| {
            let mut visible = false;
            let output = ctx.run(egui::RawInput::default(), |ctx| {
                visible = caption.sync(ctx, system, preference);
                if visible {
                    show(ctx, &Palette::new(ctx), "document.pdf");
                }
            });
            let decorations = output.viewport_output[&egui::ViewportId::ROOT]
                .commands
                .iter()
                .find_map(|cmd| match cmd {
                    Cmd::Decorations(value) => Some(*value),
                    _ => None,
                });
            (visible, decorations)
        };
        let light = Some(Theme::Light);
        let dark = Some(Theme::Dark);
        assert_eq!(draw(None, Preference::Dark), (false, None));
        assert_eq!(draw(light, Preference::System), (false, None));
        assert_eq!(draw(light, Preference::Dark), (true, Some(false)));
        assert_eq!(draw(light, Preference::Dark), (true, None));
        assert_eq!(draw(dark, Preference::Dark), (false, Some(true)));
        assert_eq!(draw(dark, Preference::Light), (true, Some(false)));
        assert_eq!(draw(dark, Preference::System), (false, Some(true)));
    }
}
