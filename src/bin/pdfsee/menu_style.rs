use super::workspace::{self, Palette};
use eframe::egui::{self, Color32, Stroke, Ui, WidgetText};

#[derive(Clone, Copy)]
#[cfg_attr(target_os = "macos", allow(dead_code))]
pub struct MenuLayout {
    bar: f32,
    title_separator: bool,
    row: f32,
}

impl MenuLayout {
    const STANDARD: Self = Self {
        bar: 30.,
        row: 30.,
        title_separator: false,
    };
    #[cfg(any(target_os = "linux", test))]
    const DDE: Self = Self {
        bar: 36.,
        row: 32.,
        title_separator: true,
    };

    #[cfg(any(windows, target_os = "linux", test))]
    pub fn show_bar(self, ctx: &egui::Context, palette: &Palette, contents: impl FnOnce(&mut Ui)) {
        let frame = palette.frame(palette.paper, 6, 3);
        egui::TopBottomPanel::top("desktop-menu-bar")
            .exact_height(self.bar)
            .frame(frame)
            .show(ctx, |ui| {
                if self.title_separator {
                    let bounds = ui.max_rect() + frame.inner_margin;
                    ui.painter().rect_filled(
                        egui::Rect::from_min_size(bounds.min, egui::vec2(bounds.width(), 1.)),
                        0,
                        palette.rule,
                    );
                }
                ui.spacing_mut().interact_size.y = ui.available_height();
                contents(ui);
            });
    }

    pub fn current() -> Self {
        #[cfg(target_os = "linux")]
        if crate::linux_desktop::is_dde() {
            return Self::DDE;
        }
        Self::STANDARD
    }
}

#[cfg(any(windows, target_os = "linux"))]
pub fn bar(ui: &mut Ui, palette: &Palette) {
    let style = ui.style_mut();
    style.spacing.button_padding = egui::vec2(8.0, 0.0);
    style.spacing.item_spacing.x = 3.0;
    let widgets = &mut style.visuals.widgets;
    widgets.inactive.fg_stroke.color = palette.label;
    for visuals in [
        &mut widgets.inactive,
        &mut widgets.hovered,
        &mut widgets.active,
    ] {
        visuals.corner_radius = egui::CornerRadius::same(6);
        visuals.expansion = 0.0;
    }
    widgets.hovered.weak_bg_fill = palette.rail_hover;
    widgets.active.weak_bg_fill = palette.rail_hover;
}

#[cfg(any(windows, target_os = "linux", test))]
pub fn bar_item(ui: &mut Ui, palette: &Palette, label: &str, contents: impl FnOnce(&mut Ui)) {
    let mut expanded = false;
    let menu = ui.menu_button(
        egui::RichText::new(label).color(Color32::TRANSPARENT),
        |ui| {
            expanded = true;
            contents(ui);
        },
    );
    let rect = menu.response.rect;
    let ink = if expanded {
        ui.painter().rect(
            rect,
            6.0,
            palette.selected,
            Stroke::new(1.0, palette.selected_border),
            egui::StrokeKind::Inside,
        );
        palette.accent
    } else {
        palette.label
    };
    ui.painter().text(
        rect.center(),
        egui::Align2::CENTER_CENTER,
        label,
        egui::TextStyle::Button.resolve(ui.style()),
        ink,
    );
}

pub fn popup<R>(context: &egui::Context, show: impl FnOnce() -> R) -> R {
    // egui creates menu areas from the context style before laying out their contents.
    let theme = context.theme();
    let previous = context.style_of(theme);
    let palette = Palette::new(context);
    let mut style = (*previous).clone();
    style.spacing.menu_margin = egui::Margin::same(5);
    style.visuals.menu_corner_radius = egui::CornerRadius::same(8);
    style.visuals.window_fill = palette.paper;
    style.visuals.window_stroke = Stroke::new(1.0, palette.rule);
    context.set_style_of(theme, style);
    let result = show();
    context.set_style_of(theme, previous);
    result
}

pub fn rows(ui: &mut Ui) {
    let palette = Palette::new(ui.ctx());
    let style = ui.style_mut();
    style.spacing.interact_size.y = MenuLayout::current().row;
    style.spacing.item_spacing = egui::vec2(9.0, 2.0);
    style.spacing.icon_spacing = 9.0;
    style.spacing.button_padding = egui::vec2(8.0, 3.0);
    style.visuals.widgets.noninteractive.bg_stroke = Stroke::new(1.0, palette.rule);
    style.visuals.selection.bg_fill = palette.selected;
    style.visuals.selection.stroke = Stroke::new(1.0, palette.accent);
    for visuals in [
        &mut style.visuals.widgets.inactive,
        &mut style.visuals.widgets.hovered,
        &mut style.visuals.widgets.active,
        &mut style.visuals.widgets.open,
    ] {
        visuals.corner_radius = egui::CornerRadius::same(5);
    }
    style.visuals.widgets.hovered.weak_bg_fill = palette.selected;
    style.visuals.widgets.active.weak_bg_fill = palette.selected;
    style.visuals.widgets.open.weak_bg_fill = palette.selected;
    style.visuals.widgets.open.fg_stroke.color = palette.accent;
}

pub fn button(ui: &Ui, label: impl Into<WidgetText>, icon: &'static [u8]) -> egui::Button<'static> {
    let tint = Palette::new(ui.ctx()).icon_accent;
    egui::Button::image_and_text(workspace::image(ui.ctx(), icon, 16.0).tint(tint), label)
}

pub fn choice(
    ui: &mut Ui,
    label: &str,
    icon: Option<&'static [u8]>,
    selected: bool,
) -> egui::Response {
    let palette = Palette::new(ui.ctx());
    let text = label;
    let label = if selected {
        egui::RichText::new(label).color(palette.accent).strong()
    } else {
        egui::RichText::new(label)
    };
    let mut item = icon.map_or_else(
        || egui::Button::new(label.clone()),
        |icon| button(ui, label.clone(), icon),
    );
    item = item.shortcut_text("   ");
    if selected {
        item = item
            .fill(palette.selected)
            .stroke(Stroke::new(1.0, palette.selected_border));
    }
    let response = ui.add(item);
    response.widget_info(|| {
        egui::WidgetInfo::selected(egui::WidgetType::Checkbox, ui.is_enabled(), selected, text)
    });
    if selected && ui.is_rect_visible(response.rect) {
        let center = egui::pos2(response.rect.right() - 14.0, response.rect.center().y);
        ui.painter().add(egui::Shape::line(
            vec![
                center + egui::vec2(-4.0, 0.0),
                center + egui::vec2(-1.0, 3.0),
                center + egui::vec2(5.0, -3.0),
            ],
            Stroke::new(1.5, palette.accent),
        ));
    }
    response
}

pub fn submenu<R>(
    ui: &mut Ui,
    label: &str,
    icon: &'static [u8],
    contents: impl FnOnce(&mut Ui) -> R,
) -> Option<R> {
    let mut title = egui::text::LayoutJob::default();
    title.append(
        label,
        25.0,
        egui::TextFormat {
            font_id: egui::TextStyle::Button.resolve(ui.style()),
            color: Color32::PLACEHOLDER,
            ..Default::default()
        },
    );
    let menu = ui.menu_button(title, |ui| {
        rows(ui);
        contents(ui)
    });
    let rect = menu.response.rect;
    if ui.is_rect_visible(rect) {
        let texture = workspace::texture(ui.ctx(), icon);
        let icon_rect = egui::Rect::from_center_size(
            egui::pos2(
                rect.left() + ui.spacing().button_padding.x + 8.0,
                rect.center().y,
            ),
            egui::Vec2::splat(16.0),
        );
        ui.painter().image(
            texture.id(),
            icon_rect,
            egui::Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1.0, 1.0)),
            Palette::new(ui.ctx())
                .icon_accent
                .gamma_multiply(if ui.is_enabled() { 1.0 } else { 0.45 }),
        );
    }
    menu.inner
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn desktop_menu_hit_areas_fit_the_bar() {
        for (size, hit_height) in [(MenuLayout::STANDARD, 24.), (MenuLayout::DDE, 30.)] {
            let ctx = egui::Context::default();
            let output = ctx.run(Default::default(), |ctx| {
                size.show_bar(ctx, &Palette::new(ctx), |ui| {
                    egui::menu::bar(ui, |ui| {
                        let item = ui.menu_button("File", |_| {});
                        assert_eq!(item.response.rect.height(), hit_height);
                        assert!(ui.clip_rect().contains_rect(item.response.rect));
                    });
                });
                assert_eq!(ctx.available_rect().top(), size.bar);
            });
            let has_rule = output.shapes.iter().any(|shape| matches!(&shape.shape,
                egui::Shape::Rect(r) if r.rect.top() == 0. && r.rect.height() == 1.
                    && r.rect.width() == ctx.screen_rect().width() && r.fill == Palette::new(&ctx).rule
            ));
            assert_eq!(has_rule, size.title_separator);
        }
    }

    #[test]
    fn expanded_bar_item_uses_the_theme_selection_color() {
        let context = egui::Context::default();
        let items = |events| {
            let mut item_rect = egui::Rect::NOTHING;
            let output = context.run(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(300.0, 200.0),
                    )),
                    events,
                    ..Default::default()
                },
                |context| {
                    let palette = Palette::new(context);
                    egui::TopBottomPanel::top("test-menu").show(context, |ui| {
                        egui::menu::bar(ui, |ui| {
                            let item = ui.scope(|ui| {
                                bar_item(ui, &palette, "View", |ui| {
                                    ui.label("Appearance");
                                });
                            });
                            item_rect = item.response.rect;
                        });
                    });
                },
            );
            (item_rect, output.shapes)
        };
        let (item, _) = items(Vec::new());
        let pos = item.center();
        let (_, hovered) = items(vec![egui::Event::PointerMoved(pos)]);
        let click = |pressed| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        items(vec![click(true)]);
        let (_, expanded) = items(vec![click(false)]);
        let palette = Palette::new(&context);
        let has_selection = |shapes: &[egui::epaint::ClippedShape]| {
            shapes.iter().any(|shape| {
                matches!(&shape.shape, egui::Shape::Rect(rect)
                    if rect.fill == palette.selected && rect.stroke.color == palette.selected_border)
            })
        };
        assert!(!has_selection(&hovered));
        assert!(has_selection(&expanded));
    }
}
