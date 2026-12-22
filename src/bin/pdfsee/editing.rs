use super::{highlight, localization::tr, workspace};
use eframe::egui;

use super::pdf::{Annotation, Edit};

pub enum Dialog {
    Note {
        point: (i32, i32),
        index: Option<usize>,
        marker: egui::Rect,
        bounds: Option<egui::Rect>,
        editing: bool,
        editable: bool,
        focus: bool,
        text: String,
        original: String,
    },
    Highlight {
        index: usize,
        rectangles: Vec<super::pdf::SearchRect>,
        color: Option<highlight::Color>,
        color_menu_open: bool,
        anchor: egui::Pos2,
        bounds: Option<egui::Rect>,
    },
    Annotations {
        page: u16,
        items: Vec<Annotation>,
        selected: Option<usize>,
        text: String,
    },
    DeletePage(u16),
}

impl Dialog {
    pub fn pending_note_edit(&self) -> Option<EditAction> {
        match self {
            Self::Note {
                point,
                index,
                text,
                editing: true,
                original,
                ..
            } if !text.trim().is_empty() && text.trim() != original => {
                let text = text.trim().to_owned();
                Some(match index {
                    Some(index) => EditAction::UpdateNote(*index, text),
                    None => EditAction::AddNote(*point, text),
                })
            }
            _ => None,
        }
    }
}

pub(super) fn confirm_delete_page(context: &egui::Context, page: u16, open: &mut bool) -> bool {
    let card = workspace::show_dialog(context, "delete-pdf-page", |ui| {
        ui.set_width(350.0);
        workspace::dialog_heading(
            ui,
            &format!("{} {}", tr("Delete page", "删除页面"), page + 1),
        );
        ui.label(tr(
            "Delete this page from the document?",
            "要从当前文档中删除这一页吗？",
        ));
        workspace::confirm_buttons(ui, tr("Delete page", "删除页面"), true)
    });
    let (delete, cancel) = card.inner;
    *open = !cancel && !card.dismissed;
    delete.clicked() && *open
}

pub fn show(dialog: &mut Dialog, context: &egui::Context, open: &mut bool) -> Option<EditAction> {
    if let Dialog::DeletePage(page) = *dialog {
        return confirm_delete_page(context, page, open).then_some(EditAction::DeletePage(page));
    }
    if let Dialog::Annotations {
        page,
        items,
        selected,
        text,
    } = dialog
    {
        return page_annotations(context, *page, items, selected, text, open);
    }
    let mut action = None;
    let (title, anchor, width, previous_bounds) = match dialog {
        Dialog::Note { marker, bounds, .. } => {
            (tr("Note", "便签").to_owned(), marker.min, 272.0, *bounds)
        }
        Dialog::Highlight { anchor, bounds, .. } => {
            (tr("Highlight", "高亮").to_owned(), *anchor, 82.0, *bounds)
        }
        Dialog::Annotations { .. } | Dialog::DeletePage(_) => unreachable!(),
    };
    {
        let menu_open = context.memory(|memory| memory.any_popup_open());
        let escape = !menu_open
            && context
                .input_mut(|input| input.consume_key(egui::Modifiers::NONE, egui::Key::Escape));
        if escape {
            *open = false;
            return None;
        }
        let dismiss = context.input(|input| {
            input.viewport().close_requested()
                || (!menu_open
                    && previous_bounds.is_some_and(|bounds| {
                        input.pointer.any_pressed()
                            && input
                                .pointer
                                .interact_pos()
                                .is_some_and(|point| !bounds.contains(point))
                    }))
        });
        if dismiss {
            *open = false;
            return dialog.pending_note_edit();
        }
    }
    if let Dialog::Note {
        index: None,
        marker,
        ..
    } = dialog
    {
        let painter = context.layer_painter(egui::LayerId::new(
            egui::Order::Foreground,
            egui::Id::new("draft-note-marker"),
        ));
        paint_note_marker(&painter, *marker);
    }
    let window = {
        let screen = context.screen_rect();
        let position = if let Dialog::Note { marker, .. } = dialog {
            note_popup_position(*marker, screen, width)
        } else {
            egui::pos2(
                (anchor.x + 12.0)
                    .min(screen.right() - width - 24.0)
                    .max(screen.left()),
                (anchor.y + 10.0)
                    .min(screen.bottom() - 132.0)
                    .max(screen.top()),
            )
        };
        egui::Window::new(title)
            .collapsible(false)
            .current_pos(position)
            .default_width(width)
            .resizable(false)
            .title_bar(false)
    };
    let mut content_bounds = None;
    let content = |ui: &mut egui::Ui| {
        match dialog {
            Dialog::Note {
                index,
                text,
                focus,
                editing,
                editable,
                ..
            } => {
                egui::ScrollArea::vertical()
                    .max_height(99.0)
                    .show(ui, |ui| {
                        if *editing {
                            let input = ui.add(
                                egui::TextEdit::multiline(text)
                                    .desired_width(272.0)
                                    .desired_rows(5)
                                    .frame(false),
                            );
                            if std::mem::take(focus) {
                                input.request_focus();
                            }
                        } else {
                            ui.set_min_height(73.0);
                            ui.add(egui::Label::new(text.as_str()).selectable(true));
                        }
                    });
                if !*editing && *editable {
                    if let Some(index) = *index {
                        ui.allocate_ui_with_layout(
                            egui::vec2(272.0, 26.0),
                            egui::Layout::right_to_left(egui::Align::Center),
                            |ui| {
                                if annotation_button(ui, tr("Delete note", "删除便签"), false) {
                                    action = Some(EditAction::RemoveAnnotation(index));
                                }
                                if annotation_button(ui, tr("Edit note", "修改便签"), true) {
                                    *editing = true;
                                    *focus = true;
                                }
                            },
                        );
                    }
                }
            }
            Dialog::Highlight {
                index,
                color,
                color_menu_open,
                ..
            } => {
                ui.horizontal(|ui| {
                    if highlight::Color::swatch_button(ui, *color) {
                        *color_menu_open = !*color_menu_open;
                    }
                    ui.separator();
                    if annotation_button(ui, tr("Delete highlight", "删除高亮"), false) {
                        action = Some(EditAction::RemoveAnnotation(*index));
                    }
                });
                if *color_menu_open {
                    ui.separator();
                    if let Some(color) = highlight::Color::options(ui, *color) {
                        action = Some(EditAction::RecolorHighlight(*index, color));
                    }
                }
            }
            Dialog::Annotations { .. } | Dialog::DeletePage(_) => unreachable!(),
        }
        content_bounds = Some(ui.min_rect().expand(8.0));
    };
    if let Some(panel) = window.show(context, content) {
        match dialog {
            Dialog::Note { bounds, .. } | Dialog::Highlight { bounds, .. } => {
                *bounds = Some(content_bounds.map_or(panel.response.rect, |content| {
                    content.union(panel.response.rect)
                }));
            }
            _ => {}
        }
    }
    action
}

const ANNOTATION_ROW_HEIGHT: f32 = 42.;
const ANNOTATION_ROW_GAP: f32 = 4.;

fn annotation_row(
    ui: &mut egui::Ui,
    item: &Annotation,
    number: usize,
    selected: bool,
    p: &workspace::Palette,
) -> bool {
    let note = item.note.is_some();
    let kind = if note {
        tr("Note", "便签")
    } else {
        tr("Highlight", "高亮")
    };
    let preview = item
        .note
        .as_deref()
        .unwrap_or(&item.excerpt)
        .trim()
        .lines()
        .next()
        .unwrap_or("");
    let fallback;
    let label = if preview.is_empty() {
        let position = match item.position {
            Some(y) if y < 0.33 => tr("Top", "页面上部"),
            Some(y) if y < 0.67 => tr("Middle", "页面中部"),
            Some(_) => tr("Bottom", "页面下部"),
            None => "",
        };
        fallback = if position.is_empty() {
            format!("{kind} {number}")
        } else {
            format!("{position} · {kind} {number}")
        };
        &fallback
    } else {
        preview
    };
    let (rect, response) = ui.allocate_exact_size(
        egui::vec2(ui.available_width(), ANNOTATION_ROW_HEIGHT),
        egui::Sense::click(),
    );
    response.widget_info(|| {
        egui::WidgetInfo::selected(
            egui::WidgetType::SelectableLabel,
            ui.is_enabled(),
            selected,
            format!("{kind} {label}"),
        )
    });
    if ui.is_rect_visible(rect) {
        if selected || response.hovered() {
            ui.painter()
                .rect_filled(rect, 6, if selected { p.selected } else { p.rail_hover });
        }
        workspace::button_focus(ui, &response, 6);
        let icon: &[u8] = if note {
            workspace::toolbar_icon!("sticky-note")
        } else {
            workspace::toolbar_icon!("highlighter")
        };
        let badge = egui::Rect::from_center_size(
            rect.left_center() + egui::vec2(21., 0.),
            egui::Vec2::splat(26.),
        );
        let (fill, ink) = match item.color {
            Some([r, g, b]) => {
                let color = egui::Color32::from_rgb(r, g, b);
                let ink = if 299 * r as u32 + 587 * g as u32 + 114 * b as u32 > 135000 {
                    egui::Color32::from_gray(35)
                } else {
                    egui::Color32::WHITE
                };
                (color, ink)
            }
            None => (p.panel, p.label),
        };
        ui.painter().rect_filled(badge, 6, fill);
        workspace::image(ui.ctx(), icon, 15.)
            .tint(ink)
            .paint_at(ui, badge.shrink(5.5));
        let tag = if !item.editable {
            tr("Read-only", "只读")
        } else {
            kind
        };
        let tag_rect = ui.painter().text(
            rect.right_center() - egui::vec2(10., 0.),
            egui::Align2::RIGHT_CENTER,
            tag,
            egui::FontId::proportional(12.),
            p.secondary_label,
        );
        let body = rect
            .with_min_x(badge.right() + 10.)
            .with_max_x(tag_rect.left() - 10.);
        let mut job = egui::text::LayoutJob::simple(
            label.into(),
            egui::FontId::proportional(13.),
            if selected { p.accent } else { p.label },
            body.width().max(1.),
        );
        job.wrap.max_rows = 1;
        job.wrap.break_anywhere = true;
        let galley = ui.painter().layout_job(job);
        ui.painter().galley(
            body.left_center() - egui::vec2(0., galley.size().y / 2.),
            galley,
            p.label,
        );
    }
    response
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .clicked()
}

fn highlight_excerpt(
    ui: &mut egui::Ui,
    annotation: &Annotation,
    height: f32,
    p: &workspace::Palette,
) {
    let excerpt = annotation.excerpt.trim();
    let preview = if excerpt.is_empty() {
        tr("No text in this area", "此区域没有可提取的文字")
    } else {
        excerpt
    };
    let stripe = annotation
        .color
        .map(|[r, g, b]| egui::Color32::from_rgb(r, g, b))
        .unwrap_or(p.rule);
    let response = egui::Frame::new()
        .fill(p.panel)
        .corner_radius(5)
        .inner_margin(egui::Margin::symmetric(10, 4))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            egui::ScrollArea::vertical()
                .id_salt(("highlight-excerpt", annotation.index))
                .max_height(height - 8.)
                .min_scrolled_height(height - 8.)
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    ui.add(
                        egui::Label::new(egui::RichText::new(preview).size(13.).color(p.label))
                            .wrap()
                            .selectable(true),
                    );
                });
        })
        .response;
    let rect = response.rect.shrink2(egui::vec2(0., 4.));
    ui.painter()
        .rect_filled(rect.with_max_x(rect.left() + 3.), 2, stripe);
}

fn note_editor(
    ui: &mut egui::Ui,
    annotation: &Annotation,
    text: &mut String,
    single_note: bool,
    palette: &workspace::Palette,
) {
    // Keep the outline and vertical padding outside the scrolling text.
    let mut frame = egui::Frame::new()
        .fill(ui.visuals().extreme_bg_color)
        .stroke(egui::Stroke::new(1., palette.rule))
        .corner_radius(6)
        .inner_margin(egui::Margin::symmetric(3, 5))
        .begin(ui);
    let height = if single_note { 64. } else { 40. };
    let editor = egui::ScrollArea::vertical()
        .id_salt(("note-editor", annotation.index))
        .min_scrolled_height(height)
        .max_height(height)
        .auto_shrink([false, false])
        .show(&mut frame.content_ui, |ui| {
            ui.add(
                egui::TextEdit::multiline(text)
                    .frame(false)
                    .interactive(annotation.editable)
                    .desired_width(f32::INFINITY)
                    .desired_rows(1)
                    .min_size(egui::vec2(0., height))
                    .font(egui::FontId::proportional(13.))
                    .margin(egui::Margin::symmetric(4, 0))
                    .hint_text(workspace::field_hint(ui, tr("Note text", "便签内容"))),
            )
        });
    if editor.inner.has_focus() {
        frame.frame.stroke.color = ui.visuals().selection.stroke.color;
    }
    frame.end(ui);
}

fn page_annotations(
    context: &egui::Context,
    page: u16,
    annotations: &[Annotation],
    selection: &mut Option<usize>,
    text: &mut String,
    open: &mut bool,
) -> Option<EditAction> {
    let p = workspace::Palette::new(context);
    let mut action = None;
    if selection.is_none() {
        if let Some(first) = annotations.first() {
            *selection = Some(first.index);
            *text = first.note.clone().unwrap_or_default();
        }
    }
    let card = workspace::show_dialog(context, "page-annotations", |ui| {
        ui.set_width((context.screen_rect().width() - 72.).clamp(240., 470.));
        workspace::dialog_heading(ui, tr("Page annotations", "页面批注"));
        let notes = annotations.iter().filter(|a| a.note.is_some()).count();
        let highlights = annotations.len() - notes;
        let page = usize::from(page) + 1;
        let summary = if crate::localization::chinese_ui() {
            format!("第 {page} 页 · {highlights} 处高亮 · {notes} 条便签")
        } else {
            format!("Page {page} · Highlights: {highlights} · Notes: {notes}")
        };
        ui.label(
            egui::RichText::new(summary)
                .size(12.)
                .color(p.secondary_label),
        );
        ui.add_space(10.);
        // Size the list and controls for the whole page, independent of selection.
        let details_height = if notes > 0 {
            94.
        } else if annotations.iter().any(|a| a.editable) {
            if ui.available_width() < 280. {
                66.
            } else {
                38.
            }
        } else {
            0.
        };
        let save_note = tr("Update note", "保存便签");
        let delete_note = tr("Delete note", "删除便签");
        let close_label = tr("Close", "关闭");
        let wraps = annotations.iter().any(|a| a.editable && a.note.is_some())
            && workspace::dialog_button_width(ui, save_note, true)
                + workspace::dialog_button_width(ui, close_label, false)
                + workspace::dialog_button_width(ui, delete_note, false)
                + 16.
                > ui.available_width();
        let extra_row = if wraps {
            workspace::DIALOG_BUTTON_HEIGHT + 8.
        } else {
            0.
        };
        let reserved = 190. + details_height + extra_row;
        let height = (context.screen_rect().height() - reserved).clamp(
            ANNOTATION_ROW_HEIGHT,
            6. * ANNOTATION_ROW_HEIGHT + 5. * ANNOTATION_ROW_GAP,
        );
        let single_note = annotations.len() == 1 && notes == 1;
        if !single_note {
            egui::Frame::new()
                .fill(p.action_background)
                .stroke(egui::Stroke::new(1., p.rule))
                .corner_radius(8)
                .inner_margin(4)
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    if annotations.is_empty() {
                        ui.add_space(16.);
                        ui.vertical_centered(|ui| {
                            workspace::form_hint(
                                ui,
                                tr("No notes or highlights on this page", "此页没有便签或高亮"),
                            );
                        });
                        ui.add_space(16.);
                    } else {
                        ui.spacing_mut().item_spacing.y = ANNOTATION_ROW_GAP;
                        egui::ScrollArea::vertical()
                            .id_salt("annotation-list")
                            .max_height(height)
                            .auto_shrink([false, true])
                            .show_rows(ui, ANNOTATION_ROW_HEIGHT, annotations.len(), |ui, rows| {
                                for row in rows {
                                    let item = &annotations[row];
                                    if annotation_row(
                                        ui,
                                        item,
                                        row + 1,
                                        *selection == Some(item.index),
                                        &p,
                                    ) && *selection != Some(item.index)
                                    {
                                        *selection = Some(item.index);
                                        *text = item.note.clone().unwrap_or_default();
                                    }
                                }
                            });
                    }
                });
        }
        let details_top = ui.next_widget_position().y;
        let selected = annotations.iter().find(|a| Some(a.index) == *selection);
        if let Some(annotation) = selected {
            if !single_note {
                ui.add_space(10.);
            }
            if annotation.note.is_some() {
                workspace::form_label(ui, tr("Note text", "便签内容"));
                note_editor(ui, annotation, text, single_note, &p);
            } else if annotation.editable {
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing.x = 5.;
                    ui.label(tr("Highlight color", "高亮颜色"));
                    for color in highlight::Color::ALL {
                        let [r, g, b] = color.rgb();
                        let (rect, response) =
                            ui.allocate_exact_size(egui::Vec2::splat(24.), egui::Sense::click());
                        let active = annotation.color == Some(color.rgb());
                        let radius = if response.hovered() { 10. } else { 8. };
                        ui.painter().circle(
                            rect.center(),
                            radius,
                            egui::Color32::from_rgb(r, g, b),
                            egui::Stroke::new(1., p.rule),
                        );
                        if active || response.has_focus() {
                            ui.painter().circle_stroke(
                                rect.center(),
                                11.,
                                egui::Stroke::new(1.5, p.accent),
                            );
                        }
                        response.widget_info(|| {
                            egui::WidgetInfo::selected(
                                egui::WidgetType::Button,
                                true,
                                active,
                                color.label(),
                            )
                        });
                        if response.on_hover_text(color.label()).clicked() && !active {
                            action = Some(EditAction::RecolorHighlight(annotation.index, color));
                        }
                    }
                });
            }
            if notes > 0 && annotation.note.is_none() {
                // Mixed lists share the note editor’s space with the highlight excerpt.
                let height = details_top + details_height
                    - ui.next_widget_position().y
                    - ui.spacing().item_spacing.y;
                if height >= 24. {
                    highlight_excerpt(ui, annotation, height, &p);
                }
            }
        }
        if !single_note {
            ui.add_space((details_top + details_height - ui.next_widget_position().y).max(0.));
        }
        let editable = selected.filter(|a| a.editable);
        let footer_top = ui.next_widget_position().y;
        let closed = workspace::dialog_footer(ui, |ui| {
            if let Some(note) = editable.filter(|a| a.note.is_some()) {
                if workspace::dialog_button(ui, save_note, true, !text.trim().is_empty()).clicked()
                {
                    action = Some(EditAction::UpdateNote(note.index, text.trim().to_owned()));
                }
            }
            let close = workspace::dialog_button(ui, close_label, false, true).clicked();
            if let Some(annotation) = editable {
                let label = if annotation.note.is_some() {
                    delete_note
                } else {
                    tr("Remove annotation", "删除批注")
                };
                if workspace::discard_button(ui, label).clicked() {
                    action = Some(EditAction::RemoveAnnotation(annotation.index));
                }
            }
            close
        });
        if wraps {
            let bottom = footer_top
                + 12.
                + workspace::DIALOG_BUTTON_HEIGHT
                + extra_row
                + ui.spacing().item_spacing.y;
            ui.add_space((bottom - ui.next_widget_position().y).max(0.));
        }
        closed
    });
    *open = !card.inner && !card.dismissed;
    if *open {
        action
    } else {
        None
    }
}

fn note_popup_position(marker: egui::Rect, screen: egui::Rect, width: f32) -> egui::Pos2 {
    let screen = screen.shrink(4.0);
    let size = egui::vec2(width + 24.0, 132.0);
    let gap = 8.0;
    let max = (screen.max - size).max(screen.min);
    let right = marker.right() + gap;
    let left = marker.left() - gap - size.x;
    let y = marker.top().clamp(screen.top(), max.y);
    if right <= max.x {
        egui::pos2(right, y)
    } else if left >= screen.left() {
        egui::pos2(left, y)
    } else {
        let below = marker.bottom() + gap;
        let above = marker.top() - gap - size.y;
        let y = if below <= max.y {
            below
        } else {
            above.max(screen.top())
        };
        egui::pos2(marker.left().clamp(screen.left(), max.x), y)
    }
}

fn annotation_button(ui: &mut egui::Ui, label: &str, pencil: bool) -> bool {
    let (rect, response) = ui.allocate_exact_size(egui::Vec2::splat(26.), egui::Sense::click());
    let visuals = ui.style().interact(&response);
    if response.hovered() || response.has_focus() {
        ui.painter().rect_filled(rect, 6., visuals.weak_bg_fill);
    }
    let center = rect.center();
    let point = |x, y| center + egui::vec2(x, y);
    let stroke = egui::Stroke::new(1.35, visuals.fg_stroke.color);
    if pencil {
        ui.painter().add(egui::Shape::closed_line(
            vec![
                point(-6.0, 6.0),
                point(-5.0, 2.0),
                point(3.0, -6.0),
                point(6.0, -3.0),
                point(-2.0, 5.0),
            ],
            stroke,
        ));
        ui.painter()
            .line_segment([point(1.0, -4.0), point(4.0, -1.0)], stroke);
    } else {
        ui.painter()
            .line_segment([point(-7.0, -4.0), point(7.0, -4.0)], stroke);
        ui.painter().add(egui::Shape::line(
            vec![
                point(-5.0, -4.0),
                point(-4.0, 6.0),
                point(4.0, 6.0),
                point(5.0, -4.0),
            ],
            stroke,
        ));
        ui.painter().add(egui::Shape::line(
            vec![
                point(-2.0, -4.0),
                point(-2.0, -6.0),
                point(2.0, -6.0),
                point(2.0, -4.0),
            ],
            stroke,
        ));
    }
    response.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, label));
    response.on_hover_text(label).clicked()
}

pub enum EditAction {
    AddNote((i32, i32), String),
    UpdateNote(usize, String),
    RecolorHighlight(usize, highlight::Color),
    RemoveAnnotation(usize),
    DeletePage(u16),
}

impl EditAction {
    pub fn as_edit(&self) -> Edit<'_> {
        match self {
            Self::AddNote(point, text) => Edit::AddNote {
                point: *point,
                text,
            },
            Self::UpdateNote(index, text) => Edit::UpdateNote {
                index: *index,
                text,
            },
            Self::RecolorHighlight(index, color) => Edit::RecolorHighlight {
                index: *index,
                color: *color,
            },
            Self::RemoveAnnotation(index) => Edit::RemoveAnnotation { index: *index },
            Self::DeletePage(page) => Edit::DeletePage(*page),
        }
    }
}

#[derive(Clone, Copy)]
pub enum PageTool {
    AddText,
    AddNote,
    HighlightArea {
        anchor: Option<egui::Pos2>,
        color: highlight::Color,
    },
    HighlightText {
        anchor: Option<egui::Pos2>,
        color: highlight::Color,
    },
}

#[cfg_attr(test, derive(Debug))]
pub enum PageGesture {
    AddNote {
        point: (i32, i32),
        view: super::page_view::PageView,
    },
    OpenNote(usize, egui::Rect),
    OpenHighlight(usize, egui::Pos2),
    HighlightArea(super::pdf::SearchRect, highlight::Color),
    HighlightText(Vec<super::pdf::SearchRect>, highlight::Color, egui::Pos2),
    Error(String),
    DragNote {
        index: usize,
        from: (i32, i32),
        to: (i32, i32),
    },
}

pub fn show_tool_status(
    ui: &mut egui::Ui,
    tool: &mut Option<PageTool>,
    palette: &workspace::Palette,
) -> bool {
    if !matches!(tool, Some(PageTool::HighlightArea { .. })) {
        return false;
    }
    let instruction = tr("Drag to highlight an area", "拖动框选高亮区域");
    ui.horizontal_centered(|ui| {
        ui.add(
            workspace::image(ui.ctx(), workspace::toolbar_icon!("highlighter"), 15.)
                .tint(palette.icon_accent),
        );
        ui.add(egui::Label::new(instruction).extend());
        let cancel = egui::RichText::new(tr("Esc  Cancel", "Esc 取消")).color(palette.accent);
        if ui.link(cancel).clicked() {
            *tool = None;
        }
    });
    true
}

impl PageTool {
    pub fn sense(self) -> egui::Sense {
        match self {
            Self::HighlightArea { .. } => egui::Sense::drag(),
            Self::HighlightText { .. } => egui::Sense::click_and_drag(),
            _ => egui::Sense::click(),
        }
    }

    pub fn gesture(
        &mut self,
        ui: &egui::Ui,
        response: egui::Response,
        view: super::page_view::PageView,
        select: impl FnOnce(super::pdf::SearchRect) -> Result<Option<super::pdf::TextSelection>, String>,
    ) -> Option<PageGesture> {
        let response = if matches!(self, Self::AddNote) {
            response.on_hover_cursor(egui::CursorIcon::Crosshair)
        } else {
            response
        };
        let position = response.interact_pointer_pos()?;
        match self {
            Self::AddNote if response.clicked() => Some(PageGesture::AddNote {
                point: view.pixel_at(position),
                view,
            }),
            Self::HighlightArea { anchor, color }
                if response.dragged_by(egui::PointerButton::Primary)
                    || response.drag_stopped_by(egui::PointerButton::Primary) =>
            {
                if response.drag_started_by(egui::PointerButton::Primary) {
                    *anchor = ui.input(|input| input.pointer.press_origin());
                }
                let start = (*anchor)?;
                let rectangle = [view.pixel_at(start), view.pixel_at(position)];
                let [r, g, b] = color.rgb();
                super::selection::paint_rectangles(
                    ui,
                    view,
                    &[rectangle],
                    egui::Color32::from_rgba_unmultiplied(r, g, b, 110),
                );
                let [(x1, y1), (x2, y2)] = rectangle;
                if response.drag_stopped_by(egui::PointerButton::Primary) && x1 != x2 && y1 != y2 {
                    Some(PageGesture::HighlightArea(rectangle, *color))
                } else {
                    None
                }
            }
            Self::HighlightText { anchor, color }
                if response.dragged_by(egui::PointerButton::Primary)
                    || response.drag_stopped_by(egui::PointerButton::Primary) =>
            {
                if response.drag_started_by(egui::PointerButton::Primary) {
                    *anchor = ui.input(|input| input.pointer.press_origin());
                }
                let start = (*anchor)?;
                let selection = select([view.pixel_at(start), view.pixel_at(position)]);
                let released = response.drag_stopped_by(egui::PointerButton::Primary);
                match selection {
                    Ok(Some(mut selection)) if !selection.rectangles.is_empty() => {
                        highlight::pad_text_rectangles(
                            &mut selection.rectangles,
                            view.pixel_height(),
                        );
                        super::selection::paint_rectangles(
                            ui,
                            view,
                            &selection.rectangles,
                            // Match the Electron text layer's 25% blue overlay in sRGB.
                            egui::Color32::from_rgba_premultiplied(0, 31, 64, 64),
                        );
                        released.then_some(PageGesture::HighlightText(
                            selection.rectangles,
                            *color,
                            position,
                        ))
                    }
                    Err(error) if released => Some(PageGesture::Error(error)),
                    _ => None,
                }
            }
            _ => None,
        }
    }
}

const NOTE_MARKER_SIZE: f32 = 25.0;
const NOTE_HIT_SIZE: f32 = 30.0;

pub fn note_marker(view: super::page_view::PageView, bounds: super::pdf::SearchRect) -> egui::Rect {
    let [a, b] = bounds.map(|pixel| view.position_of(pixel));
    let size = egui::Vec2::splat(NOTE_HIT_SIZE);
    let min = a.min(b).min(view.rect.max - size).max(view.rect.min);
    egui::Rect::from_min_size(min, size)
}

pub fn paint_note_marker(painter: &egui::Painter, marker: egui::Rect) {
    painter.image(
        super::workspace::texture(painter.ctx(), super::workspace::NOTE_MARKER).id(),
        egui::Rect::from_center_size(marker.center(), egui::Vec2::splat(NOTE_MARKER_SIZE)),
        egui::Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1.0, 1.0)),
        egui::Color32::WHITE,
    );
}

#[derive(Default)]
pub struct NoteDrag {
    start: Option<(usize, egui::Pos2)>,
}

impl NoteDrag {
    pub fn interact(
        &mut self,
        ui: &egui::Ui,
        view: super::page_view::PageView,
        notes: &[super::pdf::NoteHit],
    ) -> Option<PageGesture> {
        let button = egui::PointerButton::Primary;
        let mut gesture = None;
        for note in notes {
            let [a, b] = note.bounds.map(|pixel| view.position_of(pixel));
            let bounds = note_marker(view, note.bounds);
            let hit = bounds.intersect(view.rect);
            if !hit.is_positive() {
                continue;
            }
            let response = ui
                .interact(
                    hit,
                    ui.id().with(("note-drag", note.index)),
                    if note.draggable {
                        egui::Sense::click_and_drag()
                    } else {
                        egui::Sense::click()
                    },
                )
                .on_hover_cursor(if note.draggable {
                    egui::CursorIcon::Grab
                } else {
                    egui::CursorIcon::Default
                });
            if response.clicked_by(button) {
                gesture = Some(PageGesture::OpenNote(note.index, bounds));
            }
            if response.drag_started_by(button) {
                self.start = ui
                    .input(|input| input.pointer.press_origin())
                    .map(|point| (note.index, point));
            }
            let Some((index, start)) = self.start.filter(|(index, _)| *index == note.index) else {
                continue;
            };
            if let Some(position) = response.interact_pointer_pos() {
                let limit = (view.rect.max - bounds.size()).max(view.rect.min);
                let target = (bounds.min + (position - start)).clamp(view.rect.min, limit);
                if response.dragged_by(button) {
                    ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
                    ui.painter()
                        .with_clip_rect(view.rect.intersect(ui.clip_rect()))
                        .rect_stroke(
                            egui::Rect::from_min_size(target, bounds.size()),
                            2.0,
                            ui.visuals().selection.stroke,
                            egui::StrokeKind::Inside,
                        );
                }
                if response.drag_stopped_by(button) {
                    let origin = a.min(b);
                    let from = view.pixel_at(origin);
                    let to = view.pixel_at(origin + (target - bounds.min));
                    if from != to {
                        gesture = Some(PageGesture::DragNote { index, from, to });
                    }
                }
            }
        }
        if !ui.input(|input| input.pointer.button_down(button)) {
            self.start = None;
        }
        gesture
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::page_view::{Orientation, PageView};

    #[test]
    fn page_tool_status_keeps_reader_height_and_supports_cancel() {
        let ctx = egui::Context::default();
        crate::localization::install_fonts(&ctx);
        workspace::install_styles(&ctx);
        let mut viewport = None;
        let mut draw = |tool: &mut Option<PageTool>, events| {
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(340., 520.),
                )),
                events,
                ..Default::default()
            };
            ctx.run(input, |ctx| {
                let p = workspace::Palette::new(ctx);
                egui::TopBottomPanel::bottom("workspace-status")
                    .exact_height(29.)
                    .frame(p.frame(p.panel, 12, 5))
                    .show(ctx, |ui| {
                        if !show_tool_status(ui, tool, &p) {
                            ui.label("Ready");
                        }
                    });
                egui::CentralPanel::default().show(ctx, |ui| {
                    let rect = ui.available_rect_before_wrap();
                    assert_eq!(*viewport.get_or_insert(rect), rect);
                });
            })
        };
        draw(&mut None, vec![]);
        let mut tool = Some(PageTool::HighlightArea {
            anchor: None,
            color: Default::default(),
        });
        let frame = draw(&mut tool, vec![]);
        let pos = frame
            .shapes
            .iter()
            .find_map(|s| match &s.shape {
                egui::Shape::Text(t) if t.galley.text().starts_with("Esc") => {
                    Some(t.visual_bounding_rect().center())
                }
                _ => None,
            })
            .unwrap();
        assert!(pos.y > 491. && pos.x < 340.);
        let click = |pressed| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        draw(&mut tool, vec![egui::Event::PointerMoved(pos), click(true)]);
        draw(&mut tool, vec![click(false)]);
        assert!(tool.is_none());
        draw(&mut tool, vec![]);
    }

    #[test]
    fn backdrop_preserves_note_drafts_and_delete_confirmation() {
        let annotations = vec![Annotation {
            index: 0,
            note: Some("Original".into()),
            editable: true,
            ..Default::default()
        }];
        for mut dialog in [
            Dialog::Annotations {
                page: 0,
                items: annotations,
                selected: Some(0),
                text: "Draft".into(),
            },
            Dialog::DeletePage(0),
        ] {
            let mut open = true;
            crate::workspace::assert_modal_dismissal(|ctx| {
                assert!(show(&mut dialog, ctx, &mut open).is_none());
                if let Dialog::Annotations { text, .. } = &dialog {
                    assert_eq!(text, "Draft");
                }
                open
            });
        }
    }

    #[test]
    fn scrolling_note_keeps_the_entire_focused_outline_visible() {
        for single in [false, true] {
            let ctx = egui::Context::default();
            workspace::install_styles(&ctx);
            let note = Annotation {
                editable: true,
                ..Default::default()
            };
            let mut text = "Long note\n".repeat(25);
            let mut draw = |events| {
                let output = ctx.run(
                    egui::RawInput {
                        events,
                        ..Default::default()
                    },
                    |ctx| {
                        egui::CentralPanel::default().show(ctx, |ui| {
                            ui.set_width(300.);
                            note_editor(
                                ui,
                                &note,
                                &mut text,
                                single,
                                &workspace::Palette::new(ctx),
                            );
                        });
                    },
                );
                let mut border = None;
                let mut y = None;
                for shape in output.shapes {
                    match shape.shape {
                        egui::Shape::Rect(rect)
                            if rect.stroke.width > 0.
                                && rect.rect.width() > 290.
                                && rect.rect.height() < 80. =>
                        {
                            assert!(shape.clip_rect.contains_rect(rect.rect));
                            border = Some((rect.rect, rect.stroke.color));
                        }
                        egui::Shape::Text(t) if t.galley.text().starts_with("Long note") => {
                            y = Some(t.pos.y)
                        }
                        _ => {}
                    }
                }
                (border.unwrap(), y.unwrap())
            };
            let ((bounds, _), _) = draw(vec![]);
            let pos = bounds.center();
            let click = |pressed| egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            };
            draw(vec![egui::Event::PointerMoved(pos), click(true)]);
            let (focused, top) = draw(vec![click(false)]);
            assert_eq!(focused.1, ctx.style().visuals.selection.stroke.color);
            draw(vec![egui::Event::MouseWheel {
                unit: egui::MouseWheelUnit::Point,
                delta: egui::vec2(0., -500.),
                modifiers: egui::Modifiers::NONE,
            }]);
            for _ in 0..30 {
                assert_eq!(draw(vec![]).0, focused);
            }
            let (scrolled, y) = draw(vec![]);
            assert!(y < top - 250.);
            assert_eq!(focused, scrolled);
        }
    }

    #[test]
    fn annotation_dialog_keeps_its_bounds_when_switching_items() {
        for width in [340., 850.] {
            let ctx = egui::Context::default();
            crate::localization::install_fonts(&ctx);
            workspace::install_styles(&ctx);
            let items = [
                Annotation {
                    index: 5,
                    note: Some("test".into()),
                    editable: true,
                    ..Default::default()
                },
                Annotation {
                    index: 8,
                    excerpt: "Selected passage ".repeat(10),
                    editable: true,
                    ..Default::default()
                },
                Annotation {
                    index: 10,
                    editable: true,
                    ..Default::default()
                },
                Annotation {
                    index: 9,
                    note: Some("long note\n".repeat(50)),
                    editable: true,
                    ..Default::default()
                },
            ];
            let mut bounds = None;
            for index in [None, None, Some(8), Some(10), Some(9), Some(5)] {
                let mut selection = index;
                let mut text = items
                    .iter()
                    .find(|a| Some(a.index) == index)
                    .and_then(|a| a.note.clone())
                    .unwrap_or_default();
                let input = egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(width, 520.),
                    )),
                    ..Default::default()
                };
                let frame = ctx.run(input, |ctx| {
                    page_annotations(ctx, 0, &items, &mut selection, &mut text, &mut true);
                });
                if matches!(index, Some(8 | 10)) {
                    let expected = if index == Some(8) {
                        items[1].excerpt.trim()
                    } else {
                        tr("No text in this area", "此区域没有可提取的文字")
                    };
                    assert!(frame.shapes.iter().any(|shape| matches!(&shape.shape, egui::Shape::Text(t) if t.galley.text() == expected && t.galley.rows.len() > usize::from(index == Some(8)))));
                }
                if index.is_none() {
                    assert_eq!(selection, Some(5));
                    assert_eq!(text, "test");
                }
                let rect = ctx
                    .memory(|m| m.area_rect(egui::Id::new("page-annotations")))
                    .unwrap();
                if index.is_some() {
                    assert_eq!(Some(rect), bounds, "width {width}, selection {index:?}");
                }
                bounds = Some(rect);
            }
        }
    }

    #[test]
    fn annotation_actions_fit_narrow_and_wide_dialogs() {
        for width in [340., 850.] {
            let ctx = egui::Context::default();
            crate::localization::install_fonts(&ctx);
            workspace::install_styles(&ctx);
            let annotations = vec![Annotation {
                index: 0,
                note: Some("Original".into()),
                editable: true,
                ..Default::default()
            }];
            let mut dialog = Dialog::Annotations {
                page: 0,
                items: annotations,
                selected: Some(0),
                text: "Draft".into(),
            };
            let mut open = true;
            let mut draw = |events| {
                let mut action = None;
                let frame = ctx.run(
                    egui::RawInput {
                        screen_rect: Some(egui::Rect::from_min_size(
                            egui::Pos2::ZERO,
                            egui::vec2(width, 520.),
                        )),
                        events,
                        ..Default::default()
                    },
                    |ctx| {
                        action = show(&mut dialog, ctx, &mut open);
                    },
                );
                (frame, action)
            };
            draw(vec![]);
            draw(vec![]);
            let frame = draw(vec![]).0;
            let mut buttons = Vec::new();
            for label in [
                tr("Update note", "保存便签"),
                tr("Close", "关闭"),
                tr("Delete note", "删除便签"),
            ] {
                let rect = frame
                    .shapes
                    .iter()
                    .find_map(|s| match &s.shape {
                        egui::Shape::Text(t) if t.galley.text() == label => {
                            Some(t.visual_bounding_rect())
                        }
                        _ => None,
                    })
                    .unwrap_or_else(|| panic!("missing {label} at {width}"));
                assert!(
                    rect.left() >= 0. && rect.right() <= width,
                    "{label} {rect:?}"
                );
                assert!(buttons.iter().all(|other| !rect.intersects(*other)));
                buttons.push(rect);
            }
            let pos = buttons[0].center();
            let event = |pressed| egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            };
            draw(vec![egui::Event::PointerMoved(pos), event(true)]);
            assert!(
                matches!(draw(vec![event(false)]).1, Some(EditAction::UpdateNote(0, text)) if text == "Draft")
            );
        }
    }

    #[test]
    fn note_popup_stays_clear_of_the_marker() {
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(680.0, 470.0));
        let marker_size = egui::Vec2::splat(NOTE_HIT_SIZE);
        for (x, expected_x) in [(100.0, 138.0), (650.0, 346.0)] {
            let marker = egui::Rect::from_min_size(egui::pos2(x, 100.0), marker_size);
            assert_eq!(
                note_popup_position(marker, screen, 272.0),
                egui::pos2(expected_x, 100.0)
            );
        }
    }

    #[test]
    fn note_marker_keeps_its_size_at_different_page_scales() {
        let bounds = [(50, 100), (70, 120)];
        for scale in [0.5, 1.0, 2.0] {
            let page =
                egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(300.0, 400.0) * scale);
            let view = PageView::new(page, egui::vec2(300.0, 400.0), Orientation::default());
            let marker = note_marker(view, bounds);
            assert_eq!(marker.size(), egui::Vec2::splat(30.0));
            assert_eq!(marker.min, egui::pos2(50.0 * scale, 100.0 * scale));
        }
    }

    #[test]
    fn draft_note_marker_keeps_its_original_colors() {
        let context = egui::Context::default();
        let anchor = egui::pos2(100.0, 100.0);
        let marker = egui::Rect::from_min_size(anchor, egui::Vec2::splat(NOTE_HIT_SIZE));
        let image_bounds = egui::Rect::from_center_size(marker.center(), egui::Vec2::splat(25.0));
        let mut dialog = Dialog::Note {
            marker,
            point: (100, 100),
            index: None,
            bounds: None,
            editable: true,
            editing: true,
            focus: true,
            text: String::new(),
            original: String::new(),
        };
        let mut open = true;
        let output = context.run(egui::RawInput::default(), |context| {
            show(&mut dialog, context, &mut open);
        });
        let texture = output
            .shapes
            .iter()
            .find_map(|shape| match &shape.shape {
                egui::Shape::Mesh(mesh) if mesh.calc_bounds() == image_bounds => {
                    Some(mesh.texture_id)
                }
                _ => None,
            })
            .expect("draft note marker was not painted");
        let (_, delta) = output
            .textures_delta
            .set
            .iter()
            .find(|(id, _)| *id == texture)
            .expect("draft note marker texture was not uploaded");
        let egui::ImageData::Color(image) = &delta.image else {
            panic!("draft note marker should be a color texture");
        };
        assert!(image
            .pixels
            .iter()
            .any(|pixel| pixel.a() == 255 && pixel.r() > pixel.b()));
    }

    #[test]
    fn dragging_note_preserves_grab_offset_and_stays_on_rotated_page() {
        let context = egui::Context::default();
        let mut drag = NoteDrag::default();
        let mut gesture = None;
        let mut frame = |events| {
            let mut page = egui::Rect::NOTHING;
            let _ = context.run(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(400.0, 400.0),
                    )),
                    events,
                    ..Default::default()
                },
                |context| {
                    egui::CentralPanel::default().show(context, |ui| {
                        egui::ScrollArea::both().show(ui, |ui| {
                            let (rect, _) = ui.allocate_exact_size(
                                egui::vec2(100.0, 200.0),
                                egui::Sense::click_and_drag(),
                            );
                            page = rect;
                            gesture = drag.interact(
                                ui,
                                PageView::new(rect, egui::vec2(200.0, 100.0), Orientation::Right),
                                &[super::super::pdf::NoteHit {
                                    index: 3,
                                    draggable: true,
                                    bounds: [(20, 30), (40, 50)],
                                }],
                            );
                        });
                    });
                },
            );
            (page, gesture.take())
        };
        let (page, _) = frame(vec![]);
        let button = |pos, pressed| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        let start = page.min + egui::vec2(55.0, 25.0);
        let end = page.min + egui::vec2(115.0, 55.0);
        frame(vec![egui::Event::PointerMoved(start)]);
        frame(vec![button(start, true)]);
        assert!(frame(vec![egui::Event::PointerMoved(end)]).1.is_none());
        let (_, completed) = frame(vec![button(end, false)]);
        assert!(
            matches!(
                completed,
                Some(PageGesture::DragNote {
                    index: 3,
                    from: (20, 50),
                    to: (50, 29..=30),
                })
            ),
            "{completed:?}"
        );
        frame(vec![egui::Event::PointerMoved(start)]);
        frame(vec![button(start, true)]);
        let (_, clicked) = frame(vec![button(start, false)]);
        assert!(matches!(clicked, Some(PageGesture::OpenNote(3, _))));
    }
}
