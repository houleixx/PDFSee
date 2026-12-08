use super::localization::tr;
use super::page_view::PageView;
use super::pdf::SearchRect;
use eframe::egui;

const SWATCH_CENTER_X: f32 = 12.0;
const STORAGE_KEY: &str = "pdfsee.highlight_color";

pub(super) fn show_system_cursor(
    ui: &egui::Ui,
    response: &egui::Response,
    cursor: egui::CursorIcon,
) {
    let drag_is_inside = response.dragged()
        && response
            .interact_pointer_pos()
            .is_some_and(|position| response.interact_rect.contains(position));
    if response.hovered() || drag_is_inside {
        ui.ctx().set_cursor_icon(cursor);
    }
}

pub(super) fn pad_text_rectangles(rectangles: &mut [SearchRect], page_height: i32) {
    for [(_, y1), (_, y2)] in rectangles {
        let (top, bottom) = ((*y1).min(*y2), (*y1).max(*y2));
        let padding = ((bottom - top) as f32 * 0.08).round() as i32;
        *y1 = (top - padding).clamp(0, page_height);
        *y2 = (bottom + padding).clamp(0, page_height);
    }
}

// PDFium may split a visual line into several rectangles when punctuation uses
// a different font or sits lower than the surrounding glyphs.
pub(super) fn join_line_rectangles(rectangles: &[SearchRect]) -> Vec<SearchRect> {
    let mut lines: Vec<SearchRect> = Vec::with_capacity(rectangles.len());
    for &[(x1, y1), (x2, y2)] in rectangles {
        let (left, right) = (x1.min(x2), x1.max(x2));
        let (top, bottom) = (y1.min(y2), y1.max(y2));
        if let Some([(line_left, line_top), (line_right, line_bottom)]) = lines.last_mut() {
            let min_height = (bottom - top).min(*line_bottom - *line_top);
            let max_height = (bottom - top).max(*line_bottom - *line_top);
            let overlap = bottom.min(*line_bottom) - top.max(*line_top);
            let gap = left.max(*line_left) - right.min(*line_right);
            if min_height > 0 && overlap >= (min_height + 1) / 2 && gap <= max_height / 2 {
                *line_left = (*line_left).min(left);
                *line_top = (*line_top).min(top);
                *line_right = (*line_right).max(right);
                *line_bottom = (*line_bottom).max(bottom);
                continue;
            }
        }
        lines.push([(left, top), (right, bottom)]);
    }
    lines
}

pub(super) fn paint_outline(ui: &egui::Ui, view: PageView, rectangles: &[SearchRect]) {
    let painter = ui
        .painter()
        .with_clip_rect(view.rect.intersect(ui.clip_rect()));
    for [first, last] in join_line_rectangles(rectangles) {
        let bounds =
            egui::Rect::from_two_pos(view.position_of(first), view.position_of(last)).expand(1.0);
        for (width, color) in [
            (3.0, egui::Color32::from_rgb(240, 240, 244)),
            (1.5, egui::Color32::from_rgb(0, 96, 223)),
        ] {
            painter.rect_stroke(
                bounds,
                1,
                egui::Stroke::new(width, color),
                egui::StrokeKind::Middle,
            );
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Color {
    #[default]
    Yellow,
    Green,
    Blue,
    Pink,
    Purple,
}

impl Color {
    const ALL: [Self; 5] = [
        Self::Yellow,
        Self::Green,
        Self::Blue,
        Self::Pink,
        Self::Purple,
    ];

    fn key(self) -> &'static str {
        match self {
            Self::Yellow => "yellow",
            Self::Green => "green",
            Self::Blue => "blue",
            Self::Pink => "pink",
            Self::Purple => "purple",
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Yellow => tr("Yellow", "黄色"),
            Self::Green => tr("Green", "绿色"),
            Self::Blue => tr("Blue", "蓝色"),
            Self::Pink => tr("Pink", "粉色"),
            Self::Purple => tr("Purple", "紫色"),
        }
    }

    pub fn rgb(self) -> [u8; 3] {
        match self {
            Self::Yellow => [255, 255, 152],
            Self::Green => [145, 255, 160],
            Self::Blue => [157, 215, 255],
            Self::Pink => [255, 183, 213],
            Self::Purple => [213, 184, 255],
        }
    }

    pub fn load(storage: Option<&dyn eframe::Storage>) -> Self {
        storage
            .and_then(|storage| storage.get_string(STORAGE_KEY))
            .and_then(|key| Self::ALL.into_iter().find(|color| color.key() == key))
            .unwrap_or_default()
    }

    pub fn save(self, storage: &mut dyn eframe::Storage) {
        storage.set_string(STORAGE_KEY, self.key().into());
    }

    pub fn menu(ui: &mut egui::Ui, label: &str, selected: Option<Self>) -> Option<Self> {
        ui.menu_button(label, |ui| Self::options(ui, selected))
            .inner
            .flatten()
    }

    pub fn swatch_button(ui: &mut egui::Ui, selected: Option<Self>) -> bool {
        use super::workspace;
        let palette = workspace::Palette::new(ui.ctx());
        let (rect, response) = ui.allocate_exact_size(egui::vec2(43.0, 27.0), egui::Sense::click());
        if response.hovered() || response.has_focus() {
            ui.painter().rect_filled(rect, 4.0, palette.rail_hover);
        }
        let [r, g, b] = selected.map_or([124, 124, 124], Self::rgb);
        ui.painter().circle(
            egui::pos2(rect.left() + SWATCH_CENTER_X, rect.center().y),
            7.0,
            egui::Color32::from_rgb(r, g, b),
            egui::Stroke::new(0.5, palette.secondary_label),
        );
        let arrow = workspace::texture(ui.ctx(), workspace::toolbar_icon!("chevron-down"));
        ui.painter().image(
            arrow.id(),
            egui::Rect::from_center_size(
                egui::pos2(rect.left() + 31.0, rect.center().y),
                egui::Vec2::splat(12.0),
            ),
            egui::Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1.0, 1.0)),
            palette.label,
        );
        let label = tr("Highlight color", "高亮颜色");
        response.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, label));
        response.on_hover_text(label).clicked()
    }

    pub(super) fn options(ui: &mut egui::Ui, selected: Option<Self>) -> Option<Self> {
        let palette = super::workspace::Palette::new(ui.ctx());
        let mut choice = None;
        ui.spacing_mut().item_spacing.y = 1.0;
        for color in Self::ALL {
            let label = color.label();
            let (rect, response) =
                ui.allocate_exact_size(egui::vec2(85.0, 23.0), egui::Sense::click());
            let active = selected == Some(color);
            let highlighted = response.hovered() || response.has_focus();
            let ink = if highlighted {
                ui.painter()
                    .rect_filled(rect, 4.0, egui::Color32::from_rgb(0, 102, 204));
                egui::Color32::WHITE
            } else {
                palette.label
            };
            let y = rect.center().y;
            let left = rect.left();
            if active {
                ui.painter().add(egui::Shape::line(
                    vec![
                        egui::pos2(rect.right() - 14.0, y),
                        egui::pos2(rect.right() - 11.0, y + 3.0),
                        egui::pos2(rect.right() - 6.0, y - 4.0),
                    ],
                    egui::Stroke::new(1.3, ink),
                ));
            }
            let [r, g, b] = color.rgb();
            ui.painter().circle(
                egui::pos2(left + SWATCH_CENTER_X, y),
                7.0,
                egui::Color32::from_rgb(r, g, b),
                egui::Stroke::new(0.5, palette.secondary_label),
            );
            ui.painter().text(
                egui::pos2(left + 25.0, y),
                egui::Align2::LEFT_CENTER,
                label,
                egui::FontId::proportional(13.0),
                ink,
            );
            response.widget_info(|| {
                egui::WidgetInfo::selected(egui::WidgetType::SelectableLabel, true, active, label)
            });
            if response.clicked() {
                choice = Some(color);
                ui.close_menu();
            }
        }
        choice
    }
}

pub fn recolor(
    engine: &pdfium_render::prelude::Pdfium,
    snapshot: &[u8],
    password: Option<&str>,
    page: u16,
    annotation: usize,
    color: Color,
) -> Result<Vec<u8>, String> {
    let annotation = i32::try_from(annotation).map_err(|_| "Invalid annotation index.")?;
    let staged = super::pdf_snapshot::OpenPdf::load(engine, snapshot, password)?;
    let bindings = staged.bindings;
    // SAFETY: The staged document is live. Each non-null child handle stays open
    // while it is used and is closed before its parent.
    let updated = unsafe {
        let page = bindings.FPDF_LoadPage(staged.handle, i32::from(page));
        if page.is_null() {
            return Err("Could not open the page to recolor its highlight.".into());
        }
        let annotation = bindings.FPDFPage_GetAnnot(page, annotation);
        let updated = if annotation.is_null() {
            false
        } else {
            // Values from PDFium's public fpdf_annot.h.
            const HIGHLIGHT: i32 = 9;
            const NORMAL_APPEARANCE: i32 = 0;
            const STROKE_COLOR: u32 = 0;
            let mut opacity = 1.0;
            if !bindings.is_true(bindings.FPDFAnnot_GetNumberValue(annotation, "CA", &mut opacity))
            {
                opacity = 1.0;
            }
            let [r, g, b] = color.rgb().map(u32::from);
            let updated = bindings.FPDFAnnot_GetSubtype(annotation) == HIGHLIGHT
                // PDFium won't change the color while the old appearance stream
                // controls rendering. Clearing it leaves the original quad points.
                && bindings.is_true(bindings.FPDFAnnot_SetAP(
                    annotation, NORMAL_APPEARANCE, std::ptr::null(),
                ))
                && bindings.is_true(bindings.FPDFAnnot_SetColor(
                    annotation, STROKE_COLOR, r, g, b, (opacity.clamp(0.0, 1.0) * 255.0).round() as u32,
                ));
            bindings.FPDFPage_CloseAnnot(annotation);
            updated
        };
        bindings.FPDF_ClosePage(page);
        updated
    };
    if !updated {
        return Err("Could not recolor this highlight.".into());
    }

    staged.save()
}

#[cfg(test)]
mod tests {
    use super::{egui, join_line_rectangles, show_system_cursor};

    #[test]
    fn hovering_in_highlight_mode_uses_system_cursors() {
        let context = egui::Context::default();
        let frame = |position, cursor| {
            context.run(
                egui::RawInput {
                    events: vec![egui::Event::PointerMoved(position)],
                    ..Default::default()
                },
                |context| {
                    egui::CentralPanel::default().show(context, |ui| {
                        let (_, response) = ui.allocate_exact_size(
                            egui::vec2(100.0, 100.0),
                            egui::Sense::click_and_drag(),
                        );
                        show_system_cursor(ui, &response, cursor);
                    });
                },
            )
        };
        let _ = frame(egui::pos2(150.0, 150.0), egui::CursorIcon::Text);
        let hovered = frame(egui::pos2(40.0, 40.0), egui::CursorIcon::Text);
        assert_eq!(hovered.platform_output.cursor_icon, egui::CursorIcon::Text);
        let hovered = frame(egui::pos2(40.0, 40.0), egui::CursorIcon::Crosshair);
        assert_eq!(
            hovered.platform_output.cursor_icon,
            egui::CursorIcon::Crosshair
        );
        let outside = frame(egui::pos2(150.0, 150.0), egui::CursorIcon::Crosshair);
        assert_eq!(
            outside.platform_output.cursor_icon,
            egui::CursorIcon::Default
        );
    }

    #[test]
    fn joins_punctuation_without_bridging_columns_or_lines() {
        assert_eq!(
            join_line_rectangles(&[
                [(10, 10), (30, 30)],
                [(34, 23), (38, 29)],
                [(42, 11), (65, 31)],
                [(100, 10), (125, 30)],
                [(10, 34), (35, 54)],
            ]),
            [
                [(10, 10), (65, 31)],
                [(100, 10), (125, 30)],
                [(10, 34), (35, 54)],
            ]
        );
    }
    #[test]
    fn text_padding_preserves_width_and_stays_inside_the_page() {
        let mut rectangles = [
            [(10, 20), (60, 45)],
            [(70, 2), (20, 27)],
            [(10, 75), (60, 100)],
        ];
        super::pad_text_rectangles(&mut rectangles, 100);
        assert_eq!(
            rectangles,
            [
                [(10, 18), (60, 47)],
                [(70, 0), (20, 29)],
                [(10, 73), (60, 100)]
            ],
        );
    }
}
