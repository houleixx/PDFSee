use super::localization::tr;
use super::page_order::PageMove;
use super::page_view::Orientation;
use super::pdf::{Bookmark, Document};
use super::workspace::Palette;
use eframe::egui;
use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
};

pub enum Action {
    Jump(u16),
    Bookmark(u16),
    Move(PageMove),
    Delete(u16),
    ChooseFiles { gap: u16 },
    InsertFiles { gap: u16, paths: Vec<PathBuf> },
}

const LABEL_GAP: f32 = 6.0;
const CARD_PADDING: f32 = 8.0;
const CARD_INSET: f32 = 1.0;
const ROW_PADDING: f32 = CARD_PADDING + CARD_INSET;
const LABEL_HEIGHT: f32 = 11.0;
const ROW_EXTRA: f32 = 2.0 * ROW_PADDING + LABEL_GAP + LABEL_HEIGHT;

fn preview_limits(width: f32) -> egui::Vec2 {
    // Fit the default 160-point sidebar without outgrowing the cached PDFium bitmap.
    egui::vec2(
        (width - 2.0 * ROW_PADDING).clamp(1.0, 156.0),
        (width - 14.0).clamp(96.0, 144.0),
    )
}

#[derive(Default)]
struct ThumbnailLayout {
    // Includes the end offset, so the last row uses the same arithmetic as the others.
    offsets: Vec<f32>,
    limits: egui::Vec2,
    orientation: Orientation,
    gap: f32,
    scroll_y: f32,
}

impl ThumbnailLayout {
    fn update(
        &mut self,
        pages: &[egui::Vec2],
        width: f32,
        orientation: Orientation,
        gap: f32,
    ) -> Option<f32> {
        let limits = preview_limits(width.round());
        // Page edits invalidate offsets in Navigation::clear_cache, even for same-length reorders.
        if self.offsets.len() == pages.len() + 1
            && self.limits == limits
            && self.orientation == orientation
            && self.gap == gap
        {
            return None;
        }
        let anchor = if self.offsets.len() == pages.len() + 1 && !pages.is_empty() {
            let first = self.row_at(self.scroll_y);
            let fraction = (self.scroll_y - self.offsets[first]) / self.stride(first);
            Some((first, fraction))
        } else {
            None
        };
        self.limits = limits;
        self.orientation = orientation;
        self.gap = gap;
        self.offsets.clear();
        self.offsets.reserve(pages.len() + 1);
        let mut y = 0.0;
        self.offsets.push(y);
        for &page in pages {
            let size = orientation.displayed_size(page);
            let height = (limits.x * size.y / size.x).min(limits.y);
            y += height.ceil() + ROW_EXTRA + gap;
            self.offsets.push(y);
        }
        anchor.map(|(first, fraction)| self.offsets[first] + fraction * self.stride(first))
    }

    fn stride(&self, index: usize) -> f32 {
        self.offsets[index + 1] - self.offsets[index]
    }

    fn height(&self, index: usize) -> f32 {
        self.stride(index) - self.gap
    }

    fn row_at(&self, y: f32) -> usize {
        self.offsets[1..]
            .partition_point(|&end| end <= y)
            .min(self.offsets.len() - 2)
    }

    fn visible(&self, top: f32, bottom: f32) -> std::ops::Range<usize> {
        let end = self.offsets[..self.offsets.len() - 1].partition_point(|&start| start < bottom);
        self.row_at(top)..end
    }
}

struct ThumbnailDrag {
    sidebar: egui::Id,
    page: u16,
    texture: Option<egui::TextureHandle>,
    size: egui::Vec2,
    image: egui::Vec2,
    grab_offset: egui::Vec2,
}

struct ThumbnailBounds {
    preview: egui::Rect,
    label_pos: egui::Pos2,
    card: egui::Rect,
}

impl ThumbnailBounds {
    fn new(row: egui::Rect, image: egui::Vec2, digits: egui::Rect) -> Self {
        let limits = preview_limits(row.width().round());
        let scale = (limits.x / image.x).min(limits.y / image.y);
        let size = image * scale;
        let height = size.y + LABEL_GAP + digits.height();
        let card = egui::Rect::from_center_size(
            row.center(),
            egui::vec2(row.width() - 2.0 * CARD_INSET, height + 2.0 * CARD_PADDING),
        );
        let preview = egui::Rect::from_center_size(
            egui::pos2(row.center().x, card.top() + CARD_PADDING + size.y * 0.5),
            size,
        );
        let label_pos = egui::pos2(
            row.center().x - digits.center().x,
            preview.bottom() + LABEL_GAP - digits.top(),
        );
        Self {
            preview,
            label_pos,
            card,
        }
    }
}

fn paint_thumbnail(
    painter: &egui::Painter,
    bounds: ThumbnailBounds,
    label: std::sync::Arc<egui::Galley>,
    ink: egui::Color32,
    texture: Option<&egui::TextureHandle>,
    orientation: Orientation,
    page_shadow: bool,
) {
    if let Some(texture) = texture {
        if page_shadow {
            painter.rect_filled(
                bounds.preview.translate(egui::vec2(0.0, 1.0)).expand(1.0),
                1.0,
                egui::Color32::from_black_alpha(30),
            );
        }
        orientation.paint(painter, bounds.preview, texture.id());
    }
    painter.galley(bounds.label_pos, label, ink);
}

fn paint_drag_preview(
    ui: &egui::Ui,
    sidebar: egui::Id,
    orientation: Orientation,
    palette: &Palette,
) {
    let Some(drag) = egui::DragAndDrop::payload::<ThumbnailDrag>(ui.ctx())
        .filter(|drag| ui.is_enabled() && drag.sidebar == sidebar)
    else {
        return;
    };
    let Some(pointer) = ui.input(|input| input.pointer.hover_pos()) else {
        return;
    };
    if !ui.input(|input| input.pointer.any_down()) {
        return;
    }
    // Paint only. A floating widget here would compete with the row beneath it for the drop.
    let mut painter = ui.ctx().layer_painter(egui::LayerId::new(
        egui::Order::Tooltip,
        sidebar.with("thumbnail-drag-preview"),
    ));
    painter.set_opacity(0.94);
    let row = egui::Rect::from_center_size(pointer - drag.grab_offset, drag.size);
    let label = painter.layout_no_wrap(
        (drag.page + 1).to_string(),
        egui::FontId::proportional(11.0),
        palette.accent,
    );
    let bounds = ThumbnailBounds::new(row, drag.image, label.mesh_bounds);
    painter.rect(
        bounds.card,
        7.0,
        palette.paper,
        egui::Stroke::new(1.0, palette.selected_border),
        egui::StrokeKind::Inside,
    );
    paint_thumbnail(
        &painter,
        bounds,
        label,
        palette.accent,
        drag.texture.as_ref(),
        orientation,
        false,
    );
}

fn can_insert(path: &Path) -> bool {
    super::image_convert::supports(path)
        || path
            .extension()
            .and_then(|extension| extension.to_str())
            .is_some_and(|extension| extension.eq_ignore_ascii_case("pdf"))
}

// A 156 x 144 RGBA thumbnail uses at most 88 KiB.
const THUMBNAIL_LIMIT: usize = 256;

struct CachedThumbnail {
    last_visible: u64,
    texture: Option<egui::TextureHandle>,
    stale: bool,
}

pub struct Navigation {
    pub visible: bool,
    show_bookmarks: bool,
    bookmarks: Option<Vec<Bookmark>>,
    collapsed: BTreeSet<usize>,
    frame: u64,
    thumbnails: BTreeMap<usize, CachedThumbnail>,
    layout: ThumbnailLayout,
    visible_thumbnails: std::ops::Range<usize>,
    selected_thumbnail: Option<u16>,
}

impl Default for Navigation {
    fn default() -> Self {
        Self {
            visible: true,
            show_bookmarks: false,
            bookmarks: None,
            collapsed: BTreeSet::new(),
            frame: 0,
            thumbnails: BTreeMap::new(),
            layout: ThumbnailLayout::default(),
            visible_thumbnails: 0..0,
            selected_thumbnail: None,
        }
    }
}

impl Navigation {
    pub fn clear_cache(&mut self) {
        self.bookmarks = None;
        self.collapsed.clear();
        self.thumbnails.clear();
        self.layout.offsets.clear();
        self.visible_thumbnails = 0..0;
        self.selected_thumbnail = None;
    }

    #[cfg(test)]
    pub(super) fn visible_selection(&self) -> Option<u16> {
        self.selected_thumbnail
            .filter(|&page| self.visible_thumbnails.contains(&usize::from(page)))
    }

    pub fn missing_thumbnails(&self) -> impl Iterator<Item = u16> + '_ {
        self.visible_thumbnails
            .clone()
            .filter(|page| {
                self.visible
                    && !self.show_bookmarks
                    && self.thumbnails.get(page).is_none_or(|entry| entry.stale)
            })
            .map(|page| page as u16)
    }

    pub(super) fn thumbnail(&self, page: usize) -> Option<&egui::TextureHandle> {
        self.thumbnails
            .get(&page)
            .and_then(|entry| entry.texture.as_ref())
    }

    // Keep painting the old image until the worker returns its replacement.
    pub(super) fn refresh_thumbnail(&mut self, page: u16) {
        if let Some(entry) = self.thumbnails.get_mut(&usize::from(page)) {
            entry.stale = true;
        }
    }

    pub fn store_thumbnail(&mut self, page: u16, texture: Option<egui::TextureHandle>) {
        let index = usize::from(page);
        if self.thumbnails.len() >= THUMBNAIL_LIMIT && !self.thumbnails.contains_key(&index) {
            let oldest = self
                .thumbnails
                .iter()
                .filter(|(page, _)| !self.visible_thumbnails.contains(page))
                .min_by_key(|(_, entry)| entry.last_visible)
                .map(|(&page, _)| page);
            if let Some(oldest) = oldest {
                self.thumbnails.remove(&oldest);
            }
        }
        self.thumbnails.insert(
            index,
            CachedThumbnail {
                last_visible: self.frame,
                texture,
                stale: false,
            },
        );
    }

    pub fn show(
        &mut self,
        ui: &mut egui::Ui,
        document: &Document<'_>,
        pages: &[egui::Vec2],
        page: u16,
        orientation: Orientation,
    ) -> Option<Action> {
        super::workspace::segments(
            ui,
            &mut self.show_bookmarks,
            &[(false, tr("Pages", "页面")), (true, tr("Contents", "目录"))],
            egui::vec2(ui.available_width(), 26.),
        );
        ui.add_space(12.0 - ui.spacing().item_spacing.y);
        if self.show_bookmarks {
            self.show_bookmarks(ui, document, page)
                .map(Action::Bookmark)
        } else {
            self.show_thumbnails(ui, pages, page, orientation)
        }
    }

    fn show_bookmarks(
        &mut self,
        ui: &mut egui::Ui,
        document: &Document<'_>,
        page: u16,
    ) -> Option<u16> {
        let bookmarks = self.bookmarks.get_or_insert_with(|| document.bookmarks());
        Self::show_bookmark_list(ui, bookmarks, page, &mut self.collapsed)
    }

    fn show_bookmark_list(
        ui: &mut egui::Ui,
        bookmarks: &[Bookmark],
        page: u16,
        collapsed: &mut BTreeSet<usize>,
    ) -> Option<u16> {
        if bookmarks.is_empty() {
            ui.label(tr("No bookmarks", "没有书签"));
            return None;
        }
        let palette = Palette::new(ui.ctx());
        let mut destination = None;
        egui::ScrollArea::vertical()
            .id_salt("bookmarks")
            .auto_shrink([false, true])
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 3.;
                let mut hidden_below = None;
                for (index, bookmark) in bookmarks.iter().enumerate() {
                    if hidden_below.is_some_and(|depth| bookmark.depth > depth) {
                        continue;
                    }
                    hidden_below = None;
                    let parent = bookmarks
                        .get(index + 1)
                        .is_some_and(|next| next.depth > bookmark.depth);
                    let folded = collapsed.contains(&index);
                    if parent && folded {
                        hidden_below = Some(bookmark.depth);
                    }
                    let (_, rect) = ui.allocate_space(egui::vec2(ui.available_width(), 32.));
                    if !ui.is_rect_visible(rect) {
                        continue;
                    }
                    let selected = bookmark.page == Some(page);
                    let active = parent || bookmark.page.is_some();
                    let id = ui.make_persistent_id(("bookmark", index));
                    let row = ui.interact(
                        rect,
                        id,
                        if active {
                            egui::Sense::click()
                        } else {
                            egui::Sense::hover()
                        },
                    );
                    if active {
                        super::workspace::rail_background(ui, &palette, &row, selected);
                        super::workspace::button_focus(ui, &row, 7);
                    }
                    let painter = ui.painter().with_clip_rect(rect);
                    let muted = if selected {
                        palette.accent
                    } else {
                        palette.secondary_label
                    };
                    let indent =
                        (bookmark.depth.min(8) as f32 * 10.).min((rect.width() - 96.).max(12.));
                    let anchor = rect.left_center() + egui::vec2(13. + indent, 0.);
                    if parent {
                        let points = if folded {
                            [(-2., -4.), (2., 0.), (-2., 4.)]
                        } else {
                            [(-4., -2.), (0., 2.), (4., -2.)]
                        };
                        painter.add(egui::Shape::line(
                            points.map(|(x, y)| anchor + egui::vec2(x, y)).to_vec(),
                            egui::Stroke::new(1.5, muted),
                        ));
                    }
                    let mut end = rect.right() - 8.;
                    if let Some(target) = bookmark.page {
                        let number = painter.text(
                            egui::pos2(end, anchor.y),
                            egui::Align2::RIGHT_CENTER,
                            u32::from(target) + 1,
                            egui::FontId::proportional(11.5),
                            muted,
                        );
                        end = number.left() - 7.;
                    }
                    let start = anchor.x + 10.;
                    let color = if selected {
                        palette.accent
                    } else if active {
                        palette.label
                    } else {
                        palette.secondary_label
                    };
                    let mut job = egui::text::LayoutJob::simple_singleline(
                        bookmark.title.replace(['\n', '\r'], " "),
                        egui::FontId::proportional(13.),
                        color,
                    );
                    job.wrap = egui::text::TextWrapping::truncate_at_width((end - start).max(1.));
                    let text = painter.layout_job(job);
                    if text.elided {
                        row.clone().on_hover_text(&bookmark.title);
                    }
                    painter.galley(
                        egui::pos2(start, anchor.y - text.size().y * 0.5),
                        text,
                        color,
                    );
                    let disclosure = parent
                        && (bookmark.page.is_none()
                            || row.interact_pointer_pos().is_some_and(|p| p.x < start));
                    let toggle = row.clicked() && disclosure;
                    if toggle {
                        if !collapsed.remove(&index) {
                            collapsed.insert(index);
                        }
                        ui.ctx().request_repaint();
                    } else if row.clicked() {
                        destination = bookmark.page;
                    }
                }
            });
        destination
    }

    fn show_thumbnails(
        &mut self,
        ui: &mut egui::Ui,
        pages: &[egui::Vec2],
        page: u16,
        orientation: Orientation,
    ) -> Option<Action> {
        let selected = usize::from(page);
        if selected >= pages.len() {
            return None;
        }
        let anchored = self.layout.update(
            pages,
            ui.available_width(),
            orientation,
            ui.spacing().item_spacing.y,
        );
        let mut destination = None;
        let sidebar = ui.id();
        let palette = super::workspace::Palette::new(ui.ctx());
        // Only the inner scroll content is document-sized. The sidebar must never
        // expand the reader, even when the last row is millions of points away.
        let viewport_height = ui.available_height();
        let content_height = self.layout.offsets[pages.len()] - self.layout.gap;
        let max_scroll = (content_height - viewport_height).max(0.0);
        let mut scroll = egui::ScrollArea::vertical()
            .id_salt("thumbnails")
            .max_height(viewport_height)
            .min_scrolled_height(0.0)
            .auto_shrink([false, false])
            .drag_to_scroll(false);
        let top = self.layout.offsets[selected];
        let height = self.layout.height(selected);
        let offset = anchored.unwrap_or(self.layout.scroll_y);
        if self.selected_thumbnail != Some(page)
            && (self.selected_thumbnail.is_none()
                || top < offset
                || top + height > offset + viewport_height)
            && egui::DragAndDrop::payload::<ThumbnailDrag>(ui.ctx()).is_none()
        {
            let centered = top - (viewport_height - height) / 2.0;
            scroll = scroll.vertical_scroll_offset(centered.clamp(0.0, max_scroll));
        } else if anchored.is_some() || offset > max_scroll {
            scroll = scroll.vertical_scroll_offset(offset.clamp(0.0, max_scroll));
        }
        self.selected_thumbnail = Some(page);
        let output = scroll.show_viewport(ui, |ui, viewport| {
            ui.set_min_width(ui.available_width());
            ui.set_height(content_height);
            let visible = self.layout.visible(viewport.top(), viewport.bottom());
            self.visible_thumbnails = visible.clone();
            let mut dragged_page = egui::DragAndDrop::payload::<ThumbnailDrag>(ui.ctx())
                .filter(|drag| ui.is_enabled() && drag.sidebar == sidebar)
                .map(|drag| drag.page);
            if dragged_page.is_some() {
                let clip = ui.clip_rect();
                if let Some(pointer) = ui
                    .input(|input| input.pointer.hover_pos())
                    .filter(|pointer| clip.contains(*pointer))
                {
                    let top = (24.0 - (pointer.y - clip.top())).max(0.0);
                    let bottom = (24.0 - (clip.bottom() - pointer.y)).max(0.0);
                    let delta = top - bottom;
                    if delta != 0.0 {
                        ui.scroll_with_delta_animation(
                            egui::vec2(0.0, delta),
                            egui::style::ScrollAnimation::none(),
                        );
                        ui.ctx().request_repaint();
                    }
                }
            }
            self.frame += 1;
            for (_, entry) in self.thumbnails.range_mut(visible.clone()) {
                entry.last_visible = self.frame;
            }
            for index in visible {
                let thumbnail = self.thumbnail(index);
                let size = egui::vec2(ui.available_width(), self.layout.height(index));
                let origin = ui.max_rect().min + egui::vec2(0.0, self.layout.offsets[index]);
                let rect = egui::Rect::from_min_size(origin, size);
                let response =
                    ui.interact(rect, ui.id().with(index), egui::Sense::click_and_drag());
                let image = orientation.displayed_size(pages[index]);
                let index = index as u16;
                let selected = index == page;
                let mut painter = ui.painter().clone();
                let (font, ink) = if selected {
                    (
                        egui::FontId::new(11.0, egui::FontFamily::Name("ui-bold".into())),
                        palette.accent,
                    )
                } else {
                    (egui::FontId::proportional(11.0), palette.secondary_label)
                };
                let label = painter.layout_no_wrap((index + 1).to_string(), font, ink);
                let bounds = ThumbnailBounds::new(rect, image, label.mesh_bounds);
                if ui.is_enabled() && response.drag_started() {
                    let grab_offset = ui.input(|input| {
                        let origin = input.pointer.press_origin().unwrap_or(rect.center());
                        let limit = (bounds.card.size() * 0.5 - egui::Vec2::splat(4.0))
                            .max(egui::Vec2::ZERO);
                        (origin - rect.center()).clamp(-limit, limit)
                    });
                    response.dnd_set_drag_payload(ThumbnailDrag {
                        sidebar,
                        page: index,
                        texture: thumbnail.cloned(),
                        size: rect.size(),
                        image,
                        grab_offset,
                    });
                    dragged_page = Some(index);
                }

                if dragged_page == Some(index) {
                    painter.multiply_opacity(0.40);
                }
                if selected {
                    painter.rect(
                        bounds.card,
                        6.0,
                        palette.selected,
                        egui::Stroke::new(1.0, palette.selected_border),
                        egui::StrokeKind::Inside,
                    );
                }
                paint_thumbnail(&painter, bounds, label, ink, thumbnail, orientation, true);
                if response.clicked() {
                    destination = Some(Action::Jump(index));
                }
                if !ui.is_enabled() {
                    continue;
                }
                response.context_menu(|ui| {
                    ui.spacing_mut().button_padding = egui::vec2(7.0, 2.0);
                    ui.spacing_mut().item_spacing.y = 1.0;
                    ui.spacing_mut().interact_size.y = 22.0;
                    let widgets = &mut ui.visuals_mut().widgets;
                    widgets.hovered.weak_bg_fill = egui::Color32::from_rgb(0, 102, 204);
                    widgets.hovered.fg_stroke.color = egui::Color32::WHITE;
                    widgets.active.weak_bg_fill = widgets.hovered.weak_bg_fill;
                    widgets.active.fg_stroke.color = widgets.hovered.fg_stroke.color;
                    ui.with_layout(egui::Layout::top_down_justified(egui::Align::Min), |ui| {
                        ui.set_min_width(124.0);
                        for (label, enabled, action) in [
                            (
                                tr("Delete this page", "删除此页"),
                                pages.len() > 1,
                                Action::Delete(index),
                            ),
                            (
                                tr("Insert before this page…", "在此页前插入…"),
                                true,
                                Action::ChooseFiles { gap: index },
                            ),
                            (
                                tr("Insert after this page…", "在此页后插入…"),
                                true,
                                Action::ChooseFiles { gap: index + 1 },
                            ),
                        ] {
                            if ui
                                .add_enabled(enabled, egui::Button::new(label).corner_radius(4))
                                .clicked()
                            {
                                destination = Some(action);
                                ui.close_menu();
                            }
                        }
                    });
                });
                if !response.contains_pointer() {
                    continue;
                }
                let Some(pointer) = ui.input(|input| input.pointer.hover_pos()) else {
                    continue;
                };
                let before = pointer.y < rect.center().y;
                let gap = index + u16::from(!before);
                let movement = response
                    .dnd_hover_payload::<ThumbnailDrag>()
                    .filter(|drag| drag.sidebar == sidebar)
                    .and_then(|drag| PageMove::from_gap(drag.page, gap));
                let files_hover = ui.input(|input| {
                    !input.raw.hovered_files.is_empty()
                        && input
                            .raw
                            .hovered_files
                            .iter()
                            .all(|file| file.path.as_deref().is_none_or(can_insert))
                });
                if movement.is_some() || files_hover {
                    let y = if before { rect.top() } else { rect.bottom() };
                    ui.painter().line_segment(
                        [egui::pos2(rect.left(), y), egui::pos2(rect.right(), y)],
                        if movement.is_some() {
                            egui::Stroke::new(2.0, palette.accent)
                        } else {
                            ui.visuals().selection.stroke
                        },
                    );
                }
                if let Some(movement) = movement {
                    if response.dnd_release_payload::<ThumbnailDrag>().is_some() {
                        destination = Some(Action::Move(movement));
                    }
                }
                let paths = ui.input_mut(|input| {
                    let dropped = &mut input.raw.dropped_files;
                    if dropped
                        .iter()
                        .all(|file| file.path.as_deref().is_some_and(can_insert))
                    {
                        std::mem::take(dropped)
                            .into_iter()
                            .filter_map(|file| file.path)
                            .collect::<Vec<_>>()
                    } else {
                        Vec::new()
                    }
                });
                if !paths.is_empty() {
                    destination = Some(Action::InsertFiles { gap, paths });
                }
            }
        });
        self.layout.scroll_y = output.state.offset.y;
        paint_drag_preview(ui, sidebar, orientation, &palette);
        destination
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn selection_width_tracks_sidebar_and_height_tracks_page() {
        let digits = egui::Rect::from_min_size(egui::pos2(1., 2.), egui::vec2(12., 8.));
        for width in [96., 144., 224.] {
            let row = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(width, 180.));
            let landscape = ThumbnailBounds::new(row, egui::vec2(1600., 900.), digits);
            let portrait = ThumbnailBounds::new(row, egui::vec2(595., 842.), digits);
            assert_eq!(landscape.card.x_range(), portrait.card.x_range());
            assert_eq!(landscape.card.width(), width - 2.);
            assert!(landscape.card.height() < portrait.card.height());
            if width == 144. {
                assert_eq!(landscape.preview.left() - landscape.card.left(), 8.);
            }
            for bounds in [landscape, portrait] {
                let label = digits.translate(bounds.label_pos.to_vec2());
                assert!((bounds.preview.center().x - row.center().x).abs() < 0.001);
                assert!((bounds.preview.top() - bounds.card.top() - 8.).abs() < 0.001);
                assert!((bounds.card.bottom() - label.bottom() - 8.).abs() < 0.001);
                assert!((label.top() - bounds.preview.bottom() - 6.).abs() < 0.001);
            }
        }
    }

    #[test]
    fn mixed_page_layout_preserves_scroll_anchor_and_invalidates_after_reorder() {
        let mut nav = Navigation::default();
        let mut pages = [
            egui::vec2(1600., 900.),
            egui::vec2(595., 842.),
            egui::Vec2::splat(600.),
        ];
        let layout = &mut nav.layout;
        layout.update(&pages, 144., Orientation::Original, 4.);
        assert_eq!(layout.height(0), 71. + ROW_EXTRA);
        assert_eq!(layout.height(1), 130. + ROW_EXTRA);
        assert_eq!(layout.height(2), 126. + ROW_EXTRA);
        assert_eq!(layout.visible(110., 277.), 1..2);
        layout.scroll_y = layout.offsets[1] + layout.stride(1) * 0.5;
        let resized = layout
            .update(&pages, 180., Orientation::Original, 4.)
            .unwrap();
        assert_eq!(resized, layout.offsets[1] + layout.stride(1) * 0.5);
        layout.scroll_y = resized;
        let rotated = layout.update(&pages, 144., Orientation::Right, 4.).unwrap();
        assert_eq!(layout.height(0), 130. + ROW_EXTRA);
        assert_eq!(rotated, layout.offsets[1] + layout.stride(1) * 0.5);
        pages.swap(0, 1);
        nav.clear_cache();
        nav.layout.update(&pages, 144., Orientation::Right, 4.);
        assert_eq!(nav.layout.height(0), 90. + ROW_EXTRA);
    }

    #[test]
    fn thumbnail_cache_protects_visible_pages_at_capacity() {
        let mut nav = Navigation::default();
        nav.visible_thumbnails = 0..1;
        for page in 0..=THUMBNAIL_LIMIT {
            nav.store_thumbnail(page as u16, None);
        }
        assert_eq!(nav.thumbnails.len(), THUMBNAIL_LIMIT);
        assert!(nav.thumbnails.contains_key(&0));
        assert!(!nav.thumbnails.contains_key(&1));
    }

    #[test]
    fn long_document_jumps_only_request_visible_thumbnails() {
        let ctx = egui::Context::default();
        super::super::localization::install_fonts(&ctx);
        let mut nav = Navigation::default();
        let pages = [egui::vec2(1600., 900.), egui::vec2(595., 842.)].repeat(5000);
        let texture = ctx.load_texture(
            "first-page",
            egui::ColorImage::new([2, 2], egui::Color32::WHITE),
            Default::default(),
        );
        for (step, page) in [0, 8751, 9999, 3, 0].into_iter().enumerate() {
            let _ = ctx.run(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(160., 600.),
                    )),
                    ..Default::default()
                },
                |ctx| {
                    egui::CentralPanel::default().show(ctx, |ui| {
                        nav.show_thumbnails(ui, &pages, page, Orientation::Original);
                    });
                },
            );
            assert!(nav.visible_thumbnails.contains(&usize::from(page)));
            assert!(nav.missing_thumbnails().count() <= 6);
            assert_eq!(nav.layout.offsets.len(), 10_001);
            if step == 0 {
                nav.store_thumbnail(0, Some(texture.clone()));
            } else if page == 0 {
                assert_eq!(nav.thumbnail(0).map(|t| t.id()), Some(texture.id()));
            }
        }
    }

    #[test]
    fn longest_sidebar_stays_inside_window_and_follows_last_page() {
        let ctx = egui::Context::default();
        super::super::localization::install_fonts(&ctx);
        let mut nav = Navigation::default();
        let pages = vec![egui::vec2(595., 842.); usize::from(u16::MAX)];
        let last = u16::MAX - 1;
        for (page, width, height) in [
            (0, 160., 600.),
            (last, 160., 600.),
            (last, 112., 800.),
            (last - 10, 240., 320.),
            (last, 240., 320.),
            (1, 160., 600.),
        ] {
            let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(900., height));
            let output = ctx.run(
                egui::RawInput {
                    screen_rect: Some(screen),
                    ..Default::default()
                },
                |ctx| {
                    let side = egui::SidePanel::left("long-sidebar")
                        .exact_width(width)
                        .show(ctx, |ui| {
                            ui.add_space(38.);
                            nav.show_thumbnails(ui, &pages, page, Orientation::Original);
                            assert!(ui.min_rect().bottom() <= screen.bottom());
                        });
                    assert_eq!(side.response.rect.height(), height);
                    assert_eq!(ctx.available_rect().height(), height);
                    assert_eq!(ctx.available_rect().width(), screen.width() - width);
                },
            );
            let selected = usize::from(page);
            assert!(nav.visible_thumbnails.contains(&selected));
            assert!(nav.visible_thumbnails.len() <= 8);
            assert!(nav.layout.offsets[selected] >= nav.layout.scroll_y);
            assert!(output.shapes.iter().any(|shape| matches!(&shape.shape,
                egui::Shape::Text(text) if text.galley.text() == (selected + 1).to_string()
                    && shape.clip_rect.contains(text.pos))));
        }
    }

    #[test]
    fn contents_row_highlights_full_width_and_disclosure_does_not_jump() {
        let entries = [
            Bookmark {
                title: "Chapter".into(),
                depth: 0,
                page: Some(1),
            },
            Bookmark {
                title: "Topic".into(),
                depth: 1,
                page: Some(2),
            },
        ];
        for theme in [egui::Theme::Light, egui::Theme::Dark] {
            let ctx = egui::Context::default();
            ctx.set_theme(theme);
            let mut collapsed = BTreeSet::new();
            let mut draw = |click: Option<egui::Pos2>| {
                let mut result = None;
                let mut events = vec![];
                if let Some(pos) = click {
                    events.push(egui::Event::PointerMoved(pos));
                    for pressed in [true, false] {
                        events.push(egui::Event::PointerButton {
                            pos,
                            pressed,
                            button: egui::PointerButton::Primary,
                            modifiers: Default::default(),
                        });
                    }
                }
                let frame = ctx.run(
                    egui::RawInput {
                        events,
                        screen_rect: Some(egui::Rect::from_min_size(
                            egui::Pos2::ZERO,
                            egui::vec2(160., 240.),
                        )),
                        ..Default::default()
                    },
                    |ctx| {
                        egui::CentralPanel::default().show(ctx, |ui| {
                            result =
                                Navigation::show_bookmark_list(ui, &entries, 2, &mut collapsed);
                        });
                    },
                );
                (result, frame.shapes)
            };
            draw(None);
            let (_, shapes) = draw(None);
            let title_x = |title: &str| {
                shapes
                    .iter()
                    .find_map(|s| match &s.shape {
                        egui::Shape::Text(t) if t.galley.text() == title => Some(t.pos.x),
                        _ => None,
                    })
                    .unwrap()
            };
            assert_eq!(title_x("Topic") - title_x("Chapter"), 10.);
            let border = Palette::new(&ctx).selected_border;
            let rect = shapes
                .iter()
                .find_map(|s| match &s.shape {
                    egui::Shape::Rect(r) if r.stroke.color == border => Some(r.rect),
                    _ => None,
                })
                .unwrap();
            assert_eq!(rect.size(), egui::vec2(144., 32.));
            assert_eq!(
                draw(Some(rect.right_center() - egui::vec2(5., 0.))).0,
                Some(2)
            );
            let arrow = rect.left_center() + egui::vec2(13., -35.);
            assert_eq!(draw(Some(arrow)).0, None);
            assert!(!draw(None)
                .1
                .iter()
                .any(|s| matches!(&s.shape,egui::Shape::Text(t) if t.galley.text()=="Topic")));
            assert_eq!(draw(Some(arrow)).0, None);
            assert!(draw(None)
                .1
                .iter()
                .any(|s| matches!(&s.shape,egui::Shape::Text(t) if t.galley.text()=="Topic")));
            assert_eq!(draw(Some(arrow + egui::vec2(20., 0.))).0, Some(1));
        }
    }

    #[test]
    fn long_bookmark_keeps_the_reader_next_to_the_sidebar() {
        let context = egui::Context::default();
        let bookmarks = [Bookmark {
            title: "Long nested bookmark title ".repeat(20),
            page: Some(194),
            depth: 8,
        }];
        let mut sidebar_edge = 0.0;
        let _ = context.run(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(960.0, 700.0),
                )),
                ..Default::default()
            },
            |context| {
                let palette = Palette::new(context);
                super::super::workspace::SidebarWidth::load(
                    None,
                    "test-bookmarks",
                    160.0,
                    120.0,
                    320.0,
                )
                .show(context, palette.frame(palette.panel, 8, 6), |ui| {
                    Navigation::show_bookmark_list(ui, &bookmarks, 194, &mut BTreeSet::new());
                });
                sidebar_edge = context.available_rect().left();
            },
        );
        assert_eq!(sidebar_edge, 160.0);
    }

    #[test]
    fn moving_over_thumbnail_leaves_its_paint_unchanged() {
        let context = egui::Context::default();
        super::super::localization::install_fonts(&context);
        let mut navigation = Navigation::default();
        let texture = context.load_texture(
            "test-thumbnail",
            egui::ColorImage::new([12, 16], egui::Color32::WHITE),
            egui::TextureOptions::LINEAR,
        );
        navigation.store_thumbnail(1, Some(texture));
        let mut frame = |pos| {
            context
                .run(
                    egui::RawInput {
                        screen_rect: Some(egui::Rect::from_min_size(
                            egui::Pos2::ZERO,
                            egui::vec2(180.0, 350.0),
                        )),
                        events: vec![egui::Event::PointerMoved(pos)],
                        ..Default::default()
                    },
                    |context| {
                        egui::CentralPanel::default().show(context, |ui| {
                            navigation.show_thumbnails(
                                ui,
                                &[egui::vec2(960., 540.), egui::vec2(595., 842.)],
                                0,
                                Orientation::Original,
                            );
                        });
                    },
                )
                .shapes
        };
        let outside = egui::pos2(-10.0, -10.0);
        frame(outside);
        let idle = frame(outside);
        let hovered = frame(egui::pos2(70.0, 205.0));
        assert_eq!(idle, hovered);
    }
    #[test]
    fn dragged_thumbnail_tracks_pointer_without_blocking_the_drop() {
        let context = egui::Context::default();
        super::super::localization::install_fonts(&context);
        let mut navigation = Navigation::default();
        let texture = context.load_texture(
            "dragged-thumbnail",
            egui::ColorImage::new([32, 48], egui::Color32::WHITE),
            egui::TextureOptions::LINEAR,
        );
        let texture_id = texture.id();
        navigation.store_thumbnail(0, Some(texture));

        let mut frame = |events| {
            let mut action = None;
            let output = context.run(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(360.0, 350.0),
                    )),
                    events,
                    ..Default::default()
                },
                |context| {
                    egui::SidePanel::left("test-thumbnails")
                        .exact_width(180.0)
                        .show(context, |ui| {
                            action = navigation.show_thumbnails(
                                ui,
                                &[egui::vec2(960., 540.), egui::vec2(595., 842.)],
                                0,
                                Orientation::Original,
                            );
                        });
                },
            );
            let position = output
                .shapes
                .iter()
                .filter_map(|shape| match &shape.shape {
                    egui::Shape::Mesh(mesh) if mesh.texture_id == texture_id => {
                        Some(mesh.calc_bounds().center())
                    }
                    _ => None,
                })
                .collect::<Vec<_>>();
            (position, action)
        };
        let button = |pos, pressed| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        let start = egui::pos2(90.0, 75.0);
        frame(vec![egui::Event::PointerMoved(start)]);
        let (idle, _) = frame(vec![button(start, true)]);
        assert_eq!(idle.len(), 1);

        let outside = egui::pos2(235.0, 185.0);
        let (dragging, _) = frame(vec![egui::Event::PointerMoved(outside)]);
        assert_eq!(dragging.len(), 2);
        assert!(dragging[1].x > 180.0);

        let target = egui::pos2(90.0, 270.0);
        let (dragging_again, _) = frame(vec![egui::Event::PointerMoved(target)]);
        assert_eq!(dragging_again.len(), 2);
        assert!((dragging_again[1] - dragging[1] - (target - outside)).length() < 0.1);

        let (released, action) = frame(vec![button(target, false)]);
        assert_eq!(released.len(), 1);
        assert!(matches!(
            action,
            Some(Action::Move(PageMove { from: 0, to: 1 }))
        ));
    }
}
