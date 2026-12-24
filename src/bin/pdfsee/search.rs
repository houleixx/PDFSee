use super::localization::tr;
use super::{
    ocr,
    pdf::{Document, SearchRect},
    workspace,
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

    pub fn show_floating(
        &mut self,
        context: &egui::Context,
        document: &Document<'_>,
        cache: &ocr::Cache,
        page: u16,
        enabled: bool,
    ) -> Option<u16> {
        if enabled && context.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape))
        {
            *self = Self::default();
            return None;
        }
        // An Area leaves the page viewport (and therefore fit zoom) unchanged.
        let viewport = context.available_rect();
        let palette = workspace::Palette::new(context);
        let width = (viewport.width() - 24.).clamp(142., 502.);
        egui::Area::new(egui::Id::new("document-search"))
            .order(egui::Order::Middle)
            .pivot(egui::Align2::RIGHT_TOP)
            .fixed_pos(viewport.right_top() + egui::vec2(-12., 8.))
            .default_size(egui::vec2(width, 46.))
            .constrain_to(viewport)
            .show(context, |ui| {
                palette
                    .frame(palette.paper, 10, 8)
                    .stroke(egui::Stroke::new(1., palette.rule))
                    .corner_radius(10)
                    .shadow(egui::Shadow {
                        offset: [0, 3],
                        blur: 12,
                        spread: 0,
                        color: egui::Color32::from_black_alpha(35),
                    })
                    .show(ui, |ui| {
                        ui.set_width(width - 22.);
                        ui.add_enabled_ui(enabled, |ui| self.show(ui, document, cache, page))
                            .inner
                    })
                    .inner
            })
            .inner
    }

    fn show(
        &mut self,
        ui: &mut egui::Ui,
        document: &Document<'_>,
        cache: &ocr::Cache,
        page: u16,
    ) -> Option<u16> {
        let mut destination = None;
        let palette = workspace::Palette::new(ui.ctx());
        ui.spacing_mut().item_spacing.x = 6.;
        let available = ui.available_width();
        let stacked = available < 280.;
        let inline_status = available >= 440.;
        let width = if stacked {
            available - 62.
        } else if inline_status {
            (available - 282.).min(320.)
        } else {
            available - 170.
        };
        let count = document.page_count();
        ui.horizontal_wrapped(|ui| {
            let field = ui
                .allocate_ui_with_layout(
                    egui::vec2(width, 28.),
                    egui::Layout::top_down(egui::Align::Min),
                    |ui| {
                        workspace::form_text(
                            ui,
                            &mut self.input,
                            tr("Find in PDF", "在 PDF 中查找"),
                        )
                    },
                )
                .inner;
            if std::mem::take(&mut self.focus) {
                field.request_focus();
            }
            let enter = field.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            let submit = ui
                .add_enabled(
                    !self.input.trim().is_empty(),
                    workspace::outline_button(tr("Find", "查找"), &palette, egui::vec2(56., 28.)),
                )
                .clicked();
            if submit || enter || (field.changed() && self.input.trim().is_empty()) {
                self.start();
            }
            if stacked {
                ui.end_row();
            }
            let scan_in_progress = !self.query.is_empty() && self.next_page < count;
            if scan_in_progress {
                let was_empty = self.matches.is_empty();
                self.scan(document, cache);
                if was_empty {
                    if let Some(&first) = self.matches.first() {
                        self.select(first, 0);
                        destination = Some(first);
                    }
                }
                ui.ctx().request_repaint();
            }
            for (previous, icon, label) in [
                (
                    true,
                    workspace::toolbar_icon!("chevron-up").as_slice(),
                    tr("Previous match", "上一处匹配"),
                ),
                (
                    false,
                    workspace::toolbar_icon!("chevron-down").as_slice(),
                    tr("Next match", "下一处匹配"),
                ),
            ] {
                if ui
                    .add_enabled_ui(!self.matches.is_empty(), |ui| {
                        workspace::control(ui, icon, label)
                    })
                    .inner
                    .clicked()
                {
                    self.update_highlights(document, cache, page);
                    destination = self.navigate(page, previous);
                }
            }
            if inline_status {
                self.show_status(ui, count, &palette);
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if workspace::control(
                    ui,
                    workspace::toolbar_icon!("close"),
                    tr("Close search", "关闭查找"),
                )
                .clicked()
                {
                    *self = Self::default();
                    destination = None;
                }
            });
        });
        if !inline_status {
            self.show_status(ui, count, &palette);
        }
        if let Some(error) = &self.error {
            ui.colored_label(ui.visuals().error_fg_color, error);
        }
        destination
    }

    fn show_status(&self, ui: &mut egui::Ui, count: u16, palette: &workspace::Palette) {
        if self.query.is_empty() || self.error.is_some() {
            return;
        }
        ui.label(
            egui::RichText::new(self.status(count))
                .size(12.)
                .color(palette.secondary_label),
        );
    }

    fn status(&self, count: u16) -> String {
        if self.next_page < count {
            return format!("{} {}/{count}", tr("Searching", "查找中"), self.next_page);
        }
        match self.matches.len() {
            0 => tr("No matches", "未找到匹配项").into(),
            n if super::localization::chinese_ui() => format!("{n} 页匹配"),
            1 => "1 matching page".into(),
            n => format!("{n} matching pages"),
        }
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
                egui::Color32::from_rgba_unmultiplied(246, 139, 14, 110)
            } else {
                egui::Color32::from_rgba_unmultiplied(255, 203, 45, 68)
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
    #[ignore = "requires PDFium 7350"]
    fn search_bar_fits_between_expanded_sidebars() {
        let engine = crate::pdf::test_engine();
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("empty.pdf");
        let mut pdf = engine.create_new_pdf().unwrap();
        pdf.pages_mut()
            .create_page_at_end(pdfium_render::prelude::PdfPagePaperSize::a4())
            .unwrap();
        pdf.save_to_file(&path).unwrap();
        let doc = Document::open(engine, &path, None).unwrap();
        let ctx = egui::Context::default();
        crate::localization::install_fonts(&ctx);
        workspace::install_styles(&ctx);
        for width in [120., 275., 280., 300., 440., 700.] {
            let mut search = Search {
                input: "absent".into(),
                ..Default::default()
            };
            search.open();
            search.start();
            let _ = ctx.run(Default::default(), |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    ui.scope(|ui| {
                        ui.set_width(width);
                        search.show(ui, &doc, &ocr::Cache::default(), 0);
                        assert!(
                            ui.min_rect().width() <= width + 1.,
                            "width {width} got {:?}",
                            ui.min_rect()
                        );
                        assert!(search.matches.is_empty());
                        assert_eq!(search.status(1), tr("No matches", "未找到匹配项"));
                    })
                });
            });
        }
    }

    #[test]
    #[ignore = "requires PDFium 7350"]
    fn floating_find_does_not_resize_the_reader_or_capture_escape_after_closing() {
        use pdfium_render::prelude::*;
        let engine = crate::pdf::test_engine();
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("find.pdf");
        let mut pdf = engine.create_new_pdf().unwrap();
        let font = pdf.fonts_mut().helvetica();
        pdf.pages_mut()
            .create_page_at_end(PdfPagePaperSize::a4())
            .unwrap()
            .objects_mut()
            .create_text_object(
                PdfPoints::new(30.),
                PdfPoints::new(760.),
                "Coastal Atlas and Coastal Guide",
                font,
                PdfPoints::new(16.),
            )
            .unwrap();
        pdf.save_to_file(&path).unwrap();
        let doc = Document::open(engine, &path, None).unwrap();
        let hits = doc.search_hits(0, "Coastal").unwrap();
        assert_eq!(hits.len(), 2);
        assert!(hits[0][0][1].0 < hits[1][0][0].0);
        for (width, theme) in [
            (640., egui::Theme::Light),
            (390., egui::Theme::Dark),
            (230., egui::Theme::Light),
        ] {
            let ctx = egui::Context::default();
            crate::localization::install_fonts(&ctx);
            workspace::install_styles(&ctx);
            ctx.set_theme(theme);
            let mut search = Search::default();
            let draw = |search: &mut Search, events| {
                let mut rect = egui::Rect::NOTHING;
                let out = ctx.run(
                    egui::RawInput {
                        screen_rect: Some(egui::Rect::from_min_size(
                            egui::Pos2::ZERO,
                            egui::vec2(width + 160., 580.),
                        )),
                        events,
                        ..Default::default()
                    },
                    |ctx| {
                        egui::TopBottomPanel::top("tools")
                            .exact_height(40.)
                            .show(ctx, |_| {});
                        egui::SidePanel::left("navigation")
                            .exact_width(160.)
                            .show(ctx, |_| {});
                        let before = ctx.available_rect();
                        if search.visible {
                            search.show_floating(ctx, &doc, &ocr::Cache::default(), 0, true);
                        }
                        assert_eq!(ctx.available_rect(), before);
                        rect = egui::CentralPanel::default()
                            .show(ctx, |ui| ui.max_rect())
                            .inner;
                    },
                );
                (rect, out)
            };
            let (initial, _) = draw(&mut search, vec![]);
            search.open();
            draw(&mut search, vec![]);
            search.input = "Coastal".into();
            search.start();
            let (during, _) = draw(&mut search, vec![]);
            assert_eq!(initial, during);
            assert!(search.has_matches());
            let overlay = ctx
                .memory(|m| m.area_rect(egui::Id::new("document-search")))
                .expect("floating search frame");
            assert!(
                initial.expand(1.).contains_rect(overlay),
                "{initial:?} {overlay:?}"
            );
            let (after, _) = draw(
                &mut search,
                vec![egui::Event::Key {
                    key: egui::Key::Escape,
                    physical_key: None,
                    pressed: true,
                    repeat: false,
                    modifiers: egui::Modifiers::NONE,
                }],
            );
            assert_eq!(initial, after);
            assert!(!search.visible && !search.has_matches());
        }
    }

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
