use super::localization::tr;
use super::{
    ocr,
    pdf::{Document, SearchRect},
};
use eframe::egui;

#[derive(Default)]
pub struct Search {
    pub visible: bool,
    focus: bool,
    input: String,
    query: String,
    next_page: u16,
    matches: Vec<u16>,
    highlighted_page: Option<u16>,
    hits: Vec<Vec<SearchRect>>,
    current: Option<(u16, usize)>,
    scroll_to_match: bool,
    error: Option<String>,
}

impl Search {
    pub fn open(&mut self) {
        self.visible = true;
        self.focus = true;
    }

    pub fn show(
        &mut self,
        ui: &mut egui::Ui,
        document: &Document<'_>,
        cache: &ocr::Cache,
        page: u16,
    ) -> Option<u16> {
        let mut destination = None;
        ui.horizontal_wrapped(|ui| {
            let field = ui.add(egui::TextEdit::singleline(&mut self.input).hint_text(
                crate::workspace::field_hint(ui, tr("Find in PDF", "在 PDF 中查找")),
            ));
            if std::mem::take(&mut self.focus) {
                field.request_focus();
            }
            let submit = ui.button(tr("Find", "查找")).clicked()
                || (field.lost_focus() && ui.input(|input| input.key_pressed(egui::Key::Enter)));
            if submit {
                self.start();
            }
            let scan_in_progress = !self.query.is_empty() && self.next_page < document.page_count();
            if scan_in_progress {
                let was_empty = self.matches.is_empty();
                self.scan(document, cache);
                if was_empty {
                    if let Some(&first) = self.matches.first() {
                        self.select(first, 0);
                        destination = Some(first);
                    }
                }
                ui.label(format!(
                    "Searching {}/{}",
                    self.next_page,
                    document.page_count()
                ));
                ui.ctx().request_repaint();
            } else if !self.query.is_empty() {
                ui.label(format!("{} matching pages", self.matches.len()));
            }
            if ui
                .add_enabled(
                    !self.matches.is_empty(),
                    egui::Button::new(tr("Previous match", "上一处匹配")),
                )
                .clicked()
            {
                self.update_highlights(document, cache, page);
                destination = self.navigate(page, true);
            }
            if ui
                .add_enabled(
                    !self.matches.is_empty(),
                    egui::Button::new(tr("Next match", "下一处匹配")),
                )
                .clicked()
            {
                self.update_highlights(document, cache, page);
                destination = self.navigate(page, false);
            }

            if ui.button(tr("Close search", "关闭查找")).clicked() {
                *self = Self::default();
                destination = None;
            }
            if let Some(error) = &self.error {
                ui.colored_label(ui.visuals().error_fg_color, error);
            }
        });
        destination
    }

    fn start(&mut self) {
        self.query = self.input.trim().replace('\0', "");
        self.next_page = 0;
        self.matches.clear();
        self.highlighted_page = None;
        self.hits.clear();
        self.current = None;
        self.scroll_to_match = false;
        self.error = None;
    }

    fn scan(&mut self, document: &Document<'_>, cache: &ocr::Cache) {
        let end = self.next_page.saturating_add(12).min(document.page_count());
        while self.next_page < end {
            let page = self.next_page;
            self.next_page += 1;
            let matched = if let Some(text) = cache.text(page) {
                Ok(!text.find(&self.query).is_empty())
            } else {
                document.page_contains(page, &self.query)
            };
            match matched {
                Ok(true) => {
                    self.matches.push(page);
                    if self.highlighted_page == Some(page) {
                        self.highlighted_page = None;
                    }
                }
                Ok(false) => {}
                Err(error) => {
                    self.error = Some(format!("Could not search page {}: {error}", page + 1));
                    self.next_page = document.page_count();
                    return;
                }
            }
        }
    }

    pub fn recognition_added(&mut self, page: u16, text: &ocr::TextPage) {
        if page >= self.next_page || self.query.is_empty() {
            return;
        }
        if let Err(index) = self.matches.binary_search(&page) {
            if !text.find(&self.query).is_empty() {
                self.matches.insert(index, page);
                self.highlighted_page = None;
            }
        }
    }

    pub fn has_matches(&self) -> bool {
        self.visible && !self.matches.is_empty()
    }

    fn select(&mut self, page: u16, hit: usize) {
        self.current = Some((page, hit));
        self.scroll_to_match = true;
    }

    fn current_hit(&self, page: u16) -> Option<usize> {
        let (selected_page, index) = self.current?;
        let last = self.hits.len().checked_sub(1)?;
        (selected_page == page).then_some(index.min(last))
    }

    pub fn navigate(&mut self, page: u16, previous: bool) -> Option<u16> {
        if !self.hits.is_empty() {
            let hit = match self.current_hit(page) {
                Some(index) if previous => index.checked_sub(1),
                Some(index) => (index + 1 < self.hits.len()).then_some(index + 1),
                None if previous => Some(self.hits.len() - 1),
                None => Some(0),
            };
            if let Some(hit) = hit {
                self.select(page, hit);
                return Some(page);
            }
        }
        let destination = if previous {
            let index = self.matches.partition_point(|&matched| matched < page);
            index
                .checked_sub(1)
                .map(|index| self.matches[index])
                .or_else(|| self.matches.last().copied())
        } else {
            let index = self.matches.partition_point(|&matched| matched <= page);
            self.matches
                .get(index)
                .or_else(|| self.matches.first())
                .copied()
        }?;
        self.select(destination, if previous { usize::MAX } else { 0 });
        Some(destination)
    }

    pub fn update_highlights(&mut self, document: &Document<'_>, cache: &ocr::Cache, page: u16) {
        if self.highlighted_page == Some(page) || !self.visible {
            return;
        }
        self.highlighted_page = Some(page);
        self.hits.clear();
        if self.matches.binary_search(&page).is_ok() {
            if let Some(text) = cache.text(page) {
                self.hits = text.find(&self.query);
                return;
            }
            match document.search_hits(page, &self.query) {
                Ok(hits) => self.hits = hits,
                Err(error) => {
                    self.error = Some(format!("Could not highlight page {}: {error}", page + 1))
                }
            }
        }
    }

    pub fn paint(&mut self, ui: &egui::Ui, view: super::page_view::PageView, page: u16) {
        if self.highlighted_page != Some(page) {
            return;
        }
        let active = self.current_hit(page);
        for (index, hit) in self.hits.iter().enumerate() {
            let color = if active == Some(index) {
                egui::Color32::from_rgba_unmultiplied(255, 133, 0, 175)
            } else {
                egui::Color32::from_rgba_unmultiplied(255, 186, 39, 100)
            };
            super::selection::paint_rectangles(ui, view, hit, color);
        }
        if std::mem::take(&mut self.scroll_to_match) {
            if let Some(hit) = active.and_then(|index| self.hits.get(index)) {
                let bounds = hit.iter().fold(egui::Rect::NOTHING, |bounds, &[a, b]| {
                    bounds.union(egui::Rect::from_two_pos(
                        view.position_of(a),
                        view.position_of(b),
                    ))
                });
                ui.scroll_to_rect(bounds, Some(egui::Align::Center));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn match_navigation_visits_occurrences_before_wrapping_to_another_page() {
        let hit = vec![[(1, 2), (3, 4)]];
        let mut search = Search {
            visible: true,
            matches: vec![0, 3],
            hits: vec![hit.clone(), hit.clone(), hit.clone()],
            ..Default::default()
        };
        search.select(0, 0);
        assert_eq!(search.navigate(0, false), Some(0));
        assert_eq!(search.current_hit(0), Some(1));
        assert_eq!(search.navigate(0, false), Some(0));
        assert_eq!(search.current_hit(0), Some(2));
        assert_eq!(search.navigate(0, false), Some(3));

        search.hits = vec![hit.clone(), hit.clone()];
        assert_eq!(search.current_hit(3), Some(0));
        assert_eq!(search.navigate(3, true), Some(0));
        search.hits = vec![hit.clone(), hit.clone(), hit];
        assert_eq!(search.current_hit(0), Some(2));
        assert_eq!(search.navigate(0, true), Some(0));
        assert_eq!(search.current_hit(0), Some(1));
    }
}
