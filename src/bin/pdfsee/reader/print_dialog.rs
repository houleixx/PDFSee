use super::{page_texture, tr, workspace, OpenDocument, Palette, PrintOptions};
use crate::printing::{self, Mode, Paper};
use eframe::egui::{self, Align, Color32, Layout, RichText, Ui};
use pdfsee::print_layout::Size;

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Pages {
    #[default]
    All,
    Current,
    Range,
}

#[derive(Default)]
pub(super) struct Controls {
    selection: Pages,
    preview_position: usize,
    preview: Option<(u16, Result<Sheet, String>)>,
}

struct Sheet {
    texture: egui::TextureHandle,
    page_size: Size,
}

impl Controls {
    pub(super) fn pages(&self, range: &str, open: &OpenDocument<'_>) -> Result<Vec<usize>, String> {
        let count = usize::from(open.document.page_count());
        match self.selection {
            Pages::All => pdfsee::pages::parse("", count),
            Pages::Current => Ok(vec![usize::from(open.page)]),
            Pages::Range if range.trim().is_empty() => Err(tr(
                "Enter a page range, for example 1–3, 5.",
                "请输入页码范围，例如 1–3, 5。",
            )
            .into()),
            Pages::Range => pdfsee::pages::parse(range, count),
        }
    }
}

pub(super) fn show(
    context: &egui::Context,
    dialog: &mut PrintOptions,
    open: &OpenDocument<'_>,
    error: Option<&str>,
) -> (bool, Option<bool>) {
    let size = context.screen_rect().size();
    let width = (size.x - 32.0).clamp(560.0, 706.0);
    let body_height = (size.y - 130.0).clamp(260.0, 350.0);
    let preview_width = (width * 0.41).round();
    let palette = Palette::new(context);
    let print_fill = if context.style().visuals.dark_mode {
        palette.primary
    } else {
        palette.accent
    };
    let frame = egui::Frame::popup(&context.style())
        .fill(palette.paper)
        .stroke(egui::Stroke::new(1.0, palette.action_border))
        .corner_radius(8)
        .inner_margin(0);
    let modal = egui::Modal::new(egui::Id::new("print-preview"))
        .frame(frame)
        .backdrop_color(workspace::DIALOG_BACKDROP)
        .show(context, |ui| {
            ui.set_width(width);
            ui.spacing_mut().item_spacing.y = 0.0;
            ui.visuals_mut().selection.bg_fill = palette.selected;
            let close = palette
                .frame(palette.panel, 14, 6)
                .corner_radius(egui::CornerRadius {
                    nw: 8,
                    ne: 8,
                    ..Default::default()
                })
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.add(workspace::image(ui.ctx(), workspace::LOGO, 22.0));
                        ui.add_space(4.0);
                        workspace::dialog_heading(ui, tr("Print PDF", "打印 PDF"));
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            ui.add_sized(
                                [28.0, 28.0],
                                workspace::button_surface(
                                    egui::Button::new(RichText::new("×").size(22.0)),
                                    Color32::TRANSPARENT,
                                    egui::Stroke::NONE,
                                ),
                            )
                            .on_hover_text(tr("Close dialog", "关闭对话框"))
                            .clicked()
                        })
                        .inner
                    })
                    .inner
                })
                .inner;
            ui.separator();
            egui::Frame::new().inner_margin(12).show(ui, |ui| {
                ui.horizontal_top(|ui| {
                    preview(
                        ui,
                        dialog,
                        open,
                        egui::vec2(preview_width, body_height),
                        &palette,
                    );
                    ui.add_space(14.0);
                    ui.allocate_ui_with_layout(
                        egui::vec2(ui.available_width(), body_height),
                        Layout::top_down(Align::Min),
                        |ui| {
                            egui::ScrollArea::vertical()
                                .max_height(body_height)
                                .show(ui, |ui| {
                                    ui.set_min_width(ui.available_width());
                                    ui.spacing_mut().item_spacing.y = 7.0;
                                    ui.spacing_mut().interact_size.y = 24.0;
                                    ui.spacing_mut().icon_width = 14.0;
                                    for text_style in
                                        [egui::TextStyle::Body, egui::TextStyle::Button]
                                    {
                                        ui.style_mut()
                                            .text_styles
                                            .insert(text_style, egui::FontId::proportional(14.0));
                                    }
                                    settings(ui, dialog, &palette);
                                });
                        },
                    );
                });
                if let Some(error) = error {
                    ui.colored_label(ui.visuals().error_fg_color, error);
                }
            });
            ui.separator();
            let valid = dialog.print_controls.pages(&dialog.range, open).is_ok();
            egui::Frame::new()
                .inner_margin(egui::Margin::symmetric(12, 12))
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        workspace::outlined_field_style(ui);
                        let save = workspace::form_button(
                            ui,
                            tr("Save print-ready PDF…", "保存打印版 PDF…"),
                            142.0,
                            valid,
                        );
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            let print = ui
                                .add_enabled(
                                    valid,
                                    egui::Button::new(
                                        RichText::new(print_label())
                                            .size(14.0)
                                            .strong()
                                            .color(Color32::WHITE),
                                    )
                                    .fill(print_fill)
                                    .min_size(egui::vec2(104.0, 32.0))
                                    .corner_radius(5),
                                )
                                .clicked();
                            let cancel =
                                workspace::form_button(ui, tr("Cancel", "取消"), 88.0, true);
                            (
                                close || cancel,
                                if print {
                                    Some(false)
                                } else {
                                    save.then_some(true)
                                },
                            )
                        })
                        .inner
                    })
                    .inner
                })
                .inner
        });
    let (close, action) = modal.inner;
    (!close && !modal.should_close(), action)
}

fn print_label() -> &'static str {
    #[cfg(windows)]
    {
        tr("Print…", "打印…")
    }
    #[cfg(target_os = "linux")]
    {
        tr("Print", "打印")
    }
}

fn radio_value<T: PartialEq>(
    ui: &mut Ui,
    value: &mut T,
    choice: T,
    label: &str,
    palette: &Palette,
) {
    let selected = *value == choice;
    let response = ui.radio(selected, label);
    option_indicator(ui, &response, selected, palette);
    if response.clicked() {
        *value = choice;
    }
}

fn option_indicator(ui: &Ui, response: &egui::Response, selected: bool, palette: &Palette) {
    let (_, icon) = ui.spacing().icon_rectangles(response.rect);
    let radius = icon.width() / 2.0;
    let stroke = if selected {
        palette.icon_accent
    } else {
        palette.secondary_label
    };
    ui.painter().circle(
        icon.center(),
        radius,
        if response.hovered() {
            palette.panel
        } else {
            palette.paper
        },
        egui::Stroke::new(1.0, stroke),
    );
    if selected {
        ui.painter()
            .circle_filled(icon.center(), radius * 0.55, stroke);
    }
}

fn control_slot(ui: &mut Ui, width: f32, content: impl FnOnce(&mut Ui)) {
    ui.allocate_ui_with_layout(
        egui::vec2(width, 26.0),
        Layout::left_to_right(Align::Center),
        |ui| {
            ui.set_min_width(width);
            content(ui);
        },
    );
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
    let (rect, field_response) =
        ui.allocate_exact_size(egui::vec2(width, 25.0), egui::Sense::hover());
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

fn row_label(ui: &mut Ui, label: &str) {
    control_slot(ui, 73.0, |ui| {
        ui.label(label);
    });
}

fn settings(ui: &mut Ui, dialog: &mut PrintOptions, palette: &Palette) {
    let previous_selection = dialog.print_controls.selection;
    let previous_range = dialog.range.clone();
    workspace::dialog_heading(ui, tr("Pages", "页码"));
    ui.add_space(4.0);
    ui.horizontal_wrapped(|ui| {
        for (choice, label, width) in [
            (Pages::All, tr("All pages", "全部页面"), 85.0),
            (Pages::Current, tr("Current page", "当前页"), 72.0),
            (Pages::Range, tr("Custom range", "自定义范围"), 83.0),
        ] {
            control_slot(ui, width, |ui| {
                radio_value(
                    ui,
                    &mut dialog.print_controls.selection,
                    choice,
                    label,
                    palette,
                )
            });
        }
        ui.add_enabled_ui(dialog.print_controls.selection == Pages::Range, |ui| {
            ui.set_width(104.0);
            workspace::form_text(ui, &mut dialog.range, tr("e.g. 1–3, 5", "例如 1–3, 5"));
        });
    });
    if dialog.print_controls.selection != previous_selection || dialog.range != previous_range {
        dialog.print_controls.preview_position = 0;
        ui.ctx().request_repaint();
    }

    ui.add_space(5.0);
    ui.separator();
    ui.add_space(6.0);
    workspace::dialog_heading(ui, tr("Paper and orientation", "纸张和方向"));
    ui.add_space(4.0);
    ui.horizontal(|ui| {
        row_label(ui, tr("Paper size", "纸张大小"));
        workspace::field_combo(
            ui,
            "print-paper",
            190.0,
            dialog.paper.label(),
            |ui| {
                for paper in Paper::ALL {
                    workspace::field_option(ui, &mut dialog.paper, paper, paper.label());
                }
            },
            true,
        );
    });
    ui.horizontal(|ui| {
        row_label(ui, tr("Orientation", "方向"));
        control_slot(ui, 76.0, |ui| {
            radio_value(
                ui,
                &mut dialog.landscape,
                false,
                tr("Portrait", "纵向"),
                palette,
            );
        });
        radio_value(
            ui,
            &mut dialog.landscape,
            true,
            tr("Landscape", "横向"),
            palette,
        );
    });

    ui.add_space(5.0);
    ui.separator();
    ui.add_space(6.0);
    workspace::dialog_heading(ui, tr("PDFSee layout", "PDFSee 排版"));
    ui.add_space(4.0);
    ui.horizontal_wrapped(|ui| {
        control_slot(ui, 98.0, |ui| {
            let response = ui.checkbox(&mut dialog.layout.rotate, tr("Auto-rotate", "自动旋转"));
            option_indicator(ui, &response, dialog.layout.rotate, palette);
        });
        control_slot(ui, 94.0, |ui| {
            radio_value(
                ui,
                &mut dialog.layout.mode,
                Mode::Custom,
                tr("Custom scale", "自定义缩放"),
                palette,
            );
        });
        number_field(
            ui,
            palette,
            86.0,
            &mut dialog.layout.percent,
            1.0..=500.0,
            "%",
            dialog.layout.mode == Mode::Custom,
        );
    });
    ui.horizontal_wrapped(|ui| {
        control_slot(ui, 98.0, |ui| {
            radio_value(
                ui,
                &mut dialog.layout.mode,
                Mode::Fit,
                tr("Fit", "完整打印"),
                palette,
            );
        });
        radio_value(
            ui,
            &mut dialog.layout.mode,
            Mode::Fill,
            tr("Fill", "填满纸张"),
            palette,
        );
    });
    ui.horizontal(|ui| {
        row_label(ui, tr("Repeats per sheet", "每页份数"));
        let mut copies = dialog.layout.copies as f64;
        number_field(ui, palette, 74.0, &mut copies, 1.0..=16.0, "", true);
        dialog.layout.copies = copies.round() as usize;
    });
    #[cfg(target_os = "linux")]
    {
        ui.add_space(7.0);
        ui.separator();
        ui.add_space(7.0);
        dialog.printers.show(ui, &mut dialog.queue);
    }
}

fn preview(
    ui: &mut Ui,
    dialog: &mut PrintOptions,
    open: &OpenDocument<'_>,
    size: egui::Vec2,
    palette: &Palette,
) {
    let pages = dialog.print_controls.pages(&dialog.range, open);
    let count = pages.as_ref().map_or(0, Vec::len);
    let position = &mut dialog.print_controls.preview_position;
    *position = (*position).min(count.saturating_sub(1));
    let index = pages
        .as_ref()
        .ok()
        .and_then(|pages| pages.get(*position))
        .copied();

    egui::Frame::new()
        .fill(palette.reader)
        .corner_radius(8)
        .show(ui, |ui| {
            ui.set_width(size.x);
            ui.vertical_centered(|ui| {
                let paper_slot = egui::vec2(size.x, size.y - 42.0);
                let sheet = index
                    .and_then(|index| u16::try_from(index).ok())
                    .map(|index| {
                        let cached = &mut dialog.print_controls.preview;
                        if cached.as_ref().is_none_or(|(page, _)| *page != index) {
                            let sheet =
                                open.document.page_size(index).and_then(|(width, height)| {
                                    open.document
                                        .render_reader_preview(index)
                                        .map(|page| Sheet {
                                            texture: page_texture(ui.ctx(), page),
                                            page_size: Size { width, height },
                                        })
                                });
                            *cached = Some((index, sheet.map_err(|error| error.to_string())));
                        }
                        &cached.as_ref().unwrap().1
                    });
                if let Some(Ok(sheet)) = sheet {
                    printing::preview(
                        ui,
                        dialog.paper,
                        dialog.landscape,
                        dialog.layout,
                        &sheet.texture,
                        sheet.page_size,
                        paper_slot,
                    );
                } else {
                    let message = match sheet {
                        Some(Err(_)) => tr("Preview unavailable", "无法预览此页"),
                        _ => tr(
                            "Enter a valid page range to preview",
                            "输入有效页码范围后可预览",
                        ),
                    };
                    let (rect, response) = ui.allocate_exact_size(paper_slot, egui::Sense::hover());
                    ui.painter().text(
                        rect.center(),
                        egui::Align2::CENTER_CENTER,
                        message,
                        egui::FontId::proportional(13.0),
                        palette.label,
                    );
                    if let Some(Err(error)) = sheet {
                        response.on_hover_text(error);
                    }
                }
                ui.horizontal(|ui| {
                    let button_size = egui::vec2(29.0, 22.0);
                    let label_width = 70.0;
                    workspace::outlined_field_style(ui);
                    let arrow = |glyph| {
                        egui::Button::new(RichText::new(glyph).size(16.0))
                            .min_size(button_size)
                            .corner_radius(4)
                    };
                    let controls_width =
                        2.0 * (button_size.x + ui.spacing().item_spacing.x) + label_width;
                    ui.add_space(
                        ((size.x - controls_width) / 2.0 - ui.spacing().item_spacing.x).max(0.0),
                    );
                    let previous = ui
                        .add_enabled(*position > 0, arrow("‹"))
                        .on_hover_text(tr("Previous preview page", "上一预览页"))
                        .clicked();
                    ui.add_sized(
                        [label_width, button_size.y],
                        egui::Label::new(format!(
                            "{} / {count}",
                            if count == 0 { 0 } else { *position + 1 },
                        )),
                    );
                    let next = ui
                        .add_enabled(*position + 1 < count, arrow("›"))
                        .on_hover_text(tr("Next preview page", "下一预览页"))
                        .clicked();
                    if previous {
                        *position -= 1;
                    } else if next {
                        *position += 1;
                    }
                    if previous || next {
                        ui.ctx().request_repaint();
                    }
                });
                ui.add_space(12.0);
            });
        });
}
