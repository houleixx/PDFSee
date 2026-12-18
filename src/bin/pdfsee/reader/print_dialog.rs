use super::{page_texture, tr, workspace, OpenDocument, Palette, PrintOptions};
use crate::printing::{self, Mode, Paper};
use eframe::egui::{self, Align, Color32, Layout, RichText, Ui};
use pdfsee::print_layout::{filter_pages, Output, Parity, Pass, Sides, Size};
#[cfg(windows)]
mod device;
mod preview;
use preview::preview;

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Pages {
    #[default]
    All,
    Current,
    Range,
}
#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum View {
    #[default]
    Single,
    Pair,
    Grid,
}
#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum LayoutMode {
    #[default]
    One,
    Repeat,
    Many,
}

#[derive(Default)]
pub(super) struct Controls {
    selection: Pages,
    parity: Parity,
    reverse: bool,
    advanced: bool,
    view: View,
    position: usize,
    zoom: i32,
    cache: std::collections::VecDeque<Sheet>,
    layout: LayoutMode,
    output: Output,
    system: bool,
    short_edge: bool,
    #[cfg(windows)]
    picker: device::Picker,
}
struct Sheet {
    index: u16,
    gray: bool,
    thumb: bool,
    texture: egui::TextureHandle,
    page_size: Size,
}

impl Controls {
    pub(super) fn pages(&self, range: &str, open: &OpenDocument<'_>) -> Result<Vec<usize>, String> {
        let count = usize::from(open.document.page_count());
        let mut p = match self.selection {
            Pages::All => (0..count).collect(),
            Pages::Current => vec![usize::from(open.page)],
            Pages::Range if range.trim().is_empty() => {
                return Err(tr("Enter a page range", "请输入页码范围").into())
            }
            Pages::Range => pdfsee::pages::parse(range, count)?,
        };
        filter_pages(&mut p, self.parity, self.reverse);
        if p.is_empty() {
            return Err(tr("No matching pages", "没有符合条件的页面").into());
        }
        Ok(p)
    }
    pub(super) fn output_for(&self, save: bool) -> Output {
        let mut out = self.output;
        if save || self.system {
            out.copies = 1;
            out.pass = Pass::Both;
            out.sides = Sides::Single;
        }
        out
    }
    pub(super) fn front_pending(&self) -> bool {
        self.output.pass == Pass::Front
    }
    pub(super) fn backs(&mut self) {
        self.output.pass = Pass::Back { reverse: false };
    }
    #[cfg(windows)]
    pub(super) fn device(&self) -> Result<Option<printing::windows::Device>, String> {
        if self.system {
            return Ok(None);
        }
        self.picker
            .device
            .clone()
            .map(Some)
            .ok_or_else(|| tr("Select a printer", "请选择打印机").into())
    }
}

fn checkbox(ui: &mut Ui, checked: &mut bool, label: &str, p: &Palette) {
    let galley =
        ui.painter()
            .layout_no_wrap(label.into(), egui::FontId::proportional(14.), p.label);
    let (rect, mut response) =
        ui.allocate_exact_size(egui::vec2(21. + galley.size().x, 36.), egui::Sense::click());
    if response.clicked() {
        *checked = !*checked;
        response.mark_changed();
    }
    response.widget_info(|| {
        egui::WidgetInfo::selected(egui::WidgetType::Checkbox, ui.is_enabled(), *checked, label)
    });
    let square = egui::Rect::from_center_size(
        rect.left_center() + egui::vec2(8., 0.),
        egui::Vec2::splat(16.),
    );
    let painter = ui.painter();
    if *checked {
        painter.rect_filled(square, 2, Color32::from_rgb(191, 40, 35));
        painter.add(egui::Shape::line(
            vec![
                square.min + egui::vec2(3., 8.),
                square.min + egui::vec2(7., 12.),
                square.min + egui::vec2(13., 4.),
            ],
            egui::Stroke::new(2.2, Color32::WHITE),
        ));
    } else {
        painter.rect(
            square,
            2,
            p.paper,
            egui::Stroke::new(
                1.,
                if response.hovered() {
                    p.label
                } else {
                    p.secondary_label
                },
            ),
            egui::StrokeKind::Inside,
        );
    }
    if response.has_focus() && !response.hovered() {
        painter.rect_stroke(
            square.expand(2.),
            3,
            egui::Stroke::new(1., p.secondary_label),
            egui::StrokeKind::Outside,
        );
    }
    painter.galley(
        rect.left_center() + egui::vec2(21., -galley.size().y / 2.),
        galley,
        p.label,
    );
    response.on_hover_cursor(egui::CursorIcon::PointingHand);
}

fn row(ui: &mut Ui, title: &str, body: impl FnOnce(&mut Ui)) {
    let rect = ui
        .horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 12.;
            ui.allocate_exact_size(
                egui::vec2(82., ui.spacing().interact_size.y),
                egui::Sense::hover(),
            );
            body(ui);
        })
        .response
        .rect;
    ui.painter().text(
        rect.left_center(),
        egui::Align2::LEFT_CENTER,
        title,
        egui::FontId::proportional(14.),
        ui.visuals().text_color(),
    );
}
fn options<T: Copy + PartialEq>(ui: &mut Ui, value: &mut T, items: &[(T, &str)]) {
    workspace::segments(
        ui,
        value,
        items,
        egui::vec2(ui.available_width(), ui.spacing().interact_size.y),
    );
}
fn choices<T: Copy + PartialEq>(ui: &mut Ui, title: &str, value: &mut T, items: &[(T, &str)]) {
    row(ui, title, |ui| options(ui, value, items))
}
fn underline(ui: &mut Ui, advanced: &mut bool, p: &Palette) {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 0.;
        let w = ui.available_width() / 2.;
        for (flag, label) in [
            (false, tr("General", "常用设置")),
            (true, tr("Scale & layout", "缩放与排版")),
        ] {
            let (r, response) = ui.allocate_exact_size(egui::vec2(w, 44.), egui::Sense::click());
            if response.clicked() {
                *advanced = flag;
            }
            let selected = *advanced == flag;
            let ink = if selected {
                p.accent
            } else {
                p.secondary_label
            };
            if response.hovered() {
                ui.painter().rect_filled(r, 4, p.panel);
            }
            let text = ui.painter().text(
                r.center() + egui::vec2(11., 0.),
                egui::Align2::CENTER_CENTER,
                label,
                egui::FontId::proportional(14.),
                ink,
            );
            let origin = egui::pos2(text.left() - 22., r.center().y - 7.);
            let point = |x, y| origin + egui::vec2(x, y);
            let stroke = egui::Stroke::new(1.2, ink);
            let painter = ui.painter();
            if flag {
                painter.rect_stroke(
                    egui::Rect::from_min_size(origin, egui::vec2(14., 14.)),
                    2,
                    stroke,
                    egui::StrokeKind::Inside,
                );
                painter.line_segment([point(0., 5.), point(14., 5.)], stroke);
                painter.line_segment([point(6., 5.), point(6., 14.)], stroke);
            } else {
                for (x, y) in [(5., 4.), (10., 11.)] {
                    painter.line_segment([point(0., y), point(x - 2., y)], stroke);
                    painter.line_segment([point(x + 2., y), point(15., y)], stroke);
                    painter.circle_stroke(point(x, y), 2., stroke);
                }
            }
            ui.painter()
                .hline(r.x_range(), r.bottom(), egui::Stroke::new(1., p.rule));
            if selected {
                ui.painter().hline(
                    origin.x..=text.right(),
                    r.bottom(),
                    egui::Stroke::new(2., ink),
                );
            }
        }
    });
}
fn settings(ui: &mut Ui, dialog: &mut PrintOptions, p: &Palette, pages: &[usize]) {
    let selected = pages.len();
    workspace::outlined_field_style(ui);
    let c = &mut dialog.print_controls;
    let out = &mut c.output;
    #[cfg(windows)]
    c.picker
        .show(ui, &mut dialog.paper, &mut dialog.landscape, out);
    #[cfg(target_os = "linux")]
    dialog.printers.show(ui, &mut dialog.queue);
    underline(ui, &mut c.advanced, p);
    ui.add_space(6.);
    ui.spacing_mut().item_spacing.y = 11.;
    let l = &mut dialog.layout;
    if c.advanced {
        ui.spacing_mut().item_spacing.y = 9.;
        let hint = |text: &str| RichText::new(text).size(13.).color(p.secondary_label);
        ui.strong(tr("Page scaling", "页面缩放"));
        options(
            ui,
            &mut l.mode,
            &[
                (Mode::Fit, tr("Fit", "完整打印")),
                (Mode::Fill, tr("Fill", "填满纸张")),
                (Mode::Custom, tr("Custom", "自定义")),
            ],
        );
        if l.mode == Mode::Custom {
            row(ui, tr("Scale", "缩放比例"), |ui| {
                number_field(ui, p, 75., &mut l.percent, 1.0..=500.0, "%", true);
                ui.label(hint(tr("1% – 500%", "可设为 1% – 500%")));
            });
        }
        ui.label(hint(match l.mode {
            Mode::Fit => tr(
                "Fit proportionally inside the printable area.",
                "保持原始比例，完整放入可打印区域。",
            ),
            Mode::Fill => tr(
                "Fill the sheet. Content beyond the edges will be cropped.",
                "铺满纸张，超出边缘的内容会被裁切。",
            ),
            Mode::Custom => tr(
                "Content outside the printable area may be clipped.",
                "按原始尺寸缩放，超出可打印区域的内容可能被裁切。",
            ),
        }));
        row(ui, tr("Orientation", "页面方向"), |ui| {
            checkbox(
                ui,
                &mut l.rotate,
                tr("Auto-rotate pages", "自动旋转页面"),
                p,
            )
        });
        ui.add(egui::Separator::default().spacing(7.));
        ui.strong(tr("Pages per side", "每面排版"));
        options(
            ui,
            &mut c.layout,
            &[
                (LayoutMode::One, tr("Single", "每面一页")),
                (LayoutMode::Repeat, tr("Repeat", "重复同一页")),
                (LayoutMode::Many, tr("Multiple", "多页合一")),
            ],
        );
        if c.layout != LayoutMode::Repeat {
            l.copies = 1
        }
        if c.layout != LayoutMode::Many {
            out.per_side = 1
        }
        match c.layout {
            LayoutMode::One => {
                ui.label(hint(tr(
                    "Print one PDF page per side.",
                    "每面纸上打印一个 PDF 页面。",
                )));
            }
            LayoutMode::Repeat => {
                row(ui, tr("Repeats", "重复次数"), |ui| {
                    let mut v = l.copies as f64;
                    number_field(ui, p, 75., &mut v, 1.0..=16.0, "", true);
                    ui.label(hint(tr("1 – 16 per side", "每面 1 – 16 次")));
                    l.copies = v.round() as usize;
                });
                p.frame(p.panel,14,14).corner_radius(6).show(ui,|ui|{
                    ui.set_width(ui.available_width());
                    ui.label(tr("Repeat one page on each side for labels or cards. Set document copies in General.","将同一页重复排在一面纸上，适合打印标签和卡片。整份文档的份数可在「常用设置」中修改。"));
                });
            }
            LayoutMode::Many => {
                if out.per_side == 1 {
                    out.per_side = 2
                }
                choices(
                    ui,
                    tr("Per side", "每面页数"),
                    &mut out.per_side,
                    &[(2, "2"), (4, "4"), (6, "6"), (9, "9")],
                );
            }
        }
        ui.add(egui::Separator::default().spacing(7.));
        ui.horizontal(|ui| {
            ui.label(tr("Sides", "打印方式"));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let label = match out.sides {
                    Sides::Single => tr("One-sided", "单面打印"),
                    Sides::Manual => tr("Manual duplex", "手动双面"),
                    Sides::Long => tr("Long edge", "双面 · 长边翻转"),
                    Sides::Short => tr("Short edge", "双面 · 短边翻转"),
                };
                if ui
                    .add(egui::Button::new(RichText::new(label).color(p.accent)).frame(false))
                    .clicked()
                {
                    c.advanced = false;
                }
            });
        });
        let mut numbers = pages
            .iter()
            .take(20)
            .map(|n| (n + 1).to_string())
            .collect::<Vec<_>>()
            .join(", ");
        if pages.len() > 20 {
            numbers.push_str("…");
        }
        ui.label(hint(&format!(
            "{}　{numbers}",
            tr("Source pages", "原文页码")
        )));
        return;
    }
    row(ui, tr("Copies", "打印份数"), |ui| {
        let mut v = out.copies as f64;
        number_field(ui, p, 75., &mut v, 1.0..=99.0, "", true);
        out.copies = v.round() as usize;
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            checkbox(ui, &mut out.collate, tr("Collate", "逐份打印"), p);
        });
    });
    ui.add(egui::Separator::default().spacing(4.));
    let prev = (c.selection, c.parity, c.reverse, dialog.range.clone());
    choices(
        ui,
        tr("Pages", "打印范围"),
        &mut c.selection,
        &[
            (Pages::All, tr("All", "全部")),
            (Pages::Current, tr("Current", "当前页")),
            (Pages::Range, tr("Custom", "自定义")),
        ],
    );
    if c.selection == Pages::Range {
        ui.spacing_mut().item_spacing.y = 8.;
        ui.add_space(-1.5);
        row(ui, tr("Range", "页码"), |ui| {
            ui.add_sized(
                [ui.available_width(), 36.],
                egui::TextEdit::singleline(&mut dialog.range)
                    .hint_text(tr("e.g. 1-3, 5", "例如 1-3, 5"))
                    .margin(egui::Margin::symmetric(10, 4))
                    .vertical_align(Align::Center),
            );
        });
    }
    choices(
        ui,
        tr("Filter", "页码筛选"),
        &mut c.parity,
        &[
            (Parity::All, tr("All", "全部")),
            (Parity::Odd, tr("Odd", "奇数页")),
            (Parity::Even, tr("Even", "偶数页")),
        ],
    );
    row(ui, "", |ui| {
        checkbox(ui, &mut c.reverse, tr("Reverse order", "逆序打印"), p);
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.label(
                RichText::new(format!(
                    "{} {selected} {}",
                    tr("Selected", "已选"),
                    tr("pages", "页")
                ))
                .size(12.)
                .color(p.secondary_label),
            );
        });
    });
    if prev != (c.selection, c.parity, c.reverse, dialog.range.clone()) {
        c.position = 0;
    }
    if c.selection != Pages::Range {
        ui.add_space(1.5);
    }
    ui.add(egui::Separator::default().spacing(1.));
    #[cfg(windows)]
    let (duplex, color) = c
        .picker
        .device
        .as_ref()
        .map_or((false, true), |d| (d.duplex, d.color));
    #[cfg(target_os = "linux")]
    let (duplex, color) = (true, true);
    ui.spacing_mut().item_spacing.y = 8.;
    ui.allocate_ui_with_layout(
        egui::vec2(ui.available_width(), 20.),
        Layout::left_to_right(Align::Center),
        |ui| {
            ui.set_height(20.);
            ui.label(tr("Sides", "打印方式"));
        },
    );
    for pair in [
        [
            (Sides::Single, tr("One-sided", "单面打印")),
            (Sides::Long, tr("Long edge", "双面 · 长边翻转")),
        ],
        [
            (Sides::Short, tr("Short edge", "双面 · 短边翻转")),
            (Sides::Manual, tr("Manual duplex", "手动双面")),
        ],
    ] {
        ui.horizontal(|ui| {
            let w = (ui.available_width() - ui.spacing().item_spacing.x) / 2.;
            for (v, label) in pair {
                let active = out.sides == v;
                let mut button = egui::Button::new(RichText::new(label).color(if active {
                    p.accent
                } else {
                    p.label
                }))
                .min_size(egui::vec2(w, ui.spacing().interact_size.y + 3.));
                if active {
                    button = button
                        .fill(p.selected)
                        .stroke(egui::Stroke::new(1., p.selected_border));
                }
                if ui
                    .add_enabled(duplex || matches!(v, Sides::Single | Sides::Manual), button)
                    .on_disabled_hover_text(tr(
                        "Automatic duplex unavailable",
                        "打印机不支持自动双面，请选手动双面",
                    ))
                    .clicked()
                {
                    out.sides = v;
                }
            }
        });
    }
    ui.add(egui::Separator::default().spacing(if c.selection == Pages::Range { 1. } else { 4.5 }));
    if c.selection != Pages::Range {
        ui.spacing_mut().item_spacing.y = 11.;
        ui.add_space(4.);
    }
    row(ui, tr("Paper size", "纸张大小"), |ui| {
        workspace::print_dropdown(
            ui,
            "print-paper",
            format!(
                "{}    {}",
                dialog.paper.label(),
                match dialog.paper {
                    Paper::A4 => "210 × 297 mm",
                    Paper::Letter => "216 × 279 mm",
                    Paper::A3 => "297 × 420 mm",
                    Paper::A5 => "148 × 210 mm",
                    Paper::B5 => "182 × 257 mm",
                }
            ),
            |ui| {
                for paper in Paper::ALL {
                    #[cfg(windows)]
                    if c.picker
                        .device
                        .as_ref()
                        .is_some_and(|d| !d.papers.contains(&paper))
                    {
                        continue;
                    }
                    workspace::field_option(ui, &mut dialog.paper, paper, paper.label());
                }
            },
            36.,
            12.,
        )
    });
    choices(
        ui,
        tr("Orientation", "纸张方向"),
        &mut dialog.landscape,
        &[
            (false, tr("Portrait", "纵向")),
            (true, tr("Landscape", "横向")),
        ],
    );
    ui.add_enabled_ui(color, |ui| {
        choices(
            ui,
            tr("Color", "色彩"),
            &mut out.gray,
            &[
                (false, tr("Color", "彩色")),
                (true, tr("Grayscale", "黑白")),
            ],
        )
    });
    row(ui, tr("Scaling", "页面缩放"), |ui| {
        let label = match l.mode {
            Mode::Fit => tr("Fit", "完整打印").to_owned(),
            Mode::Fill => tr("Fill", "填满纸张").to_owned(),
            Mode::Custom => format!("{}%", l.percent),
        };
        let (r, response) = ui.allocate_exact_size(
            egui::vec2(ui.available_width(), ui.spacing().interact_size.y),
            egui::Sense::click(),
        );
        ui.painter().rect(
            r,
            6,
            if response.hovered() {
                p.panel
            } else {
                p.action_background
            },
            egui::Stroke::new(1., p.action_border),
            egui::StrokeKind::Inside,
        );
        ui.painter().text(
            r.left_center() + egui::vec2(10., 0.),
            egui::Align2::LEFT_CENTER,
            label,
            egui::FontId::proportional(14.),
            p.label,
        );
        ui.painter().text(
            r.right_center() - egui::vec2(14., 0.),
            egui::Align2::CENTER_CENTER,
            "›",
            egui::FontId::proportional(18.),
            p.label,
        );
        if response.clicked() {
            c.advanced = true;
        }
    });
    #[cfg(windows)]
    c.picker
        .sync(ui.ctx(), dialog.paper, dialog.landscape, *out);
}
fn number_field(
    ui: &mut Ui,
    palette: &Palette,
    width: f32,
    value: &mut f64,
    range: std::ops::RangeInclusive<f64>,
    suffix: &str,
    enabled: bool,
) {
    const ARROWS: f32 = 20.0;
    let (rect, field_response) = ui.allocate_exact_size(
        egui::vec2(width, ui.spacing().interact_size.y),
        egui::Sense::hover(),
    );
    let ink = if enabled {
        palette.label
    } else {
        palette.secondary_label
    };
    ui.painter().rect(
        rect,
        4.0,
        palette.action_background,
        egui::Stroke::new(1.0, palette.action_border),
        egui::StrokeKind::Inside,
    );

    let field = egui::Rect::from_min_max(
        rect.min + egui::vec2(5.0, 1.0),
        rect.max - egui::vec2(ARROWS, 1.0),
    );
    if enabled {
        let mut ui = ui.new_child(
            egui::UiBuilder::new()
                .id_salt(field_response.id)
                .max_rect(field),
        );
        let visuals = ui.visuals_mut();
        visuals.override_text_color = Some(ink);
        for widget in [
            &mut visuals.widgets.inactive,
            &mut visuals.widgets.hovered,
            &mut visuals.widgets.active,
        ] {
            widget.bg_fill = Color32::TRANSPARENT;
            widget.weak_bg_fill = Color32::TRANSPARENT;
            widget.bg_stroke = egui::Stroke::NONE;
        }
        visuals.extreme_bg_color = Color32::TRANSPARENT;
        ui.add_sized(
            field.size(),
            egui::DragValue::new(value)
                .range(range.clone())
                .suffix(suffix)
                .speed(1.0)
                .update_while_editing(true),
        );
    } else {
        ui.painter().text(
            egui::pos2(field.left() + 4.0, field.center().y),
            egui::Align2::LEFT_CENTER,
            format!("{value}{suffix}"),
            egui::FontId::proportional(14.0),
            ink,
        );
    }
    for (index, delta, label) in [
        (0, 1.0, tr("Increase value", "增大数值")),
        (1, -1.0, tr("Decrease value", "减小数值")),
    ] {
        let half = rect.height() / 2.0;
        let arrow = egui::Rect::from_min_size(
            egui::pos2(rect.right() - ARROWS, rect.top() + index as f32 * half),
            egui::vec2(ARROWS, half),
        );
        let response = ui.interact(
            arrow,
            field_response.id.with(("print-number-step", index)),
            if enabled {
                egui::Sense::click()
            } else {
                egui::Sense::hover()
            },
        );
        response
            .widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, enabled, label));
        let center = arrow.center();
        let direction = delta as f32;
        let color = if enabled && response.hovered() {
            palette.icon_accent
        } else {
            ink
        };
        ui.painter().add(egui::Shape::convex_polygon(
            vec![
                center + egui::vec2(-3.4, 1.6 * direction),
                center + egui::vec2(3.4, 1.6 * direction),
                center + egui::vec2(0.0, -2.0 * direction),
            ],
            color,
            egui::Stroke::NONE,
        ));
        if enabled && response.on_hover_text(label).clicked() {
            *value = (*value + delta).clamp(*range.start(), *range.end());
        }
    }
}

fn manual(
    ctx: &egui::Context,
    dialog: &mut PrintOptions,
    open: &OpenDocument<'_>,
) -> (bool, Option<bool>) {
    let pages = dialog
        .print_controls
        .pages(&dialog.range, open)
        .unwrap_or_default();
    let c = &mut dialog.print_controls;
    let front = c.output.pass == Pass::Front;
    let mut submit = false;
    let mut close = false;
    let content = |ui: &mut Ui| {
        ui.set_width(438.);
        let palette = Palette::new(ctx);
        close = workspace::dialog_close(
            ui,
            ui.max_rect().right_top() + egui::vec2(4., -4.),
            &palette,
        );
        workspace::outlined_field_style(ui);
        ui.spacing_mut().item_spacing.y = 12.;
        ui.spacing_mut().interact_size.y = 34.;
        ui.colored_label(
            Palette::new(ctx).accent,
            if front {
                tr("Manual duplex   /   1 of 2", "手动双面打印   /   1 / 2")
            } else {
                tr("Manual duplex   /   2 of 2", "手动双面打印   /   2 / 2")
            },
        );
        workspace::dialog_heading(
            ui,
            if front {
                tr("Print fronts first", "先打印纸张正面")
            } else {
                tr("Reload paper for backs", "重新放纸，打印背面")
            },
        );
        if front {
            ui.label(tr("Test two pages first to check the feed direction. Wait for all fronts to finish before reloading.","建议先用两页试印，确认打印面和进纸方向。等正面全部出纸后再重新放纸。"));
            choices(
                ui,
                tr("Binding", "装订方向"),
                &mut c.short_edge,
                &[
                    (false, tr("Long edge", "长边翻转")),
                    (true, tr("Short edge", "短边翻转")),
                ],
            );
        } else {
            ui.label(if c.short_edge {
                tr(
                    "Flip on the short edge and reload according to the feed marks.",
                    "沿短边翻转，按打印机进纸标识放回纸张。",
                )
            } else {
                tr(
                    "Flip on the long edge and reload according to the feed marks.",
                    "沿长边翻转，按打印机进纸标识放回纸张。",
                )
            });
            if c.output.faces(pages.len()) % 2 == 1 {
                ui.label(tr(
                    "Remove the last sheet of each copy. Its back stays blank.",
                    "请取出每份的最后一张纸，背面留白。",
                ));
            }
            if let Pass::Back { reverse } = &mut c.output.pass {
                choices(
                    ui,
                    tr("Back order", "背面顺序"),
                    reverse,
                    &[
                        (false, tr("Forward", "正序")),
                        (true, tr("Reverse", "逆序")),
                    ],
                );
            }
        }
        let seq = c
            .output
            .sequence(pages.len())
            .take(13)
            .enumerate()
            .map(|(i, f)| {
                if i == 12 {
                    "…".into()
                } else {
                    c.output
                        .face(&pages, f)
                        .iter()
                        .map(|i| (i + 1).to_string())
                        .collect::<Vec<_>>()
                        .join(",")
                }
            })
            .collect::<Vec<_>>()
            .join(" → ");
        palette
            .frame(palette.panel, 12, 10)
            .corner_radius(6)
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.strong(if front {
                    tr("Front pages", "正面页码")
                } else {
                    tr("Back pages", "背面页码")
                });
                ui.label(seq);
            });
        ui.horizontal(|ui| {
            let cancel = workspace::form_button(ui, tr("Cancel", "取消"), 82., true);
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let title = if front {
                    tr("Print fronts", "打印正面，继续")
                } else {
                    tr("Print backs", "打印背面")
                };
                submit = ui
                    .add(
                        egui::Button::new(RichText::new(title).color(Color32::WHITE))
                            .fill(palette.primary)
                            .min_size(egui::vec2(128., 32.)),
                    )
                    .clicked();
            });
            cancel
        })
        .inner
    };
    let modal = workspace::dialog_card(ctx, "manual-print").show(ctx, content);
    if close || workspace::dialog_escape(&modal) || modal.inner {
        c.output.pass = Pass::Both;
        return (front, None);
    }
    (true, submit.then_some(false))
}

pub(super) fn show(
    context: &egui::Context,
    dialog: &mut PrintOptions,
    open: &OpenDocument<'_>,
) -> (bool, Option<bool>) {
    if dialog.print_controls.output.pass != Pass::Both {
        return manual(context, dialog, open);
    }
    let screen = context.screen_rect().size();
    // The prototype scales one 1320 × 900 canvas, including its hit targets.
    // Keep a readable minimum scale and allow scrolling on very small windows.
    let available = screen - egui::Vec2::splat(44.);
    let scale = (available.x / 1320.)
        .min(available.y / 900.)
        .clamp(0.68, 1.);
    let width = (available.x / scale).clamp(720., 1320.);
    let height = (available.y / scale).clamp(460., 900.);
    let p = Palette::new(context);
    let dark = context.style().visuals.dark_mode;
    let surface = if dark { p.paper } else { Color32::WHITE };
    let stage = if dark {
        p.reader
    } else {
        Color32::from_rgb(233, 235, 239)
    };
    let bar = if dark {
        p.panel
    } else {
        Color32::from_rgb(249, 249, 250)
    };
    let mut action = None;
    let mut close = false;
    let modal = egui::Modal::new(egui::Id::new("print-preview"))
        .frame(
            egui::Frame::popup(&context.style())
                .fill(surface)
                .corner_radius(10)
                .inner_margin(0),
        )
        .backdrop_color(workspace::DIALOG_BACKDROP)
        .show(context, |ui| {
            let size = egui::vec2(width, height);
            let (frame, _) = ui.allocate_exact_size(size * scale, egui::Sense::hover());
            let parent = ui.layer_id();
            let layer = egui::LayerId::new(parent.order, parent.id.with("print-canvas"));
            context.set_sublayer(parent, layer);
            context.set_transform_layer(
                layer,
                egui::emath::TSTransform {
                    scaling: scale,
                    translation: frame.min.to_vec2(),
                },
            );
            let bounds = egui::Rect::from_min_size(egui::Pos2::ZERO, size);
            // Register the transformed canvas as an Area so wheel hit testing
            // resolves to the same layer as the controls.
            egui::Area::new(layer.id)
                .order(layer.order)
                .fixed_pos(bounds.min)
                .default_size(size)
                .constrain(false)
                .movable(false)
                .show(context, |ui| {
                    ui.set_min_size(size);
                    ui.set_max_size(size);
                    ui.set_clip_rect(bounds);
                    for style in [egui::TextStyle::Body, egui::TextStyle::Button] {
                        ui.style_mut()
                            .text_styles
                            .insert(style, egui::FontId::proportional(14.));
                    }
                    let header = bounds.with_max_y(48.);
                    let footer = bounds.with_min_y(height - 72.);
                    let body = egui::Rect::from_min_max(header.left_bottom(), footer.right_top());
                    let aside = body.with_min_x(body.right() - 444.);
                    let left = body.with_max_x(aside.left());
                    ui.painter().rect_filled(
                        header,
                        egui::CornerRadius {
                            nw: 10,
                            ne: 10,
                            ..Default::default()
                        },
                        bar,
                    );
                    ui.painter().rect_filled(
                        footer,
                        egui::CornerRadius {
                            sw: 10,
                            se: 10,
                            ..Default::default()
                        },
                        bar,
                    );
                    ui.painter().rect_filled(left, 0, stage);
                    for y in [header.bottom(), footer.top()] {
                        ui.painter()
                            .hline(bounds.x_range(), y, egui::Stroke::new(1., p.rule));
                    }
                    ui.painter()
                        .vline(left.right(), left.y_range(), egui::Stroke::new(1., p.rule));
                    let mut title = ui.new_child(
                        egui::UiBuilder::new()
                            .max_rect(header.shrink2(egui::vec2(16., 10.)))
                            .layout(Layout::left_to_right(Align::Center)),
                    );
                    title.add(workspace::image(ui.ctx(), workspace::LOGO, 21.));
                    title.label(tr("PDFSee   ·   Print", "PDFSee   ·   打印"));
                    title.separator();
                    title.add(
                        egui::Label::new(
                            open.path
                                .file_name()
                                .unwrap_or_default()
                                .to_string_lossy()
                                .as_ref(),
                        )
                        .truncate(),
                    );
                    close = workspace::dialog_close(
                        ui,
                        header.right_center() - egui::vec2(24., 0.),
                        &p,
                    );
                    let area = left.shrink2(egui::vec2(12., 26.));
                    let mut stage_ui = ui.new_child(
                        egui::UiBuilder::new()
                            .max_rect(area)
                            .layout(Layout::top_down(Align::Min)),
                    );
                    stage_ui.set_clip_rect(left.intersect(ui.clip_rect()));
                    preview(&mut stage_ui, dialog, open, area.size(), &p);
                    dialog.print_controls.system = false;
                    let selected_pages = dialog
                        .print_controls
                        .pages(&dialog.range, open)
                        .unwrap_or_default();
                    let pad = 26.;
                    let controls = aside
                        .shrink2(egui::vec2(pad, 19.))
                        .with_min_x(aside.left() + pad + 1.);
                    #[cfg(windows)]
                    let controls = {
                        let link = controls.with_min_y(controls.bottom() - 20.);

                        let mut sys_ui = ui.new_child(
                            egui::UiBuilder::new()
                                .max_rect(link)
                                .layout(Layout::left_to_right(Align::Center)),
                        );
                        if sys_ui
                            .add_enabled(
                                !selected_pages.is_empty(),
                                egui::Button::new(
                                    RichText::new(tr(
                                        "Print using system dialog…",
                                        "使用系统对话框打印",
                                    ))
                                    .color(p.accent),
                                )
                                .frame(false),
                            )
                            .on_hover_text(tr(
                                "The system controls copies, paper and duplex.",
                                "由系统选择打印机、份数、纸张和双面方式。",
                            ))
                            .clicked()
                        {
                            dialog.print_controls.system = true;
                            action = Some(false);
                        }
                        let v = egui::pos2(sys_ui.next_widget_position().x, link.center().y - 5.5);
                        let pen = egui::Stroke::new(1.2, p.accent);
                        sys_ui.painter().add(egui::Shape::line(
                            vec![
                                v + egui::vec2(4., 0.),
                                v,
                                v + egui::vec2(0., 11.),
                                v + egui::vec2(11., 11.),
                                v + egui::vec2(11., 7.),
                            ],
                            pen,
                        ));
                        sys_ui
                            .painter()
                            .line_segment([v + egui::vec2(5., 6.), v + egui::vec2(11., 0.)], pen);
                        sys_ui.painter().add(egui::Shape::line(
                            vec![
                                v + egui::vec2(7., 0.),
                                v + egui::vec2(11., 0.),
                                v + egui::vec2(11., 4.),
                            ],
                            pen,
                        ));
                        controls.with_max_y(link.top() - 12.)
                    };
                    let mut settings_ui = ui.new_child(
                        egui::UiBuilder::new()
                            // Keep the floating scrollbar in the outer gutter, including when
                            // the custom page range adds an extra row.
                            .max_rect(controls.with_max_x(aside.right() - 4.))
                            .layout(Layout::top_down(Align::Min)),
                    );
                    settings_ui.spacing_mut().scroll.floating_width = 4.;
                    egui::ScrollArea::vertical()
                        .auto_shrink([false, false])
                        .show(&mut settings_ui, |ui| {
                            ui.set_width(controls.width());
                            ui.spacing_mut().item_spacing.y = 8.;
                            ui.spacing_mut().interact_size.y = 36.;
                            settings(ui, dialog, &p, &selected_pages);
                        });
                    let pages = dialog.print_controls.pages(&dialog.range, open);
                    let c = &mut dialog.print_controls;
                    let valid = pages.is_ok();
                    #[cfg(windows)]
                    let ready = c.picker.ready();
                    #[cfg(target_os = "linux")]
                    let ready = true;
                    let mut bottom = ui.new_child(
                        egui::UiBuilder::new()
                            .max_rect(footer.shrink2(egui::vec2(pad, 6.)))
                            .layout(Layout::right_to_left(Align::Center)),
                    );
                    workspace::outlined_field_style(&mut bottom);
                    bottom.spacing_mut().item_spacing.x = 12.;
                    let compact = width < 800.;
                    let primary = if dark {
                        p.primary
                    } else {
                        Color32::from_rgb(191, 40, 35)
                    };
                    let print = egui::Button::new("")
                        .fill(primary)
                        .min_size(egui::vec2(if compact { 86. } else { 125. }, 39.));
                    let response = bottom.add_enabled(valid && ready, print);
                    let pos = response.rect.center();
                    let ink = if ready && valid {
                        Color32::WHITE
                    } else {
                        Color32::from_white_alpha(145)
                    };
                    let icon = workspace::texture(ui.ctx(), workspace::toolbar_icon!("printer"));
                    ui.painter().image(
                        icon.id(),
                        egui::Rect::from_center_size(
                            pos - egui::vec2(20., 0.),
                            egui::Vec2::splat(17.),
                        ),
                        egui::Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1., 1.)),
                        ink,
                    );
                    ui.painter().text(
                        pos + egui::vec2(11., 0.),
                        egui::Align2::CENTER_CENTER,
                        tr("Print", "打印"),
                        egui::FontId::proportional(15.),
                        ink,
                    );
                    response.widget_info(|| {
                        egui::WidgetInfo::labeled(
                            egui::WidgetType::Button,
                            valid && ready,
                            tr("Print", "打印"),
                        )
                    });
                    if response.clicked() {
                        if c.output.sides == Sides::Manual
                            && pages.as_ref().is_ok_and(|v| c.output.faces(v.len()) > 1)
                        {
                            c.output.pass = Pass::Front;
                        } else {
                            action = Some(false);
                        }
                    }
                    close |= bottom
                        .add_sized(
                            [if compact { 70. } else { 102. }, 39.],
                            egui::Button::new(tr("Cancel", "取消")),
                        )
                        .clicked();
                    if bottom
                        .add_enabled(
                            valid,
                            egui::Button::new(tr("Save print-ready PDF…", "保存打印版 PDF…"))
                                .min_size(egui::vec2(150., 39.)),
                        )
                        .clicked()
                    {
                        action = Some(true);
                    }
                    bottom.with_layout(Layout::left_to_right(Align::Center), |ui| match pages {
                        Ok(pages) => {
                            let n = pages.len();
                            let sheets = c.output.sheets(n);
                            let copies = c.output.copies;
                            if !compact {
                                let (r, _) = ui.allocate_exact_size(
                                    egui::vec2(16., 18.),
                                    egui::Sense::hover(),
                                );
                                let pen = egui::Stroke::new(1.2, p.label);
                                let a = r.min + egui::vec2(2., 1.);
                                let pt = |x, y| a + egui::vec2(x, y);
                                ui.painter().add(egui::Shape::line(
                                    vec![a, pt(8., 0.), pt(12., 4.), pt(12., 16.), pt(0., 16.), a],
                                    pen,
                                ));
                                ui.painter().add(egui::Shape::line(
                                    vec![pt(8., 0.), pt(8., 4.), pt(12., 4.)],
                                    pen,
                                ));
                            }
                            let summary = if crate::localization::chinese_ui() {
                                format!(
                                    "已选 {n} 页   ·   {copies} 份   ·   预计使用 {sheets} 张纸"
                                )
                            } else {
                                format!("{n} pages   ·   {copies} copies   ·   {sheets} sheets")
                            };
                            ui.add(egui::Label::new(summary).truncate());
                        }
                        Err(e) => {
                            ui.add(
                                egui::Label::new(
                                    RichText::new(&e).color(ui.visuals().error_fg_color),
                                )
                                .truncate(),
                            )
                            .on_hover_text(e);
                        }
                    });
                });
        });
    (!close && !workspace::dialog_escape(&modal), action)
}
