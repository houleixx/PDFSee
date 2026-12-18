use super::{highlight, localization::tr};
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

pub fn show(
    dialog: &mut Dialog,
    context: &egui::Context,
    annotations: &[Annotation],
    open: &mut bool,
) -> Option<EditAction> {
    if let Dialog::DeletePage(page) = *dialog {
        let card = super::workspace::dialog_card(context, "delete-pdf-page").show(context, |ui| {
            ui.set_width(350.0);
            super::workspace::dialog_heading(
                ui,
                &format!("{} {}", tr("Delete page", "删除页面"), page + 1),
            );
            ui.label(tr(
                "Delete this page from the document?",
                "要从当前文档中删除这一页吗？",
            ));
            ui.add_space(12.0);
            ui.horizontal(|ui| {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let delete = super::workspace::form_button(
                        ui,
                        tr("Delete page", "删除页面"),
                        108.0,
                        true,
                    );
                    let cancel =
                        super::workspace::form_button(ui, tr("Cancel", "取消"), 72.0, true);
                    (delete, cancel)
                })
                .inner
            })
            .inner
        });
        let (delete, cancel) = card.inner;
        *open = !cancel && !super::workspace::dialog_escape(&card);
        return (delete && *open).then_some(EditAction::DeletePage(page));
    }
    let mut action = None;
    let (title, anchor, width, previous_bounds) = match dialog {
        Dialog::Note { marker, bounds, .. } => (
            tr("Note", "便签").to_owned(),
            Some(marker.min),
            272.0,
            *bounds,
        ),
        Dialog::Highlight { anchor, bounds, .. } => (
            tr("Highlight", "高亮").to_owned(),
            Some(*anchor),
            82.0,
            *bounds,
        ),
        Dialog::Annotations { .. } => (
            tr("Page annotations", "页面批注").to_owned(),
            None,
            0.0,
            None,
        ),
        Dialog::DeletePage(_) => unreachable!(),
    };
    if anchor.is_some() {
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
    let mut window = egui::Window::new(title.clone()).collapsible(false);
    if let Some(anchor) = anchor {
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
        window = window
            .current_pos(position)
            .default_width(width)
            .resizable(false)
            .title_bar(false);
    }
    let mut content_bounds = None;
    let mut content = |ui: &mut egui::Ui| {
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
            Dialog::Annotations { selected, text } => {
                if annotations.is_empty() {
                    ui.label(tr(
                        "No notes or highlights on this page",
                        "此页没有便签或高亮",
                    ));
                }
                egui::ScrollArea::vertical()
                    .max_height(200.0)
                    .show(ui, |ui| {
                        for annotation in annotations {
                            let label = match &annotation.note {
                                Some(note) => note
                                    .lines()
                                    .next()
                                    .filter(|line| !line.is_empty())
                                    .unwrap_or("Note"),
                                None => tr("Highlight", "高亮"),
                            };
                            if ui
                                .selectable_label(*selected == Some(annotation.index), label)
                                .clicked()
                            {
                                *selected = Some(annotation.index);
                                *text = annotation.note.clone().unwrap_or_default();
                            }
                        }
                    });
                if let Some(annotation) = annotations
                    .iter()
                    .find(|annotation| Some(annotation.index) == *selected)
                {
                    if !annotation.editable {
                        if let Some(note) = &annotation.note {
                            ui.add(egui::Label::new(note).selectable(true));
                        }
                        ui.label(tr("Read-only annotation", "只读批注"));
                        return;
                    }
                    if annotation.note.is_some() {
                        ui.add(
                            egui::TextEdit::multiline(text).hint_text(tr("Note text", "便签内容")),
                        );
                        if ui
                            .add_enabled(
                                !text.trim().is_empty(),
                                egui::Button::new(tr("Update note", "保存便签")),
                            )
                            .clicked()
                        {
                            action = Some(EditAction::UpdateNote(
                                annotation.index,
                                text.trim().to_owned(),
                            ));
                        }
                        if ui.button(tr("Move note…", "移动便签…")).clicked() {
                            action = Some(EditAction::MoveNote(annotation.index));
                        }
                    } else if let Some(color) = highlight::Color::menu(
                        ui,
                        tr("Change highlight color", "更改高亮颜色"),
                        None,
                    ) {
                        action = Some(EditAction::RecolorHighlight(annotation.index, color));
                    }
                    if ui.button(tr("Remove annotation", "删除批注")).clicked() {
                        action = Some(EditAction::RemoveAnnotation(annotation.index));
                    }
                }
            }
            Dialog::DeletePage(_) => unreachable!(),
        }
        if anchor.is_some() {
            content_bounds = Some(ui.min_rect().expand(8.0));
        }
    };
    if anchor.is_none() {
        let card = super::workspace::dialog_card(context, "page-annotations").show(context, |ui| {
            super::workspace::dialog_heading(ui, &title);
            content(ui);
            ui.button(tr("Close", "关闭")).clicked()
        });
        *open = !card.inner && !super::workspace::dialog_escape(&card);
        return action;
    }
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
    let (rect, response) = ui.allocate_exact_size(egui::vec2(27.0, 24.0), egui::Sense::click());
    let visuals = ui.style().interact(&response);
    if response.hovered() || response.has_focus() {
        ui.painter().rect_filled(rect, 4.0, visuals.weak_bg_fill);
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
    MoveNote(usize),
    RecolorHighlight(usize, highlight::Color),
    RemoveAnnotation(usize),
    DeletePage(u16),
}

impl EditAction {
    pub fn as_edit(&self) -> Option<Edit<'_>> {
        Some(match self {
            Self::AddNote(point, text) => Edit::AddNote {
                point: *point,
                text,
            },
            Self::UpdateNote(index, text) => Edit::UpdateNote {
                index: *index,
                text,
            },
            Self::MoveNote(_) => return None,
            Self::RecolorHighlight(index, color) => Edit::RecolorHighlight {
                index: *index,
                color: *color,
            },
            Self::RemoveAnnotation(index) => Edit::RemoveAnnotation { index: *index },
            Self::DeletePage(page) => Edit::DeletePage(*page),
        })
    }
}

#[derive(Clone, Copy)]
pub enum PageTool {
    AddText,
    AddNote,
    MoveNote(usize),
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
    MoveNote {
        index: usize,
        point: (i32, i32),
    },
    HighlightArea(super::pdf::SearchRect, highlight::Color),
    HighlightText(Vec<super::pdf::SearchRect>, highlight::Color, egui::Pos2),
    Error(String),
    DragNote {
        index: usize,
        from: (i32, i32),
        to: (i32, i32),
    },
}

impl PageTool {
    pub fn sense(self) -> egui::Sense {
        match self {
            Self::HighlightArea { .. } => egui::Sense::drag(),
            Self::HighlightText { .. } => egui::Sense::click_and_drag(),
            _ => egui::Sense::click(),
        }
    }

    pub fn instruction(self) -> Option<&'static str> {
        match self {
            Self::AddText | Self::AddNote | Self::HighlightText { .. } => None,
            Self::MoveNote(_) => Some(tr(
                "Click the new location for the note",
                "点击便签的新位置",
            )),
            Self::HighlightArea { .. } => Some(tr(
                "Drag across the area to highlight",
                "在页面上拖动以高亮区域",
            )),
        }
    }

    pub fn gesture(
        &mut self,
        ui: &egui::Ui,
        response: egui::Response,
        view: super::page_view::PageView,
        select: impl FnOnce(super::pdf::SearchRect) -> Result<Option<super::pdf::TextSelection>, String>,
    ) -> Option<PageGesture> {
        let response = if matches!(self, Self::AddNote | Self::MoveNote(_)) {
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
            Self::MoveNote(index) if response.clicked() => Some(PageGesture::MoveNote {
                index: *index,
                point: view.pixel_at(position),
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
    fn backdrop_preserves_note_drafts_and_delete_confirmation() {
        let annotations = [Annotation {
            index: 0,
            note: Some("Original".into()),
            editable: true,
        }];
        for mut dialog in [
            Dialog::Annotations {
                selected: Some(0),
                text: "Draft".into(),
            },
            Dialog::DeletePage(0),
        ] {
            let mut open = true;
            crate::workspace::assert_modal_dismissal(|ctx| {
                assert!(show(&mut dialog, ctx, &annotations, &mut open).is_none());
                if let Dialog::Annotations { text, .. } = &dialog {
                    assert_eq!(text, "Draft");
                }
                open
            });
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
            show(&mut dialog, context, &[], &mut open);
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
