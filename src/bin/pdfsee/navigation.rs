use super::localization::tr;
use super::page_order::PageMove;
use super::page_view::Orientation;
use super::pdf::{Bookmark, Document};
use super::workspace::Palette;
use eframe::egui;
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
};

pub enum Action {
    Jump(u16),
    Move(PageMove),
    Delete(u16),
    ChooseFiles { gap: u16 },
    InsertFiles { gap: u16, paths: Vec<PathBuf> },
}

struct ThumbnailDrag {
    sidebar: egui::Id,
    page: u16,
    texture: Option<egui::TextureHandle>,
    size: egui::Vec2,
    grab_offset: egui::Vec2,
}

fn paint_thumbnail(
    painter: &egui::Painter,
    rect: egui::Rect,
    page: u16,
    texture: Option<&egui::TextureHandle>,
    orientation: Orientation,
    (font, ink): (egui::FontId, egui::Color32),
    page_shadow: bool,
) {
    let label = painter.layout_no_wrap((u32::from(page) + 1).to_string(), font, ink);
    // Center the visible glyphs rather than the line box, which includes space below the digits.
    let label_bounds = label.mesh_bounds;
    let mut label_top = rect.center().y - label_bounds.center().y;
    if let Some(texture) = texture {
        let image = orientation.displayed_size(texture.size_vec2());
        let limits = egui::vec2((rect.width() - 12.0).clamp(1.0, 84.0), 112.0);
        let scale = (limits.x / image.x).min(limits.y / image.y).min(1.0);
        let preview_size = image * scale;
        let label_gap = 7.0;
        let content_height = preview_size.y + label_gap + label_bounds.height();
        let preview = egui::Rect::from_min_size(
            egui::pos2(
                rect.center().x - preview_size.x / 2.0,
                rect.center().y - content_height / 2.0,
            ),
            preview_size,
        );
        if page_shadow {
            painter.rect_filled(
                preview.translate(egui::vec2(0.0, 1.0)).expand(1.0),
                1.0,
                egui::Color32::from_black_alpha(30),
            );
        }
        label_top = preview.bottom() + label_gap - label_bounds.top();
        orientation.paint(painter, preview, texture.id());
    }
    painter.galley(
        egui::pos2(rect.center().x - label.size().x / 2.0, label_top),
        label,
        ink,
    );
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
    let card = egui::Rect::from_center_size(pointer - drag.grab_offset, drag.size);
    painter.rect(
        card,
        7.0,
        palette.paper,
        egui::Stroke::new(1.0, palette.selected_border),
        egui::StrokeKind::Inside,
    );
    paint_thumbnail(
        &painter,
        card,
        drag.page,
        drag.texture.as_ref(),
        orientation,
        (egui::FontId::proportional(11.0), palette.accent),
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

pub struct Navigation {
    pub visible: bool,
    show_bookmarks: bool,
    bookmarks: Option<Vec<Bookmark>>,
    thumbnails: BTreeMap<usize, Option<egui::TextureHandle>>,
    visible_thumbnails: std::ops::Range<usize>,
    selected_thumbnail: Option<u16>,
}

impl Default for Navigation {
    fn default() -> Self {
        Self {
            visible: true,
            show_bookmarks: false,
            bookmarks: None,
            thumbnails: BTreeMap::new(),
            visible_thumbnails: 0..0,
            selected_thumbnail: None,
        }
    }
}

impl Navigation {
    pub fn clear_cache(&mut self) {
        self.bookmarks = None;
        self.thumbnails.clear();
    }

    pub fn missing_thumbnails(&self) -> impl Iterator<Item = u16> + '_ {
        self.visible_thumbnails
            .clone()
            .filter(|page| {
                self.visible && !self.show_bookmarks && !self.thumbnails.contains_key(page)
            })
            .map(|page| page as u16)
    }

    pub(super) fn thumbnail(&self, page: usize) -> Option<&egui::TextureHandle> {
        self.thumbnails.get(&page).and_then(Option::as_ref)
    }

    pub fn store_thumbnail(&mut self, page: u16, texture: Option<egui::TextureHandle>) {
        self.thumbnails.insert(usize::from(page), texture);
    }

    pub fn show(
        &mut self,
        ui: &mut egui::Ui,
        document: &Document<'_>,
        page: u16,
        orientation: Orientation,
    ) -> Option<Action> {
        let palette = super::workspace::Palette::new(ui.ctx());
        ui.horizontal(|ui| {
            let width = (ui.available_width() - ui.spacing().item_spacing.x) * 0.5;
            for (active, title) in [(false, tr("Pages", "页面")), (true, tr("Contents", "目录"))]
            {
                let selected = self.show_bookmarks == active;
                let ink = if selected {
                    palette.accent
                } else {
                    palette.secondary_label
                };
                let text = egui::RichText::new(title).size(13.0).color(ink);
                let fill = if selected {
                    palette.selected
                } else {
                    palette.panel
                };
                let button = egui::Button::new(text).min_size(egui::vec2(width, 26.0));
                if ui
                    .add(super::workspace::button_surface(
                        button,
                        fill,
                        egui::Stroke::NONE,
                    ))
                    .clicked()
                {
                    self.show_bookmarks = active;
                }
            }
        });
        ui.separator();
        if self.show_bookmarks {
            self.show_bookmarks(ui, document, page).map(Action::Jump)
        } else {
            self.show_thumbnails(ui, document.page_count(), page, orientation)
        }
    }

    fn show_bookmarks(
        &mut self,
        ui: &mut egui::Ui,
        document: &Document<'_>,
        page: u16,
    ) -> Option<u16> {
        let bookmarks = self.bookmarks.get_or_insert_with(|| document.bookmarks());
        Self::show_bookmark_list(ui, bookmarks, page)
    }

    fn show_bookmark_list(ui: &mut egui::Ui, bookmarks: &[Bookmark], page: u16) -> Option<u16> {
        if bookmarks.is_empty() {
            ui.label(tr("No bookmarks", "没有书签"));
            return None;
        }
        let mut destination = None;
        egui::ScrollArea::vertical()
            .id_salt("bookmarks")
            .show(ui, |ui| {
                for bookmark in bookmarks {
                    ui.horizontal(|ui| {
                        ui.add_space(bookmark.depth.min(8) as f32 * 9.0);
                        if ui
                            .add_enabled_ui(bookmark.page.is_some(), |ui| {
                                ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Truncate);
                                ui.selectable_label(bookmark.page == Some(page), &bookmark.title)
                            })
                            .inner
                            .clicked()
                        {
                            destination = bookmark.page;
                        }
                    });
                }
            });
        destination
    }

    fn show_thumbnails(
        &mut self,
        ui: &mut egui::Ui,
        page_count: u16,
        page: u16,
        orientation: Orientation,
    ) -> Option<Action> {
        const ROW_HEIGHT: f32 = 146.0;
        let mut destination = None;
        let sidebar = ui.id();
        let palette = super::workspace::Palette::new(ui.ctx());
        let selected = usize::from(page);
        let mut scroll = egui::ScrollArea::vertical()
            .id_salt("thumbnails")
            .drag_to_scroll(false);
        if self.selected_thumbnail != Some(page)
            && !self.visible_thumbnails.contains(&selected)
            && egui::DragAndDrop::payload::<ThumbnailDrag>(ui.ctx()).is_none()
        {
            let row = ROW_HEIGHT + ui.spacing().item_spacing.y;
            let offset = selected as f32 * row - (ui.available_height() - ROW_HEIGHT) / 2.0;
            scroll = scroll.vertical_scroll_offset(offset.max(0.0));
        }
        self.selected_thumbnail = Some(page);
        scroll.show_rows(ui, ROW_HEIGHT, usize::from(page_count), |ui, visible| {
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
            let keep = visible.start.saturating_sub(4)..visible.end.saturating_add(4);
            self.thumbnails.retain(|index, _| keep.contains(index));
            for index in visible {
                let thumbnail = self.thumbnail(index);
                let size = egui::vec2(ui.available_width(), ROW_HEIGHT);
                let (rect, response) = ui.allocate_exact_size(size, egui::Sense::click_and_drag());
                let index = index as u16;
                if ui.is_enabled() && response.drag_started() {
                    let card_size = egui::vec2(rect.width().min(104.0), ROW_HEIGHT - 8.0);
                    let grab_offset = ui.input(|input| {
                        let origin = input.pointer.press_origin().unwrap_or(rect.center());
                        let limit =
                            (card_size * 0.5 - egui::Vec2::splat(4.0)).max(egui::Vec2::ZERO);
                        (origin - rect.center()).clamp(-limit, limit)
                    });
                    response.dnd_set_drag_payload(ThumbnailDrag {
                        sidebar,
                        page: index,
                        texture: thumbnail.cloned(),
                        size: card_size,
                        grab_offset,
                    });
                    dragged_page = Some(index);
                }

                let selected = index == page;
                let mut painter = ui.painter().clone();
                if dragged_page == Some(index) {
                    painter.multiply_opacity(0.40);
                }
                if selected {
                    painter.rect(
                        rect.shrink(1.0),
                        6.0,
                        palette.selected,
                        egui::Stroke::new(1.0, palette.selected_border),
                        egui::StrokeKind::Inside,
                    );
                }
                let (font, ink) = if selected {
                    (
                        egui::FontId::new(11.0, egui::FontFamily::Name("ui-bold".into())),
                        palette.accent,
                    )
                } else {
                    (egui::FontId::proportional(11.0), palette.secondary_label)
                };
                paint_thumbnail(
                    &painter,
                    rect,
                    index,
                    thumbnail,
                    orientation,
                    (font, ink),
                    true,
                );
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
                                page_count > 1,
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
        paint_drag_preview(ui, sidebar, orientation, &palette);
        destination
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
                    Navigation::show_bookmark_list(ui, &bookmarks, 194);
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
                            navigation.show_thumbnails(ui, 2, 0, Orientation::Original);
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
                            action = navigation.show_thumbnails(ui, 2, 0, Orientation::Original);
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
