use super::localization::tr;
use super::page_view::PageView;
use super::pdf::{SearchRect, TextSelection};
use eframe::egui;

#[derive(Default)]
pub struct Selection {
    pub enabled: bool,
    anchor: Option<(i32, i32)>,
    endpoint: Option<(i32, i32)>,
    selected: Option<TextSelection>,
    error: Option<String>,
}

impl Selection {
    pub fn rectangles(&self) -> &[SearchRect] {
        self.selected
            .as_ref()
            .map_or(&[], |selection| &selection.rectangles)
    }

    pub fn clear(&mut self) {
        *self = Self {
            enabled: self.enabled,
            ..Self::default()
        };
    }

    pub fn interact(
        &mut self,
        ui: &egui::Ui,
        response: &egui::Response,
        view: PageView,
        select: impl FnOnce(SearchRect) -> Result<Option<TextSelection>, String>,
    ) {
        if !self.enabled {
            return;
        }
        if response.clicked() {
            response.request_focus();
            self.clear();
        }
        if response.drag_started_by(egui::PointerButton::Primary) {
            response.request_focus();
            self.clear();
            self.anchor = ui
                .input(|input| input.pointer.press_origin())
                .map(|point| view.pixel_at(point));
        }
        if response.dragged_by(egui::PointerButton::Primary)
            || response.drag_stopped_by(egui::PointerButton::Primary)
        {
            if let (Some(anchor), Some(point)) = (self.anchor, response.interact_pointer_pos()) {
                let endpoint = view.pixel_at(point);
                if self.endpoint != Some(endpoint) {
                    self.endpoint = Some(endpoint);
                    match select([anchor, endpoint]) {
                        Ok(Some(selected)) => self.selected = Some(selected),
                        Ok(None) => {}
                        Err(error) => self.error = Some(error),
                    }
                }
            }
        }
        if let Some(selected) = &self.selected {
            paint_rectangles(
                ui,
                view,
                &selected.rectangles,
                egui::Color32::from_rgba_unmultiplied(38, 132, 255, 102),
            );
            if response.has_focus() && ui.input(|input| input.events.contains(&egui::Event::Copy)) {
                ui.ctx().copy_text(selected.text.clone());
            }
        }
    }

    pub fn show_status(&self, ui: &mut egui::Ui) {
        if !self.enabled {
            return;
        }
        if let Some(error) = &self.error {
            ui.colored_label(ui.visuals().error_fg_color, error);
        } else if let Some(selected) = &self.selected {
            if ui
                .button(tr("Copy selected text", "复制所选文字"))
                .clicked()
            {
                ui.ctx().copy_text(selected.text.clone());
            }
        }
    }
}

pub fn paint_rectangles(
    ui: &egui::Ui,
    view: PageView,
    rectangles: &[SearchRect],
    color: egui::Color32,
) {
    let painter = ui
        .painter()
        .with_clip_rect(view.rect.intersect(ui.clip_rect()));
    for &[first, last] in rectangles {
        painter.rect_filled(
            egui::Rect::from_two_pos(view.position_of(first), view.position_of(last)),
            0.0,
            color,
        );
    }
}
