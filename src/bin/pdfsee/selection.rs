use super::page_view::PageView;
use super::pdf::{SearchRect, TextSelection};
use eframe::egui;

pub struct Selection {
    pub enabled: bool,
    anchor: Option<(i32, i32)>,
    endpoint: Option<(i32, i32)>,
    selected: Option<TextSelection>,
    error: Option<String>,
}

impl Default for Selection {
    fn default() -> Self {
        Self {
            enabled: true,
            anchor: None,
            endpoint: None,
            selected: None,
            error: None,
        }
    }
}

impl Selection {
    pub fn rectangles(&self) -> &[SearchRect] {
        self.selected
            .as_ref()
            .map_or(&[], |selection| &selection.rectangles)
    }

    pub fn selected_text(&self) -> Option<&str> {
        self.selected
            .as_ref()
            .map(|selection| selection.text.as_str())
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
    ) -> bool {
        if !self.enabled {
            return false;
        }
        let mut changed = false;
        if response.clicked() {
            response.request_focus();
            self.clear();
            changed = true;
        }
        if response.drag_started_by(egui::PointerButton::Primary) {
            response.request_focus();
            self.clear();
            changed = true;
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
                        Ok(Some(selected)) => {
                            self.selected = Some(selected);
                            changed = true;
                        }
                        // Keep the last valid text range while the pointer crosses
                        // whitespace between glyphs or lines.
                        Ok(None) => {}
                        Err(error) => {
                            self.error = Some(error);
                            changed = true;
                        }
                    }
                }
            }
        }
        if let Some(selected) = &self.selected {
            if response.has_focus() && ui.input(|input| input.events.contains(&egui::Event::Copy)) {
                ui.ctx().copy_text(selected.text.clone());
            }
        }
        changed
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
