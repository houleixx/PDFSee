mod file_picker;
mod insert_pages;
mod merge_workspace;
mod opening;
mod page_workspace;
mod settings;
mod split;
mod windows;
use file_picker::Dialog as FileDialog;
pub(super) use windows::Desktop;
mod text_edit;
use super::text_box;
mod presentation;
#[cfg(any(windows, target_os = "linux"))]
mod print_dialog;

#[cfg(target_os = "linux")]
use super::linux_update::Prepared as PendingUpdate;
use super::localization::{tr, Preference};
#[cfg(target_os = "macos")]
use super::macos_update::Install as PendingUpdate;
#[cfg(windows)]
use super::windows_update::Prepared as PendingUpdate;
use super::{
    appearance, association, batch_export, editing, highlight, menu_style,
    navigation::Navigation,
    ocr,
    page_view::{Orientation, PageLayout, PageStack, PageView},
    pdf,
    reader_render::{self, Request as RenderRequest, Size as RenderSize},
    search::Search,
    selection::Selection,
    workspace::{self, toolbar_icon, DocumentAction, Palette, Tool},
    zoom::Zoom,
};
use eframe::egui;
use pdfium_render::prelude::{PdfPageRenderRotation, Pdfium, PdfiumError, PdfiumInternalError};
use std::{
    collections::{HashMap, VecDeque},
    path::PathBuf,
    sync::Arc,
};

const PAGE_LAYOUT_KEY: &str = "pdfsee.reader.layout";
const TOOL_SIDEBAR_VISIBLE_KEY: &str = "pdfsee.tools.visible";

const ACTIVE_REFINE_DELAY: f64 = 0.05;
const SCROLL_IDLE_DELAY: f64 = 0.15;

const TAB_GAP: f32 = 10.0;
const TAB_MIN: f32 = 110.0;
const TAB_MAX: f32 = 215.0;

fn page_layout_options(ui: &mut egui::Ui, layout: &mut PageLayout) -> bool {
    workspace::radio_menu(
        ui,
        layout,
        [
            (PageLayout::Single, tr("Single page", "单页连续")),
            (PageLayout::Two, tr("Two pages", "双页连续")),
            (
                PageLayout::Cover,
                tr("Two pages with cover", "双页连续，封面单页显示"),
            ),
        ],
    )
}

fn fit_tab_widths(widths: &mut [f32], available: f32) {
    let mut remaining = available - widths.len().saturating_sub(1) as f32 * TAB_GAP;
    if widths.iter().sum::<f32>() <= remaining {
        return;
    }
    // Short titles keep their natural width. Share the rest among longer titles.
    let mut sorted = widths.to_vec();
    sorted.sort_unstable_by(f32::total_cmp);
    for (i, width) in sorted.into_iter().enumerate() {
        let cap = (remaining / (widths.len() - i) as f32).floor().max(TAB_MIN);
        if width > cap {
            for width in widths {
                *width = width.min(cap);
            }
            break;
        }
        remaining -= width;
    }
}

fn tab_title(ui: &egui::Ui, title: &str, active: bool) -> Arc<egui::Galley> {
    let mut text = egui::RichText::new(title).size(13.0);
    if active {
        text = text.family(egui::FontFamily::Name("ui-bold".into()));
    }
    egui::WidgetText::from(text).into_galley(
        ui,
        Some(egui::TextWrapMode::Extend),
        f32::INFINITY,
        egui::TextStyle::Button,
    )
}

fn compact_tab_title(ui: &egui::Ui, title: &str, active: bool, width: f32) -> Arc<egui::Galley> {
    let chars: Vec<_> = title.chars().collect();
    let extension = title
        .rsplit_once('.')
        .map_or(0, |(_, ext)| ext.chars().count() + 1);
    let mut best = tab_title(ui, "…", active);
    let mut low = 1;
    let mut high = chars.len().saturating_sub(1);
    while low <= high {
        let keep = (low + high) / 2;
        let head = keep.saturating_sub(extension) / 2;
        let tail = keep - head;
        let short: String = chars[..head]
            .iter()
            .copied()
            .chain(['…'])
            .chain(chars[chars.len() - tail..].iter().copied())
            .collect();
        let candidate = tab_title(ui, &short, active);
        if candidate.size().x <= width {
            best = candidate;
            low = keep + 1;
        } else {
            high = keep - 1;
        }
    }
    best
}

// Prefetch into RAM. Only upload a bitmap when it is actually needed for
// drawing. After upload, neighboring pages retain just the texture.
enum CachedBitmap {
    Pixels(Arc<egui::ColorImage>),
    Texture(egui::TextureHandle),
}

impl CachedBitmap {
    fn size(&self) -> egui::Vec2 {
        match self {
            Self::Pixels(image) => egui::vec2(image.width() as f32, image.height() as f32),
            Self::Texture(texture) => texture.size_vec2(),
        }
    }

    fn texture(&mut self, ctx: &egui::Context) -> egui::TextureHandle {
        match self {
            Self::Texture(texture) => texture.clone(),
            Self::Pixels(image) => {
                let texture = texture_from_image(ctx, Arc::clone(image));
                *self = Self::Texture(texture.clone());
                texture
            }
        }
    }
}

struct OpenDocument<'engine> {
    has_seals: bool,
    tool_drafts: HashMap<Tool, ToolDraft>,
    document: pdf::Document<'engine>,
    path: PathBuf,
    page: u16,
    texture: Option<egui::TextureHandle>,
    page_image: Option<Arc<egui::ColorImage>>,
    selection_bounds: Option<[usize; 4]>,
    page_sizes: Vec<egui::Vec2>,
    adjacent_pages: HashMap<u16, (RenderSize, Option<CachedBitmap>)>,
    screen_pages: HashMap<u16, reader_render::ScreenPage>,
    nearby_pages: std::ops::Range<usize>,
    pending_bookmark: Option<(u16, std::ops::Range<usize>)>,
    renderer: Option<reader_render::Worker>,
    render_bytes: std::cell::OnceCell<pdf::SharedBytes>,
    full_render_failed: bool,
    last_scroll_time: f64,
    last_fast_scroll: f64,
    scroll_forward: bool,
    motion: reader_render::Motion,
    scroll_to_page: bool,
    scroll_position: Option<f32>,
    scroll_anchor: Option<(usize, f32)>,
    scroll_layout: Option<(egui::Vec2, Zoom, Orientation, PageLayout)>,
    zoom: Zoom,
    orientation: Orientation,
    search: Search,
    navigation: Navigation,
    selection: Selection,
    ocr: ocr::Cache,
    password: Option<crate::pdf::Password>,
    source_version: pdf::SourceVersion,
    revision: u64,
    saved_revision: u64,
    next_revision: u64,
    undo: VecDeque<UndoEntry>,
    organize_base: Option<UndoEntry>,
    page_tool: Option<editing::PageTool>,
    note_hits: HashMap<(u16, bool), Vec<pdf::NoteHit>>,
    note_drag: editing::NoteDrag,
}

#[derive(Clone, Copy)]
enum PageNumberAction {
    Jump,
    Move,
}

struct PageNumberDialog {
    action: PageNumberAction,
    input: String,
    focus: bool,
}

impl PageNumberDialog {
    fn new(action: PageNumberAction) -> Self {
        Self {
            action,
            input: String::new(),
            focus: true,
        }
    }
}

#[derive(Default)]
struct PasswordSaveDialog {
    save_as: bool,
    remove_password: bool,
    require_password: bool,
    in_place: bool,
    password: crate::pdf::Password,
    confirmation: crate::pdf::Password,
    visible: [bool; 2],
}

struct UndoEntry {
    snapshot: pdf::UndoSnapshot,
    scope: pdf::EditScope,
    page: u16,
    revision: u64,
}

impl<'engine> OpenDocument<'engine> {
    fn dirty(&self) -> bool {
        self.revision != self.saved_revision
    }

    fn update_selection_texture(&mut self, context: &egui::Context) {
        let Some(source) = &self.page_image else {
            return;
        };
        let rectangles = self.selection.rectangles();
        let next = reader_render::selection_bounds(source.size, rectangles);
        let dirty = match (self.selection_bounds, next) {
            (Some([x0, y0, x1, y1]), Some([a0, b0, a1, b1])) => {
                Some([x0.min(a0), y0.min(b0), x1.max(a1), y1.max(b1)])
            }
            (Some(bounds), None) | (None, Some(bounds)) => Some(bounds),
            (None, None) => None,
        };
        if let Some([left, top, right, bottom]) = dirty {
            let patch =
                reader_render::selection_patch(source, [left, top, right, bottom], rectangles);
            if let Some(texture) = &mut self.texture {
                texture.set_partial([left, top], patch, egui::TextureOptions::LINEAR);
            } else {
                self.texture = Some(texture_from_image(
                    context,
                    reader_render::selection_image(source, rectangles),
                ));
            }
        }
        self.selection_bounds = next;
    }

    fn render_snapshot(&self) -> Result<pdf::SharedBytes, String> {
        if let Some(bytes) = self.render_bytes.get() {
            return Ok(bytes.clone());
        }
        let bytes = self.document.reader_snapshot().map_err(|e| e.to_string())?;
        Ok(self.render_bytes.get_or_init(|| bytes.into()).clone())
    }

    fn clear_page_caches(&mut self, scope: pdf::EditScope) {
        self.pending_bookmark = None;
        self.motion = reader_render::Motion::default();
        self.last_fast_scroll = f64::NEG_INFINITY;
        if scope == pdf::EditScope::Document {
            self.page_sizes = self.document.reader_page_sizes();
            self.navigation.clear_cache();
            self.adjacent_pages.clear();
            self.scroll_layout = None;
        } else {
            // Thumbnails include page content but exclude annotations.
            if scope == pdf::EditScope::PageContent {
                self.navigation.refresh_thumbnail(self.page);
            }
            self.adjacent_pages.remove(&self.page);
        }
        self.screen_pages.clear();
        self.renderer = None;
        self.render_bytes.take();
        self.full_render_failed = false;
        self.page_image = None;
        self.selection_bounds = None;
        self.selection.clear();
        self.ocr = ocr::Cache::default();
        self.search = Search::default();
        self.note_hits.clear();
        self.clear_page_interactions();
    }

    fn accept_edit(
        &mut self,
        staged: pdf::Document<'engine>,
        snapshot: pdf::UndoSnapshot,
        texture: egui::TextureHandle,
        page: u16,
        scope: pdf::EditScope,
    ) {
        self.document = staged;
        if self.undo.len() == 20 {
            self.undo.pop_front();
        }
        self.undo.push_back(UndoEntry {
            snapshot,
            scope,
            page: self.page,
            revision: self.revision,
        });
        self.revision = self.next_revision;
        self.next_revision += 1;
        self.scroll_to_page |= self.page != page;
        self.page = page;
        self.texture = Some(texture);
        self.page_image = None;
        self.selection_bounds = None;
        self.clear_page_caches(scope);
    }

    // Keep painting the current viewport until the new spread can be shown
    // without white placeholders. Recalculate after zoom or window changes.
    fn prepare_bookmark(&mut self, ctx: &egui::Context, stack: &PageStack, height: f32) {
        let Some((target, _)) = self.pending_bookmark else {
            return;
        };
        let top = stack
            .offset(usize::from(target), 0.)
            .min((stack.size.y - height).max(0.));
        let pages = stack.visible(top, top + height);
        if pages.clone().all(|i| self.has_bitmap(i as u16)) {
            self.select_page(ctx, target);
            self.scroll_to_page = true;
            self.last_scroll_time = f64::NEG_INFINITY;
        } else {
            self.pending_bookmark = Some((target, pages));
        }
    }

    fn has_bitmap(&self, page: u16) -> bool {
        (page == self.page && self.texture.is_some())
            || matches!(self.adjacent_pages.get(&page), Some((_, Some(_))))
    }

    fn select_page(&mut self, context: &egui::Context, index: u16) {
        self.pending_bookmark = None;
        if index == self.page {
            return;
        }
        // Remove any selection overlay before returning this texture to the cache.
        self.selection.clear();
        if self.selection_bounds.is_some() {
            self.update_selection_texture(context);
        }
        if let Some(previous) = self.texture.take() {
            self.adjacent_pages.insert(
                self.page,
                (RenderSize::Full, Some(CachedBitmap::Texture(previous))),
            );
        }
        self.page_image = None;
        self.texture = if matches!(self.adjacent_pages.get(&index), Some((RenderSize::Full, _))) {
            self.adjacent_pages.remove(&index).and_then(|(_, bitmap)| {
                let mut bitmap = bitmap?;
                if let CachedBitmap::Pixels(image) = &bitmap {
                    self.page_image = Some(Arc::clone(image));
                }
                Some(bitmap.texture(context))
            })
        } else {
            None
        };
        self.full_render_failed = false;
        self.page = index;
        if let Some(worker) = &mut self.renderer {
            worker.cancel_text_queries();
        }
        self.selection_bounds = None;
        let page_tool = match self.page_tool {
            Some(editing::PageTool::HighlightText { color, .. }) => {
                Some(editing::PageTool::HighlightText {
                    anchor: None,
                    color,
                })
            }
            Some(editing::PageTool::HighlightArea { color, .. }) => {
                Some(editing::PageTool::HighlightArea {
                    anchor: None,
                    color,
                })
            }
            Some(editing::PageTool::AddText) => Some(editing::PageTool::AddText),
            Some(editing::PageTool::AddNote) => Some(editing::PageTool::AddNote),
            _ => None,
        };
        self.clear_page_interactions();
        self.page_tool = page_tool;
        context.request_repaint();
    }

    fn paint_adjacent_page(&mut self, ui: &egui::Ui, page: u16, rect: egui::Rect) {
        if let Some((size, Some(bitmap))) = self.adjacent_pages.get_mut(&page) {
            let view = PageView::new(rect, bitmap.size(), self.orientation);
            let shown = self
                .screen_pages
                .get(&page)
                .and_then(|p| p.texture.as_ref())
                .map(egui::TextureHandle::id)
                .unwrap_or_else(|| bitmap.texture(ui.ctx()).id());
            self.orientation.paint(ui.painter(), rect, shown);
            let compact = *size == RenderSize::Compact;
            self.paint_notes(ui, view, page, compact);
        } else {
            ui.painter().rect_filled(rect, 0, egui::Color32::WHITE);
        }
    }

    fn paint_notes(&mut self, ui: &egui::Ui, view: PageView, page: u16, compact: bool) {
        let notes = self.note_hits.entry((page, compact)).or_insert_with(|| {
            self.document
                .reader_note_hits(page, compact)
                .unwrap_or_default()
        });
        let painter = ui
            .painter()
            .with_clip_rect(view.rect.intersect(ui.clip_rect()));
        for note in notes.iter() {
            editing::paint_note_marker(&painter, editing::note_marker(view, note.bounds));
        }
    }

    fn poll_render(&mut self, context: &egui::Context) -> Option<String> {
        let (request, result) = self.renderer.as_ref()?.poll()?;
        let pending = self
            .pending_bookmark
            .as_ref()
            .is_some_and(|(_, pages)| pages.contains(&usize::from(request.page)));
        if pending
            && matches!(request.size, RenderSize::Full | RenderSize::Compact)
            && !self.has_bitmap(request.page)
        {
            if let Err(error) = &result {
                self.pending_bookmark = None;
                context.request_repaint();
                return Some(format!(
                    "Could not render page {}: {error}",
                    request.page + 1
                ));
            }
        }
        if request.size != RenderSize::Thumbnail
            && !pending
            && request.page != self.page
            && !self.nearby_pages.contains(&usize::from(request.page))
        {
            context.request_repaint();
            return None;
        }
        let result = result.map(|(image, notes)| {
            if matches!(request.size, RenderSize::Full | RenderSize::Compact) {
                self.note_hits
                    .insert((request.page, request.size == RenderSize::Compact), notes);
            }
            image
        });
        match request.size {
            RenderSize::Screen(size) => {
                if let Some(page) = self.screen_pages.get_mut(&request.page) {
                    page.complete(context, size, result.ok());
                }
            }
            RenderSize::Thumbnail => self.navigation.store_thumbnail(
                request.page,
                result.ok().map(|image| texture_from_image(context, image)),
            ),
            RenderSize::Full if request.page == self.page => match result {
                Ok(image) => {
                    self.adjacent_pages.remove(&request.page);
                    let image = Arc::new(image);
                    self.texture = Some(texture_from_image(context, Arc::clone(&image)));
                    self.page_image = Some(image);
                    self.selection_bounds = None;
                }
                Err(error) => {
                    self.full_render_failed = true;
                    return Some(format!(
                        "Could not render page {}: {error}",
                        request.page + 1
                    ));
                }
            },
            size => {
                let existing = self.adjacent_pages.get(&request.page);
                if existing.is_none_or(|(_, bitmap)| bitmap.is_none())
                    || (size == RenderSize::Full
                        && result.is_ok()
                        && existing.is_some_and(|(size, _)| *size == RenderSize::Compact))
                {
                    self.adjacent_pages.insert(
                        request.page,
                        (
                            size,
                            result
                                .ok()
                                .map(|image| CachedBitmap::Pixels(Arc::new(image))),
                        ),
                    );
                }
            }
        }
        context.request_repaint();
        None
    }

    // The layout has one entry per page and is refreshed on structural edits.
    // Asking PDFium for the count each frame can block behind the render worker.
    fn page_count(&self) -> u16 {
        self.page_sizes.len() as u16
    }

    fn scrolling(&self, context: &egui::Context) -> bool {
        context.input(|input| input.time - self.last_scroll_time < SCROLL_IDLE_DELAY)
    }

    fn trim_reader_cache(&mut self, visible: std::ops::Range<usize>, mut budget: usize) {
        self.nearby_pages = reader_render::cache_range(visible.clone());
        let pending = self.pending_bookmark.as_ref().map(|(_, pages)| pages);
        self.adjacent_pages.retain(|page, _| {
            let page = usize::from(*page);
            self.nearby_pages.contains(&page) || pending.is_some_and(|pages| pages.contains(&page))
        });
        self.screen_pages
            .retain(|page, _| self.nearby_pages.contains(&usize::from(*page)));
        self.note_hits.retain(|(page, _), _| {
            *page == self.page || self.nearby_pages.contains(&usize::from(*page))
        });

        // Visible pages and bookmark destinations are never evicted. Keep the
        // immediate prefetch pair to avoid repeatedly requesting the same pages.
        for distance in 1..=reader_render::LOOKAHEAD {
            for index in [
                visible.start.checked_sub(distance),
                Some(visible.end + distance - 1),
            ]
            .into_iter()
            .flatten()
            {
                if index >= self.page_sizes.len()
                    || pending.is_some_and(|pages| pages.contains(&index))
                {
                    continue;
                }
                let page = index as u16;
                if let Some((size, Some(bitmap))) = self.adjacent_pages.get(&page) {
                    let pixels = bitmap.size();
                    let bytes = pixels.x as usize * pixels.y as usize * 4;
                    if distance > 1 && *size == RenderSize::Full && bytes > budget {
                        self.adjacent_pages.remove(&page);
                        self.screen_pages.remove(&page);
                        continue;
                    }
                    budget = budget.saturating_sub(bytes);
                }
                if let Some(texture) = self
                    .screen_pages
                    .get(&page)
                    .and_then(|p| p.texture.as_ref())
                {
                    let bytes = texture.byte_size();
                    if bytes > budget {
                        self.screen_pages.remove(&page);
                    } else {
                        budget -= bytes;
                    }
                }
            }
        }
    }

    fn request_render(
        &mut self,
        context: &egui::Context,
        engine: &Arc<Pdfium>,
        stack: &PageStack,
        visible: std::ops::Range<usize>,
    ) -> Result<(), String> {
        let mut requests = Vec::new();
        let active = usize::from(self.page);
        let profile = self
            .renderer
            .as_ref()
            .map(|r| r.profile())
            .unwrap_or_default();
        self.trim_reader_cache(visible.clone(), profile.cache_bytes());
        let elapsed = context.input(|input| input.time - self.last_fast_scroll);
        let preview = elapsed < SCROLL_IDLE_DELAY && self.pending_bookmark.is_none();
        // As motion slows, refine the active page first. Leave previews on its
        // neighbors until the longer idle delay, in case scrolling resumes.
        let direct = profile.direct() && !self.motion.flinging;
        let predicted = self
            .motion
            .target
            .filter(|page| preview && self.nearby_pages.contains(page));
        let refine_active = (elapsed >= ACTIVE_REFINE_DELAY || predicted == Some(active))
            && self.has_bitmap(self.page);
        let needs_preview = |page| preview && (page != active || !refine_active);
        if preview {
            let next = if elapsed < ACTIVE_REFINE_DELAY {
                ACTIVE_REFINE_DELAY
            } else {
                SCROLL_IDLE_DELAY
            };
            context.request_repaint_after(std::time::Duration::from_secs_f64(next - elapsed));
        }
        let scale = context.pixels_per_point();
        let bitmap_size = |page: usize| {
            let displayed = stack.rect(page, stack.size.x).size();
            let pixels = self.orientation.displayed_size(displayed) * scale;
            if (needs_preview(page) && !direct)
                || (page != active && pixels.x <= 480. && pixels.y <= 640.)
            {
                RenderSize::Compact
            } else {
                RenderSize::Full
            }
        };
        let pending = self
            .pending_bookmark
            .as_ref()
            .map_or(0..0, |(_, pages)| pages.clone());
        for i in pending.clone() {
            if !self.has_bitmap(i as u16) {
                requests.push(RenderRequest {
                    page: i as u16,
                    size: bitmap_size(i),
                });
            }
        }
        let missing_bitmap = |page: usize| {
            if pending.contains(&page)
                || (page == active && (self.texture.is_some() || self.full_render_failed))
            {
                return None;
            }
            let size = bitmap_size(page);
            let page = page as u16;
            match self.adjacent_pages.get(&page) {
                None => Some(RenderRequest { page, size }),
                Some((RenderSize::Compact, _)) if size == RenderSize::Full => {
                    Some(RenderRequest { page, size })
                }
                _ => None,
            }
        };
        if visible.contains(&active) {
            requests.extend(missing_bitmap(active));
        }
        // Fill blank neighbors before sharpening. A neighbor with an existing
        // bitmap can display the screen texture while its full bitmap catches up.
        let neighbors = visible
            .clone()
            .filter(|&page| page != active)
            .filter_map(missing_bitmap);
        let cached =
            |r: &RenderRequest| matches!(self.adjacent_pages.get(&r.page), Some((_, Some(_))));
        requests.extend(neighbors.clone().filter(|r| !cached(r)));
        // Give a likely landing page priority over speculative neighbors.
        if let Some(target) = predicted.filter(|page| !visible.contains(page) && *page != active) {
            requests.extend(missing_bitmap(target));
        }
        let screens = std::iter::once(active)
            .filter(|page| visible.contains(page))
            .chain(visible.clone().filter(|&page| page != active));
        for page in screens {
            let points = self
                .orientation
                .displayed_size(stack.rect(page, stack.size.x).size());
            let page = page as u16;
            if let Some(size) = reader_render::screen_size(points, scale) {
                let screen = self
                    .screen_pages
                    .entry(page)
                    .or_insert_with(|| reader_render::ScreenPage::new(size));
                let request = screen.request(page, size);
                if !needs_preview(usize::from(page)) {
                    requests.extend(request);
                }
            } else {
                self.screen_pages.remove(&page);
            }
        }
        requests.extend(neighbors.filter(cached));
        reader_render::queue_background(
            &mut requests,
            preview,
            self.navigation.missing_thumbnails(),
            reader_render::prefetch_pages(
                visible.clone(),
                self.scroll_forward,
                self.page_sizes.len(),
                preview && !direct,
            )
            .filter(|&page| page != active && Some(page) != predicted)
            .filter_map(missing_bitmap),
        );
        self.submit_render(context, engine, requests)
    }

    fn submit_render(
        &mut self,
        context: &egui::Context,
        engine: &Arc<Pdfium>,
        requests: Vec<RenderRequest>,
    ) -> Result<(), String> {
        if self.renderer.is_none() && !requests.is_empty() {
            let snapshot = self.render_snapshot()?;
            self.renderer = Some(
                reader_render::Worker::start(
                    Arc::clone(engine),
                    snapshot,
                    self.password.clone(),
                    context.clone(),
                )
                .map_err(|error| error.to_string())?,
            );
        }
        if let Some(renderer) = &self.renderer {
            renderer.request(requests);
        }
        Ok(())
    }

    fn clear_page_interactions(&mut self) {
        self.page_tool = None;
        self.note_drag = editing::NoteDrag::default();
    }
}

#[derive(Clone, Copy)]
enum CloseRequest {
    Tab(usize),
    App,
    InstallUpdate,
}

#[derive(Clone, Copy)]
enum OpenTarget {
    Reader,
    CurrentWorkspace,
}

struct PasswordPrompt {
    target: OpenTarget,
    path: PathBuf,
    password: crate::pdf::Password,
    incorrect: bool,
}

enum PdfTool {
    Compress(super::compress_pdf::Level),
    ExportPages {
        range: String,
        rotation: PdfPageRenderRotation,
    },
    Merge {
        paths: Vec<PathBuf>,
        passwords: HashMap<PathBuf, crate::pdf::Password>,
        options: super::merge_pdf::Options,
    },
    Split(split::Settings),
    Images {
        inputs: Vec<PathBuf>,
        order: InputOrder,
        paper: super::image_convert::Paper,
    },
}

impl Tool {
    fn uses_pdf_source(self) -> bool {
        !matches!(
            self,
            Tool::Reader | Tool::Merge | Tool::Images | Tool::Office
        )
    }
}

enum ToolDraft {
    // Absence means first use. An explicit clear must survive navigation.
    Cleared,
    Pdf(PdfTool, Option<Box<page_workspace::Grid>>),
    Batch(BatchOptions),
    Watermark(Box<super::watermark::Form>),
}

struct BatchOptions {
    format: batch_export::Format,
    custom_range: bool,
    range: String,
}

struct PrintOptions {
    range: String,
    paper: super::printing::Paper,
    landscape: bool,
    layout: super::printing::Options,
    #[cfg(any(windows, target_os = "linux"))]
    print_controls: print_dialog::Controls,
    #[cfg(all(unix, not(target_os = "macos")))]
    queue: String,
    #[cfg(all(unix, not(target_os = "macos")))]
    printers: super::printing::QueuePicker,
}

impl Default for PrintOptions {
    fn default() -> Self {
        Self {
            range: String::new(),
            paper: super::printing::Paper::A4,
            landscape: false,
            layout: super::printing::Options::default(),
            #[cfg(any(windows, target_os = "linux"))]
            print_controls: print_dialog::Controls::default(),
            #[cfg(all(unix, not(target_os = "macos")))]
            queue: String::new(),
            #[cfg(all(unix, not(target_os = "macos")))]
            printers: super::printing::QueuePicker::default(),
        }
    }
}

pub(super) struct Reader<'engine> {
    #[cfg(windows)]
    pub(super) startup_window: Option<super::windows_startup::StartupWindow>,
    engine: Result<&'engine Arc<Pdfium>, &'engine str>,
    ocr_engine: Option<Arc<ocr::Engine>>,
    ocr_worker: Option<ocr::Worker>,
    picker: Option<file_picker::Picker>,
    opener: Option<std::sync::mpsc::Sender<opening::Task<'engine>>>,
    opening: Option<opening::Pending<'engine>>,
    cancel_picker: bool,
    pending_inputs: VecDeque<PathBuf>,
    presentation: presentation::Presentation,
    pub(super) inbox: Option<crate::instance::Inbox>,
    settings: Option<settings::Section>,
    language: Preference,
    #[cfg(target_os = "macos")]
    native_menu: Option<super::macos_open::Registration>,
    appearance: egui::ThemePreference,
    #[cfg(target_os = "linux")]
    desktop_theme: crate::linux_desktop::DesktopTheme,
    #[cfg(target_os = "linux")]
    caption: crate::dde_caption::Caption,
    association: Option<association::Request>,
    association_prompt: association::Prompt,
    about: super::updates::About,
    update_download: Option<super::update_download::Download>,
    prepared_update: Option<(PendingUpdate, tempfile::TempDir)>,
    install_update_automatically: bool,
    office_install_prompt: Option<PathBuf>,
    office_source: Option<PathBuf>,
    highlight_color: highlight::Color,
    documents: Vec<OpenDocument<'engine>>,
    active: Option<usize>,
    drag_tab: Option<PathBuf>,
    detach: Option<(usize, egui::Pos2)>,
    tab_offset: f32,
    tab_layout: Option<(usize, f32, f32, f32)>,
    workspace: Tool,
    rail_visible: bool,
    page_layout: PageLayout,
    preferred_rail_visible: bool,
    rail_width: workspace::SidebarWidth,
    reader_width: workspace::SidebarWidth,
    large_pdf: Option<opening::LargePdf>,
    password_prompt: Option<PasswordPrompt>,
    password_save: Option<PasswordSaveDialog>,
    pdf_tool: Option<PdfTool>,
    watermark: Option<super::watermark::Form>,
    // Session-only drafts, including protected input passwords, never enter egui storage.
    drafts: HashMap<Tool, ToolDraft>,
    source_cleared: bool,
    batch_options: Option<BatchOptions>,
    job: Option<super::background::Job>,
    print_options: Option<PrintOptions>,
    #[cfg(target_os = "macos")]
    native_print: Option<std::sync::mpsc::Receiver<bool>>,
    retry_tool: Option<Tool>,
    insert_seal: Option<super::watermark::InsertSeal>,
    text_editor: Option<text_box::Editor>,
    text_style: text_box::Style,
    edit_dialog: Option<editing::Dialog>,
    insert_pages: Option<insert_pages::InsertDialog>,
    organize_grid: page_workspace::Grid,
    extract_grid: page_workspace::Grid,
    split_grid: page_workspace::Grid,
    merge_grid: merge_workspace::MergeGrid,
    close_request: Option<CloseRequest>,
    page_number_dialog: Option<PageNumberDialog>,
    other_windows: bool,
    window_paths: Arc<[PathBuf]>,
    allow_close: bool,
    error: Option<String>,
    error_notice: Option<String>,
    success_notice: Option<(String, std::time::Instant)>,
}

impl<'engine> Reader<'engine> {
    pub(super) fn new(
        engine: Result<&'engine Arc<Pdfium>, &'engine str>,
        pending_inputs: VecDeque<PathBuf>,
        storage: Option<&dyn eframe::Storage>,
        context: &egui::Context,
    ) -> Self {
        Self::create(engine, pending_inputs, storage, context, None)
    }
    fn create(
        engine: Result<&'engine Arc<Pdfium>, &'engine str>,
        pending_inputs: VecDeque<PathBuf>,
        storage: Option<&dyn eframe::Storage>,
        context: &egui::Context,
        parent: Option<&Self>,
    ) -> Self {
        let appearance = parent.map_or_else(|| appearance::load(storage), |r| r.appearance);
        if parent.is_none() {
            appearance::apply(context, appearance);
        }
        Self {
            engine,
            ocr_engine: ocr::Engine::find(),
            ocr_worker: None,
            #[cfg(windows)]
            startup_window: None,
            picker: None,
            opener: None,
            opening: None,
            cancel_picker: false,
            pending_inputs,
            presentation: presentation::Presentation::load(storage),
            inbox: None,
            settings: None,
            language: parent.map_or_else(|| Preference::load(storage), |r| r.language.clone()),
            #[cfg(target_os = "macos")]
            native_menu: None,
            appearance,
            #[cfg(target_os = "linux")]
            desktop_theme: Default::default(),
            #[cfg(target_os = "linux")]
            caption: Default::default(),
            association: None,
            association_prompt: association::Prompt::new(context, storage),
            about: if parent.is_none() {
                super::updates::About::new(context, storage)
            } else {
                super::updates::About::idle(storage)
            },
            update_download: None,
            prepared_update: None,
            install_update_automatically: false,
            office_install_prompt: None,
            office_source: None,
            highlight_color: highlight::Color::load(storage),
            documents: Vec::new(),
            active: None,
            drag_tab: None,
            detach: None,
            tab_offset: 0.0,
            tab_layout: None,
            workspace: Tool::Reader,
            rail_visible: true,
            page_layout: storage
                .and_then(|s| eframe::get_value(s, PAGE_LAYOUT_KEY))
                .unwrap_or_default(),
            preferred_rail_visible: storage
                .and_then(|storage| eframe::get_value(storage, TOOL_SIDEBAR_VISIBLE_KEY))
                .unwrap_or(true),
            rail_width: workspace::SidebarWidth::load(
                storage,
                "pdfsee.tools.width",
                200.0,
                156.0,
                300.0,
            ),
            reader_width: workspace::SidebarWidth::load(
                storage,
                "pdfsee.navigation.width",
                160.0,
                112.0,
                240.0,
            ),
            large_pdf: None,
            password_prompt: None,
            password_save: None,
            pdf_tool: None,
            watermark: None,
            drafts: HashMap::new(),
            source_cleared: false,
            batch_options: None,
            job: None,
            print_options: None,
            #[cfg(target_os = "macos")]
            native_print: None,
            retry_tool: None,
            insert_seal: None,
            text_editor: None,
            text_style: Default::default(),
            edit_dialog: None,
            insert_pages: None,
            organize_grid: Default::default(),
            extract_grid: Default::default(),
            split_grid: Default::default(),
            merge_grid: Default::default(),
            close_request: None,
            page_number_dialog: None,
            other_windows: false,
            window_paths: Arc::default(),
            allow_close: false,
            error: None,
            error_notice: engine.err().map(str::to_owned),
            success_notice: None,
        }
    }

    fn next_input_index(&self) -> Option<usize> {
        if self.pending_inputs.is_empty()
            || self.insert_seal.is_some()
            || self.text_editor.is_some()
            || self.edit_dialog.is_some()
            || !self.modal_allowed()
        {
            return None;
        }
        if self.pdf_tool.is_none() && self.batch_options.is_none() {
            return Some(0);
        }
        // A deferred conversion must not block a PDF opened from the file manager.
        self.pending_inputs.iter().position(|path| {
            path.extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case("pdf"))
        })
    }

    fn open_pending_inputs(&mut self, context: &egui::Context) {
        let mut errors = Vec::new();
        while let Some(index) = self.next_input_index() {
            let Some(path) = self.pending_inputs.remove(index) else {
                break;
            };
            self.error = None;
            self.open_input(context, path);
            if let Some(error) = self.error.take() {
                errors.push(error);
            }
        }
        if !errors.is_empty() {
            self.error = Some(errors.join("\n"));
        }
    }

    fn open_input(&mut self, context: &egui::Context, path: PathBuf) {
        if super::image_convert::supports(&path) {
            self.open_images_tool(vec![path]);
        } else if pdfsee::office::supports(&path) {
            self.convert_office_document(context, path);
        } else {
            self.open_for(context, path, None, OpenTarget::Reader);
        }
    }

    fn open_images_tool(&mut self, inputs: Vec<PathBuf>) {
        self.choose_workspace(Tool::Images);
        if let Some(PdfTool::Images {
            inputs: existing, ..
        }) = &mut self.pdf_tool
        {
            existing.extend(inputs);
        }
    }

    fn activate_opened_pdf(&mut self, context: &egui::Context, index: usize, target: OpenTarget) {
        if matches!(target, OpenTarget::Reader) && self.workspace != Tool::Reader {
            self.choose_workspace(Tool::Reader);
        }
        self.activate(context, Some(index));
        self.use_current_pdf();
    }

    fn active_document(&self) -> Option<&OpenDocument<'engine>> {
        self.active.and_then(|index| self.documents.get(index))
    }

    fn activate(&mut self, context: &egui::Context, index: Option<usize>) {
        let switch = self.active != index && self.workspace.uses_pdf_source();
        if switch {
            self.stash_tool();
        }
        // Keep settings for inactive tabs without holding each full-page preview.
        if let Some(old) = self.active.filter(|&old| Some(old) != index) {
            // Do not multiply the active cache allowance across background tabs.
            let previous = &mut self.documents[old];
            let current = usize::from(previous.page);
            previous.trim_reader_cache(current..current + 1, 0);
            for draft in previous.tool_drafts.values_mut() {
                if let ToolDraft::Watermark(form) = draft {
                    form.discard_preview();
                }
            }
        }
        self.set_active_tab(context, index);
        if switch {
            self.restore_tool();
        }
    }

    fn set_active_tab(&mut self, context: &egui::Context, index: Option<usize>) {
        // The empty workspace exposes the tools without changing the reading preference.
        if self.active.is_some() != index.is_some() {
            self.rail_visible = index.is_none() || self.preferred_rail_visible;
        }
        self.active = index;
        self.tab_layout = None;
        self.error = None;
        let title = self.window_title();
        context.send_viewport_cmd(egui::ViewportCommand::Title(title));
        #[cfg(target_os = "macos")]
        if let Some(menu) = &self.native_menu {
            menu.update_password_menu(self.password_action_title(), self.has_opening_password());
        }
    }

    fn window_title(&self) -> String {
        self.active_document()
            .and_then(|open| open.path.file_name())
            .map_or_else(
                || "PDFSee".to_owned(),
                |name| name.to_string_lossy().into_owned(),
            )
    }

    fn workspace_can_switch(&self) -> bool {
        self.picker.is_none()
            && self.opening.is_none()
            && self.engine.is_ok()
            && self.large_pdf.is_none()
            && self.password_prompt.is_none()
            && self.password_save.is_none()
            && self.error_notice.is_none()
            && self.office_install_prompt.is_none()
            && self.job.is_none()
            && self.print_options.is_none()
            && !self.has_blocking_edit_dialog()
            && self.close_request.is_none()
            && self.page_number_dialog.is_none()
            && !self
                .watermark
                .as_ref()
                .is_some_and(super::watermark::Form::confirming)
    }

    fn source_index(&self) -> Option<usize> {
        self.active.filter(|_| !self.source_cleared)
    }

    fn source_document(&self) -> Option<&OpenDocument<'engine>> {
        self.source_index().and_then(|i| self.documents.get(i))
    }

    fn current_grid(&mut self) -> Option<&mut page_workspace::Grid> {
        match self.workspace {
            Tool::Organize => Some(&mut self.organize_grid),
            Tool::Extract => Some(&mut self.extract_grid),
            Tool::Split => Some(&mut self.split_grid),
            _ => None,
        }
    }

    // Single-document drafts belong to the open tab, so closing or renumbering
    // tabs cannot transfer settings to a different PDF. Merge and Images are global.
    fn stash_tool(&mut self) {
        let draft = if let Some(form) = self.pdf_tool.take() {
            let grid = self.current_grid().map(|grid| {
                grid.suspend();
                Box::new(std::mem::take(grid))
            });
            ToolDraft::Pdf(form, grid)
        } else if let Some(form) = self.batch_options.take() {
            ToolDraft::Batch(form)
        } else if let Some(form) = self.watermark.take() {
            ToolDraft::Watermark(Box::new(form))
        } else {
            return;
        };
        if self.workspace.uses_pdf_source() {
            if self.source_cleared {
                return;
            }
            if let Some(i) = self.active {
                self.documents[i].tool_drafts.insert(self.workspace, draft);
                return;
            }
        }
        // The merge list is shared, but an empty list should only seed a PDF
        // that has not already been cleared or removed in this tab.
        if matches!(&draft, ToolDraft::Pdf(PdfTool::Merge { paths, .. }, _) if paths.is_empty()) {
            if let Some(i) = self.active {
                self.documents[i]
                    .tool_drafts
                    .insert(Tool::Merge, ToolDraft::Cleared);
            }
        }
        self.drafts.insert(self.workspace, draft);
    }

    fn restore_tool(&mut self) {
        self.source_cleared = false;
        let tool = self.workspace;
        let draft = match self.active {
            Some(i) if tool.uses_pdf_source() => self.documents[i].tool_drafts.remove(&tool),
            _ => self.drafts.remove(&tool),
        };
        match draft {
            Some(ToolDraft::Cleared) => self.clear_workspace(),
            Some(ToolDraft::Pdf(form, grid)) => {
                self.pdf_tool = Some(form);
                if let (Some(slot), Some(grid)) = (self.current_grid(), grid) {
                    *slot = *grid;
                }
            }
            Some(ToolDraft::Batch(form)) => self.batch_options = Some(form),
            Some(ToolDraft::Watermark(form)) => self.watermark = Some(*form),
            None => self.init_workspace(),
        }
        if tool == Tool::Merge
            && matches!(&self.pdf_tool, Some(PdfTool::Merge { paths, .. }) if paths.is_empty())
            && self
                .active_document()
                .is_some_and(|doc| !doc.tool_drafts.contains_key(&tool))
        {
            self.add_current_to_merge();
        }
    }

    fn use_current_pdf(&mut self) {
        let Some(index) = self.active.filter(|_| self.source_cleared) else {
            return;
        };
        self.error = None;
        let drafts = &mut self.documents[index].tool_drafts;
        match drafts.get(&self.workspace) {
            Some(ToolDraft::Cleared) => {
                drafts.remove(&self.workspace);
                self.source_cleared = false;
            }
            // Closing the previous tab left the neighbouring tab's draft intact.
            Some(_) => self.restore_tool(),
            None => self.source_cleared = false,
        }
    }

    fn choose_workspace(&mut self, tool: Tool) {
        self.error = None;
        if self.workspace == tool {
            return;
        }
        self.stash_tool();
        self.merge_grid.suspend();
        self.workspace = tool;
        self.restore_tool();
    }

    fn clear_workspace(&mut self) {
        self.source_cleared = self.workspace.uses_pdf_source();
        if self.source_cleared {
            if let Some(i) = self.active {
                self.documents[i]
                    .tool_drafts
                    .insert(self.workspace, ToolDraft::Cleared);
            }
        }
        self.reset_tool_settings();
    }

    fn reset_tool_settings(&mut self) {
        match self.workspace {
            Tool::Office => self.office_source = None,
            Tool::Organize => self.organize_grid = Default::default(),
            Tool::Extract => self.extract_grid = Default::default(),
            Tool::Split => self.split_grid = Default::default(),
            Tool::Merge => self.merge_grid = Default::default(),
            Tool::Watermark | Tool::Seal => self.watermark = None,
            _ => {}
        }
        self.error = None;
        self.init_workspace();
    }

    fn init_workspace(&mut self) {
        let tool = self.workspace;
        match tool {
            Tool::Reader | Tool::Office => {}
            Tool::Seal => {
                self.watermark
                    .get_or_insert_with(crate::watermark::Form::seal);
            }
            Tool::Watermark => {
                self.watermark.get_or_insert_with(Default::default);
            }
            Tool::Merge => {
                self.pdf_tool = Some(PdfTool::Merge {
                    paths: Vec::new(),
                    passwords: HashMap::new(),
                    options: super::merge_pdf::Options {
                        bookmarks: super::merge_pdf::Bookmarks::Discard,
                        ..Default::default()
                    },
                });
            }
            Tool::Images => {
                self.pdf_tool = Some(PdfTool::Images {
                    inputs: Vec::new(),
                    order: Default::default(),
                    paper: super::image_convert::Paper::Original,
                })
            }
            Tool::Compress => {
                self.pdf_tool = Some(PdfTool::Compress(super::compress_pdf::Level::Balanced))
            }
            Tool::Split => {
                self.pdf_tool = Some(PdfTool::Split(split::Settings::new()));
            }
            Tool::Extract | Tool::Organize => {
                self.pdf_tool = Some(PdfTool::ExportPages {
                    range: String::new(),
                    rotation: PdfPageRenderRotation::None,
                });
            }
            _ => {
                let format = match tool {
                    Tool::Pages => batch_export::Format::Pages,
                    Tool::LongImage => batch_export::Format::LongImage,
                    Tool::ImagePdf => batch_export::Format::ImagePdf,
                    Tool::Slides => batch_export::Format::Slides,
                    Tool::Word => batch_export::Format::Word,
                    _ => return,
                };
                self.batch_options = Some(BatchOptions {
                    format,
                    custom_range: false,
                    range: String::new(),
                });
            }
        }
    }

    fn has_blocking_edit_dialog(&self) -> bool {
        self.settings.is_some()
            || self.insert_pages.is_some()
            || (self.workspace == Tool::Organize && self.organize_grid.confirming())
            || (self.workspace == Tool::Extract && self.extract_grid.confirming())
            || (self.workspace == Tool::Split && self.split_grid.confirming())
            || (self.workspace == Tool::Merge && self.merge_grid.confirming())
            || matches!(
                self.edit_dialog,
                Some(editing::Dialog::Annotations { .. } | editing::Dialog::DeletePage(_))
            )
    }

    fn editing_allowed(&self) -> bool {
        self.pdf_tool.is_none() && self.batch_options.is_none() && self.modal_allowed()
    }

    fn start_association(&mut self, context: &egui::Context) {
        if self.association.is_none() {
            match association::Request::start(context) {
                Ok(request) => self.association = Some(request),
                Err(error) => self.error = Some(error),
            }
        }
    }

    fn about_allowed(&self) -> bool {
        !self.allow_close
            && self.modal_allowed()
            && self.edit_dialog.is_none()
            && self.update_download.is_none()
    }

    fn modal_allowed(&self) -> bool {
        self.picker.is_none()
            && self.opening.is_none()
            && self.large_pdf.is_none()
            && self.password_prompt.is_none()
            && self.password_save.is_none()
            && self.error_notice.is_none()
            && self.office_install_prompt.is_none()
            && self.job.is_none()
            && self.print_options.is_none()
            && !self.has_blocking_edit_dialog()
            && self.close_request.is_none()
            && self.page_number_dialog.is_none()
            && !self
                .watermark
                .as_ref()
                .is_some_and(super::watermark::Form::confirming)
    }

    fn finish_seal(&mut self, context: &egui::Context, confirm: bool) {
        if let Some(seal) = self.insert_seal.take() {
            if confirm && seal.changed() {
                self.error = self.apply_edit(context, seal.edit()).err();
            }
            context.request_repaint();
        }
    }

    fn apply_edit(&mut self, context: &egui::Context, edit: pdf::Edit<'_>) -> Result<(), String> {
        let index = self.active.ok_or("Open a PDF first.")?;
        self.apply_edit_at(context, index, edit)
    }

    fn apply_edit_at(
        &mut self,
        context: &egui::Context,
        index: usize,
        edit: pdf::Edit<'_>,
    ) -> Result<(), String> {
        let engine = self.engine.map_err(str::to_owned)?;
        let open = &mut self.documents[index];
        let (staged, snapshot) =
            open.document
                .edited(engine, open.password.as_deref(), open.page, edit)?;
        let page = edit.visible_page(open.page, open.document.page_count(), staged.page_count());
        let texture = load_texture(context, &staged, page).map_err(|error| error.to_string())?;
        // Only a contiguous run of organizer edits can be reset. Never roll
        // back a later annotation, reader edit or save in another workspace.
        if self.workspace == Tool::Organize
            && matches!(
                edit,
                pdf::Edit::MovePage(_)
                    | pdf::Edit::DeletePage(_)
                    | pdf::Edit::RotateAt(_)
                    | pdf::Edit::InsertSized { .. }
                    | pdf::Edit::InsertFiles { .. }
            )
        {
            if open.organize_base.is_none() {
                open.organize_base = Some(UndoEntry {
                    snapshot: snapshot.try_clone()?,
                    scope: pdf::EditScope::Document,
                    page: open.page,
                    revision: open.revision,
                });
            }
        } else {
            open.organize_base = None;
        }
        open.has_seals |= matches!(edit, pdf::Edit::InsertSeal(_));
        open.accept_edit(staged, snapshot, texture, page, edit.scope());
        Ok(())
    }

    fn undo_edit(&mut self, context: &egui::Context) {
        let Some(index) = self.active else { return };
        self.undo_edit_at(context, index);
    }

    fn undo_edit_at(&mut self, context: &egui::Context, index: usize) {
        self.restore_edit(context, index, false);
    }

    fn reset_page_edits(&mut self, context: &egui::Context, index: usize) {
        self.restore_edit(context, index, true);
        if self.documents[index].organize_base.is_none() {
            self.reset_tool_settings();
        }
    }

    fn restore_edit(&mut self, context: &egui::Context, index: usize, reset: bool) {
        let open = &mut self.documents[index];
        let entry = if reset {
            open.organize_base.as_mut()
        } else {
            open.undo.back_mut()
        };
        let Some(entry) = entry else {
            return;
        };
        let Ok(engine) = self.engine else { return };
        let staged = entry
            .snapshot
            .restore(engine, open.password.as_deref())
            .and_then(|document| {
                let texture = load_texture(context, &document, entry.page)
                    .map_err(|error| error.to_string())?;
                Ok((document, texture))
            });
        match staged {
            Ok((document, texture)) => {
                let scope = entry.scope;
                let previous_texture = open.texture.replace(texture);
                if scope != pdf::EditScope::Document && open.page != entry.page {
                    if let Some(texture) = previous_texture {
                        open.adjacent_pages.insert(
                            open.page,
                            (RenderSize::Full, Some(CachedBitmap::Texture(texture))),
                        );
                    }
                }
                open.document = document;
                open.page_image = None;
                open.selection_bounds = None;
                open.scroll_to_page |= open.page != entry.page;
                open.page = entry.page;
                open.revision = entry.revision;
                if reset {
                    open.undo.retain(|edit| edit.revision < open.revision);
                } else {
                    open.undo.pop_back();
                }
                if open
                    .organize_base
                    .as_ref()
                    .is_some_and(|base| open.revision <= base.revision)
                {
                    open.organize_base = None;
                }
                open.clear_page_caches(scope);
                self.error = None;
            }
            Err(error) => self.error = Some(error),
        }
    }

    fn save_tab(&mut self, index: usize) -> Result<(), String> {
        let open = &mut self.documents[index];
        if open.dirty() {
            open.source_version = open
                .document
                .save_in_place(&open.path, open.source_version)
                .map_err(|error| format!("{}: {error}", open.path.display()))?;
            open.saved_revision = open.revision;
            open.organize_base = None;
            self.notify_success(tr("Saved", "已保存"));
        }
        Ok(())
    }

    fn begin_password_save(&mut self, save_as: bool) {
        if let Some(open) = self.active_document() {
            let require_password = !save_as || open.password.is_some();
            self.error = None;
            self.password_save = Some(PasswordSaveDialog {
                save_as,
                require_password,
                ..Default::default()
            });
        }
    }

    fn save_copy_for_tab(
        &mut self,
        context: &egui::Context,
        index: usize,
        destination: PathBuf,
    ) -> Result<(), String> {
        let open = &self.documents[index];
        let version = open.document.save_edited_copy(&open.path, &destination)?;
        self.finish_saved_document(context, index, destination, version);
        self.notify_success(tr("Copy saved", "已保存副本"));
        Ok(())
    }

    fn copy_dialog(&self, index: usize, suffix: &str) -> FileDialog {
        let open = &self.documents[index];
        let stem = open
            .path
            .file_stem()
            .unwrap_or(open.path.as_os_str())
            .to_string_lossy();
        FileDialog::pdf().save(format!("{stem}-{suffix}.pdf"))
    }

    fn validate_copy_path(&self, destination: &std::path::Path) -> Result<(), String> {
        if !destination
            .extension()
            .is_some_and(|extension| extension.eq_ignore_ascii_case("pdf"))
        {
            return Err(tr(
                "Choose a filename ending in .pdf.",
                "请选择以 .pdf 结尾的文件名。",
            )
            .into());
        }
        if destination.canonicalize().is_ok_and(|existing| {
            self.window_paths.contains(&existing)
                || self
                    .documents
                    .iter()
                    .any(|document| document.path == existing)
        }) {
            return Err(tr(
                "Choose a destination that is not open in a tab.",
                "请选择未在标签页中打开的文件作为保存位置。",
            )
            .into());
        }
        Ok(())
    }

    fn finish_saved_document(
        &mut self,
        context: &egui::Context,
        index: usize,
        destination: PathBuf,
        version: pdf::SourceVersion,
    ) {
        let open = &mut self.documents[index];
        open.path = destination
            .canonicalize()
            .unwrap_or_else(|_| destination.clone());
        open.source_version = version;
        open.saved_revision = open.revision;
        open.organize_base = None;
        if self.active == Some(index) {
            self.activate(context, Some(index));
        }
    }

    fn open_note(&mut self, index: usize, marker: egui::Rect) {
        let Some(open) = self.active_document() else {
            return;
        };
        match open.document.annotations(open.page) {
            Ok(annotations) => {
                if let Some(note) = annotations.into_iter().find(|item| item.index == index) {
                    if let Some(text) = note.note {
                        self.error = None;
                        self.edit_dialog = Some(editing::Dialog::Note {
                            point: (0, 0),
                            index: Some(index),
                            marker,
                            bounds: None,
                            editing: false,
                            editable: note.editable,
                            focus: false,
                            original: text.clone(),
                            text,
                        });
                    }
                }
            }
            Err(error) => self.error = Some(error),
        }
    }

    fn open_highlight(
        &mut self,
        index: usize,
        anchor: egui::Pos2,
        color: Option<highlight::Color>,
    ) {
        let rectangles = self
            .active_document()
            .and_then(|open| open.document.highlight_rectangles(open.page, index).ok())
            .unwrap_or_default();
        self.error = None;
        self.edit_dialog = Some(editing::Dialog::Highlight {
            index,
            rectangles,
            color,
            color_menu_open: false,
            anchor,
            bounds: None,
        });
    }

    fn open_page_annotations(&mut self, row: usize) {
        let Some(doc) = self.active_document() else {
            return;
        };
        let Ok(engine) = self.engine else { return };
        match doc.document.annotation_list(engine, doc.page) {
            Ok(items) => {
                let current = items.get(row).or_else(|| items.last());
                self.edit_dialog = Some(editing::Dialog::Annotations {
                    page: doc.page,
                    selected: current.map(|item| item.index),
                    text: current
                        .and_then(|item| item.note.clone())
                        .unwrap_or_default(),
                    items,
                });
                self.error = None;
            }
            Err(error) => self.error = Some(error),
        }
    }

    fn show_edit_dialog(&mut self, context: &egui::Context) {
        let Some(mut dialog) = self.edit_dialog.take() else {
            return;
        };
        let Some(open) = self.active_document() else {
            return;
        };
        let highlighting = matches!(dialog, editing::Dialog::Highlight { .. })
            && matches!(
                open.page_tool,
                Some(editing::PageTool::HighlightText { .. })
            );
        let mut visible = true;
        if let Some(action) = editing::show(&mut dialog, context, &mut visible) {
            match self.apply_edit(context, action.as_edit()) {
                Ok(()) => {
                    if let editing::EditAction::RecolorHighlight(_, color) = action {
                        self.highlight_color = color;
                    }
                    if let editing::Dialog::Annotations {
                        items, selected, ..
                    } = &dialog
                    {
                        // PDFium renumbers annotations after deletion. Keep the list
                        // position and read back the new indices and appearance.
                        let row = items
                            .iter()
                            .position(|item| Some(item.index) == *selected)
                            .unwrap_or_default();
                        self.open_page_annotations(row);
                        context.request_repaint();
                        return;
                    }
                    if highlighting {
                        if let Some(index) = self.active {
                            self.documents[index].page_tool =
                                Some(editing::PageTool::HighlightText {
                                    anchor: None,
                                    color: self.highlight_color,
                                });
                        }
                    }
                    self.error = None;
                    return;
                }
                Err(error) => {
                    self.error = Some(error);
                    visible = true;
                    if context.input(|input| input.viewport().close_requested()) {
                        context.send_viewport_cmd(egui::ViewportCommand::CancelClose);
                    }
                }
            }
        }
        if visible {
            self.edit_dialog = Some(dialog);
        } else {
            self.error = None;
        }
    }

    fn request_page_deletion(&mut self, page: u16) {
        self.error = None;
        self.edit_dialog = Some(editing::Dialog::DeletePage(page));
    }

    fn choose_pages_to_insert(&mut self, gap: u16) {
        if let Some(index) = self.active {
            self.choose_insert_at(index, gap);
        }
    }

    fn request_close_tab(&mut self, context: &egui::Context, index: usize) {
        if self.documents[index].dirty() {
            self.close_request = Some(CloseRequest::Tab(index));
        } else {
            self.close_tab(context, index);
        }
    }

    fn close_tab(&mut self, context: &egui::Context, index: usize) {
        // Do not turn a close into an implicit selection of the neighbouring PDF.
        if self.active == Some(index) && self.workspace.uses_pdf_source() {
            self.clear_workspace();
        }
        self.documents.remove(index);
        let active = self.active.and_then(|active| {
            if self.documents.is_empty() {
                None
            } else if active > index {
                Some(active - 1)
            } else {
                Some(active.min(self.documents.len() - 1))
            }
        });
        self.set_active_tab(context, active);
    }

    fn request_app_close(&mut self, context: &egui::Context) {
        if self.close_request.is_some() {
            return;
        }
        let pending = self
            .edit_dialog
            .as_ref()
            .and_then(editing::Dialog::pending_note_edit);
        if let Some(edit) = pending.as_ref().map(editing::EditAction::as_edit) {
            if let Err(error) = self.apply_edit(context, edit) {
                self.error = Some(error);
                return;
            }
        }
        self.edit_dialog = None;
        if self.documents.iter().any(OpenDocument::dirty) {
            self.close_request = Some(CloseRequest::App);
        } else {
            self.finish_close(context, CloseRequest::App);
        }
    }

    fn show_close_prompt(&mut self, context: &egui::Context) {
        if context.input(|input| input.viewport().close_requested())
            && self.text_editor.is_none()
            && !self.allow_close
            && !matches!(
                self.edit_dialog,
                Some(editing::Dialog::Note { editing: true, .. })
            )
            && self.documents.iter().any(OpenDocument::dirty)
        {
            context.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            self.close_request = Some(CloseRequest::App);
        }
        let Some(request) = self.close_request else {
            return;
        };
        let dirty: Vec<_> = match request {
            CloseRequest::Tab(index) => vec![index],
            _ => self
                .documents
                .iter()
                .enumerate()
                .filter_map(|(index, open)| open.dirty().then_some(index))
                .collect(),
        };
        let name = if let [index] = dirty.as_slice() {
            let path = &self.documents[*index].path;
            path.file_name()
                .unwrap_or(path.as_os_str())
                .to_string_lossy()
        } else {
            format!(
                "{} {}",
                dirty.len(),
                tr("documents with unsaved changes", "份文档有未保存的改动"),
            )
            .into()
        };
        let palette = workspace::Palette::new(context);
        let modal = workspace::show_dialog(context, "save-close-confirmation", |ui| {
            let width = (context.screen_rect().width() - 64.0).clamp(270.0, 472.0);
            ui.set_width(width);
            ui.set_min_height(128.0);
            ui.horizontal_top(|ui| {
                egui::Frame::new()
                    .fill(palette.selected)
                    .corner_radius(8)
                    .inner_margin(10)
                    .show(ui, |ui| {
                        ui.add(
                            workspace::image(ui.ctx(), workspace::Tool::Word.icon(), 20.0)
                                .tint(palette.icon_accent),
                        );
                    });
                ui.add_space(4.0);
                ui.vertical(|ui| {
                    ui.label(
                        egui::RichText::new(tr("Save changes?", "要保存更改吗？"))
                            .size(18.0)
                            .family(egui::FontFamily::Name("ui-bold".into()))
                            .color(palette.label),
                    );
                    ui.add_space(1.0);
                    ui.add(
                        egui::Label::new(
                            egui::RichText::new(name.as_ref())
                                .size(14.0)
                                .color(palette.label),
                        )
                        .truncate(),
                    )
                    .on_hover_text(name.as_ref());
                });
            });
            let button_height = workspace::DIALOG_BUTTON_HEIGHT;
            let space_to_bottom = ui.min_rect().bottom() - ui.cursor().top();
            ui.add_space((space_to_bottom - button_height - 12.).max(10.));
            workspace::dialog_footer(ui, |ui| {
                let save = workspace::dialog_button(ui, tr("Save", "保存"), true, true).clicked();
                let copy =
                    workspace::dialog_button(ui, tr("Save As…", "另存为…"), false, true).clicked();
                let cancel =
                    workspace::dialog_button(ui, tr("Cancel", "取消"), false, true).clicked();
                let discard =
                    workspace::discard_button(ui, tr("Discard changes", "放弃改动")).clicked();
                (discard, save, copy, cancel)
            })
        });
        let (discard, save, copy, cancel) = modal.inner;
        let enter = modal.is_top_modal
            && context.memory(|m| m.focused().is_none())
            && context.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Enter));
        if cancel || modal.dismissed {
            self.close_request = None;
        } else if discard {
            self.finish_close(context, request);
        } else if save || enter || copy {
            if copy {
                self.save_copies_before_close(context, request, dirty.into());
                return;
            }
            for index in dirty {
                if let Err(error) = self.save_tab(index) {
                    self.error = Some(error);
                    return;
                }
            }
            self.error = None;
            self.finish_close(context, request);
        }
    }

    fn save_copies_before_close(
        &mut self,
        ctx: &egui::Context,
        request: CloseRequest,
        mut pending: VecDeque<usize>,
    ) {
        let Some(index) = pending.pop_front() else {
            self.error = None;
            self.finish_close(ctx, request);
            return;
        };
        self.choose_file(
            self.copy_dialog(index, "edited"),
            move |reader, ctx, path| {
                reader.validate_copy_path(&path)?;
                reader.save_copy_for_tab(ctx, index, path)?;
                reader.save_copies_before_close(ctx, request, pending);
                Ok(())
            },
        );
    }

    fn finish_close(&mut self, context: &egui::Context, request: CloseRequest) {
        self.close_request = None;
        match request {
            CloseRequest::Tab(index) => self.close_tab(context, index),
            CloseRequest::InstallUpdate => {
                if let Some((update, directory)) = self.prepared_update.take() {
                    #[cfg(target_os = "macos")]
                    let keep_package = matches!(&update, PendingUpdate::DiskImage(_));
                    #[cfg(not(target_os = "macos"))]
                    let keep_package = true;
                    match update.launch() {
                        Ok(()) => {
                            if keep_package {
                                // The external installer may open the package after PDFSee exits.
                                let _ = directory.keep();
                            }
                            self.allow_close = true;
                            context.send_viewport_cmd(egui::ViewportCommand::Close);
                        }
                        Err(error) => self.about.show_download_error(format!(
                            "{}: {error}",
                            tr("Could not start installation", "无法启动安装"),
                        )),
                    }
                }
            }
            CloseRequest::App => {
                self.allow_close = true;
                if !self.other_windows {
                    context.send_viewport_cmd(egui::ViewportCommand::Close);
                }
            }
        }
    }

    fn edit_menu(&mut self, ui: &mut egui::Ui, context: &egui::Context) {
        menu_style::rows(ui);
        let Some(index) = self.active else { return };
        let selected_text = self.documents[index]
            .selection
            .selected_text()
            .map(str::to_owned);
        if ui
            .add_enabled(
                selected_text.is_some(),
                menu_style::button(ui, tr("Copy", "复制"), toolbar_icon!("copy")),
            )
            .clicked()
        {
            if let Some(text) = selected_text {
                context.copy_text(text);
            }
            ui.close_menu();
            return;
        }
        if ui
            .add(menu_style::button(
                ui,
                tr("Add Watermark…", "添加水印…"),
                Tool::Watermark.icon(),
            ))
            .clicked()
        {
            self.choose_workspace(Tool::Watermark);
            ui.close_menu();
            return;
        }
        if ui
            .add(menu_style::button(
                ui,
                tr("Rotate view", "旋转视图"),
                toolbar_icon!("rotate-cw"),
            ))
            .clicked()
        {
            let open = &mut self.documents[index];
            open.orientation = open.orientation.clockwise();
            open.page_tool = None;
            ui.close_menu();
        }
        if let Some(color) = menu_style::submenu(
            ui,
            tr("Highlight color", "高亮颜色"),
            toolbar_icon!("palette"),
            |ui| highlight::Color::options(ui, Some(self.highlight_color)),
        )
        .flatten()
        {
            self.highlight_color = color;
        }
        let open = &self.documents[index];
        if ui
            .add(menu_style::button(
                ui,
                tr("Add note", "添加便签"),
                toolbar_icon!("sticky-note"),
            ))
            .clicked()
        {
            self.error = None;
            self.documents[index].page_tool = Some(editing::PageTool::AddNote);
            ui.close_menu();
        } else if ui
            .add(menu_style::button(
                ui,
                tr("Highlight area", "高亮区域"),
                toolbar_icon!("highlighter"),
            ))
            .clicked()
        {
            self.error = None;
            self.documents[index].page_tool = Some(editing::PageTool::HighlightArea {
                anchor: None,
                color: self.highlight_color,
            });
            ui.close_menu();
        } else if ui
            .add(menu_style::button(
                ui,
                tr("Page annotations…", "页面批注…"),
                toolbar_icon!("message-square-text"),
            ))
            .clicked()
        {
            self.open_page_annotations(0);
            ui.close_menu();
        } else if ui
            .add_enabled(
                !open.selection.rectangles().is_empty(),
                menu_style::button(
                    ui,
                    tr("Highlight selection", "高亮所选文字"),
                    toolbar_icon!("highlighter"),
                ),
            )
            .clicked()
        {
            let rectangles = open.selection.rectangles().to_vec();
            self.error = self
                .apply_edit(
                    context,
                    pdf::Edit::Highlight {
                        rectangles: &rectangles,
                        color: self.highlight_color,
                    },
                )
                .err();
            ui.close_menu();
        } else if ui
            .add_enabled(
                open.document.page_count() > 1,
                menu_style::button(
                    ui,
                    tr("Delete current page…", "删除当前页…"),
                    toolbar_icon!("close"),
                ),
            )
            .clicked()
        {
            self.request_page_deletion(open.page);
            ui.close_menu();
        } else if ui
            .add(menu_style::button(
                ui,
                tr("Rotate current page clockwise", "顺时针旋转当前页"),
                toolbar_icon!("rotate-cw"),
            ))
            .clicked()
        {
            self.error = self.apply_edit(context, pdf::Edit::RotatePage).err();
            ui.close_menu();
        } else if ui
            .add_enabled(
                open.document.page_count() > 1,
                menu_style::button(
                    ui,
                    tr("Move current page…", "移动当前页…"),
                    toolbar_icon!("arrow-right"),
                ),
            )
            .clicked()
        {
            self.error = None;
            self.page_number_dialog = Some(PageNumberDialog::new(PageNumberAction::Move));
            ui.close_menu();
        } else if ui
            .add(menu_style::button(
                ui,
                tr("Insert before current page…", "在当前页前插入…"),
                toolbar_icon!("chevron-up"),
            ))
            .clicked()
        {
            ui.close_menu();
            self.choose_pages_to_insert(open.page);
        } else if ui
            .add(menu_style::button(
                ui,
                tr("Insert after current page…", "在当前页后插入…"),
                toolbar_icon!("chevron-down"),
            ))
            .clicked()
        {
            ui.close_menu();
            self.choose_pages_to_insert(open.page + 1);
        } else if ui
            .add_enabled(
                !open.undo.is_empty(),
                menu_style::button(
                    ui,
                    tr("Undo last edit", "撤销上次编辑"),
                    toolbar_icon!("undo-2"),
                ),
            )
            .clicked()
        {
            self.undo_edit(context);
            ui.close_menu();
        } else if ui
            .add_enabled(
                open.dirty(),
                menu_style::button(ui, tr("Save", "保存"), toolbar_icon!("save")),
            )
            .clicked()
        {
            self.error = self.save_tab(index).err();
            ui.close_menu();
        } else if ui
            .add_enabled(
                open.dirty(),
                menu_style::button(
                    ui,
                    tr("Save edited copy…", "另存编辑后的副本…"),
                    toolbar_icon!("save-all"),
                ),
            )
            .clicked()
        {
            self.begin_password_save(true);
            ui.close_menu();
        }
    }

    fn open_feedback(context: &egui::Context) {
        context.open_url(egui::OpenUrl::new_tab(super::updates::FEEDBACK_URL));
    }

    fn toggle_tool_sidebar(&mut self) {
        self.rail_visible = !self.rail_visible;
        self.preferred_rail_visible = self.rail_visible;
    }

    fn tool_sidebar_button(&mut self, ui: &mut egui::Ui) {
        if workspace::control(
            ui,
            toolbar_icon!("panel-left"),
            tr("Toggle tool sidebar", "切换工具栏"),
        )
        .clicked()
        {
            self.toggle_tool_sidebar();
        }
    }

    fn show_workspace_header(&mut self, context: &egui::Context, palette: &Palette) {
        let page_source = self.source_index().filter(|&i| {
            i < self.documents.len()
                && match self.workspace {
                    Tool::Organize => !self.organize_grid.manual,
                    Tool::Split | Tool::Extract | Tool::Watermark | Tool::Seal => true,
                    _ => false,
                }
        });
        let merge_count = match &self.pdf_tool {
            Some(PdfTool::Merge { paths, .. })
                if self.workspace == Tool::Merge && !paths.is_empty() =>
            {
                Some(paths.len())
            }
            _ => None,
        };
        let compact = page_source.is_some() || merge_count.is_some();
        let header = egui::TopBottomPanel::top("workspace-header")
            .exact_height(46.)
            .show_separator_line(false)
            .frame(palette.frame(palette.paper, 12, 0))
            .show(context, |ui| {
                ui.horizontal_centered(|ui| {
                    self.tool_sidebar_button(ui);
                    let title = if self.workspace == Tool::Reader {
                        self.active_document()
                            .and_then(|doc| doc.path.file_name())
                            .map(|name| name.to_string_lossy().into_owned())
                            .unwrap_or_else(|| self.workspace.label().into())
                    } else {
                        self.workspace.label().into()
                    };
                    ui.add(
                        egui::Label::new(
                            egui::RichText::new(title)
                                .size(14.0)
                                .family(egui::FontFamily::Name("ui-bold".into()))
                                .color(palette.label),
                        )
                        .truncate(),
                    );
                    if compact {
                        ui.label(
                            egui::RichText::new("›")
                                .size(18.)
                                .color(ui.visuals().weak_text_color()),
                        );
                        if let Some(count) = merge_count {
                            ui.weak(format!(
                                "{count} {}",
                                tr(if count == 1 { "PDF" } else { "PDFs" }, "份 PDF")
                            ));
                        }
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let icon_only = compact && ui.available_width() < 260.;
                        if workspace::feedback_link(ui, icon_only).clicked() {
                            Self::open_feedback(context);
                        }
                        if let Some(index) = page_source {
                            ui.allocate_ui_with_layout(
                                egui::vec2(ui.available_width(), 26.),
                                egui::Layout::left_to_right(egui::Align::Center),
                                |ui| self.show_document_bar(ui, context, index),
                            );
                        }
                    });
                });
            });
        if !compact {
            let bounds = header.response.rect;
            let inset = f32::from(workspace::TOOL_CONTENT_MARGIN);
            context.layer_painter(header.response.layer_id).hline(
                bounds.left() + inset..=bounds.right() - inset,
                bounds.bottom() - 0.5,
                egui::Stroke::new(1., palette.rule),
            );
        }
    }

    const TOOLBAR_TRAILING_BUTTONS: usize = 5;
    const DIVIDER_WIDTH: f32 = 6.;
    const PAGE_NUMBER_WIDTH: f32 = 48.;

    fn fit_toolbar_spacing(ui: &mut egui::Ui, count_label: &str) {
        let label = ui.painter().layout_no_wrap(
            count_label.into(),
            egui::TextStyle::Body.resolve(ui.style()),
            ui.visuals().text_color(),
        );
        // 13 leading buttons, 5 dividers, page number, page count and zoom.
        let buttons = 13 + Self::TOOLBAR_TRAILING_BUTTONS;
        let fixed = buttons as f32 * workspace::READER_CONTROL_WIDTH
            + 5. * Self::DIVIDER_WIDTH
            + Self::PAGE_NUMBER_WIDTH
            + Zoom::PRESET_WIDTH
            + label.size().x.ceil();
        let gaps = (buttons + 5 + 3 - 1) as f32;
        let gap = ((ui.available_width() - fixed) / gaps).floor().max(3.);
        ui.spacing_mut().item_spacing.x = gap.min(ui.spacing().item_spacing.x);
    }

    fn reader_divider(ui: &mut egui::Ui, palette: &Palette) {
        let (rect, _) =
            ui.allocate_exact_size(egui::vec2(Self::DIVIDER_WIDTH, 16.0), egui::Sense::hover());
        ui.painter().vline(
            rect.center().x,
            rect.y_range(),
            egui::Stroke::new(1.0, palette.rule),
        );
    }

    fn show_tabs(&mut self, context: &egui::Context) {
        if self.documents.is_empty() {
            return;
        }
        let mut select = None;
        let mut close = None;
        use windows::window_origin;
        let mut detach = None;
        let pressed = windows::primary_event(context, true);
        let draggable = self.documents.len() > 1
            && !context.embed_viewports()
            && self.edit_dialog.is_none()
            && self.text_editor.is_none();
        let palette = Palette::new(context);
        const TAB_HEIGHT: f32 = 34.0;
        egui::TopBottomPanel::top("document-tabs")
            .exact_height(TAB_HEIGHT + 6.0)
            .show_separator_line(false)
            .frame(palette.frame(palette.panel, 0, 0))
            .show(context, |ui| {
                let strip = ui.available_rect_before_wrap();
                let baseline = egui::Rect::from_min_max(
                    egui::pos2(strip.left(), strip.bottom() - 1.0),
                    strip.right_bottom(),
                );
                ui.painter().rect_filled(baseline, 0, palette.rule);
                let enabled = self.workspace_can_switch()
                    && !(self.text_editor.is_some() && context.memory(|m| m.any_popup_open()));
                // Keep both buttons outside the scrolling document list.
                let inset = workspace::READER_CONTROL_WIDTH + 23.0;
                let mut tabs = strip.shrink2(egui::vec2(inset, 0.0));
                tabs.min.y += 6.0;
                let mut left = ui.new_child(
                    egui::UiBuilder::new()
                        .max_rect(egui::Rect::from_min_max(strip.min, tabs.left_bottom()))
                        .layout(egui::Layout::left_to_right(egui::Align::Center)),
                );
                left.spacing_mut().item_spacing.x = 0.0;
                left.add_space(10.0);
                self.tool_sidebar_button(&mut left);
                Self::reader_divider(&mut left, &palette);
                let mut widths = Vec::with_capacity(self.documents.len());
                let mut labels = Vec::with_capacity(self.documents.len());
                for (index, open) in self.documents.iter().enumerate() {
                    let title = open
                        .path
                        .file_name()
                        .unwrap_or(open.path.as_os_str())
                        .to_string_lossy();
                    let active = self.active == Some(index);
                    let dirty = open.dirty();
                    let leading = if dirty { 19.0 } else { 12.0 };
                    let full = tab_title(ui, &title, active);
                    widths.push((full.size().x.ceil() + leading + 46.0).clamp(TAB_MIN, TAB_MAX));
                    labels.push((open, title, active, dirty, leading, full));
                }
                fit_tab_widths(&mut widths, tabs.width());
                let mut content_width = 0.0;
                let mut active_bounds = None;
                for (index, &width) in widths.iter().enumerate() {
                    if index > 0 {
                        content_width += TAB_GAP;
                    }
                    if self.active == Some(index) {
                        active_bounds = Some((index, content_width, content_width + width));
                    }
                    content_width += width;
                }
                let overflow = content_width > tabs.width();
                let button_width = workspace::READER_CONTROL_WIDTH;
                if overflow {
                    tabs.max.x -= 2.0 * button_width + 4.0;
                }
                let viewport = tabs.width().max(1.0);
                let limit = (content_width - viewport).max(0.0);
                // Reveal the selection once, then allow scrolling away from it.
                let layout =
                    active_bounds.map(|(index, left, right)| (index, left, right, viewport));
                if self.tab_layout != layout {
                    if let Some((_, left, right)) = active_bounds {
                        self.tab_offset = self.tab_offset.max(right - viewport).min(left);
                    }
                    self.tab_layout = layout;
                }
                self.tab_offset = self.tab_offset.clamp(0.0, limit);
                if overflow {
                    for (i, direction, label) in [
                        (0, -1.0, tr("Scroll tabs left", "向左滚动标签页")),
                        (1, 1.0, tr("Scroll tabs right", "向右滚动标签页")),
                    ] {
                        let center = egui::pos2(
                            tabs.right() + 4.0 + (i as f32 + 0.5) * button_width,
                            tabs.center().y,
                        );
                        let rect =
                            egui::Rect::from_center_size(center, egui::Vec2::splat(button_width));
                        let mut arrow = ui.new_child(egui::UiBuilder::new().max_rect(rect));
                        let available = if direction < 0.0 {
                            self.tab_offset > 0.0
                        } else {
                            self.tab_offset < limit
                        };
                        let icon = workspace::image(context, toolbar_icon!("chevron-up"), 16.0)
                            .rotate(
                                direction * std::f32::consts::FRAC_PI_2,
                                egui::Vec2::splat(0.5),
                            )
                            .tint(ui.visuals().text_color());
                        let button = egui::Button::image(icon).min_size(rect.size());
                        if arrow
                            .add_enabled(
                                enabled && available,
                                workspace::button_surface(
                                    button,
                                    egui::Color32::TRANSPARENT,
                                    egui::Stroke::NONE,
                                ),
                            )
                            .on_hover_text(label)
                            .clicked()
                        {
                            self.tab_offset =
                                (self.tab_offset + direction * viewport * 0.8).clamp(0.0, limit);
                        }
                    }
                }
                let mut tab_ui = ui.new_child(egui::UiBuilder::new().max_rect(tabs));
                tab_ui.set_clip_rect(tabs.intersect(ui.clip_rect()));
                tab_ui.style_mut().always_scroll_the_only_direction = true;
                let tab_list = tab_ui.add_enabled_ui(enabled, |ui| {
                    egui::ScrollArea::horizontal()
                        .min_scrolled_width(1.0)
                        .horizontal_scroll_offset(self.tab_offset)
                        .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden)
                        .show(ui, |ui| {
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = TAB_GAP;
                                for (index, (open, title, active, dirty, leading, full)) in
                                    labels.into_iter().enumerate()
                                {
                                    ui.push_id(&open.path, |ui| {
                                        let (tab, tab_response) = ui.allocate_exact_size(
                                            egui::vec2(widths[index], TAB_HEIGHT),
                                            egui::Sense::hover(),
                                        );
                                        let compact = tab.width() < 140.0;
                                        let leading = if compact { leading - 4.0 } else { leading };
                                        let close_inset = if compact { 15.0 } else { 18.0 };
                                        let close_rect = egui::Rect::from_center_size(
                                            egui::pos2(tab.right() - close_inset, tab.center().y),
                                            egui::vec2(24.0, 28.0),
                                        );
                                        let title_rect = egui::Rect::from_min_max(
                                            tab.left_top(),
                                            egui::pos2(close_rect.left(), tab.bottom()),
                                        );
                                        let choose = ui
                                            .interact(
                                                title_rect,
                                                ui.id().with("select"),
                                                if draggable {
                                                    egui::Sense::click_and_drag()
                                                } else {
                                                    egui::Sense::click()
                                                },
                                            )
                                            .on_hover_text(open.path.display().to_string());
                                        if draggable && ui.is_enabled() {
                                            if pressed.is_some_and(|pos| {
                                                title_rect.intersect(tabs).contains(pos)
                                            }) {
                                                self.drag_tab = Some(open.path.clone());
                                            }
                                            choose.context_menu(|ui| {
                                                if ui
                                                    .button(tr("Move to new window", "移至新窗口"))
                                                    .clicked()
                                                {
                                                    detach = Some((
                                                        index,
                                                        window_origin(context)
                                                            + egui::vec2(34., 34.),
                                                    ));
                                                    ui.close_menu();
                                                }
                                            });
                                        }
                                        choose.widget_info(|| {
                                            egui::WidgetInfo::labeled(
                                                egui::WidgetType::Button,
                                                ui.is_enabled(),
                                                title.as_ref(),
                                            )
                                        });
                                        let dismiss = ui
                                            .interact(
                                                close_rect,
                                                ui.id().with("close"),
                                                egui::Sense::click(),
                                            )
                                            .on_hover_text(tr("Close document", "关闭文档"));
                                        dismiss.widget_info(|| {
                                            egui::WidgetInfo::labeled(
                                                egui::WidgetType::Button,
                                                ui.is_enabled(),
                                                tr("Close document", "关闭文档"),
                                            )
                                        });

                                        let painter = ui.painter();
                                        let corners = egui::CornerRadius {
                                            nw: 8,
                                            ne: 8,
                                            sw: 0,
                                            se: 0,
                                        };
                                        if active {
                                            painter.rect_filled(tab, corners, palette.rule);
                                            let inner = egui::Rect::from_min_max(
                                                tab.min + egui::vec2(1.0, 1.0),
                                                tab.max - egui::vec2(1.0, 0.0),
                                            );
                                            painter.rect_filled(
                                                inner,
                                                egui::CornerRadius {
                                                    nw: 7,
                                                    ne: 7,
                                                    ..corners
                                                },
                                                palette.paper,
                                            );
                                        }
                                        let pressed = dismiss.is_pointer_button_down_on();
                                        let close_hovered = dismiss.hovered() || pressed;
                                        if !active
                                            && (tab_response.hovered()
                                                || choose.hovered()
                                                || close_hovered)
                                        {
                                            painter.rect_filled(tab, corners, palette.rail_hover);
                                        }
                                        // Keep the full hit target around the square background.
                                        if close_hovered {
                                            let background = egui::Rect::from_center_size(
                                                close_rect.center(),
                                                egui::Vec2::splat(20.),
                                            );
                                            painter.rect_filled(
                                                background,
                                                5,
                                                if !active {
                                                    palette.label.gamma_multiply(if pressed {
                                                        0.20
                                                    } else {
                                                        0.10
                                                    })
                                                } else if pressed {
                                                    palette.rule
                                                } else {
                                                    palette.rail_hover
                                                },
                                            );
                                        }
                                        workspace::button_focus(ui, &choose, 5);
                                        workspace::button_focus(ui, &dismiss, 5);
                                        if dirty {
                                            painter.circle_filled(
                                                egui::pos2(
                                                    tab.left() + leading - 8.0,
                                                    tab.center().y,
                                                ),
                                                3.0,
                                                palette.accent,
                                            );
                                        }
                                        let label_width = title_rect.width() - leading - 4.0;
                                        let label = if full.size().x <= label_width {
                                            full
                                        } else {
                                            compact_tab_title(ui, &title, active, label_width)
                                        };
                                        let label_pos = egui::pos2(
                                            tab.left() + leading,
                                            tab.center().y - label.size().y / 2.0,
                                        );
                                        let ink = if active {
                                            ui.visuals().text_color()
                                        } else {
                                            palette.secondary_label
                                        };
                                        painter.galley(label_pos, label, ink);
                                        let center = close_rect.center();
                                        let stroke = egui::Stroke::new(
                                            1.2,
                                            if close_hovered {
                                                palette.label
                                            } else {
                                                palette.secondary_label
                                            },
                                        );
                                        workspace::paint_close(&painter, center, stroke);
                                        if choose.clicked() {
                                            select = Some(index);
                                        }
                                        if dismiss.clicked() {
                                            close = Some(index);
                                        }
                                    });
                                }
                            });
                        })
                });
                self.tab_offset = tab_list.inner.state.offset.x;
                if let Some(request) = self.dragged_window(context, strip, draggable && enabled) {
                    detach = Some(request);
                }
                let plus_left = if overflow {
                    strip.right() - inset
                } else {
                    tab_list.response.rect.right()
                };
                let mut right = ui.new_child(
                    egui::UiBuilder::new()
                        .max_rect(egui::Rect::from_min_max(
                            egui::pos2(plus_left, tabs.top()),
                            strip.max,
                        ))
                        .layout(egui::Layout::left_to_right(egui::Align::Center)),
                );
                right.add_space(8.0);
                if right
                    .add_enabled_ui(enabled, |ui| {
                        workspace::control(ui, toolbar_icon!("plus"), tr("Open PDF…", "打开 PDF…"))
                    })
                    .inner
                    .clicked()
                {
                    self.choose_workspace(Tool::Reader);
                    self.choose_document();
                }
            });
        if let Some(request) = detach {
            self.detach = Some(request);
            context.request_repaint();
        } else if let Some(index) = close {
            self.request_close_tab(context, index);
        } else if let Some(index) = select {
            self.choose_workspace(Tool::Reader);
            self.activate(context, Some(index));
        }
    }

    fn activate_link(&mut self, context: &egui::Context, target: pdf::LinkTarget) {
        match target {
            pdf::LinkTarget::Page(page) => self.change_page(context, page),
            pdf::LinkTarget::Web(url) => context.open_url(egui::OpenUrl::new_tab(url.as_str())),
        }
    }

    fn change_page(&mut self, context: &egui::Context, index: u16) {
        let Some(open) = self.active.and_then(|index| self.documents.get_mut(index)) else {
            return;
        };
        if index >= open.document.page_count() {
            return;
        }
        open.select_page(context, index);
        open.scroll_to_page = true;
        open.last_scroll_time = f64::NEG_INFINITY;
        self.error = None;
    }

    fn choose_document(&mut self) {
        self.choose_file(FileDialog::pdf(), |reader, ctx, path| {
            reader.open(ctx, path, None);
            Ok(())
        });
    }

    fn export_document(&mut self, extension: &'static str) {
        let Some(open) = self.active_document() else {
            return;
        };
        let filename = open.path.with_extension(extension);
        let Some(name) = filename.file_name() else {
            return;
        };
        let description = if extension == "docx" {
            "Word document"
        } else {
            "PNG image"
        };
        let page = open.page;
        self.choose_file(
            FileDialog::files(description, &[extension]).save(name.to_string_lossy()),
            move |reader, _, path| {
                if !path
                    .extension()
                    .is_some_and(|v| v.eq_ignore_ascii_case(extension))
                {
                    return Err(format!("Choose a filename ending in .{extension}."));
                }
                let open = reader.active_document().ok_or("Open a PDF first.")?;
                if extension == "docx" {
                    open.document.export_docx(&path)?;
                } else {
                    open.document.export_png(page, &path)?;
                }
                reader.notify_success(tr("Export complete", "导出成功"));
                Ok(())
            },
        );
    }

    fn has_opening_password(&self) -> bool {
        self.active_document()
            .is_some_and(|open| open.password.is_some())
    }

    fn password_action_title(&self) -> &'static str {
        if self.has_opening_password() {
            tr("Change Opening Password…", "更改打开密码…")
        } else {
            tr("Set Opening Password…", "设置打开密码…")
        }
    }

    fn show_password_save(&mut self, context: &egui::Context) {
        let Some(mut dialog) = self.password_save.take() else {
            return;
        };
        let Some(index) = self.active else { return };
        let open = &self.documents[index];
        let palette = Palette::new(context);
        let card = workspace::show_dialog(context, "password-save", |ui| {
            ui.set_width(if dialog.save_as { 326.0 } else { 306.0 });
            ui.spacing_mut().item_spacing = egui::vec2(10.0, 5.0);
            let title = if dialog.save_as {
                tr("Save As", "另存为")
            } else if dialog.remove_password {
                tr("Remove Opening Password", "移除打开密码")
            } else if open.password.is_some() {
                tr("Change Opening Password", "更改打开密码")
            } else {
                tr("Set Opening Password", "设置打开密码")
            };
            ui.horizontal(|ui| {
                let (rect, _) =
                    ui.allocate_exact_size(egui::vec2(42.0, 42.0), egui::Sense::hover());
                let center = rect.center();
                let painter = ui.painter();
                let stroke = egui::Stroke::new(1.6, palette.icon_accent);
                painter.rect_filled(rect, 10.0, palette.selected);
                painter.rect_stroke(
                    egui::Rect::from_center_size(
                        center + egui::vec2(0.0, -3.0),
                        egui::vec2(9.0, 14.0),
                    ),
                    4.0,
                    stroke,
                    egui::StrokeKind::Inside,
                );
                painter.rect(
                    egui::Rect::from_center_size(
                        center + egui::vec2(0.0, 4.0),
                        egui::vec2(16.0, 12.0),
                    ),
                    3.0,
                    palette.selected,
                    stroke,
                    egui::StrokeKind::Inside,
                );
                ui.vertical(|ui| {
                    workspace::dialog_heading(ui, title);
                    if dialog.save_as {
                        let name = open
                            .path
                            .file_name()
                            .unwrap_or(open.path.as_os_str())
                            .to_string_lossy();
                        ui.add(
                            egui::Label::new(
                                egui::RichText::new(name.as_ref()).color(palette.secondary_label),
                            )
                            .truncate(),
                        )
                        .on_hover_text(name.as_ref());
                    } else {
                        ui.label(
                            egui::RichText::new(if dialog.remove_password {
                                tr(
                                    "The saved PDF will open without a password.",
                                    "保存后，打开此 PDF 无需密码。",
                                )
                            } else {
                                tr(
                                    "Opening the saved PDF will require a password.",
                                    "保存后，打开此 PDF 需要密码。",
                                )
                            })
                            .color(palette.secondary_label),
                        );
                    }
                });
            });
            ui.add_space(12.0);
            let mut focus_password = false;
            if dialog.save_as {
                ui.separator();
                ui.add_space(4.0);
                let changed = workspace::form_checkbox(
                    ui,
                    &mut dialog.require_password,
                    tr("Require a password to open", "需要密码才能打开"),
                )
                .changed();
                if changed {
                    dialog.visible = [false; 2];
                    focus_password = dialog.require_password;
                    ui.ctx().request_repaint();
                }
                if dialog.require_password {
                    ui.add_space(8.0);
                }
            }
            let mut valid = true;
            if dialog.require_password {
                let keep_current = dialog.save_as && open.password.is_some();
                if keep_current {
                    ui.label(
                        egui::RichText::new(tr(
                            "Leave both fields empty to keep the current password.",
                            "两项留空可保留当前密码。",
                        ))
                        .color(palette.secondary_label),
                    );
                    ui.add_space(4.0);
                }
                let placeholder =
                    if keep_current && dialog.password.is_empty() && dialog.confirmation.is_empty()
                    {
                        "••••••••"
                    } else {
                        ""
                    };
                let password = Self::password_save_field(
                    ui,
                    tr("Opening password", "打开密码"),
                    dialog.password.edit(),
                    &mut dialog.visible[0],
                    placeholder,
                );
                if focus_password {
                    password.request_focus();
                }
                ui.add_space(6.0);
                let confirmation = Self::password_save_field(
                    ui,
                    tr("Confirm password", "确认密码"),
                    dialog.confirmation.edit(),
                    &mut dialog.visible[1],
                    placeholder,
                );
                let invalid = dialog.password.len() > 127 || dialog.password.contains('\0');
                let mismatch =
                    !dialog.confirmation.is_empty() && dialog.password != dialog.confirmation;
                if invalid {
                    workspace::field_error_with_suffix(
                        ui,
                        &password,
                        tr(
                            "Use a password no longer than 127 UTF-8 bytes.",
                            "密码不能超过 127 个 UTF-8 字节。",
                        ),
                        28.,
                    );
                } else if mismatch {
                    workspace::field_error_with_suffix(
                        ui,
                        &confirmation,
                        tr("Passwords do not match.", "两次输入的密码不一致。"),
                        28.,
                    );
                }
                valid =
                    (keep_current && dialog.password.is_empty() && dialog.confirmation.is_empty())
                        || (!invalid
                            && !dialog.password.trim().is_empty()
                            && dialog.password == dialog.confirmation);
            }
            if !dialog.save_as {
                ui.add_space(6.0);
                ui.separator();
                for (in_place, label) in [
                    (
                        false,
                        if dialog.remove_password {
                            tr("Save a password-free copy", "另存为无密码副本")
                        } else {
                            tr("Save an encrypted copy", "另存为加密副本")
                        },
                    ),
                    (true, tr("Save to original file", "保存到原文件")),
                ] {
                    workspace::radio_value(ui, &mut dialog.in_place, in_place, label);
                }
            }
            ui.add_space(6.0);
            ui.separator();
            let (submit, cancel) =
                workspace::confirm_buttons(ui, tr("Continue Saving", "继续保存"), valid);
            (submit.clicked(), cancel)
        });
        let (submit, cancel) = card.inner;
        if cancel || card.dismissed {
            return;
        }
        if submit && dialog.in_place {
            match self.finish_password_save(context, index, &dialog, None) {
                Ok(()) => return,
                Err(error) => self.error = Some(error),
            }
        } else if submit {
            let suffix = if dialog.require_password && !dialog.password.is_empty() {
                "protected"
            } else {
                "edited"
            };
            self.choose_file(self.copy_dialog(index, suffix), move |reader, ctx, path| {
                reader.validate_copy_path(&path)?;
                if let Some(form) = reader.password_save.take() {
                    if let Err(error) = reader.finish_password_save(ctx, index, &form, Some(path)) {
                        reader.password_save = Some(form);
                        return Err(error);
                    }
                }
                Ok(())
            });
        }
        self.password_save = Some(dialog);
    }

    fn password_save_field(
        ui: &mut egui::Ui,
        label: &str,
        value: &mut String,
        visible: &mut bool,
        placeholder: &str,
    ) -> egui::Response {
        let label = ui.label(label);
        let right = ui.available_rect_before_wrap().right();
        let text = workspace::form_input(
            ui,
            value,
            placeholder,
            !*visible,
            28 + workspace::ERROR_INSET,
        )
        .labelled_by(label.id);
        let eye = egui::Rect::from_center_size(
            egui::pos2(right - 17.0, text.rect.center().y),
            egui::vec2(28.0, 27.0),
        );
        let action = if *visible {
            tr("Hide password", "隐藏密码")
        } else {
            tr("Show password", "显示密码")
        };
        let toggle = ui
            .interact(eye, text.id.with("visibility"), egui::Sense::click())
            .on_hover_text(action);
        toggle.widget_info(|| {
            egui::WidgetInfo::labeled(egui::WidgetType::Button, ui.is_enabled(), action)
        });
        let visuals = ui.style().interact(&toggle);
        if toggle.hovered() || toggle.has_focus() {
            ui.painter().rect_filled(eye, 4.0, visuals.bg_fill);
        }
        let center = eye.center();
        let stroke = visuals.fg_stroke;
        for direction in [-1.0, 1.0] {
            ui.painter()
                .add(egui::epaint::CubicBezierShape::from_points_stroke(
                    [
                        center + egui::vec2(-8.0, 0.0),
                        center + egui::vec2(-3.5, direction * 6.0),
                        center + egui::vec2(3.5, direction * 6.0),
                        center + egui::vec2(8.0, 0.0),
                    ],
                    false,
                    egui::Color32::TRANSPARENT,
                    stroke,
                ));
        }
        ui.painter().circle_stroke(center, 2.0, stroke);
        if *visible {
            ui.painter().line_segment(
                [
                    center + egui::vec2(-7.0, 6.0),
                    center + egui::vec2(7.0, -6.0),
                ],
                stroke,
            );
        }
        if toggle.clicked() {
            *visible = !*visible;
        }
        text
    }

    fn finish_password_save(
        &mut self,
        context: &egui::Context,
        index: usize,
        dialog: &PasswordSaveDialog,
        copy: Option<PathBuf>,
    ) -> Result<(), String> {
        let was_protected = self.documents[index].password.is_some();
        let keep_password = dialog.require_password && dialog.password.is_empty();
        if keep_password || (!dialog.require_password && !was_protected) {
            return self.save_copy_for_tab(context, index, copy.ok_or("Choose a destination.")?);
        }
        let password = dialog.require_password.then_some(dialog.password.as_str());
        let engine = self.engine.map_err(str::to_owned)?;
        let open = &self.documents[index];
        let (destination, expected) = match copy {
            Some(path) => (path, None),
            None => (open.path.clone(), Some(open.source_version)),
        };
        let (document, version) = open.document.save_with_opening_password(
            engine,
            &destination,
            expected,
            open.password.as_deref(),
            password,
        )?;
        let open = &mut self.documents[index];
        open.renderer = None;
        open.render_bytes.take();
        open.document = document;
        open.password = password.map(crate::pdf::Password::from);
        // Older undo snapshots carry the previous security settings.
        open.undo.clear();
        self.finish_saved_document(context, index, destination, version);
        let label = if password.is_none() {
            if dialog.in_place {
                tr("Opening password removed", "已移除打开密码")
            } else {
                tr("Password-free copy saved", "已保存无密码副本")
            }
        } else if !dialog.in_place {
            tr("Encrypted copy saved", "已保存加密副本")
        } else if was_protected {
            tr("Opening password updated", "已更新打开密码")
        } else {
            tr("Opening password set", "已设置打开密码")
        };
        self.notify_success(label);
        Ok(())
    }

    fn poll_association(&mut self, context: &egui::Context) {
        if !self.about_allowed() || self.about.visible || self.error.is_some() {
            return;
        }
        let Some(result) = self
            .association
            .as_mut()
            .and_then(|request| request.poll(context))
        else {
            return;
        };
        self.association = None;
        match result {
            Ok(()) => {
                self.association_prompt.hide();
                self.notify_success(tr("Set as default reader", "已设为默认阅读器"));
            }
            Err(error) => {
                self.association_prompt.refresh(context);
                self.error = Some(error);
            }
        }
        context.request_repaint();
    }

    fn notify_success(&mut self, label: impl Into<String>) {
        self.success_notice = Some((label.into(), std::time::Instant::now()));
    }

    fn show_success_notice(&mut self, context: &egui::Context) {
        let Some((label, started)) = &self.success_notice else {
            return;
        };
        let duration = std::time::Duration::from_millis(1600);
        let remaining = duration.saturating_sub(started.elapsed());
        if remaining.is_zero() {
            self.success_notice = None;
            return;
        }
        context.request_repaint_after(remaining);
        Self::operation_toast(context, label, false);
    }

    fn operation_toast(context: &egui::Context, label: &str, loading: bool) {
        egui::Area::new(egui::Id::new(("operation-notice", loading)))
            .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
            .order(egui::Order::Tooltip)
            .interactable(false)
            .show(context, |ui| {
                egui::Frame::new()
                    .fill(egui::Color32::from_rgb(37, 42, 48))
                    .corner_radius(12)
                    .inner_margin(egui::Margin::symmetric(20, 16))
                    .show(ui, |ui| {
                        let font =
                            egui::FontId::new(14.0, egui::FontFamily::Name("ui-bold".into()));
                        let text = ui.painter().layout_no_wrap(
                            label.to_owned(),
                            font,
                            egui::Color32::WHITE,
                        );
                        ui.set_width(text.size().x.max(72.0));
                        ui.vertical_centered(|ui| {
                            if loading {
                                ui.add(egui::Spinner::new().size(26.).color(egui::Color32::WHITE));
                            } else {
                                let (rect, _) = ui.allocate_exact_size(
                                    egui::vec2(26.0, 26.0),
                                    egui::Sense::hover(),
                                );
                                let center = rect.center();
                                ui.painter().add(egui::Shape::line(
                                    vec![
                                        center + egui::vec2(-9.0, 0.0),
                                        center + egui::vec2(-3.0, 6.0),
                                        center + egui::vec2(9.0, -6.0),
                                    ],
                                    egui::Stroke::new(2.5, egui::Color32::from_rgb(121, 220, 163)),
                                ));
                            }
                            ui.add_space(5.0);
                            ui.label(text);
                        });
                    });
            });
    }

    fn show_error_notice(&mut self, context: &egui::Context) {
        if let Some(error) = self.error.take() {
            let details = error
                .lines()
                .map(str::trim)
                .filter(|line| !line.is_empty())
                .collect::<Vec<_>>()
                .join(" ");
            self.error_notice = Some(details);
            self.success_notice = None;
        }
        let Some(error) = &self.error_notice else {
            return;
        };
        let dialog = workspace::show_dialog(context, "operation-error-notice", |ui| {
            ui.set_width(360.0);
            workspace::dialog_heading(ui, tr("Operation failed", "操作失败"));
            ui.add_space(8.0);
            egui::ScrollArea::vertical()
                .max_height(220.0)
                .show(ui, |ui| {
                    ui.add(egui::Label::new(error).wrap().selectable(true));
                });
            workspace::dialog_footer(ui, |ui| {
                workspace::dialog_button(ui, tr("OK", "确定"), true, true).clicked()
            })
        });
        if dialog.inner || dialog.dismissed || dialog.backdrop_clicked {
            self.error_notice = None;
        }
    }

    fn show_password_prompt(&mut self, context: &egui::Context) {
        let Some(mut prompt) = self.password_prompt.take() else {
            return;
        };
        let card = workspace::show_dialog(context, "pdf-password", |ui| {
            ui.set_width(350.0);
            workspace::dialog_heading(ui, tr("Unlock PDF", "解锁 PDF"));
            let name = prompt
                .path
                .file_name()
                .unwrap_or(prompt.path.as_os_str())
                .to_string_lossy();
            ui.add(egui::Label::new(name.as_ref()).truncate())
                .on_hover_text(name.as_ref());
            ui.add_space(8.0);
            let input = workspace::form_password(
                ui,
                prompt.password.edit(),
                tr("PDF password", "PDF 密码"),
            );
            if !input.has_focus() && !input.lost_focus() {
                input.request_focus();
            }
            if input.changed() {
                prompt.incorrect = false;
            }
            if prompt.incorrect {
                workspace::field_error(
                    ui,
                    &input,
                    tr("Incorrect password. Try again.", "密码错误，请重试。"),
                );
            }
            let (submit, cancel) =
                workspace::confirm_buttons(ui, tr("Unlock", "解锁"), !prompt.incorrect);
            (
                !prompt.incorrect
                    && (submit.clicked()
                        || (input.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)))),
                cancel,
            )
        });
        let (submit, cancel) = card.inner;
        let open = !cancel && !card.dismissed;
        if submit && open {
            self.open_for(context, prompt.path, Some(&prompt.password), prompt.target);
        } else if open {
            self.password_prompt = Some(prompt);
        }
    }

    fn show_navigation(&mut self, context: &egui::Context) {
        #[cfg(target_os = "macos")]
        let keep_navigation = self.native_print.is_some();
        #[cfg(not(target_os = "macos"))]
        let keep_navigation = false;
        if self.job.is_some() && !keep_navigation {
            return;
        }
        let Some(index) = self.active else { return };
        let enabled = self.editing_allowed();
        let open = &mut self.documents[index];
        if !open.navigation.visible {
            return;
        }
        let mut destination = None;
        let palette = Palette::new(context);
        self.reader_width =
            self.reader_width
                .show(context, palette.frame(palette.panel, 8, 6), |ui| {
                    ui.push_id(&open.path, |ui| {
                        ui.add_enabled_ui(enabled, |ui| {
                            destination = open.navigation.show(
                                ui,
                                &open.document,
                                &open.page_sizes,
                                open.page,
                                open.orientation,
                            );
                        });
                    });
                });
        if destination.is_some() && !self.finish_text(context, false) {
            return;
        }
        match destination {
            Some(super::navigation::Action::Bookmark(page)) => {
                self.documents[index].pending_bookmark = Some((page, 0..0));
                self.error = None;
                context.request_repaint();
            }
            Some(super::navigation::Action::Jump(page)) => self.change_page(context, page),
            Some(super::navigation::Action::Delete(page)) => self.request_page_deletion(page),
            Some(super::navigation::Action::ChooseFiles { gap }) => {
                self.choose_pages_to_insert(gap)
            }
            Some(super::navigation::Action::Move(movement)) => {
                self.error = self
                    .apply_edit(context, pdf::Edit::MovePage(movement))
                    .err();
            }
            Some(super::navigation::Action::InsertFiles { gap, paths }) => {
                if let Some(index) = self.active {
                    self.error = self.prepare_insert(context, index, gap, paths).err();
                }
            }
            None => {}
        }
    }

    fn drive_ocr(&mut self, context: &egui::Context) {
        let active = self
            .active
            .filter(|_| self.workspace == Tool::Reader && self.editing_allowed());
        let key = active.map(|index| {
            let open = &self.documents[index];
            ocr::PageKey {
                path: open.path.clone(),
                revision: open.revision,
                page: open.page,
            }
        });
        if let Some(worker) = &mut self.ocr_worker {
            let same_page = key.as_ref() == Some(&worker.key);
            if !same_page {
                worker.cancel();
            }
            if let Some(result) = worker.poll() {
                let canceled = worker.canceled();
                self.ocr_worker = None;
                if let Some(index) = active.filter(|_| same_page && !canceled) {
                    let open = &mut self.documents[index];
                    let entry = match result {
                        Ok(text) => {
                            open.search.recognition_added(open.page, &text);
                            ocr::Page::Text(text)
                        }
                        Err(error) => ocr::Page::Error(error),
                    };
                    open.ocr.insert(open.page, entry);
                }
            } else {
                context.request_repaint_after(std::time::Duration::from_millis(50));
                return;
            }
        }

        let (Some(index), Some(key)) = (active, key) else {
            return;
        };
        let open = &mut self.documents[index];
        if open.texture.is_none() || open.scrolling(context) {
            return;
        }
        if open.ocr.get(open.page).is_some() {
            return;
        }
        let available = self.ocr_engine.is_some();
        let input = match &mut open.renderer {
            Some(worker) => {
                let Some(input) = worker.prepare_ocr(open.page, available) else {
                    return;
                };
                input
            }
            None => open.document.prepare_ocr(open.page, available),
        };
        let image = match input {
            Ok(None) => {
                open.ocr.insert(open.page, ocr::Page::Native);
                return;
            }
            Err(error) => {
                open.ocr.insert(open.page, ocr::Page::Error(error));
                return;
            }
            Ok(Some(image)) => image,
        };
        let Some(engine) = self.ocr_engine.as_ref().map(Arc::clone) else {
            return;
        };
        open.ocr.insert(open.page, ocr::Page::Recognizing);
        let result = ocr::Worker::start(key, engine, image, context.clone());
        match result {
            Ok(worker) => {
                self.ocr_worker = Some(worker);
                context.request_repaint_after(std::time::Duration::from_millis(50));
            }
            Err(error) => open.ocr.insert(open.page, ocr::Page::Error(error)),
        }
    }

    fn show_search(&mut self, context: &egui::Context) {
        if self.workspace != Tool::Reader || self.job.is_some() {
            return;
        }
        let Some(index) = self.active else { return };
        let enabled = self.editing_allowed();
        let open = &mut self.documents[index];
        if !open.search.visible {
            return;
        }
        if let Some(page) =
            open.search
                .show_floating(context, &open.document, &open.ocr, open.page, enabled)
        {
            self.change_page(context, page);
        }
        let open = &mut self.documents[index];
        open.search
            .update_highlights(&open.document, &open.ocr, open.page);
    }

    fn open_print(&mut self, context: &egui::Context) {
        self.error = None;
        #[cfg(target_os = "macos")]
        if let Err(error) = self.start_print(context, &PrintOptions::default(), None) {
            self.error = Some(error);
        }
        #[cfg(not(target_os = "macos"))]
        {
            let _ = context;
            self.print_options = Some(PrintOptions::default());
        }
    }

    fn show_print_options(&mut self, context: &egui::Context) {
        if self.job.is_some() {
            return;
        }
        let Some(mut dialog) = self.print_options.take() else {
            return;
        };
        let Some(open) = self.active_document() else {
            return;
        };
        #[cfg(any(windows, target_os = "linux"))]
        let (visible, action) = print_dialog::show(context, &mut dialog, open);
        #[cfg(not(any(windows, target_os = "linux")))]
        let (visible, action) = {
            let mut action = None;
            let title = if cfg!(target_os = "macos") {
                tr("Save Print Layout", "保存打印版 PDF")
            } else {
                tr("Print PDF", "打印 PDF")
            };
            let card = workspace::show_dialog(context, "print-layout", |ui| {
                workspace::dialog_heading(ui, title);
                ui.horizontal_wrapped(|ui| {
                    ui.label(tr("Pages", "页码"));
                    ui.add(egui::TextEdit::singleline(&mut dialog.range).hint_text(
                        crate::workspace::field_hint(
                            ui,
                            tr("All pages, or 1–3, 5", "全部页，或输入 1–3, 5"),
                        ),
                    ));
                    if ui.button(tr("Current page", "当前页")).clicked() {
                        dialog.range = (open.page + 1).to_string();
                    }
                });
                egui::ComboBox::from_label(tr("Paper", "纸张"))
                    .icon(|ui, rect, visuals, is_open, _| {
                        workspace::paint_combo_arrow(ui, rect, visuals, is_open, 4.0);
                    })
                    .selected_text(dialog.paper.label())
                    .show_ui(ui, |ui| {
                        for paper in super::printing::Paper::ALL {
                            ui.selectable_value(&mut dialog.paper, paper, paper.label());
                        }
                    });
                ui.checkbox(&mut dialog.landscape, tr("Landscape paper", "横向纸张"));
                ui.horizontal_wrapped(|ui| {
                    ui.selectable_value(
                        &mut dialog.layout.mode,
                        super::printing::Mode::Fit,
                        tr("Fit", "适合纸张"),
                    );
                    ui.selectable_value(
                        &mut dialog.layout.mode,
                        super::printing::Mode::Fill,
                        tr("Fill", "填满纸张"),
                    );
                    ui.selectable_value(
                        &mut dialog.layout.mode,
                        super::printing::Mode::Custom,
                        tr("Scale", "自定义缩放"),
                    );
                    if dialog.layout.mode == super::printing::Mode::Custom {
                        ui.add(
                            egui::DragValue::new(&mut dialog.layout.percent)
                                .range(1.0..=500.0)
                                .suffix("%"),
                        );
                    }
                });
                ui.checkbox(
                    &mut dialog.layout.rotate,
                    tr("Auto-rotate pages", "自动旋转页面"),
                );
                ui.horizontal(|ui| {
                    ui.label(tr("Repeats per sheet", "每张纸重复次数"));
                    ui.add(egui::DragValue::new(&mut dialog.layout.copies).range(1..=16));
                });
                #[cfg(all(unix, not(target_os = "macos")))]
                dialog.printers.show(ui, &mut dialog.queue);
                workspace::dialog_footer(ui, |ui| {
                    #[cfg(not(target_os = "macos"))]
                    if workspace::dialog_button(
                        ui,
                        tr("Send to printer", "发送到打印机"),
                        true,
                        true,
                    )
                    .clicked()
                    {
                        action = Some(false);
                    }
                    if workspace::dialog_button(
                        ui,
                        tr("Save print-ready PDF…", "保存打印版 PDF…"),
                        cfg!(target_os = "macos"),
                        true,
                    )
                    .clicked()
                    {
                        action = Some(true);
                    }
                    workspace::dialog_button(ui, tr("Cancel", "取消"), false, true).clicked()
                })
            });
            (!card.inner && !card.dismissed, action)
        };
        if !visible {
            self.error = None;
            return;
        }
        if action == Some(true) {
            if let Some(index) = self.active {
                self.choose_file(self.copy_dialog(index, "print"), |reader, ctx, path| {
                    reader.validate_copy_path(&path)?;
                    if let Some(dialog) = reader.print_options.take() {
                        if let Err(error) = reader.start_print(ctx, &dialog, Some(path)) {
                            reader.print_options = Some(dialog);
                            return Err(error);
                        }
                    }
                    Ok(())
                });
            }
            self.print_options = Some(dialog);
            return;
        } else if action == Some(false) {
            match self.start_print(context, &dialog, None) {
                Ok(()) => {
                    #[cfg(any(windows, target_os = "linux"))]
                    if dialog.print_controls.front_pending() {
                        self.print_options = Some(dialog);
                    }
                    return;
                }
                Err(error) => self.error = Some(error),
            }
        }
        self.print_options = Some(dialog);
    }

    fn start_print(
        &mut self,
        context: &egui::Context,
        dialog: &PrintOptions,
        output: Option<PathBuf>,
    ) -> Result<(), String> {
        let save_file = output.is_some();
        let open = self
            .active_document()
            .ok_or(tr("Open a PDF first.", "请先打开 PDF。"))?;
        #[cfg(any(windows, target_os = "linux"))]
        let pages = dialog.print_controls.pages(&dialog.range, open)?;
        #[cfg(not(any(windows, target_os = "linux")))]
        let pages = pdfsee::pages::parse(&dialog.range, usize::from(open.document.page_count()))?;
        let engine = self.engine.map_err(str::to_owned)?;
        let title = open
            .path
            .file_stem()
            .unwrap_or(open.path.as_os_str())
            .to_string_lossy()
            .into_owned();
        #[cfg(target_os = "macos")]
        let (send_print, receive_print) = std::sync::mpsc::sync_channel(1);
        let destination = if let Some(path) = output {
            super::printing::Destination::File(path)
        } else {
            super::printing::Destination::Printer {
                #[cfg(windows)]
                device: dialog.print_controls.device()?,
                title,
                #[cfg(all(unix, not(target_os = "macos")))]
                queue: dialog.queue.clone(),
                #[cfg(target_os = "macos")]
                completed: send_print,
                #[cfg(target_os = "macos")]
                language: tr("en", "zh-CN"),
            }
        };
        let request = super::printing::Request {
            #[cfg(any(windows, target_os = "linux"))]
            output: dialog.print_controls.output_for(save_file),
            #[cfg(not(any(windows, target_os = "linux")))]
            output: Default::default(),
            pages,
            paper: dialog.paper,
            landscape: dialog.landscape,
            options: dialog.layout,
        };
        let job = super::printing::start(
            Arc::clone(engine),
            &open.document,
            open.password.clone(),
            request,
            destination,
            context.clone(),
        )?;
        #[cfg(target_os = "macos")]
        {
            self.native_print = (!save_file).then_some(receive_print);
        }
        self.job = Some(job);
        self.error = None;
        Ok(())
    }

    fn poll_update_download(&mut self) {
        let Some(result) = self
            .update_download
            .as_mut()
            .and_then(|download| download.job.poll())
        else {
            return;
        };
        let download = self.update_download.take().unwrap();
        match result {
            Ok(()) => {
                if let Some(path) = download.job.destination.clone() {
                    #[cfg(target_os = "macos")]
                    let update = download
                        .installer
                        .try_recv()
                        .map_or_else(|_| PendingUpdate::DiskImage(path), PendingUpdate::Managed);
                    #[cfg(windows)]
                    let update = PendingUpdate {
                        path,
                        sha256: download.sha256,
                    };
                    #[cfg(target_os = "linux")]
                    let update = PendingUpdate(path);
                    self.prepared_update = Some((update, download.directory));
                    self.install_update_automatically = true;
                }
            }
            Err(error) if error == super::background::CANCELED_MESSAGE => {}
            Err(error) => self.about.show_download_error(error),
        }
    }

    fn start_pending_update(&mut self, context: &egui::Context) {
        if self.allow_close
            || !self.editing_allowed()
            || self.edit_dialog.is_some()
            || self.other_windows
            || !self.install_update_automatically
            || self.prepared_update.is_none()
        {
            return;
        }
        self.install_update_automatically = false;
        self.error = None;
        let request = CloseRequest::InstallUpdate;
        if self.documents.iter().any(OpenDocument::dirty) {
            self.close_request = Some(request);
        } else {
            self.finish_close(context, request);
        }
    }

    fn show_update_status(&mut self, ui: &mut egui::Ui, palette: &Palette) -> bool {
        if let Some(download) = &self.update_download {
            let job = &download.job;
            let total = job.total.unwrap_or(1);
            let received = job.completed().min(total);
            let fraction = received as f32 / total as f32;
            let label = if received == total {
                tr("Verifying update", "正在校验更新")
            } else {
                tr("Downloading update", "正在下载更新")
            };
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui
                    .add_enabled(job.can_cancel(), egui::Button::new(tr("Cancel", "取消")))
                    .clicked()
                {
                    job.cancel();
                }
                let width = (ui.available_width() * 0.18).clamp(52.0, 120.0);
                ui.add(
                    egui::ProgressBar::new(fraction)
                        .desired_width(width)
                        .desired_height(8.0)
                        .fill(palette.primary),
                );
                ui.label(format!(
                    "{label} {} · {}%",
                    download.version,
                    received as u64 * 100 / total as u64
                ));
                super::updates::website_download_link(ui, palette);
            });
            ui.ctx()
                .request_repaint_after(std::time::Duration::from_millis(100));
            return true;
        }

        if self.prepared_update.is_none() {
            return false;
        }
        let enabled = self.editing_allowed() && self.edit_dialog.is_none();
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if self.install_update_automatically {
                ui.label(tr("Waiting to install update…", "等待安装更新…"));
            } else if ui
                .add_enabled(enabled, egui::Button::new(tr("Install update", "安装更新")))
                .clicked()
            {
                self.install_update_automatically = true;
                ui.ctx().request_repaint();
            }
        });
        true
    }

    fn show_background_job(&mut self, context: &egui::Context) {
        if let Some(job) = &mut self.job {
            if let Some(result) = job.poll() {
                let destination = job.destination.clone();
                let success = job.success_message();
                let copy = job.toast_since.is_some();
                self.job = None;
                #[cfg(target_os = "macos")]
                if let Some(prepared) = self.native_print.take() {
                    let result = result
                        .and_then(|()| prepared.try_recv().map_err(|error| error.to_string()));
                    match result {
                        Ok(true) => {
                            self.notify_success(tr("Print job submitted", "已提交打印任务"))
                        }
                        Ok(false) => {}
                        Err(error) if error == super::background::CANCELED_MESSAGE => {}
                        Err(error) => self.error = Some(error),
                    }
                    context.request_repaint();
                    return;
                }
                #[cfg(any(windows, target_os = "linux"))]
                if let Some(d) = self
                    .print_options
                    .as_mut()
                    .filter(|d| d.print_controls.front_pending())
                {
                    if result.is_ok() {
                        d.print_controls.backs();
                    } else {
                        self.print_options = None;
                    }
                }
                let previous_tool = self.retry_tool.take();
                match result {
                    Ok(()) if copy => {
                        self.notify_success(
                            success.unwrap_or_else(|| tr("Copy saved", "已保存副本").into()),
                        );
                        if self.workspace == Tool::Watermark {
                            self.choose_workspace(Tool::Reader);
                        }
                    }
                    Ok(()) if destination.is_none() => {
                        self.notify_success(tr("Print job submitted", "已提交打印任务"));
                    }
                    Ok(()) => self.notify_success(
                        success.unwrap_or_else(|| tr("Export complete", "导出成功").into()),
                    ),
                    Err(error) => {
                        if error != super::background::CANCELED_MESSAGE {
                            self.error = Some(error);
                        }
                        if let Some(tool) = previous_tool {
                            self.choose_workspace(tool);
                        }
                    }
                }
                context.request_repaint();
                return;
            }
            #[cfg(target_os = "macos")]
            if self.native_print.is_some() {
                context.request_repaint_after(std::time::Duration::from_millis(100));
                return;
            }
            if let Some(start) = job.toast_since {
                let delay = std::time::Duration::from_millis(300);
                if start.elapsed() < delay {
                    context.request_repaint_after(delay.saturating_sub(start.elapsed()));
                    return;
                }
                let label = match job.total {
                    Some(total) if job.completed() < total => {
                        format!("{}  {} / {}", job.title, job.completed(), total)
                    }
                    _ => tr("Saving copy…", "正在保存副本…").to_owned(),
                };
                Self::operation_toast(context, &label, true);
                context.request_repaint_after(std::time::Duration::from_millis(100));
                return;
            }
            let can_cancel = job.can_cancel();
            let progress = workspace::show_dialog_with_close(
                context,
                "reader-background-job",
                can_cancel,
                |ui| {
                    ui.set_width(345.0);
                    workspace::dialog_heading(ui, job.title);
                    ui.add_space(8.0);
                    if let Some(total) = job.total.filter(|total| *total > 0) {
                        let done = job.completed();
                        ui.add(
                            egui::ProgressBar::new(done as f32 / total as f32)
                                .text(format!("{done} / {total}")),
                        );
                    } else {
                        ui.spinner();
                    }
                    workspace::dialog_footer(ui, |ui| {
                        workspace::dialog_button(ui, tr("Cancel", "取消"), false, can_cancel)
                            .clicked()
                    })
                },
            );
            if progress.dismissed || progress.inner {
                job.cancel();
            }
            context.request_repaint_after(std::time::Duration::from_millis(100));
        }
    }

    fn show_export_form(&mut self, ui: &mut egui::Ui, context: &egui::Context) {
        let tool = self.workspace;
        let mut submit = false;
        tool_form(ui, tool, &Palette::new(context), |ui| {
            if tool == Tool::Organize {
                if workspace::text_action(
                    ui,
                    tr("Back to thumbnails", "返回缩略图"),
                    false,
                    self.modal_allowed(),
                )
                .clicked()
                {
                    self.organize_grid.manual = false;
                    return;
                }
                ui.add_space(12.);
            }
            workspace::tool_intro(ui, tool);
            let valid = if tool == Tool::Office {
                self.show_office_tool(ui, context);
                true
            } else if self.pdf_tool.is_some() {
                ui.add_enabled_ui(self.modal_allowed(), |ui| self.show_pdf_tool(ui, context))
                    .inner
            } else {
                self.show_batch_export(ui, context)
            };
            let ready = valid
                && match tool {
                    Tool::Office => self.office_source.is_some(),
                    Tool::Images => {
                        matches!(&self.pdf_tool, Some(PdfTool::Images {inputs, ..}) if !inputs.is_empty())
                    }
                    _ => self.source_document().is_some(),
                };
            ui.add_space(15.);
            ui.horizontal(|ui| {
                ui.spacing_mut().button_padding = egui::vec2(12., 6.);
                submit = workspace::ToolFooter::button(
                    ui,
                    tool.export_action(),
                    true,
                    ready && self.workspace_can_switch(),
                );
            });
            ui.add_space(18.);
        });
        if submit {
            if tool == Tool::Office {
                if let Some(source) = self.office_source.clone() {
                    self.convert_office_document(context, source);
                }
            } else if self.pdf_tool.is_some() {
                self.choose_tool_output();
            } else {
                self.choose_batch_output();
            }
        }
    }

    fn show_batch_export(&mut self, ui: &mut egui::Ui, context: &egui::Context) -> bool {
        self.tool_source(ui, context);
        let count = self.source_document().map(|doc| doc.document.page_count());
        let Some(export) = self.batch_options.as_mut() else {
            return false;
        };
        let all = tr("All Pages", "全部页面");
        let custom = tr("Selected Pages", "指定页码");
        if workspace::settings_heading(
            ui,
            tr("Export Pages", "导出页面"),
            export.custom_range || !export.range.is_empty(),
        ) {
            export.custom_range = false;
            export.range.clear();
            self.error = None;
        }
        let range_label = if export.custom_range { custom } else { all };
        workspace::form_combo(ui, "batch-range", range_label, |ui| {
            workspace::field_option(ui, &mut export.custom_range, false, all);
            workspace::field_option(ui, &mut export.custom_range, true, custom);
        });
        if export.custom_range {
            ui.add_space(12.0);
            workspace::form_label(ui, tr("Page Range", "页码范围"));
            let valid = range_input(ui, &mut export.range, "1–3, 5", count, true);
            workspace::form_hint(
                ui,
                tr(
                    "Enter page numbers or ranges. Pages are exported once.",
                    "输入单个页码或页码范围，每个页面只导出一次。",
                ),
            );
            return valid;
        }
        true
    }

    fn choose_batch_output(&mut self) {
        let Some(export) = self.batch_options.as_ref() else {
            return;
        };
        if let Some(index) = self.source_index() {
            let name = &self.documents[index].path;
            let stem = name
                .file_stem()
                .unwrap_or(name.as_os_str())
                .to_string_lossy();
            let dialog = if let Some(ext) = export.format.extension() {
                FileDialog::files(export.format.label(), &[ext])
                    .save(format!("{stem}-export.{ext}"))
            } else {
                FileDialog::folder()
            };
            self.choose_file(dialog, |reader, ctx, path| {
                if let Some(options) = reader.batch_options.take() {
                    let result = reader.start_batch_export(ctx, &options, path);
                    reader.batch_options = Some(options);
                    result?;
                    reader.choose_workspace(Tool::Reader);
                }
                Ok(())
            });
        }
    }

    fn show_office_tool(&mut self, ui: &mut egui::Ui, context: &egui::Context) {
        if let Some(path) = drop_tool_input(context, pdfsee::office::supports) {
            self.office_source = Some(path);
        }
        if workspace::file_choice(
            ui,
            tr("Choose or drop a file", "选择文件或拖到此处"),
            "Word、Excel、PowerPoint、OpenDocument、RTF、TXT",
        ) {
            self.choose_file(
                FileDialog::files("Office documents", pdfsee::office::EXTENSIONS),
                |reader, _, path| {
                    reader.office_source = Some(path);
                    Ok(())
                },
            );
        }
        if let Some(path) = &self.office_source {
            let remove = ui
                .horizontal(|ui| {
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let clicked = ui
                            .add(workspace::button_surface(
                                egui::Button::new("×"),
                                egui::Color32::TRANSPARENT,
                                egui::Stroke::NONE,
                            ))
                            .on_hover_text(tr("Remove file", "移除文件"))
                            .clicked();
                        ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                            ui.add(
                                egui::Label::new(
                                    path.file_name()
                                        .unwrap_or(path.as_os_str())
                                        .to_string_lossy(),
                                )
                                .truncate(),
                            )
                            .on_hover_text(path.display().to_string());
                        });
                        clicked
                    })
                    .inner
                })
                .inner;
            if remove {
                self.office_source = None;
            }
            ui.separator();
        }
    }

    fn convert_office_document(&mut self, context: &egui::Context, input: PathBuf) {
        self.error = None;
        if let Some(executable) = pdfsee::office::find() {
            let name = input.with_extension("pdf");
            if let Some(filename) = name.file_name() {
                self.choose_file(
                    FileDialog::pdf().save(filename.to_string_lossy()),
                    move |reader, ctx, destination| {
                        reader.start_office_conversion(ctx, input, executable, destination)
                    },
                );
                context.request_repaint();
            }
        } else {
            self.office_install_prompt = Some(input);
        }
    }

    fn show_office_install_prompt(&mut self, context: &egui::Context) {
        let Some(input) = self.office_install_prompt.take() else {
            return;
        };
        if context.input(|input| input.key_pressed(egui::Key::Escape)) {
            return;
        }
        let card = workspace::show_dialog(context, "office-install", |ui| {
            ui.set_width(390.0);
            workspace::dialog_heading(ui, tr("LibreOffice required", "需要 LibreOffice"));
            ui.label(tr(
                "Install LibreOffice, then retry to convert the selected document.",
                "请安装 LibreOffice，再重试转换已选文档。",
            ));
            let name = input
                .file_name()
                .unwrap_or(input.as_os_str())
                .to_string_lossy();
            ui.add(egui::Label::new(name.as_ref()).truncate())
                .on_hover_text(name.as_ref());
            #[cfg(target_os = "linux")]
            workspace::form_hint(
                ui,
                tr(
                    "You can also install LibreOffice through your system's software center.",
                    "也可以通过系统的软件中心安装 LibreOffice。",
                ),
            );
            ui.add_space(12.0);
            ui.horizontal(|ui| {
                ui.hyperlink_to(
                    tr("Official LibreOffice download", "LibreOffice 官方下载"),
                    "https://www.libreoffice.org/download/",
                );
            });
            let (retry, cancel) = workspace::confirm_buttons(ui, tr("Retry", "重试"), true);
            (retry.clicked(), cancel)
        });
        let (retry, cancel) = card.inner;
        let visible = !card.dismissed;
        if visible && !cancel {
            if retry {
                self.convert_office_document(context, input);
            } else {
                self.office_install_prompt = Some(input);
            }
        }
    }

    fn start_office_conversion(
        &mut self,
        context: &egui::Context,
        input: PathBuf,
        executable: PathBuf,
        destination: PathBuf,
    ) -> Result<(), String> {
        let engine = self.engine.map_err(str::to_owned)?;
        if !destination
            .extension()
            .is_some_and(|value| value.eq_ignore_ascii_case("pdf"))
        {
            return Err("Choose a filename ending in .pdf.".into());
        }
        if let Ok(existing) = destination.canonicalize() {
            if input.canonicalize().is_ok_and(|path| path == existing)
                || self
                    .documents
                    .iter()
                    .any(|document| document.path == existing)
            {
                return Err(
                    "Choose a destination other than the input file or an open PDF.".into(),
                );
            }
        }
        let job = super::office_convert::start(
            Arc::clone(engine),
            executable,
            input,
            destination,
            context.clone(),
        )?;
        self.job = Some(job);
        Ok(())
    }

    fn start_batch_export(
        &mut self,
        context: &egui::Context,
        options: &BatchOptions,
        destination: PathBuf,
    ) -> Result<(), String> {
        let open = self.source_document().ok_or("Open a PDF first.")?;
        let engine = self.engine.map_err(str::to_owned)?;
        let stem = open
            .path
            .file_stem()
            .unwrap_or(open.path.as_os_str())
            .to_string_lossy();
        let destination = if options.format.extension().is_none() {
            destination.join(format!("{stem}-pages"))
        } else {
            destination
        };
        if let Some(extension) = options.format.extension() {
            if !destination
                .extension()
                .is_some_and(|value| value.eq_ignore_ascii_case(extension))
            {
                return Err(format!("Choose a filename ending in .{extension}."));
            }
        }
        if let Ok(existing) = destination.canonicalize() {
            if self
                .documents
                .iter()
                .any(|document| document.path == existing)
            {
                return Err("Choose a destination that is not open in a tab.".into());
            }
        }
        let request = batch_export::Request::new(
            options.format,
            if options.custom_range {
                &options.range
            } else {
                ""
            },
            open.document.page_count(),
            destination,
        )?;
        let snapshot = open.document.export_snapshot()?;
        let job = batch_export::start(
            Arc::clone(engine),
            snapshot,
            open.password.clone(),
            request,
            context.clone(),
        )?;
        self.error = None;
        self.job = Some(job);
        Ok(())
    }

    fn empty_pdf_tool(&mut self, ui: &mut egui::Ui, context: &egui::Context) {
        tool_form(ui, self.workspace, &Palette::new(context), |ui| {
            workspace::tool_intro(ui, self.workspace);
            ui.add_enabled_ui(self.modal_allowed(), |ui| self.tool_source(ui, context));
        });
    }

    fn tool_source(&mut self, ui: &mut egui::Ui, context: &egui::Context) {
        if let Some(path) = drop_tool_input(context, |path| {
            path.extension()
                .is_some_and(|extension| extension.eq_ignore_ascii_case("pdf"))
        }) {
            self.open(context, path, None);
        }
        if workspace::file_choice(
            ui,
            tr("Choose or drop a file", "选择文件或拖到此处"),
            tr("PDF file", "PDF 文件"),
        ) {
            self.choose_document();
        }
        if self.source_index().is_none()
            && self.active_document().is_some()
            && workspace::current_pdf_choice(ui, self.workspace_can_switch())
        {
            self.use_current_pdf();
            context.request_repaint();
            return;
        }
        let name = self
            .source_document()
            .and_then(|open| open.path.file_name())
            .map(|name| name.to_string_lossy().into_owned());
        if let Some(name) = name {
            if workspace::form_source_removed(ui, &name) {
                self.clear_workspace();
                context.request_repaint();
                return;
            }
            ui.separator();
            ui.add_space(12.0);
        }
    }

    fn show_document_bar(&mut self, ui: &mut egui::Ui, context: &egui::Context, index: usize) {
        let path = &self.documents[index].path;
        let name = path
            .file_name()
            .unwrap_or(path.as_os_str())
            .to_string_lossy();
        let action = ui
            .add_enabled_ui(self.modal_allowed(), |ui| {
                workspace::document_bar(ui, &name)
            })
            .inner;
        match action {
            Some(DocumentAction::Remove) => self.clear_workspace(),
            Some(DocumentAction::Replace) => self.choose_document(),
            None => return,
        }
        context.request_repaint();
    }

    fn show_watermark_tool(&mut self, ui: &mut egui::Ui, context: &egui::Context) {
        let Some(index) = self.source_index() else {
            self.empty_pdf_tool(ui, context);
            return;
        };

        if self.job.is_some() {
            ui.disable();
        }
        let Some(mut form) = self.watermark.take() else {
            return;
        };

        let open = &self.documents[index];
        form.set_source(&open.path, open.page, open.revision);
        use super::watermark::Action;
        match form.show(ui, &open.document, open.page, &open.page_sizes) {
            Some(Action::ChoosePicture { append }) => {
                self.choose_file(
                    FileDialog::files(tr("PNG or JPEG", "PNG 或 JPEG"), &["png", "jpg", "jpeg"]),
                    move |reader, _, path| {
                        if let Some(form) = &mut reader.watermark {
                            form.import_picture(&path, append);
                        }
                        Ok(())
                    },
                );
            }
            Some(Action::SaveCopy) => {
                self.choose_file(
                    self.copy_dialog(
                        index,
                        if self.workspace == Tool::Seal {
                            tr("sealed", "骑缝章")
                        } else {
                            tr("watermark", "水印")
                        },
                    ),
                    move |reader, ctx, path| reader.save_watermark_copy(ctx, index, path),
                );
            }
            Some(Action::SaveCurrent) => match self.save_watermark(context, &form, index) {
                Ok(()) => {
                    self.watermark = Some(form);
                    self.choose_workspace(Tool::Reader);
                    return;
                }
                Err(error) => self.error = Some(error),
            },
            None => {}
        }
        self.watermark = Some(form);
    }

    fn save_watermark_copy(
        &mut self,
        context: &egui::Context,
        index: usize,
        path: PathBuf,
    ) -> Result<(), String> {
        self.validate_copy_path(&path)?;
        if self.job.is_some() {
            return Ok(());
        }
        let Some(form) = &self.watermark else {
            return Ok(());
        };
        let engine = Arc::clone(self.engine.map_err(str::to_owned)?);
        let open = &self.documents[index];
        let pages = form.pages(open.page, open.document.page_count())?;
        let snapshot = open.document.watermark_snapshot()?;
        let plan = form.copy_plan()?;
        let source = open.path.clone();
        let password = open.password.clone();
        let title = if self.workspace == Tool::Seal {
            tr("Applying seals", "正在盖章")
        } else {
            tr("Adding watermark", "正在添加水印")
        };
        let mut job = super::background::Job::start(
            title,
            Some(path.clone()),
            Some(pages.len()),
            context.clone(),
            move |progress| {
                let staged = pdf::Document::from_snapshot(&engine, snapshot, password.as_deref())
                    .map_err(|e| e.to_string())?;
                staged.apply_copy_plan(&plan, &pages, progress)?;
                progress.start_commit()?;
                staged.save_edited_copy(&source, &path)?;
                Ok(())
            },
        )?;
        job.toast_since = Some(std::time::Instant::now());
        self.success_notice = None;
        self.job = Some(job);
        context.request_repaint();
        Ok(())
    }

    fn save_watermark(
        &mut self,
        context: &egui::Context,
        form: &super::watermark::Form,
        index: usize,
    ) -> Result<(), String> {
        let engine = self.engine.map_err(str::to_owned)?;
        let open = &mut self.documents[index];
        let page = open.page;
        let pages = form.pages(page, open.document.page_count())?;
        let (staged, snapshot) =
            open.document
                .edited(engine, open.password.as_deref(), page, form.edit(&pages))?;
        let texture = load_texture(context, &staged, page).map_err(|error| error.to_string())?;
        let version = staged.save_in_place(&open.path, open.source_version)?;
        open.accept_edit(staged, snapshot, texture, page, pdf::EditScope::Document);
        open.source_version = version;
        open.saved_revision = open.revision;
        open.organize_base = None;
        self.notify_success(tr("Saved", "已保存"));
        Ok(())
    }

    fn show_pdf_tool(&mut self, ui: &mut egui::Ui, context: &egui::Context) -> bool {
        if matches!(
            self.pdf_tool,
            Some(PdfTool::Compress(_) | PdfTool::ExportPages { .. })
        ) {
            self.tool_source(ui, context);
        }
        let Some(mut tool) = self.pdf_tool.take() else {
            return false;
        };
        let mut valid = true;
        match &mut tool {
            PdfTool::ExportPages { range, rotation } => {
                if workspace::settings_heading(
                    ui,
                    tr("Page range or new order", "页码范围或新顺序"),
                    !range.is_empty() || *rotation != PdfPageRenderRotation::None,
                ) {
                    range.clear();
                    *rotation = PdfPageRenderRotation::None;
                    self.error = None;
                }
                let count = self.source_document().map(|doc| doc.document.page_count());
                valid = range_input(
                    ui,
                    range,
                    tr("e.g. 1-3, 5, 8-6", "例如 1-3, 5, 8-6"),
                    count,
                    false,
                );
                workspace::form_hint(
                    ui,
                    tr(
                        "Leave blank to use all pages. Pages are exported in the order entered.",
                        "留空使用全部页面。可按你输入的顺序导出。",
                    ),
                );
                if self.workspace == Tool::Organize {
                    ui.add_space(12.0);
                    workspace::form_label(ui, tr("Clockwise Rotation", "顺时针旋转"));
                    let unchanged = tr("Keep Original Orientation", "保持原方向");
                    let label = |angle: PdfPageRenderRotation| {
                        if angle == PdfPageRenderRotation::None {
                            unchanged.to_owned()
                        } else {
                            format!("{}°", angle.as_degrees())
                        }
                    };
                    workspace::form_combo(ui, "organize-rotation", label(*rotation), |ui| {
                        for angle in pdf::ROTATIONS {
                            workspace::field_option(ui, rotation, angle, label(angle));
                        }
                    });
                }
            }
            PdfTool::Compress(level) => {
                let default = super::compress_pdf::Level::Balanced;
                if workspace::settings_heading(ui, tr("Compression", "压缩方式"), *level != default)
                {
                    *level = default;
                    self.error = None;
                }
                workspace::form_combo(ui, "compression", level.label(), |ui| {
                    for mode in super::compress_pdf::Level::ALL {
                        workspace::field_option(ui, level, mode, mode.label());
                    }
                });
                ui.add_space(8.0);
                ui.weak(level.description());
            }
            PdfTool::Split(_) | PdfTool::Merge { .. } => {
                unreachable!("handled by thumbnail workspaces")
            }
            PdfTool::Images {
                inputs,
                paper,
                order,
            } => {
                let dropped = context.input_mut(|input| {
                    std::mem::take(&mut input.raw.dropped_files)
                        .into_iter()
                        .filter_map(|file| file.path)
                        .filter(|path| super::image_convert::supports(path))
                        .collect::<Vec<_>>()
                });
                inputs.extend(dropped);
                if workspace::file_choice(
                    ui,
                    tr("Choose or drop a file", "选择文件或拖到此处"),
                    "JPG、JPEG、PNG",
                ) {
                    self.choose_files(
                        FileDialog::files("PNG and JPEG", super::image_convert::EXTENSIONS)
                            .multiple(),
                        |reader, _, files| {
                            if let Some(PdfTool::Images { inputs, .. }) = &mut reader.pdf_tool {
                                inputs.extend(files);
                            }
                            Ok(())
                        },
                    );
                }
                if !inputs.is_empty() {
                    ui.horizontal(|ui| {
                        if workspace::remove_all_button(ui).clicked() {
                            inputs.clear();
                            *order = InputOrder::default();
                        }
                    });
                }
                file_order(ui, inputs, order);
                ui.add_space(12.0);
                let default = super::image_convert::Paper::Original;
                if workspace::settings_heading(
                    ui,
                    tr("Paper Size", "纸张尺寸"),
                    *paper != default || order.changed(),
                ) {
                    order.restore(inputs);
                    *paper = default;
                    self.error = None;
                }
                let label = |size: super::image_convert::Paper| match size {
                    super::image_convert::Paper::Original => tr("Fit Images", "适合图片尺寸"),
                    _ => size.label(),
                };
                workspace::form_combo(ui, "images-paper-size", label(*paper), |ui| {
                    for size in super::image_convert::Paper::ALL {
                        workspace::field_option(ui, paper, size, label(size));
                    }
                });
            }
        }
        self.pdf_tool = Some(tool);
        valid
    }

    fn choose_tool_output(&mut self) {
        let Some(tool) = self.pdf_tool.as_ref() else {
            return;
        };
        let dialog = match tool {
            PdfTool::Split(_) => FileDialog::folder(),
            PdfTool::ExportPages { .. } => FileDialog::pdf().save("selected-pages.pdf"),
            PdfTool::Merge { .. } => FileDialog::pdf().save("merged.pdf"),
            PdfTool::Images { .. } => FileDialog::pdf().save("images.pdf"),
            PdfTool::Compress(_) => {
                let Some(open) = self.source_document() else {
                    return;
                };
                FileDialog::pdf().save(super::compress_pdf::output_name(&open.path))
            }
        };
        self.choose_file(dialog, |reader, ctx, path| {
            let Some(tool) = reader.pdf_tool.take() else {
                return Ok(());
            };
            if let Err(error) = reader.write_pdf_tool_output(ctx, &tool, path) {
                reader.pdf_tool = Some(tool);
                return Err(error);
            }
            if matches!(tool, PdfTool::Merge { .. } | PdfTool::Compress(_)) && reader.job.is_some()
            {
                reader.retry_tool = Some(reader.workspace);
            }
            reader.pdf_tool = Some(tool);
            reader.choose_workspace(Tool::Reader);
            Ok(())
        });
    }

    fn write_pdf_tool_output(
        &mut self,
        context: &egui::Context,
        tool: &PdfTool,
        output: PathBuf,
    ) -> Result<(), String> {
        if let PdfTool::Split(settings) = tool {
            let open = self.source_document().ok_or("Open a PDF first.")?;
            let plan = settings.build(open.document.page_count())?;
            let stem = open
                .path
                .file_stem()
                .unwrap_or(open.path.as_os_str())
                .to_string_lossy();
            let destination = output.join(format!("{stem}-parts"));
            let engine = self.engine.map_err(str::to_owned)?;
            let request = batch_export::SplitRequest {
                titles: plan.titles,
                pages: plan.pages,
                ends: plan.ends,
                destination,
            };
            self.job = Some(batch_export::start_split(
                Arc::clone(engine),
                open.document.export_snapshot()?,
                open.password.clone(),
                request,
                context.clone(),
            )?);
        } else {
            self.save_pdf_tool(context, tool, &output)?;
            if self.job.is_none() {
                self.notify_success(tr("Export complete", "导出成功"));
            }
        }
        self.error = None;
        Ok(())
    }

    fn save_pdf_tool(
        &mut self,
        context: &egui::Context,
        tool: &PdfTool,
        output: &std::path::Path,
    ) -> Result<(), String> {
        if !output
            .extension()
            .is_some_and(|extension| extension.eq_ignore_ascii_case("pdf"))
        {
            return Err("Choose a filename ending in .pdf.".into());
        }
        if let Ok(existing) = output.canonicalize() {
            if self
                .documents
                .iter()
                .any(|document| document.path == existing)
            {
                return Err("Choose a destination that is not open in a tab.".into());
            }
        }
        let engine = self.engine.map_err(str::to_owned)?;
        match tool {
            PdfTool::Compress(level) => {
                let open = self.source_document().ok_or("Open a PDF first.")?;
                if open.dirty() {
                    return Err(
                        tr("Save changes before compressing.", "请先保存改动再压缩。").into(),
                    );
                }
                open.document.check_compression()?;
                self.job = Some(super::compress_pdf::start(
                    Arc::clone(engine),
                    open.path.clone(),
                    open.source_version,
                    *level,
                    output.to_owned(),
                    context.clone(),
                )?);
                Ok(())
            }
            PdfTool::Split(_) => unreachable!(),
            PdfTool::ExportPages { range, rotation } => {
                let open = self.source_document().ok_or("Open a PDF first.")?;
                let pages = pdfsee::pages::parse(range, usize::from(open.document.page_count()))?;
                self.job = Some(batch_export::start_page_export(
                    Arc::clone(engine),
                    open.document.export_snapshot()?,
                    open.password.clone(),
                    batch_export::PageExport {
                        source: open.path.clone(),
                        destination: output.to_path_buf(),
                        pages,
                        rotation: *rotation,
                    },
                    context.clone(),
                )?);
                Ok(())
            }
            PdfTool::Merge {
                paths,
                passwords,
                options,
            } => {
                let inputs = paths
                    .iter()
                    .map(|path| super::merge_pdf::Input {
                        path: path.clone(),
                        password: passwords
                            .get(path)
                            .filter(|password| !password.is_empty())
                            .cloned(),
                    })
                    .collect();
                self.job = Some(super::merge_pdf::start(
                    Arc::clone(engine),
                    inputs,
                    options.clone(),
                    output.to_path_buf(),
                    context.clone(),
                )?);
                Ok(())
            }
            PdfTool::Images { inputs, paper, .. } => {
                self.job = Some(super::image_convert::start(
                    Arc::clone(engine),
                    inputs.clone(),
                    *paper,
                    output.to_path_buf(),
                    context.clone(),
                )?);
                Ok(())
            }
        }
    }

    #[cfg(target_os = "macos")]
    pub(super) fn install_native_menu(&mut self, menu: super::macos_open::Registration) {
        menu.install_menu(&self.language, self.rail_visible);
        menu.update_password_menu(self.password_action_title(), self.has_opening_password());
        self.native_menu = Some(menu);
    }

    fn select_language(
        &mut self,
        context: &egui::Context,
        language: super::localization::Language,
    ) {
        self.language.select(language);
        #[cfg(target_os = "macos")]
        if let Some(menu) = &self.native_menu {
            menu.install_menu(&self.language, self.rail_visible);
            menu.update_password_menu(self.password_action_title(), self.has_opening_password());
        }
        context.request_repaint();
    }

    #[cfg(target_os = "macos")]
    fn handle_native_menu(&mut self, context: &egui::Context) {
        for command in super::macos_open::take_commands() {
            self.finish_seal(context, true);
            if matches!(command, super::macos_open::MenuCommand::ToggleSidebar)
                || self.finish_text(context, false)
            {
                self.handle_native_menu_command(context, command);
            }
        }
    }

    #[cfg(target_os = "macos")]
    fn handle_native_menu_command(
        &mut self,
        context: &egui::Context,
        command: super::macos_open::MenuCommand,
    ) {
        use super::{macos_open::MenuCommand, shortcuts::Action};

        match command {
            MenuCommand::ToggleSidebar => self.toggle_tool_sidebar(),
            MenuCommand::Appearance(preference) => {
                self.appearance = preference;
                appearance::apply(context, preference);
            }
            MenuCommand::Settings => self.open_settings(),
            MenuCommand::Language(language) => self.select_language(context, language),
            MenuCommand::Reader(Action::CloseWindow) => self.request_app_close(context),
            MenuCommand::Feedback => Self::open_feedback(context),
            MenuCommand::About => {
                if self.about_allowed() {
                    self.about.visible = true;
                }
            }
            MenuCommand::Association => {
                if self.about_allowed() {
                    self.start_association(context);
                }
            }
            MenuCommand::CheckForUpdates => {
                if self.about_allowed() {
                    self.about.check_now(context);
                }
            }
            _ if !self.editing_allowed() || self.edit_dialog.is_some() => {}
            MenuCommand::Reader(Action::Open) if self.engine.is_err() => {}
            MenuCommand::Reader(action) => self.run_reader_action(context, action),
            MenuCommand::AddWatermark => {
                if self.active.is_some() {
                    self.choose_workspace(Tool::Watermark);
                }
            }
            MenuCommand::SavePrintLayout if self.active.is_some() => {
                self.error = None;
                self.print_options = Some(PrintOptions::default());
            }
            MenuCommand::SavePrintLayout => {}
        }
    }

    fn handle_shortcut(&mut self, context: &egui::Context) {
        use super::shortcuts::Action;

        if context.input_mut(|i| i.consume_key(egui::Modifiers::COMMAND, egui::Key::Comma)) {
            self.open_settings();
            return;
        }
        if !self.editing_allowed() || self.edit_dialog.is_some() {
            return;
        }
        let Some(action) = super::shortcuts::take(context, |action| match action {
            Action::Present { .. } => self.can_present(),
            Action::Open => self.engine.is_ok(),
            Action::CloseWindow => true,
            Action::PreviousMatch | Action::NextMatch => self
                .active_document()
                .is_some_and(|open| open.search.has_matches()),
            Action::PreviousTab | Action::NextTab => self.documents.len() > 1,
            Action::CancelPageTool => self
                .active_document()
                .is_some_and(|open| open.page_tool.is_some()),
            _ => self.active.is_some(),
        }) else {
            return;
        };
        self.run_reader_action(context, action);
    }

    fn run_reader_action(&mut self, context: &egui::Context, action: super::shortcuts::Action) {
        use super::shortcuts::Action;
        match action {
            Action::Open => self.choose_document(),
            Action::CloseWindow => self.request_app_close(context),
            Action::JumpPage => {
                self.error = None;
                self.page_number_dialog = Some(PageNumberDialog::new(PageNumberAction::Jump));
            }
            _ => {
                let Some(index) = self.active else {
                    return;
                };
                let page = self.documents[index].page;
                let last = self.documents[index].document.page_count() - 1;
                match action {
                    Action::Present { current } => self.start_presentation(context, current),
                    Action::Print => self.open_print(context),
                    Action::Save => self.error = self.save_tab(index).err(),
                    Action::SaveCopy => self.begin_password_save(true),
                    Action::SetPassword => self.begin_password_save(false),
                    Action::RemovePassword => {
                        if self.has_opening_password() {
                            self.error = None;
                            self.password_save = Some(PasswordSaveDialog {
                                remove_password: true,
                                ..Default::default()
                            });
                        }
                    }

                    Action::Find => self.documents[index].search.open(),
                    Action::PreviousMatch | Action::NextMatch => {
                        let open = &mut self.documents[index];
                        open.search
                            .update_highlights(&open.document, &open.ocr, page);
                        if let Some(page) =
                            open.search.navigate(page, action == Action::PreviousMatch)
                        {
                            self.change_page(context, page);
                        }
                    }
                    Action::Undo => self.undo_edit(context),
                    Action::CloseTab => self.request_close_tab(context, index),
                    Action::PreviousTab => self.activate(
                        context,
                        Some(index.checked_sub(1).unwrap_or(self.documents.len() - 1)),
                    ),
                    Action::NextTab => {
                        self.activate(context, Some((index + 1) % self.documents.len()))
                    }
                    Action::PreviousPage => self.change_page(context, page.saturating_sub(1)),
                    Action::NextPage => self.change_page(context, (page + 1).min(last)),
                    Action::FirstPage => self.change_page(context, 0),
                    Action::LastPage => self.change_page(context, last),
                    Action::CancelPageTool => self.documents[index].page_tool = None,
                    Action::Open | Action::CloseWindow | Action::JumpPage => unreachable!(),
                }
            }
        }
    }
    #[cfg(any(windows, target_os = "linux"))]
    fn show_desktop_menu_bar(&mut self, context: &egui::Context, palette: &Palette) {
        use super::shortcuts::Action;

        let enabled = self.editing_allowed();
        let has_document = self.active.is_some();
        let multiple_tabs = self.documents.len() > 1;
        let mut action = None;
        let mut language = None;
        menu_style::MenuLayout::current().show_bar(context, palette, |ui| {
            menu_style::popup(context, || {
                egui::menu::bar(ui, |ui| {
                    menu_style::bar(ui, palette);
                    ui.add_enabled_ui(enabled, |ui| {
                        menu_style::bar_item(ui, palette, tr("File", "文件"), |ui| {
                            menu_style::rows(ui);
                            let entries: [(_, _, _, &[u8]); 7] = [
                                (
                                    tr("Open PDF…", "打开 PDF…"),
                                    Action::Open,
                                    self.engine.is_ok(),
                                    toolbar_icon!("folder-open"),
                                ),
                                (
                                    tr("Close document", "关闭文档"),
                                    Action::CloseTab,
                                    has_document,
                                    toolbar_icon!("close"),
                                ),
                                (
                                    tr("Save", "保存"),
                                    Action::Save,
                                    has_document,
                                    toolbar_icon!("save"),
                                ),
                                (
                                    tr("Save As…", "另存为…"),
                                    Action::SaveCopy,
                                    has_document,
                                    toolbar_icon!("save-all"),
                                ),
                                (
                                    self.password_action_title(),
                                    Action::SetPassword,
                                    has_document,
                                    toolbar_icon!("lock"),
                                ),
                                (
                                    tr("Remove Opening Password…", "移除打开密码…"),
                                    Action::RemovePassword,
                                    self.has_opening_password(),
                                    toolbar_icon!("lock"),
                                ),
                                (
                                    tr("Print…", "打印…"),
                                    Action::Print,
                                    has_document,
                                    toolbar_icon!("printer"),
                                ),
                            ];
                            for (label, command, available, icon) in entries {
                                if ui
                                    .add_enabled(available, menu_style::button(ui, label, icon))
                                    .clicked()
                                {
                                    action = Some(command);
                                    ui.close_menu();
                                }
                            }
                        });
                        ui.add_enabled_ui(has_document, |ui| {
                            menu_style::bar_item(ui, palette, tr("Edit", "编辑"), |ui| {
                                self.edit_menu(ui, context)
                            });
                        });
                        menu_style::bar_item(ui, palette, tr("View", "视图"), |ui| {
                            menu_style::rows(ui);
                            ui.set_min_width(148.0);
                            appearance::menu(ui, &mut self.appearance);
                            language = self.language.menu(ui);
                            if ui.button(tr("Settings…", "设置…")).clicked() {
                                self.open_settings();
                                ui.close_menu();
                            }
                            ui.separator();
                            if menu_style::choice(
                                ui,
                                tr("Navigation sidebar", "导航栏"),
                                Some(toolbar_icon!("panel-left")),
                                self.rail_visible,
                            )
                            .clicked()
                            {
                                self.toggle_tool_sidebar();
                                ui.close_menu();
                            }
                            if ui
                                .add_enabled(
                                    has_document,
                                    menu_style::button(
                                        ui,
                                        tr("Find in PDF…", "在 PDF 中查找…"),
                                        toolbar_icon!("search"),
                                    ),
                                )
                                .clicked()
                            {
                                action = Some(Action::Find);
                                ui.close_menu();
                            }
                            if ui
                                .add_enabled(
                                    has_document,
                                    menu_style::button(
                                        ui,
                                        tr("Go to page…", "跳转到页面…"),
                                        toolbar_icon!("arrow-right"),
                                    ),
                                )
                                .clicked()
                            {
                                action = Some(Action::JumpPage);
                                ui.close_menu();
                            }
                        });
                        menu_style::bar_item(ui, palette, tr("Window", "窗口"), |ui| {
                            menu_style::rows(ui);
                            let entries: [(_, _, &[u8]); 2] = [
                                (
                                    tr("Previous tab", "上一个标签页"),
                                    Action::PreviousTab,
                                    toolbar_icon!("chevron-up"),
                                ),
                                (
                                    tr("Next tab", "下一个标签页"),
                                    Action::NextTab,
                                    toolbar_icon!("chevron-down"),
                                ),
                            ];
                            for (label, command, icon) in entries {
                                if ui
                                    .add_enabled(multiple_tabs, menu_style::button(ui, label, icon))
                                    .clicked()
                                {
                                    action = Some(command);
                                    ui.close_menu();
                                }
                            }
                            ui.separator();
                            if ui
                                .add(menu_style::button(
                                    ui,
                                    tr("Minimize", "最小化"),
                                    toolbar_icon!("minus"),
                                ))
                                .clicked()
                            {
                                context.send_viewport_cmd(egui::ViewportCommand::Minimized(true));
                                ui.close_menu();
                            }
                            if ui
                                .add(menu_style::button(
                                    ui,
                                    tr("Close window", "关闭窗口"),
                                    toolbar_icon!("close"),
                                ))
                                .clicked()
                            {
                                action = Some(Action::CloseWindow);
                                ui.close_menu();
                            }
                        });
                    });
                    ui.add_enabled_ui(self.about_allowed(), |ui| {
                        menu_style::bar_item(ui, palette, tr("Help", "帮助"), |ui| {
                            menu_style::rows(ui);
                            ui.set_min_width(148.0);
                            if ui
                                .add(menu_style::button(
                                    ui,
                                    tr("Feedback", "反馈"),
                                    toolbar_icon!("message-square-text"),
                                ))
                                .clicked()
                            {
                                Self::open_feedback(context);
                                ui.close_menu();
                            }
                            if ui
                                .add(menu_style::button(
                                    ui,
                                    tr("About PDFSee", "关于 PDFSee"),
                                    toolbar_icon!("info"),
                                ))
                                .clicked()
                            {
                                self.about.visible = true;
                                ui.close_menu();
                            }
                            if ui
                                .add_enabled(
                                    self.update_download.is_none(),
                                    menu_style::button(
                                        ui,
                                        tr("Check for Updates…", "检查更新…"),
                                        toolbar_icon!("download"),
                                    ),
                                )
                                .clicked()
                            {
                                self.about.check_now(context);
                                ui.close_menu();
                            }
                        });
                    });
                });
            });
        });
        if let Some(action) = action {
            self.run_reader_action(context, action);
        }
        if let Some(language) = language {
            self.select_language(context, language);
        }
    }

    fn show_page_number_dialog(&mut self, context: &egui::Context) {
        let Some(mut dialog) = self.page_number_dialog.take() else {
            return;
        };
        let Some(open) = self.active_document() else {
            return;
        };
        if context.input(|input| input.key_pressed(egui::Key::Escape)) {
            self.error = None;
            return;
        }
        let count = open.document.page_count();
        let current = open.page;
        let (title, command) = match dialog.action {
            PageNumberAction::Jump => (tr("Go to page", "跳转到页面"), tr("Go", "跳转")),
            PageNumberAction::Move => (tr("Move current page", "移动当前页"), tr("Move", "移动")),
        };
        let card = workspace::show_dialog(context, "reader-page-number", |ui| {
            ui.set_width(318.0);
            workspace::dialog_heading(ui, title);
            ui.add_space(6.0);
            let field = workspace::form_input(
                ui,
                &mut workspace::Digits(&mut dialog.input),
                &format!("1–{count}"),
                false,
                workspace::ERROR_INSET,
            );
            if std::mem::take(&mut dialog.focus) {
                field.request_focus();
            }
            if field.changed() {
                self.error = None;
            }
            let target = dialog
                .input
                .parse::<u16>()
                .ok()
                .filter(|n| (1..=count).contains(n));
            if !dialog.input.is_empty() && target.is_none() {
                let error = if super::localization::chinese_ui() {
                    format!("请输入 1 至 {count} 之间的页码。")
                } else {
                    format!("Enter a page number from 1 to {count}.")
                };
                workspace::field_error(ui, &field, &error);
            }
            let (submit, cancel) = workspace::confirm_buttons(ui, command, target.is_some());
            let submitted = submit.clicked() || ui.input(|i| i.key_pressed(egui::Key::Enter));
            (target.filter(|_| submitted), cancel)
        });
        let (target, cancel) = card.inner;
        let visible = !cancel && !card.dismissed;
        if let Some(page) = target.filter(|_| visible) {
            let target = page - 1;
            self.error = match dialog.action {
                PageNumberAction::Jump => {
                    self.change_page(context, target);
                    return;
                }
                PageNumberAction::Move if current != target => self
                    .apply_edit(
                        context,
                        pdf::Edit::MovePage(super::page_order::PageMove {
                            from: current,
                            to: target,
                        }),
                    )
                    .err(),
                PageNumberAction::Move => None,
            };
            if self.error.is_none() {
                return;
            }
            dialog.focus = true;
        }
        if visible {
            self.page_number_dialog = Some(dialog);
        } else {
            self.error = None;
        }
    }
}

impl eframe::App for Reader<'_> {
    fn save(&mut self, storage: &mut dyn eframe::Storage) {
        eframe::set_value(storage, PAGE_LAYOUT_KEY, &self.page_layout);
        self.presentation.save(storage);
        self.language.save(storage);
        appearance::save(self.appearance, storage);
        self.highlight_color.save(storage);
        eframe::set_value(
            storage,
            TOOL_SIDEBAR_VISIBLE_KEY,
            &self.preferred_rail_visible,
        );
        self.rail_width.save(storage);
        self.reader_width.save(storage);
        self.about.save(storage);
        self.association_prompt.save(storage);
    }

    fn persist_egui_memory(&self) -> bool {
        false
    }

    fn raw_input_hook(&mut self, ctx: &egui::Context, input: &mut egui::RawInput) {
        #[cfg(target_os = "linux")]
        self.desktop_theme.fill_missing(ctx, input);
        if self.picker.is_some() || self.opening.is_some() {
            input.dropped_files.clear();
            // Keep releases so egui does not classify the next Ctrl+O as a repeat.
            input.events.retain(|event| {
                if let egui::Event::Key {
                    key: egui::Key::Escape,
                    pressed: true,
                    ..
                } = event
                {
                    self.cancel_picker = true;
                }
                !matches!(
                    event,
                    egui::Event::Key { pressed: true, .. }
                        | egui::Event::Text(_)
                        | egui::Event::Paste(_)
                        | egui::Event::Cut
                )
            });
            if let Some(viewport) = input.viewports.get_mut(&input.viewport_id) {
                viewport.events.retain(|event| {
                    if matches!(event, egui::ViewportEvent::Close) {
                        self.cancel_picker = true;
                        ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
                        false
                    } else {
                        true
                    }
                });
            }
        }
    }

    fn update(&mut self, context: &egui::Context, frame: &mut eframe::Frame) {
        #[cfg(windows)]
        super::windows_startup::StartupWindow::show_when_ready(
            &mut self.startup_window,
            context,
            frame,
        );
        if let Some(open) = self.active.and_then(|index| self.documents.get_mut(index)) {
            if let Some(error) = open.poll_render(context) {
                self.error = Some(error);
            }
        }
        if self.show_presentation(context) {
            return;
        }
        self.poll_update_download();
        self.association_prompt.poll(context);
        self.start_pending_update(context);
        let closing = context.input(|i| i.viewport().close_requested());
        if self
            .text_editor
            .as_ref()
            .is_some_and(|e| closing || (self.error_notice.is_none() && e.should_finish(context)))
            && !self.finish_text(context, false)
            && closing
        {
            context.send_viewport_cmd(egui::ViewportCommand::CancelClose);
        }
        if closing || context.input(|i| !i.raw.dropped_files.is_empty()) {
            self.finish_seal(context, true);
        } else if let Some(confirm) = self.insert_seal.as_ref().and_then(|s| s.outcome(context)) {
            self.finish_seal(context, confirm);
        }
        let rail_was_visible = self.rail_visible;
        let previous_rail_preference = self.preferred_rail_visible;
        let annotation_panel = matches!(
            self.edit_dialog,
            Some(editing::Dialog::Note { .. } | editing::Dialog::Highlight { .. })
        );
        if annotation_panel {
            self.show_edit_dialog(context);
        }
        #[cfg(target_os = "macos")]
        if context.input(|i| i.focused) && self.picker.is_none() && self.opening.is_none() {
            self.handle_native_menu(context);
        }
        if self.text_editor.is_none() && self.insert_seal.is_none() {
            self.handle_shortcut(context);
        }
        let palette = Palette::new(context);
        #[cfg(target_os = "linux")]
        if crate::linux_desktop::is_dde()
            && self
                .caption
                .sync(context, context.system_theme(), self.appearance)
            && crate::dde_caption::show(context, &palette, &self.window_title())
        {
            self.request_app_close(context);
        }
        #[cfg(any(windows, target_os = "linux"))]
        self.show_desktop_menu_bar(context, &palette);
        let mut language = None;
        if self.rail_visible {
            let frame = egui::Frame::new()
                .fill(palette.rail)
                .inner_margin(egui::Margin {
                    top: 18,
                    ..egui::Margin::symmetric(15, 13)
                });
            self.rail_width = self.rail_width.show(context, frame, |ui| {
                let (chosen, brand, settings) = ui
                    .add_enabled_ui(self.workspace_can_switch(), |ui| {
                        workspace::rail(ui, &palette, self.workspace)
                    })
                    .inner;
                menu_style::popup(context, || {
                    brand.context_menu(|ui| {
                        menu_style::rows(ui);
                        ui.set_min_width(195.0);
                        appearance::menu(ui, &mut self.appearance);
                        language = self.language.menu(ui);
                        if ui
                            .add(menu_style::button(
                                ui,
                                tr("Set as default PDF reader", "设为默认 PDF 阅读器"),
                                toolbar_icon!("folder-open"),
                            ))
                            .clicked()
                        {
                            self.start_association(context);
                            ui.close_menu();
                        }
                        if ui
                            .add(menu_style::button(
                                ui,
                                tr("About…", "关于…"),
                                toolbar_icon!("info"),
                            ))
                            .clicked()
                        {
                            self.about.visible = true;
                            ui.close_menu();
                        }
                    })
                });
                if settings {
                    self.open_settings();
                }
                if let Some(tool) = chosen {
                    self.choose_workspace(tool);
                }
            });
        }
        let mut zoom_multiplier = 1.0;
        if self.workspace != Tool::Reader || self.documents.is_empty() {
            self.show_workspace_header(context, &palette);
        }
        if self.association_prompt.visible && self.association.is_none() {
            let size = association::PROMPT_BUTTON_SIZE;
            egui::TopBottomPanel::top("default-pdf-banner")
                .frame(palette.frame(palette.selected, 12, 6))
                .show(context, |ui| {
                    ui.horizontal(|ui| {
                        let text_width =
                            (ui.available_width() - 2.0 * (size.x + ui.spacing().item_spacing.x))
                                .max(60.0);
                        ui.allocate_ui_with_layout(
                            egui::vec2(text_width, size.y),
                            egui::Layout::left_to_right(egui::Align::Center),
                            |ui| ui.add(egui::Label::new(
                                egui::RichText::new(tr(
                                    "Set PDFSee as the default PDF reader to open PDFs with a double-click.",
                                    "将 PDFSee 设为默认 PDF 阅读器，以后双击 PDF 就能直接打开。",
                                ))
                                .size(13.0)
                                .color(palette.label),
                            )
                            .wrap()),
                        );
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if ui
                                .add(workspace::button_surface(
                                    association::prompt_button(
                                        ui,
                                        egui::RichText::new(tr("Don’t ask again", "不再提示"))
                                            .color(palette.label),
                                    ),
                                    palette.paper,
                                    egui::Stroke::new(1.0, palette.rule),
                                ))
                                .clicked()
                            {
                                self.association_prompt.dismiss();
                                if let Some(storage) = frame.storage_mut() {
                                    self.association_prompt.save(storage);
                                    storage.flush();
                                }
                            }
                            if ui
                                .add_enabled(
                                    self.workspace_can_switch(),
                                    workspace::button_surface(
                                        association::prompt_button(
                                            ui,
                                            egui::RichText::new(tr("Set as default", "设为默认")).font(workspace::action_font(ui,true))
                                                .color(egui::Color32::WHITE),
                                        ),
                                        palette.primary,
                                        egui::Stroke::NONE,
                                    ),
                                )
                                .clicked()
                            {
                                self.start_association(context);
                            }
                        });
                    });
                });
        }
        if self.workspace == Tool::Reader {
            self.show_tabs(context);
        }
        if self.workspace == Tool::Reader && self.active.is_some() {
            const TOOLBAR_ROW_HEIGHT: f32 = 32.0;
            const TOOLBAR_PADDING_Y: i8 = 3;
            let toolbar = egui::TopBottomPanel::top("reader-controls")
                .show_separator_line(false)
                .min_height(TOOLBAR_ROW_HEIGHT + 2.0 * f32::from(TOOLBAR_PADDING_Y))
                .frame(palette.frame(palette.paper, 10, TOOLBAR_PADDING_Y))
                .show(context, |ui| {
                    ui.visuals_mut().widgets.noninteractive.bg_stroke = palette.toolbar_stroke;
                    ui.add_enabled_ui(self.editing_allowed(), |ui| {
                        let row = egui::vec2(ui.available_width(), TOOLBAR_ROW_HEIGHT);
                        let layout =
                            egui::Layout::left_to_right(egui::Align::Center).with_main_wrap(true);
                        ui.allocate_ui_with_layout(row, layout, |ui| {
                            if let Some(index) = self.active {
                                let current = self.documents[index].page;
                                let count = self.documents[index].page_count();
                                let count_label = format!("/ {count}");
                                Self::fit_toolbar_spacing(ui, &count_label);
                                if workspace::control(
                                    ui,
                                    toolbar_icon!("panel-left"),
                                    tr("Toggle page sidebar", "切换页面栏"),
                                )
                                .clicked()
                                {
                                    self.documents[index].navigation.visible =
                                        !self.documents[index].navigation.visible;
                                }
                                Self::reader_divider(ui, &palette);
                                let previous = ui
                                    .add_enabled_ui(current > 0, |ui| {
                                        workspace::control(
                                            ui,
                                            toolbar_icon!("chevron-up"),
                                            tr("Previous", "上一页"),
                                        )
                                        .clicked()
                                    })
                                    .inner;
                                let mut number = current + 1;
                                let jump_field = egui::DragValue::new(&mut number)
                                    .range(1..=count)
                                    .update_while_editing(false);
                                let jump = ui
                                    .scope(|ui| {
                                        workspace::reader_field_style(ui);
                                        ui.add_sized(
                                            egui::vec2(Self::PAGE_NUMBER_WIDTH, 28.0),
                                            jump_field,
                                        )
                                    })
                                    .inner;
                                ui.label(count_label);
                                let next = ui
                                    .add_enabled_ui(current + 1 < count, |ui| {
                                        workspace::control(
                                            ui,
                                            toolbar_icon!("chevron-down"),
                                            tr("Next", "下一页"),
                                        )
                                        .clicked()
                                    })
                                    .inner;
                                Self::reader_divider(ui, &palette);
                                if workspace::control(
                                    ui,
                                    toolbar_icon!("minus"),
                                    tr("Zoom out", "缩小"),
                                )
                                .clicked()
                                {
                                    zoom_multiplier /= 1.1;
                                }
                                self.documents[index].zoom.show_presets(ui);
                                if workspace::control(
                                    ui,
                                    toolbar_icon!("plus"),
                                    tr("Zoom in", "放大"),
                                )
                                .clicked()
                                {
                                    zoom_multiplier *= 1.1;
                                }
                                workspace::reader_menu(ui, toolbar_icon!("two-pages"), |ui| {
                                    if page_layout_options(ui, &mut self.page_layout) {
                                        ui.close_menu();
                                    }
                                })
                                .on_hover_text(tr("Page layout", "阅读布局"));
                                if previous {
                                    self.change_page(context, current - 1);
                                } else if next {
                                    self.change_page(context, current + 1);
                                } else if jump.changed() {
                                    self.change_page(context, number - 1);
                                }
                                Self::reader_divider(ui, &palette);
                                let undo = !self.documents[index].undo.is_empty();
                                if ui
                                    .add_enabled_ui(undo, |ui| {
                                        workspace::control(
                                            ui,
                                            toolbar_icon!("undo-2"),
                                            tr("Undo", "撤销"),
                                        )
                                        .clicked()
                                    })
                                    .inner
                                {
                                    self.undo_edit(context);
                                }
                                let tool = self.documents[index].page_tool;
                                Self::reader_divider(ui, &palette);
                                let active = matches!(tool, Some(editing::PageTool::AddText));
                                if workspace::toggle_control(
                                    ui,
                                    toolbar_icon!("type"),
                                    tr("Add text", "添加文字"),
                                    active || self.text_editor.is_some(),
                                )
                                .clicked()
                                {
                                    let open = &mut self.documents[index];
                                    open.selection.clear();
                                    open.update_selection_texture(context);
                                    open.page_tool =
                                        (!active).then_some(editing::PageTool::AddText);
                                }
                                if workspace::toggle_control(
                                    ui,
                                    workspace::INSERT_SEAL_ICON,
                                    tr("Insert seal", "插入印章"),
                                    self.insert_seal.is_some(),
                                )
                                .clicked()
                                {
                                    self.choose_file(
                                        FileDialog::files(
                                            tr("Seal image", "印章图片"),
                                            &["png", "jpg", "jpeg"],
                                        ),
                                        |reader, ctx, path| {
                                            let index = reader.active.ok_or("Open a PDF first.")?;
                                            let open = &mut reader.documents[index];
                                            let mut seal = super::watermark::InsertSeal::new(
                                                ctx,
                                                &path,
                                                open.page,
                                                open.page_sizes[usize::from(open.page)],
                                                open.orientation,
                                                open.document.signed(),
                                            )?;
                                            seal.set_paper(
                                                open.document
                                                    .render_watermark_preview(open.page)
                                                    .map_err(|e| e.to_string())?,
                                            );
                                            reader.insert_seal = Some(seal);
                                            open.page_tool = None;
                                            open.selection.clear();
                                            open.update_selection_texture(ctx);
                                            Ok(())
                                        },
                                    );
                                }
                                if workspace::toggle_control(
                                    ui,
                                    toolbar_icon!("highlighter"),
                                    tr("Highlight text", "高亮文字"),
                                    matches!(tool, Some(editing::PageTool::HighlightText { .. })),
                                )
                                .clicked()
                                {
                                    let open = &mut self.documents[index];
                                    open.selection.clear();
                                    open.update_selection_texture(context);
                                    open.page_tool = match open.page_tool {
                                        Some(editing::PageTool::HighlightText { .. }) => None,
                                        _ => Some(editing::PageTool::HighlightText {
                                            anchor: None,
                                            color: self.highlight_color,
                                        }),
                                    };
                                }
                                if workspace::toggle_control(
                                    ui,
                                    toolbar_icon!("sticky-note"),
                                    tr("Add note", "添加便签"),
                                    matches!(tool, Some(editing::PageTool::AddNote)),
                                )
                                .clicked()
                                {
                                    let open = &mut self.documents[index];
                                    open.page_tool = if matches!(
                                        open.page_tool,
                                        Some(editing::PageTool::AddNote)
                                    ) {
                                        None
                                    } else {
                                        Some(editing::PageTool::AddNote)
                                    };
                                }
                                Self::reader_divider(ui, &palette);
                                let dirty = self.documents[index].dirty();
                                if ui
                                    .add_enabled_ui(dirty, |ui| {
                                        workspace::control(
                                            ui,
                                            toolbar_icon!("save"),
                                            tr("Save", "保存"),
                                        )
                                        .clicked()
                                    })
                                    .inner
                                {
                                    self.error = self.save_tab(index).err();
                                }
                                if ui
                                    .add_enabled_ui(dirty, |ui| {
                                        workspace::control(
                                            ui,
                                            toolbar_icon!("save-all"),
                                            tr("Save as", "另存为"),
                                        )
                                        .clicked()
                                    })
                                    .inner
                                {
                                    self.begin_password_save(true);
                                }
                                let trailing_width = Self::TOOLBAR_TRAILING_BUTTONS as f32
                                    * workspace::READER_CONTROL_WIDTH
                                    + (Self::TOOLBAR_TRAILING_BUTTONS - 1) as f32
                                        * ui.spacing().item_spacing.x;
                                if ui.available_size_before_wrap().x < trailing_width {
                                    ui.end_row();
                                }
                                ui.with_layout(
                                    egui::Layout::right_to_left(egui::Align::Center),
                                    |ui| {
                                        workspace::reader_menu(
                                            ui,
                                            toolbar_icon!("download"),
                                            |ui| {
                                                if ui
                                                    .button(tr(
                                                        "Export current page as PNG…",
                                                        "将当前页导出为 PNG…",
                                                    ))
                                                    .clicked()
                                                {
                                                    self.export_document("png");
                                                    ui.close_menu();
                                                }
                                                if ui
                                                    .button(tr(
                                                        "Export text to DOCX…",
                                                        "导出文字为 DOCX…",
                                                    ))
                                                    .clicked()
                                                {
                                                    self.export_document("docx");
                                                    ui.close_menu();
                                                }
                                            },
                                        )
                                        .on_hover_text(tr("Export", "导出"));
                                        if workspace::control(
                                            ui,
                                            toolbar_icon!("printer"),
                                            tr("Print", "打印"),
                                        )
                                        .clicked()
                                        {
                                            self.open_print(context);
                                        }
                                        if workspace::control(
                                            ui,
                                            toolbar_icon!("search"),
                                            tr("Find", "查找"),
                                        )
                                        .clicked()
                                        {
                                            if let Some(index) = self.active {
                                                self.documents[index].search.open();
                                            }
                                        }
                                        if ui
                                            .add_enabled_ui(self.can_present(), |ui| {
                                                presentation::toolbar_button(ui)
                                            })
                                            .inner
                                            .clicked()
                                        {
                                            self.start_presentation(context, true);
                                        }
                                        if workspace::control(
                                            ui,
                                            toolbar_icon!("rotate-cw"),
                                            tr("Rotate view", "旋转视图"),
                                        )
                                        .clicked()
                                        {
                                            if let Some(index) = self.active {
                                                let open = &mut self.documents[index];
                                                open.orientation = open.orientation.clockwise();
                                                open.page_tool = None;
                                            }
                                        }
                                    },
                                );
                            }
                        });
                    });
                    ui.clip_rect().bottom()
                });
            let bounds = toolbar.response.rect;
            // egui clips the panel to its previous height. Re-layout before
            // presenting a newly wrapped row so the clear color never shows.
            if bounds.bottom() > toolbar.inner {
                context.request_discard("reader toolbar grew");
            }
            context.layer_painter(toolbar.response.layer_id).hline(
                bounds.x_range(),
                bounds.bottom() - palette.toolbar_stroke.width / 2.0,
                palette.toolbar_stroke,
            );
        }
        egui::TopBottomPanel::bottom("workspace-status")
            .exact_height(29.0)
            .frame(palette.frame(palette.panel, 12, 5))
            .show(context, |ui| {
                if let Some(seal) = &self.insert_seal {
                    ui.label(seal.status());
                    return;
                }
                if self.workspace == Tool::Reader
                    && self.editing_allowed()
                    && self.edit_dialog.is_none()
                    && self.text_editor.is_none()
                {
                    if let Some(index) = self.active {
                        if editing::show_tool_status(
                            ui,
                            &mut self.documents[index].page_tool,
                            &palette,
                        ) {
                            return;
                        }
                    }
                }
                if self.show_update_status(ui, &palette) {
                    return;
                }
                if matches!(self.workspace, Tool::Watermark | Tool::Seal)
                    && self.source_index().is_none()
                {
                    ui.label(tr("No PDF selected.", "尚未选择 PDF。"));
                    return;
                }
                let inputs = match &self.pdf_tool {
                    Some(PdfTool::Merge { paths, .. }) => Some(paths.len()),
                    Some(PdfTool::Images { inputs, .. }) => Some(inputs.len()),
                    _ if self.workspace == Tool::Office => {
                        Some(usize::from(self.office_source.is_some()))
                    }
                    _ if self.workspace != Tool::Reader && self.source_index().is_none() => Some(0),
                    _ => None,
                };
                if let Some(count) = inputs {
                    if count == 0 {
                        ui.label(tr("No files added yet.", "尚未添加文件。"));
                    } else {
                        ui.label(format!("{} · {count}", tr("Files added", "已添加文件")));
                    }
                } else if let Some(open) = self.source_document() {
                    if matches!(open.page_tool, Some(editing::PageTool::AddText)) {
                        ui.label(tr(
                            "Click the page to add or edit text. Press Esc to cancel.",
                            "点击页面添加文字或编辑已添加的文字，按 Esc 取消",
                        ));
                        return;
                    }
                    if matches!(open.page_tool, Some(editing::PageTool::AddNote)) {
                        ui.label(tr(
                            "Click the PDF to add a note. Press Esc to cancel.",
                            "点击 PDF 页面添加便签，按 Esc 取消",
                        ));
                        return;
                    }
                    let title = open
                        .path
                        .file_name()
                        .unwrap_or(open.path.as_os_str())
                        .to_string_lossy();
                    let count = open.page_count();
                    let kib = open
                        .path
                        .metadata()
                        .map(|m| (m.len() as f64 / 1024.0).ceil() as u64)
                        .unwrap_or(0);
                    ui.label(format!(
                        "{} · {} {} · {} KB",
                        title,
                        count,
                        tr("pages", "页"),
                        kib
                    ));
                } else {
                    ui.label(tr("Ready", "就绪"));
                }
            });
        if self.workspace == Tool::Reader {
            self.show_navigation(context);
        }
        if self.editing_allowed() && self.edit_dialog.is_none() && self.workspace != Tool::Office {
            let dropped = context.input_mut(|input| {
                std::mem::take(&mut input.raw.dropped_files)
                    .into_iter()
                    .filter_map(|file| file.path)
                    .collect::<Vec<_>>()
            });
            if matches!(self.workspace, Tool::Watermark | Tool::Seal) {
                let pdf = dropped.iter().find(|path| {
                    path.extension()
                        .is_some_and(|ext| ext.eq_ignore_ascii_case("pdf"))
                });
                if let Some(path) = pdf {
                    self.open(context, path.clone(), None);
                } else if self.source_index().is_some() {
                    if let Some(form) = &mut self.watermark {
                        form.accept_dropped_picture(&dropped);
                    }
                }
            } else if !dropped.is_empty()
                && dropped
                    .iter()
                    .all(|path| super::image_convert::supports(path))
            {
                self.open_images_tool(dropped);
            } else {
                self.pending_inputs.extend(dropped);
            }
        }
        self.open_pending_inputs(context);
        self.drive_ocr(context);
        self.show_search(context);
        let mut text_click = None;
        let mut finish_seal = false;
        let mut text_view = None;
        let mut page_gesture = None;
        let mut page_response = None;
        let mut activated_link = None;
        let document_visible = self.workspace == Tool::Reader && self.active.is_some();
        let surface = if document_visible {
            palette.reader
        } else {
            palette.paper
        };
        let margin = self.workspace_margin();
        egui::CentralPanel::default()
            .frame(palette.frame(surface, margin, margin))
            .show(context, |ui| {
                if let Err(error) = self.engine {
                    ui.label(error);
                    return;
                }
                if matches!(self.workspace, Tool::Watermark | Tool::Seal) {
                    self.show_watermark_tool(ui, context);
                    return;
                }
                if self.workspace == Tool::Merge && self.job.is_none() {
                    self.show_merge_workspace(ui, context);
                    return;
                }
                if matches!(self.workspace, Tool::Organize | Tool::Extract | Tool::Split)
                    && self.job.is_none()
                {
                    self.show_page_workspace(ui, context);
                    return;
                }
                if self.workspace != Tool::Reader && self.job.is_none() {
                    self.show_export_form(ui, context);
                    return;
                }
                if let Some(index) = self.active {
                    let enabled = self.editing_allowed();
                    let can_interact = enabled
                        && self.edit_dialog.is_none()
                        && self.text_editor.is_none()
                        && self.insert_seal.is_none();
                    let open = &mut self.documents[index];
                    if open.selection.enabled || open.search.visible {
                        if let Some(ocr::Page::Error(error)) = open.ocr.get(open.page) {
                            let retry = ui
                                .horizontal_wrapped(|ui| {
                                    ui.label(error);
                                    self.ocr_engine.is_some()
                                        && ui
                                            .add_enabled(
                                                can_interact,
                                                egui::Button::new(tr("Retry OCR", "重试文字识别")),
                                            )
                                            .clicked()
                                })
                                .inner;
                            if retry {
                                open.ocr.remove(open.page);
                                context.request_repaint();
                            }
                        }
                    }

                    let viewport = ui.available_rect_before_wrap();
                    let active_page = usize::from(open.page);
                    let (zoom_viewport, points) = self.page_layout.zoom_bounds(
                        &open.page_sizes,
                        active_page,
                        open.orientation,
                        viewport.size(),
                    );
                    if can_interact {
                        if ui.rect_contains_pointer(viewport) {
                            zoom_multiplier *= ui.input(|input| input.zoom_delta());
                        }
                        if !context.wants_keyboard_input() {
                            context.input_mut(|input| {
                                if input.consume_key(egui::Modifiers::COMMAND, egui::Key::Plus)
                                    || input
                                        .consume_key(egui::Modifiers::COMMAND, egui::Key::Equals)
                                {
                                    zoom_multiplier *= 1.1;
                                }
                                if input.consume_key(egui::Modifiers::COMMAND, egui::Key::Minus) {
                                    zoom_multiplier /= 1.1;
                                }
                                if input.consume_key(egui::Modifiers::COMMAND, egui::Key::Num0) {
                                    open.zoom = Zoom::Automatic;
                                }
                            });
                        }
                        open.zoom.adjust(zoom_viewport, points, zoom_multiplier);
                    }
                    let stack = PageStack::new(
                        &open.page_sizes,
                        viewport.size(),
                        open.zoom,
                        open.orientation,
                        self.page_layout,
                    );
                    if !can_interact
                        || (ui.rect_contains_pointer(viewport)
                            && ui.input(|i| {
                                i.raw_scroll_delta != egui::Vec2::ZERO || i.pointer.any_pressed()
                            }))
                    {
                        open.pending_bookmark = None;
                    }
                    open.prepare_bookmark(context, &stack, viewport.height());
                    let active_page = usize::from(open.page);
                    let scroll_layout = (
                        viewport.size(),
                        open.zoom,
                        open.orientation,
                        self.page_layout,
                    );
                    let layout_changed = open.scroll_layout != Some(scroll_layout);
                    let mode_changed = open
                        .scroll_layout
                        .is_some_and(|old| old.3 != self.page_layout);
                    let jump = std::mem::take(&mut open.scroll_to_page);
                    let max_scroll = (stack.size.y - viewport.height()).max(0.0);
                    let mut scroll = egui::ScrollArea::both()
                        .enable_scrolling(self.text_editor.is_none())
                        .auto_shrink([false, false])
                        .animated(false)
                        .drag_to_scroll(
                            self.insert_seal.is_none()
                                && !open.selection.enabled
                                && open.page_tool.is_none(),
                        )
                        .id_salt((&open.path, "continuous-pages"));
                    if (jump || layout_changed)
                        && (self.page_layout != PageLayout::Single || mode_changed)
                    {
                        let rect = stack.rect(active_page, stack.size.x);
                        scroll = scroll.horizontal_scroll_offset(
                            (rect.center().x - viewport.width() / 2.0)
                                .clamp(0.0, (stack.size.x - viewport.width()).max(0.0)),
                        );
                    }
                    if jump
                        || (mode_changed
                            && open
                                .scroll_anchor
                                .is_some_and(|(page, _)| page != active_page))
                    {
                        scroll = scroll.vertical_scroll_offset(
                            stack.offset(usize::from(open.page), 0.0).min(max_scroll),
                        );
                    } else if layout_changed {
                        if let Some((page, fraction)) = open.scroll_anchor {
                            let page = page.min(open.page_sizes.len() - 1);
                            scroll = scroll.vertical_scroll_offset(
                                stack.offset(page, fraction).min(max_scroll),
                            );
                        }
                    }
                    open.scroll_layout = Some(scroll_layout);
                    scroll.show_viewport(ui, |ui, viewport| {
                        let origin = ui.min_rect().min;
                        let width = stack.size.x.max(viewport.width());
                        ui.set_min_size(egui::vec2(width, stack.size.y));
                        let visible = stack.visible(viewport.top(), viewport.bottom());
                        let scrolled = open
                            .scroll_position
                            .is_some_and(|old| old != viewport.top());
                        if jump || layout_changed || ui.input(|i| i.pointer.any_pressed()) {
                            open.last_fast_scroll = f64::NEG_INFINITY;
                            open.motion = reader_render::Motion::default();
                        } else if let Some(old) = open.scroll_position {
                            let (now, dt) = context.input(|i| (i.time, i.stable_dt));
                            let delta = viewport.top() - old;
                            open.motion.target = open
                                .motion
                                .projection(delta, viewport.height(), dt)
                                .and_then(|distance| {
                                    let top = (viewport.top() + distance).clamp(0., max_scroll);
                                    let projected =
                                        viewport.translate(egui::vec2(0., top - viewport.top()));
                                    stack.most_visible(
                                        stack.visible(top, projected.bottom()),
                                        projected,
                                        active_page,
                                    )
                                });
                            if reader_render::fast_scroll(delta, viewport.height(), dt) {
                                open.last_fast_scroll = now;
                            }
                        }
                        if scrolled && !jump {
                            open.last_scroll_time = context.input(|input| input.time);
                            context.request_repaint_after(std::time::Duration::from_secs_f64(
                                SCROLL_IDLE_DELAY,
                            ));
                            open.scroll_forward =
                                open.scroll_position.is_none_or(|old| viewport.top() > old);
                        }
                        open.scroll_anchor = Some(stack.anchor(viewport.top(), active_page));
                        let press = ui
                            .input(|input| {
                                input
                                    .pointer
                                    .any_pressed()
                                    .then(|| input.pointer.interact_pos())
                                    .flatten()
                            })
                            .filter(|point| ui.clip_rect().contains(*point));
                        // Keep a selection or annotation on its original page, but
                        // let scrollbar and hand-tool drags update the sidebar live.
                        let surface = ui.id();
                        let page_id = |page: usize| surface.with(("pdf-page-surface", page));
                        let active_id = page_id(active_page);
                        let page_gesture_active = context.is_being_dragged(active_id)
                            || context.drag_stopped_id() == Some(active_id)
                            || press.is_some();
                        if scrolled && ui.input(|input| input.pointer.any_released()) {
                            context.request_repaint();
                        }
                        let clicked_page = press.and_then(|point| {
                            visible.clone().find(|&page| {
                                stack
                                    .rect(page, width)
                                    .translate(origin.to_vec2())
                                    .contains(point)
                            })
                        });
                        let scrolled_page = if can_interact
                            && !jump
                            && !layout_changed
                            && scrolled
                            && !page_gesture_active
                        {
                            if self.page_layout == PageLayout::Single
                                && viewport.bottom() >= stack.size.y - 1.0
                            {
                                visible.clone().last()
                            } else {
                                stack.most_visible(visible.clone(), viewport, active_page)
                            }
                        } else {
                            None
                        };
                        if jump || (can_interact && !page_gesture_active) {
                            open.scroll_position = Some(viewport.top());
                        }
                        if let Some(page) = clicked_page.filter(|_| can_interact).or(scrolled_page)
                        {
                            open.select_page(context, page as u16);
                        }
                        if let Ok(engine) = self.engine {
                            if let Err(error) =
                                open.request_render(context, engine, &stack, visible.clone())
                            {
                                open.pending_bookmark = None;
                                self.error = Some(error);
                            }
                        }
                        let sense = if let Some(tool) = open.page_tool.filter(|_| can_interact) {
                            tool.sense()
                        } else if open.selection.enabled && can_interact {
                            egui::Sense::click_and_drag()
                        } else if can_interact {
                            egui::Sense::click()
                        } else {
                            egui::Sense::hover()
                        };
                        for page in visible {
                            let rect = reader_render::align_page(
                                stack.rect(page, width).translate(origin.to_vec2()),
                                context.pixels_per_point(),
                            );
                            let response = ui.interact(rect, page_id(page), sense);
                            if can_interact {
                                match open.page_tool {
                                    Some(
                                        editing::PageTool::AddText
                                        | editing::PageTool::HighlightText { .. },
                                    ) => {
                                        highlight::show_system_cursor(
                                            ui,
                                            &response,
                                            egui::CursorIcon::Text,
                                        );
                                    }
                                    Some(editing::PageTool::HighlightArea { .. }) => {
                                        highlight::show_system_cursor(
                                            ui,
                                            &response,
                                            egui::CursorIcon::Crosshair,
                                        );
                                    }
                                    _ => {}
                                }
                            }
                            if page != usize::from(open.page) || open.texture.is_none() {
                                open.paint_adjacent_page(ui, page as u16, rect);
                                continue;
                            }
                            ui.push_id(page, |ui| {
                                if can_interact {
                                    page_response = Some(response.clone());
                                }
                                let Some(texture) = &open.texture else { return };
                                let view =
                                    PageView::new(rect, texture.size_vec2(), open.orientation);
                                if let Some(position) = response.hover_pos().filter(|position| {
                                    !open.scrolling(context) && view.rect.contains(*position)
                                }) {
                                    let pixel = view.pixel_at(position);
                                    let has_text = if let Some(text) = open.ocr.text(open.page) {
                                        text.select([pixel, pixel]).is_some()
                                    } else if let Some(worker) = &mut open.renderer {
                                        worker.text_at(open.page, pixel)
                                    } else {
                                        open.document.has_text_at(open.page, pixel).unwrap_or(false)
                                    };
                                    if has_text {
                                        response.clone().on_hover_cursor(egui::CursorIcon::Text);
                                    }
                                }
                                if can_interact
                                    && open.has_seals
                                    && open.page_tool.is_none()
                                    && ui.rect_contains_pointer(rect)
                                {
                                    if let Some(at) =
                                        windows::primary_event(context, true).filter(|at| {
                                            rect.contains(*at)
                                                && ui.clip_rect().contains(*at)
                                                && open
                                                    .document
                                                    .has_image_at(open.page, view.pixel_at(*at))
                                        })
                                    {
                                        let size = open.page_sizes[usize::from(open.page)];
                                        let point = (at - rect.center()) / rect.size()
                                            * open.orientation.displayed_size(size);
                                        let password = open.password.as_deref();
                                        let result = super::watermark::InsertSeal::reopen(
                                            context,
                                            &open.document,
                                            password,
                                            open.page,
                                            size,
                                            open.orientation,
                                            point,
                                        );
                                        match result {
                                            Ok(Some((mut seal, bytes))) => {
                                                let background = pdf::Document::from_snapshot(
                                                    self.engine.unwrap(),
                                                    bytes,
                                                    password,
                                                )
                                                .and_then(|doc| {
                                                    seal.set_paper(
                                                        doc.render_watermark_preview(open.page)?,
                                                    );
                                                    load_texture(context, &doc, open.page)
                                                });
                                                match background {
                                                    Ok(texture) => {
                                                        seal.preview = Some(texture);
                                                        self.insert_seal = Some(seal);
                                                        context.request_repaint();
                                                    }
                                                    Err(e) => self.error = Some(e.to_string()),
                                                }
                                            }
                                            Err(e) => {
                                                self.error = Some(e.to_string());
                                                return;
                                            }
                                            Ok(None) => {}
                                        }
                                    }
                                }
                                text_view = Some((rect, viewport));
                                let shown = self
                                    .text_editor
                                    .as_ref()
                                    .and_then(|e| e.preview.as_ref())
                                    .or_else(|| {
                                        self.insert_seal
                                            .as_ref()
                                            .and_then(|seal| seal.preview.as_ref())
                                    })
                                    .or_else(|| {
                                        open.screen_pages
                                            .get(&open.page)
                                            .filter(|_| open.selection_bounds.is_none())
                                            .and_then(|p| p.texture.as_ref())
                                    })
                                    .unwrap_or(texture);
                                open.orientation.paint(ui.painter(), rect, shown.id());
                                if let Some(seal) = &mut self.insert_seal {
                                    open.paint_notes(ui, view, open.page, false);
                                    finish_seal = seal.show(ui, rect);
                                    return;
                                }
                                let create =
                                    matches!(open.page_tool, Some(editing::PageTool::AddText));
                                if can_interact
                                    && ((create && response.clicked())
                                        || (open.page_tool.is_none() && response.double_clicked()))
                                {
                                    if let Some(at) = response.interact_pointer_pos() {
                                        text_click = Some((view, at, create));
                                        return;
                                    }
                                }
                                open.paint_notes(ui, view, open.page, false);
                                let page_tool = open.page_tool.as_mut().filter(|_| can_interact);
                                open.search.paint(ui, view, open.page);
                                if let Some(editing::Dialog::Highlight { rectangles, .. }) =
                                    &self.edit_dialog
                                {
                                    highlight::paint_outline(ui, view, rectangles);
                                }
                                let clicked_highlight =
                                    response.interact_pointer_pos().and_then(|position| {
                                        if !response.clicked_by(egui::PointerButton::Primary)
                                            || page_tool.as_deref().is_some_and(|tool| {
                                                !matches!(
                                                    tool,
                                                    editing::PageTool::HighlightText { .. }
                                                )
                                            })
                                        {
                                            return None;
                                        }
                                        open.document
                                            .highlight_at(open.page, view.pixel_at(position))
                                            .map(|index| {
                                                editing::PageGesture::OpenHighlight(index, position)
                                            })
                                    });
                                if clicked_highlight.is_some() {
                                    page_gesture = clicked_highlight;
                                } else if let Some(tool) = page_tool {
                                    page_gesture = tool.gesture(ui, response, view, |rect| {
                                        // A broken Unicode map does not invalidate glyph positions.
                                        // Prefer them to OCR word boxes when drawing highlights.
                                        let native = open.document.select_text(open.page, rect)?;
                                        Ok(native.filter(|s| !s.rectangles.is_empty()).or_else(
                                            || match open.ocr.get(open.page) {
                                                Some(ocr::Page::Text(text)) => text.select(rect),
                                                _ => None,
                                            },
                                        ))
                                    });
                                    if page_gesture.is_some()
                                        && !matches!(tool, editing::PageTool::HighlightText { .. })
                                    {
                                        open.page_tool = None;
                                    }
                                } else if can_interact {
                                    let notes = &open.note_hits[&(open.page, false)];
                                    page_gesture = open.note_drag.interact(ui, view, notes);
                                    let selection_changed =
                                        open.selection.interact(ui, &response, view, |rect| {
                                            match open.ocr.get(open.page) {
                                                Some(ocr::Page::Text(text)) => {
                                                    Ok(text.select(rect))
                                                }
                                                Some(ocr::Page::Native) | None => {
                                                    open.document.select_text(open.page, rect)
                                                }
                                                Some(
                                                    ocr::Page::Recognizing | ocr::Page::Error(_),
                                                ) => Ok(None),
                                            }
                                        });
                                    if selection_changed {
                                        if open.page_image.is_none() {
                                            open.page_image = open
                                                .document
                                                .render_reader(open.page)
                                                .ok()
                                                .map(reader_render::texture_image)
                                                .map(Arc::new);
                                        }
                                        open.update_selection_texture(context);
                                    }
                                    if !open.selection.enabled {
                                        let clicked =
                                            response.clicked_by(egui::PointerButton::Primary);
                                        let position = if clicked {
                                            response.interact_pointer_pos()
                                        } else if open.scrolling(context) {
                                            None
                                        } else {
                                            response.hover_pos()
                                        };
                                        if let Some(target) = position.and_then(|position| {
                                            open.document
                                                .link_target(open.page, view.pixel_at(position))
                                        }) {
                                            let response = response
                                                .on_hover_cursor(egui::CursorIcon::PointingHand);
                                            if let pdf::LinkTarget::Web(url) = &target {
                                                response.on_hover_text(url.as_str());
                                            }
                                            if clicked {
                                                activated_link = Some(target);
                                            }
                                        }
                                    }
                                }
                            });
                        }
                    });
                } else {
                    let show_drop_frame = self.modal_allowed() && !self.about.visible;
                    let (open, tool) = workspace::welcome(ui, &palette, show_drop_frame);
                    if open && self.editing_allowed() {
                        self.choose_document();
                    } else if let Some(tool) = tool.filter(|_| self.workspace_can_switch()) {
                        self.choose_workspace(tool);
                    }
                }
            });

        if finish_seal || (self.insert_seal.is_some() && text_view.is_none()) {
            self.finish_seal(context, true);
        }
        if let Some((view, at, create)) = text_click {
            if let Err(error) = self.begin_text(context, view, at, create) {
                self.error = Some(error)
            }
        }
        if let (Some(editor), Some((rect, viewport))) = (&mut self.text_editor, text_view) {
            let outcome = editor.show(context, rect, viewport);
            if outcome != text_box::Outcome::Keep {
                self.finish_text(context, outcome == text_box::Outcome::Delete);
            }
        }
        if let Some(response) = page_response {
            menu_style::popup(context, || {
                response.context_menu(|ui| self.edit_menu(ui, context))
            });
        }
        if let Some(target) = activated_link {
            self.activate_link(context, target);
        }
        match page_gesture {
            Some(editing::PageGesture::AddNote { point, view }) => {
                if let Some(open) = self.active_document() {
                    match open.document.draft_note_bounds(open.page, point) {
                        Ok(bounds) => {
                            self.edit_dialog = Some(editing::Dialog::Note {
                                point,
                                marker: editing::note_marker(view, bounds),
                                index: None,
                                bounds: None,
                                editing: true,
                                editable: true,
                                focus: true,
                                original: String::new(),
                                text: String::new(),
                            });
                        }
                        Err(error) => self.error = Some(error.to_string()),
                    }
                }
            }
            Some(editing::PageGesture::OpenNote(index, marker)) => self.open_note(index, marker),
            Some(editing::PageGesture::OpenHighlight(index, anchor)) => {
                self.open_highlight(index, anchor, None)
            }
            Some(editing::PageGesture::DragNote { index, from, to }) => {
                self.error = self
                    .apply_edit(context, pdf::Edit::DragNote { index, from, to })
                    .err();
            }
            Some(editing::PageGesture::HighlightArea(rectangle, color)) => {
                self.error = self
                    .apply_edit(
                        context,
                        pdf::Edit::Highlight {
                            rectangles: &[rectangle],
                            color,
                        },
                    )
                    .err();
            }
            Some(editing::PageGesture::HighlightText(rectangles, color, anchor)) => {
                self.error = self
                    .apply_edit(
                        context,
                        pdf::Edit::Highlight {
                            rectangles: &rectangles,
                            color,
                        },
                    )
                    .err();
                if let Some(index) = self.active {
                    self.documents[index].page_tool = Some(editing::PageTool::HighlightText {
                        anchor: None,
                        color,
                    });
                }
                if self.error.is_none() {
                    if let Some(index) = self.active_document().and_then(|open| {
                        open.document
                            .annotations(open.page)
                            .ok()?
                            .into_iter()
                            .rev()
                            .find(|annotation| annotation.note.is_none())
                            .map(|annotation| annotation.index)
                    }) {
                        self.open_highlight(index, anchor, Some(color));
                    }
                }
            }
            Some(editing::PageGesture::Error(error)) => self.error = Some(error),
            None => {}
        }
        self.show_close_prompt(context);
        if self.close_request.is_none() && !self.allow_close {
            self.show_large_pdf(context);
            self.show_password_prompt(context);
            self.show_password_save(context);
            self.show_page_number_dialog(context);
            self.show_insert_pages(context);
            self.show_background_job(context);
            self.show_office_install_prompt(context);
            self.show_print_options(context);
            if !annotation_panel {
                self.show_edit_dialog(context);
            }
            self.poll_association(context);
        }
        if self.about_allowed() {
            if let Some(package) = self.about.show(context) {
                match package.start(context) {
                    Ok(download) => {
                        self.about.visible = false;
                        self.prepared_update = None;
                        self.install_update_automatically = false;
                        self.update_download = Some(download);
                    }
                    Err(error) => {
                        self.about.show_download_error(error);
                    }
                }
            }
        }
        self.show_settings(context);
        self.poll_open(context);
        self.show_error_notice(context);
        self.show_success_notice(context);
        self.show_picker(context, frame);
        if self.rail_visible != rail_was_visible {
            #[cfg(target_os = "macos")]
            if let Some(menu) = &self.native_menu {
                menu.update_sidebar_menu(self.rail_visible);
            }
            context.request_repaint();
        }
        if self.preferred_rail_visible != previous_rail_preference {
            if let Some(storage) = frame.storage_mut() {
                eframe::set_value(
                    storage,
                    TOOL_SIDEBAR_VISIBLE_KEY,
                    &self.preferred_rail_visible,
                );
                storage.flush();
            }
        }
        if let Some(language) = language {
            self.select_language(context, language);
        }
        if !self.allow_close && self.next_input_index().is_some() {
            context.request_repaint();
        }
    }
}

fn tool_form(
    ui: &mut egui::Ui,
    tool: Tool,
    palette: &Palette,
    contents: impl FnOnce(&mut egui::Ui),
) {
    egui::ScrollArea::vertical().id_salt(tool).show(ui, |ui| {
        ui.add_space(26.0);
        ui.vertical_centered(|ui| {
            let width = (ui.available_width() - 38.0).clamp(0.0, 610.0);
            ui.allocate_ui_with_layout(
                egui::vec2(width, 200.0),
                egui::Layout::top_down(egui::Align::Min),
                |ui| {
                    ui.set_width(width);
                    ui.spacing_mut().interact_size.y = 27.0;
                    let field = &mut ui.visuals_mut().widgets.inactive;
                    field.weak_bg_fill = palette.paper;
                    field.bg_fill = palette.paper;
                    field.bg_stroke = egui::Stroke::new(1.0, palette.rule);
                    field.corner_radius = 5.into();

                    contents(ui);
                },
            );
        });
    });
}

fn drop_tool_input(
    context: &egui::Context,
    accepts: impl Fn(&std::path::Path) -> bool,
) -> Option<PathBuf> {
    context.input_mut(|input| {
        std::mem::take(&mut input.raw.dropped_files)
            .into_iter()
            .filter_map(|file| file.path)
            .find(|path| accepts(path))
    })
}

fn range_input(
    ui: &mut egui::Ui,
    range: &mut String,
    hint: &str,
    count: Option<u16>,
    required: bool,
) -> bool {
    let field = workspace::form_input(ui, range, hint, false, workspace::ERROR_INSET);
    if range.trim().is_empty() {
        if required && count.is_some() {
            workspace::field_error(ui, &field, tr("Enter a page range.", "请输入页码范围。"));
        }
        return !required;
    }
    if let Some(count) = count {
        if let Err(error) = pdfsee::pages::parse(range, usize::from(count)) {
            workspace::field_error(ui, &field, &error);
            return false;
        }
    }
    true
}

// Track input positions, not paths. The same image may appear more than once.
// Newly appended files already follow the reordered prefix in input order.
#[derive(Default)]
struct InputOrder(Vec<usize>);

impl InputOrder {
    fn changed(&self) -> bool {
        self.0.iter().enumerate().any(|(index, &pos)| index != pos)
    }

    fn move_file(&mut self, files: &mut [PathBuf], from: usize, to: usize) {
        self.0.extend(self.0.len()..files.len());
        if to > from {
            files[from..=to].rotate_left(1);
            self.0[from..=to].rotate_left(1);
        } else {
            files[to..=from].rotate_right(1);
            self.0[to..=from].rotate_right(1);
        }
    }

    fn remove(&mut self, index: usize) {
        if index < self.0.len() {
            let removed = self.0.remove(index);
            for pos in &mut self.0 {
                if *pos > removed {
                    *pos -= 1;
                }
            }
        }
    }

    fn restore(&mut self, files: &mut [PathBuf]) {
        for i in 0..self.0.len() {
            while self.0[i] != i {
                let dest = self.0[i];
                files.swap(i, dest);
                self.0.swap(i, dest);
            }
        }
        self.0.clear();
    }
}

#[test]
fn reset_order_keeps_duplicate_inputs_and_respects_removals() {
    let mut files = vec!["a".into(), "b".into(), "a".into(), "c".into()];
    let mut order = InputOrder::default();
    order.move_file(&mut files, 3, 0);
    order.remove(1);
    files.remove(1);
    files.push("d".into());
    order.move_file(&mut files, 0, 3);
    files.push("e".into());
    order.restore(&mut files);
    assert_eq!(files, ["b", "a", "c", "d", "e"].map(PathBuf::from));
}

fn file_order(ui: &mut egui::Ui, inputs: &mut Vec<PathBuf>, order: &mut InputOrder) {
    let mut swap = None;
    let mut remove = None;
    egui::ScrollArea::vertical()
        .max_height(240.0)
        .show(ui, |ui| {
            for (index, path) in inputs.iter().enumerate() {
                ui.push_id(index, |ui| {
                    ui.horizontal(|ui| {
                        if ui.add_enabled(index > 0, egui::Button::new("↑")).clicked() {
                            swap = Some((index, index - 1));
                        }
                        if ui
                            .add_enabled(index + 1 < inputs.len(), egui::Button::new("↓"))
                            .clicked()
                        {
                            swap = Some((index, index + 1));
                        }
                        if ui.button(tr("Remove", "移除")).clicked() {
                            remove = Some(index);
                        }
                        ui.label(path.display().to_string());
                    });
                });
            }
        });
    if let Some(index) = remove {
        order.remove(index);
        inputs.remove(index);
    } else if let Some((first, second)) = swap {
        order.move_file(inputs, first, second);
    }
}

fn load_texture(
    context: &egui::Context,
    document: &pdf::Document<'_>,
    index: u16,
) -> Result<egui::TextureHandle, PdfiumError> {
    Ok(page_texture(context, document.render_reader(index)?))
}

fn texture_from_image(
    context: &egui::Context,
    image: impl Into<egui::ImageData>,
) -> egui::TextureHandle {
    context.load_texture("pdf-page", image, egui::TextureOptions::LINEAR)
}

fn page_texture(context: &egui::Context, page: pdf::RenderedPage) -> egui::TextureHandle {
    texture_from_image(context, reader_render::texture_image(page))
}

#[cfg(test)]
pub(super) fn verify_open_queue(
    engine: &Arc<Pdfium>,
    source: &std::path::Path,
    protected: &std::path::Path,
    output: &std::path::Path,
) {
    let missing = source.with_file_name("missing-startup-input.pdf");
    let context = egui::Context::default();
    super::localization::install_fonts(&context);
    // A native eframe renderer supplies this value from the graphics backend.
    let _ = context.run(
        egui::RawInput {
            max_texture_side: Some(4096),
            ..Default::default()
        },
        |_| {},
    );
    let mut reader = Reader::new(
        Ok(engine),
        [
            missing,
            source.to_path_buf(),
            protected.to_path_buf(),
            output.to_path_buf(),
        ]
        .into(),
        None,
        &context,
    );

    reader.open_pending_inputs(&context);
    assert_eq!(reader.documents.len(), 1);
    assert!(reader
        .error
        .as_deref()
        .unwrap()
        .contains("missing-startup-input.pdf"));
    assert_eq!(
        reader.password_prompt.as_ref().unwrap().path,
        protected.canonicalize().unwrap()
    );
    reader.open_pending_inputs(&context);
    assert_eq!(reader.pending_inputs.len(), 1);

    let prompt = reader.password_prompt.take().unwrap();
    reader.open(&context, prompt.path, Some("reader"));
    reader.open_pending_inputs(&context);
    assert_eq!(reader.documents.len(), 3);
    assert_eq!(
        reader.active_document().unwrap().path,
        output.canonicalize().unwrap()
    );
    assert!(reader.pending_inputs.is_empty());

    let event = |key, modifiers| egui::Event::Key {
        key,
        modifiers,
        physical_key: None,
        pressed: true,
        repeat: false,
    };
    let keyboard_frame = |reader: &mut Reader<'_>, events| {
        let _ = context.run(
            egui::RawInput {
                events,
                max_texture_side: Some(4096),
                ..Default::default()
            },
            |context| {
                reader.handle_shortcut(context);
                reader.show_page_number_dialog(context);
            },
        );
    };
    keyboard_frame(
        &mut reader,
        vec![event(egui::Key::L, egui::Modifiers::COMMAND)],
    );
    keyboard_frame(&mut reader, vec![egui::Event::Text("2".into())]);
    keyboard_frame(
        &mut reader,
        vec![event(egui::Key::Enter, egui::Modifiers::NONE)],
    );
    assert!(reader.page_number_dialog.is_none());
    assert_eq!(reader.active_document().unwrap().page, 1);

    let original = reader
        .active_document()
        .unwrap()
        .document
        .page_text(1)
        .unwrap();
    reader.page_number_dialog = Some(PageNumberDialog::new(PageNumberAction::Move));
    keyboard_frame(&mut reader, vec![]);
    keyboard_frame(&mut reader, vec![egui::Event::Text("1".into())]);
    keyboard_frame(
        &mut reader,
        vec![event(egui::Key::Enter, egui::Modifiers::NONE)],
    );
    assert!(reader.page_number_dialog.is_none());
    let open = reader.active_document().unwrap();
    assert_eq!(open.page, 0);
    assert_eq!(open.document.page_text(0).unwrap(), original);
    assert!(open.dirty());
    reader.undo_edit(&context);
    let open = reader.active_document().unwrap();
    assert_eq!(open.page, 1);
    assert_eq!(open.document.page_text(1).unwrap(), original);
    assert!(!open.dirty());

    keyboard_frame(
        &mut reader,
        vec![event(egui::Key::Tab, egui::Modifiers::CTRL)],
    );
    assert_eq!(reader.active, Some(0));
    keyboard_frame(
        &mut reader,
        vec![egui::Event::Key {
            key: egui::Key::Tab,
            physical_key: None,
            pressed: false,
            repeat: false,
            modifiers: egui::Modifiers::CTRL,
        }],
    );
    keyboard_frame(
        &mut reader,
        vec![event(
            egui::Key::Tab,
            egui::Modifiers::CTRL | egui::Modifiers::SHIFT,
        )],
    );
    assert_eq!(reader.active, Some(2));

    let open = &mut reader.documents[2];
    let page = open.page;
    let thumbnail = page_texture(&context, open.document.thumbnail(page).unwrap());
    let thumbnail_id = thumbnail.id();
    open.navigation.store_thumbnail(page, Some(thumbnail));
    let neighbor = if page == 0 { 1 } else { page - 1 };
    let neighbor_texture = load_texture(&context, &open.document, neighbor).unwrap();
    let neighbor_texture_id = neighbor_texture.id();
    open.adjacent_pages.insert(
        neighbor,
        (
            RenderSize::Full,
            Some(CachedBitmap::Texture(neighbor_texture)),
        ),
    );
    // Scroll onto a prefetched page and back while both pages remain visible.
    open.select_page(&context, neighbor);
    open.select_page(&context, page);
    let frame = context.run(egui::RawInput::default(), |ctx| {
        egui::CentralPanel::default().show(ctx, |ui| {
            open.paint_adjacent_page(ui, neighbor, ui.max_rect());
        });
    });
    assert!(
        frame
            .shapes
            .iter()
            .any(|shape| shape.shape.texture_id() == neighbor_texture_id),
        "visible neighbor was painted white after scrolling back"
    );
    reader
        .apply_edit(
            &context,
            pdf::Edit::Highlight {
                rectangles: &[[(100, 100), (180, 120)]],
                color: highlight::Color::Yellow,
            },
        )
        .unwrap();
    let assert_unedited_textures_kept = |reader: &Reader<'_>| {
        let open = reader.active_document().unwrap();
        assert_eq!(
            open.navigation
                .thumbnail(usize::from(page))
                .map(egui::TextureHandle::id),
            Some(thumbnail_id)
        );
        assert_eq!(
            open.adjacent_pages
                .get(&neighbor)
                .and_then(|(_, bitmap)| match bitmap {
                    Some(CachedBitmap::Texture(texture)) => Some(texture.id()),
                    _ => None,
                }),
            Some(neighbor_texture_id),
            "an annotation edit must not blank an unedited neighboring page",
        );
    };
    assert_unedited_textures_kept(&reader);
    reader
        .apply_edit(
            &context,
            pdf::Edit::AddNote {
                point: (100, 100),
                text: "Click to edit",
            },
        )
        .unwrap();
    assert_unedited_textures_kept(&reader);
    let note_index = {
        let open = reader.active_document().unwrap();
        open.document
            .annotations(open.page)
            .unwrap()
            .into_iter()
            .find(|annotation| annotation.note.as_deref() == Some("Click to edit"))
            .unwrap()
            .index
    };
    reader.open_note(note_index, egui::Rect::ZERO);
    assert!(matches!(
        reader.edit_dialog.as_ref(),
        Some(editing::Dialog::Note {index: Some(index), text, editing: false, ..})
            if *index == note_index && text == "Click to edit"
    ));
    reader.edit_dialog = None;
    assert_unedited_textures_kept(&reader);
    reader.change_page(&context, neighbor);
    reader.undo_edit(&context);
    assert_unedited_textures_kept(&reader);

    reader.edit_dialog = Some(editing::Dialog::Note {
        point: (100, 100),
        index: None,
        marker: egui::Rect::ZERO,
        bounds: Some(egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            egui::vec2(290.0, 116.0),
        )),
        editing: true,
        editable: true,
        focus: false,
        original: String::new(),
        text: "Save when clicking outside".into(),
    });
    let _ = context.run(
        egui::RawInput {
            events: vec![egui::Event::PointerButton {
                pos: egui::pos2(400.0, 300.0),
                button: egui::PointerButton::Primary,
                pressed: true,
                modifiers: egui::Modifiers::NONE,
            }],
            ..Default::default()
        },
        |context| reader.show_edit_dialog(context),
    );
    assert!(reader.edit_dialog.is_none());
    let open = reader.active_document().unwrap();
    assert!(open
        .document
        .annotations(open.page)
        .unwrap()
        .iter()
        .any(|item| { item.note.as_deref() == Some("Save when clicking outside") }));
    reader.undo_edit(&context);

    #[cfg(target_os = "macos")]
    {
        reader.edit_dialog = Some(editing::Dialog::Note {
            point: (100, 100),
            index: None,
            marker: egui::Rect::ZERO,
            bounds: None,
            editing: true,
            editable: true,
            focus: false,
            original: String::new(),
            text: "Save when quitting".into(),
        });
        reader.handle_native_menu_command(
            &context,
            super::macos_open::MenuCommand::Reader(super::shortcuts::Action::CloseWindow),
        );
        assert!(reader.edit_dialog.is_none());
        assert!(matches!(reader.close_request, Some(CloseRequest::App)));
        let open = reader.active_document().unwrap();
        assert!(open
            .document
            .annotations(open.page)
            .unwrap()
            .iter()
            .any(|item| { item.note.as_deref() == Some("Save when quitting") }));
        reader.close_request = None;
        reader.undo_edit(&context);
    }

    let web = "https://example.com/document";
    let web_output = context.run(egui::RawInput::default(), |context| {
        reader.activate_link(context, pdf::LinkTarget::Web(web.parse().unwrap()));
    });
    assert!(web_output
        .platform_output
        .commands
        .iter()
        .any(|command| matches!(
            command,
            egui::OutputCommand::OpenUrl(request) if request.url == web,
        )));

    reader.apply_edit(&context, pdf::Edit::RotatePage).unwrap();
    assert!(reader
        .active_document()
        .unwrap()
        .navigation
        .thumbnail(usize::from(page))
        .is_none());
    keyboard_frame(
        &mut reader,
        vec![event(egui::Key::W, egui::Modifiers::COMMAND)],
    );
    assert_eq!(reader.documents.len(), 3);
    assert!(reader.active_document().unwrap().dirty());
    if cfg!(target_os = "macos") {
        assert!(matches!(reader.close_request, Some(CloseRequest::App)));
    } else {
        assert!(matches!(reader.close_request, Some(CloseRequest::Tab(2))));
    }
    let _ = context.run(egui::RawInput::default(), |context| {
        reader.show_close_prompt(context)
    });
    let _ = context.run(
        egui::RawInput {
            events: vec![event(egui::Key::Escape, egui::Modifiers::NONE)],
            ..Default::default()
        },
        |context| reader.show_close_prompt(context),
    );
    assert!(reader.close_request.is_none());
    assert_eq!(reader.documents.len(), 3);
    assert!(reader.active_document().unwrap().dirty());

    let save_path = output.with_file_name("reader-save-feedback.pdf");
    std::fs::copy(output, &save_path).unwrap();
    reader.open(&context, save_path.clone(), None);
    let before = std::fs::read(&save_path).unwrap();
    reader.apply_edit(&context, pdf::Edit::RotatePage).unwrap();
    reader.save_tab(reader.active.unwrap()).unwrap();
    assert_ne!(std::fs::read(&save_path).unwrap(), before);
    assert!(!reader.active_document().unwrap().dirty());
    assert_eq!(
        reader
            .success_notice
            .as_ref()
            .map(|(label, _)| label.as_str()),
        Some(tr("Saved", "已保存"))
    );
}

#[cfg(test)]
#[test]
fn association_runs_silently_and_waits_for_focus() {
    let context = egui::Context::default();
    super::localization::install_fonts(&context);
    let mut reader = Reader::new(Err("test"), VecDeque::new(), None, &context);
    reader.error_notice = None;
    let (dialog, confirm) = association::Request::pending_for_test(&context);
    reader.association = Some(dialog);
    let frame = |reader: &mut Reader<'_>, focused| {
        let input = egui::RawInput {
            focused,
            ..Default::default()
        };
        let output = context.run(input, |ctx| reader.poll_association(ctx));
        assert!(output.shapes.is_empty());
    };
    frame(&mut reader, true);
    assert!(reader.modal_allowed());
    assert!(reader.success_notice.is_none());
    confirm();
    frame(&mut reader, false);
    assert!(reader.success_notice.is_none());
    frame(&mut reader, true);
    assert_eq!(
        reader.success_notice.take().unwrap().0,
        tr("Set as default reader", "已设为默认阅读器")
    );
    assert!(reader.association.is_none());
    frame(&mut reader, true);
    assert!(reader.success_notice.is_none());
}

#[cfg(all(test, target_os = "macos"))]
#[test]
fn native_association_menu_preserves_pending_request_over_merge_form() {
    let context = egui::Context::default();
    let mut reader = Reader::new(Err("test"), VecDeque::new(), None, &context);
    reader.error_notice = None;
    reader.choose_workspace(Tool::Merge);
    let (pending, confirm) = association::Request::pending_for_test(&context);
    reader.association = Some(pending);
    reader.handle_native_menu_command(&context, super::macos_open::MenuCommand::Association);
    confirm();
    let _ = context.run(Default::default(), |ctx| reader.poll_association(ctx));
    assert!(reader.success_notice.is_some());
    assert!(matches!(reader.pdf_tool, Some(PdfTool::Merge { .. })));
}

#[cfg(all(test, target_os = "macos"))]
#[test]
fn native_about_menu_reopens_while_a_merge_form_is_open() {
    use super::macos_open::MenuCommand;

    let context = egui::Context::default();
    let mut reader = Reader::new(Err("test"), VecDeque::new(), None, &context);
    reader.error_notice = None;
    reader.choose_workspace(Tool::Merge);
    reader.handle_native_menu_command(&context, MenuCommand::About);
    assert!(reader.about.visible);
    reader.about.visible = false;
    reader.handle_native_menu_command(&context, MenuCommand::About);
    assert!(reader.about.visible);
    assert!(matches!(reader.pdf_tool, Some(PdfTool::Merge { .. })));
    assert!(reader.about_allowed());
    assert!(!reader.editing_allowed());
}

#[cfg(test)]
#[test]
#[ignore = "requires PDFium 7350"]
fn reader_context_menu_lists_actual_page_annotations() {
    let engine = pdf::test_engine();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("annotations.pdf");
    let mut doc = engine.create_new_pdf().unwrap();
    let font = doc.fonts_mut().helvetica();
    use pdfium_render::prelude::{PdfPageObjectsCommon, PdfPagePaperSize, PdfPoints};
    doc.pages_mut()
        .create_page_at_end(PdfPagePaperSize::a4())
        .unwrap()
        .objects_mut()
        .create_text_object(
            PdfPoints::new(40.),
            PdfPoints::new(440.),
            "Review",
            font,
            PdfPoints::new(20.),
        )
        .unwrap();
    doc.save_to_file(&path).unwrap();
    let ctx = egui::Context::default();
    crate::localization::install_fonts(&ctx);
    workspace::install_styles(&ctx);
    let _ = ctx.run(
        egui::RawInput {
            max_texture_side: Some(4096),
            ..Default::default()
        },
        |_| {},
    );
    let mut reader = Reader::new(Ok(engine), VecDeque::new(), None, &ctx);
    reader.open(&ctx, path, None);
    let rectangles = reader
        .active_document()
        .unwrap()
        .document
        .search_hits(0, "Review")
        .unwrap()
        .remove(0);
    reader
        .apply_edit(
            &ctx,
            pdf::Edit::Highlight {
                rectangles: &rectangles,
                color: highlight::Color::Green,
            },
        )
        .unwrap();
    reader
        .apply_edit(
            &ctx,
            pdf::Edit::AddNote {
                point: (120, 150),
                text: "Check dates",
            },
        )
        .unwrap();
    let mut frame = |events| {
        ctx.run(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(900., 780.),
                )),
                events,
                ..Default::default()
            },
            |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    let response = ui.allocate_response(ui.available_size(), egui::Sense::click());
                    menu_style::popup(ctx, || {
                        response.context_menu(|ui| reader.edit_menu(ui, ctx))
                    });
                });
                reader.show_edit_dialog(ctx);
            },
        )
    };
    let find = |output: &egui::FullOutput, label: &str| {
        output
            .shapes
            .iter()
            .find_map(|s| match &s.shape {
                egui::Shape::Text(t) if t.galley.text() == label => {
                    Some(t.visual_bounding_rect().center())
                }
                _ => None,
            })
            .unwrap_or_else(|| panic!("missing {label}"))
    };
    let click = |pos, button, pressed| egui::Event::PointerButton {
        pos,
        button,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    frame(vec![]);
    let pos = egui::pos2(90., 100.);
    frame(vec![
        egui::Event::PointerMoved(pos),
        click(pos, egui::PointerButton::Secondary, true),
    ]);
    frame(vec![click(pos, egui::PointerButton::Secondary, false)]);
    let menu = find(&frame(vec![]), tr("Page annotations…", "页面批注…"));
    frame(vec![
        egui::Event::PointerMoved(menu),
        click(menu, egui::PointerButton::Primary, true),
    ]);
    frame(vec![click(menu, egui::PointerButton::Primary, false)]);
    frame(vec![]);
    let list = frame(vec![]);
    let highlight = find(&list, "Review");
    let note = find(&list, "Check dates");
    let close = find(&list, tr("Close", "关闭"));
    assert!(close.x > note.x && close.y > note.y);
    frame(vec![
        egui::Event::PointerMoved(highlight),
        click(highlight, egui::PointerButton::Primary, true),
    ]);
    frame(vec![click(highlight, egui::PointerButton::Primary, false)]);
    find(&frame(vec![]), tr("Highlight color", "高亮颜色"));
    let note = find(&frame(vec![]), "Check dates");
    frame(vec![
        egui::Event::PointerMoved(note),
        click(note, egui::PointerButton::Primary, true),
    ]);
    frame(vec![click(note, egui::PointerButton::Primary, false)]);
    let note_frame = frame(vec![]);
    let save = find(&note_frame, tr("Update note", "保存便签"));
    for label in [
        tr("Move note…", "移动便签…"),
        tr("Remove annotation", "删除批注"),
    ] {
        assert!(!note_frame
            .shapes
            .iter()
            .any(|s| matches!(&s.shape, egui::Shape::Text(t) if t.galley.text() == label)));
    }
    let field = note_frame
        .shapes
        .iter()
        .filter_map(|s| match &s.shape {
            egui::Shape::Text(t) if t.galley.text() == "Check dates" => {
                Some(t.visual_bounding_rect().center())
            }
            _ => None,
        })
        .max_by(|a, b| a.y.total_cmp(&b.y))
        .unwrap();
    frame(vec![
        egui::Event::PointerMoved(field),
        click(field, egui::PointerButton::Primary, true),
    ]);
    frame(vec![click(field, egui::PointerButton::Primary, false)]);
    frame(vec![egui::Event::Text("!".into())]);
    let mut press = |pos| {
        frame(vec![
            egui::Event::PointerMoved(pos),
            click(pos, egui::PointerButton::Primary, true),
        ]);
        frame(vec![click(pos, egui::PointerButton::Primary, false)]);
        frame(vec![])
    };
    let after_save = press(save);
    find(&after_save, tr("Update note", "保存便签"));
    let highlight = find(&after_save, "Review");
    let after_select = press(highlight);
    let swatch = after_select
        .shapes
        .iter()
        .find_map(|shape| match &shape.shape {
            egui::Shape::Circle(c) if c.fill == egui::Color32::from_rgb(157, 215, 255) => {
                Some(c.center)
            }
            _ => None,
        })
        .unwrap();
    let after_color = press(swatch);
    find(&after_color, tr("Highlight color", "高亮颜色"));
    assert!(after_color.shapes.iter().any(|s| matches!(&s.shape, egui::Shape::Circle(c) if c.center.distance(swatch)<1. && c.radius == 11.)));
    let delete = find(&after_color, tr("Remove annotation", "删除批注"));
    let after_delete = press(delete);
    find(&after_delete, tr("Update note", "保存便签"));
    assert!(after_delete
        .shapes
        .iter()
        .any(|s| matches!(&s.shape, egui::Shape::Text(t) if t.galley.text().contains('!'))));
    let delete_note = find(&after_delete, tr("Delete note", "删除便签"));
    let empty = press(delete_note);
    find(
        &empty,
        tr("No notes or highlights on this page", "此页没有便签或高亮"),
    );
    assert!(
        matches!(&reader.edit_dialog, Some(editing::Dialog::Annotations { items, selected: None, text, .. }) if items.is_empty() && text.is_empty())
    );
}

#[cfg(all(test, target_os = "macos"))]
#[test]
fn native_quit_works_while_an_annotation_popup_is_open() {
    use super::{macos_open::MenuCommand, shortcuts::Action};

    let context = egui::Context::default();
    let mut reader = Reader::new(Err("test"), VecDeque::new(), None, &context);
    reader.edit_dialog = Some(editing::Dialog::Annotations {
        page: 0,
        items: Vec::new(),
        selected: None,
        text: String::new(),
    });
    let output = context.run(egui::RawInput::default(), |context| {
        reader.handle_native_menu_command(context, MenuCommand::Reader(Action::CloseWindow));
    });
    assert!(output.viewport_output[&egui::ViewportId::ROOT]
        .commands
        .contains(&egui::ViewportCommand::Close));
}

#[cfg(all(test, target_os = "macos"))]
#[test]
fn native_appearance_menu_switches_theme_while_annotation_is_open() {
    use super::macos_open::MenuCommand;

    let context = egui::Context::default();
    let mut reader = Reader::new(Err("test"), VecDeque::new(), None, &context);
    reader.edit_dialog = Some(editing::Dialog::Highlight {
        index: 0,
        rectangles: Vec::new(),
        color: None,
        color_menu_open: false,
        anchor: egui::Pos2::ZERO,
        bounds: None,
    });
    let _ = context.run(egui::RawInput::default(), |context| {
        reader.handle_native_menu_command(
            context,
            MenuCommand::Appearance(egui::ThemePreference::Dark),
        );
        assert_eq!(reader.appearance, egui::ThemePreference::Dark);
        assert_eq!(context.theme(), egui::Theme::Dark);
        assert!(reader.edit_dialog.is_some());
    });
}

#[cfg(test)]
#[test]
fn tool_drafts_survive_switching_and_clear_independently() {
    use super::merge_pdf::{Bookmarks, Contents};
    let context = egui::Context::default();
    let mut reader = Reader::new(Err("test"), VecDeque::new(), None, &context);
    reader.choose_workspace(Tool::Merge);
    let files = vec![PathBuf::from("b.pdf"), PathBuf::from("a.pdf")];
    if let Some(PdfTool::Merge {
        paths,
        passwords,
        options,
    }) = &mut reader.pdf_tool
    {
        *paths = files.clone();
        passwords.insert(files[0].clone(), "test".into());
        options.bookmarks = Bookmarks::Group;
        options.contents = Contents::Title;
    }
    reader.choose_workspace(Tool::Office);
    reader.office_source = Some("sample.docx".into());
    reader.open_images_tool(vec!["b.png".into()]);
    reader.choose_workspace(Tool::Split);
    if let Some(PdfTool::Split(settings)) = &mut reader.pdf_tool {
        settings.range = "1-4,8".into();
        settings.size = "2".into();
    }
    let exports = [
        Tool::Pages,
        Tool::LongImage,
        Tool::Slides,
        Tool::Word,
        Tool::ImagePdf,
    ];
    for (i, tool) in exports.into_iter().enumerate() {
        reader.choose_workspace(tool);
        let form = reader.batch_options.as_mut().unwrap();
        form.custom_range = true;
        form.range = (i + 1).to_string();
    }
    reader.choose_workspace(Tool::Reader);
    assert!(reader.pdf_tool.is_none() && reader.batch_options.is_none());
    reader.choose_workspace(Tool::Merge);
    reader.choose_workspace(Tool::Merge);
    assert!(
        matches!(&reader.pdf_tool, Some(PdfTool::Merge { paths, passwords, options })
        if *paths == files && passwords[&files[0]].as_str() == "test" && options.bookmarks == Bookmarks::Group && options.contents == Contents::Title)
    );
    reader.clear_workspace();
    reader.open_images_tool(vec!["a.png".into()]);
    assert!(
        matches!(&reader.pdf_tool, Some(PdfTool::Images {inputs, ..}) if *inputs == [PathBuf::from("b.png"), PathBuf::from("a.png")])
    );
    reader.choose_workspace(Tool::Merge);
    assert!(
        matches!(&reader.pdf_tool, Some(PdfTool::Merge {paths, passwords, ..}) if paths.is_empty() && passwords.is_empty())
    );
    reader.choose_workspace(Tool::Office);
    assert_eq!(reader.office_source, Some("sample.docx".into()));
    reader.choose_workspace(Tool::Split);
    assert!(
        matches!(&reader.pdf_tool, Some(PdfTool::Split(settings)) if settings.range == "1-4,8" && settings.size == "2")
    );
    for (i, tool) in exports.into_iter().enumerate() {
        reader.choose_workspace(tool);
        let form = reader.batch_options.as_ref().unwrap();
        assert!(form.custom_range);
        assert_eq!(form.range, (i + 1).to_string());
    }
}

#[cfg(test)]
#[test]
#[ignore = "requires PDFium 7350"]
fn tool_header_keeps_feedback_and_leaves_clear_to_file_controls() {
    let ctx = egui::Context::default();
    super::localization::install_fonts(&ctx);
    workspace::install_styles(&ctx);
    let mut reader = Reader::new(Ok(pdf::test_engine()), VecDeque::new(), None, &ctx);
    for theme in [egui::Theme::Light, egui::Theme::Dark] {
        ctx.set_theme(theme);
        for tool in [
            Tool::Reader,
            Tool::Word,
            Tool::Extract,
            Tool::Organize,
            Tool::Watermark,
            Tool::Split,
            Tool::Merge,
        ] {
            reader.choose_workspace(tool);
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(430., 370.),
                )),
                ..Default::default()
            };
            let output = ctx.run(input, |ctx| {
                reader.show_workspace_header(ctx, &Palette::new(ctx))
            });
            let palette = Palette::new(&ctx);
            let inset = f32::from(workspace::TOOL_CONTENT_MARGIN);
            assert!(output.shapes.iter().any(|shape| matches!(&shape.shape,
                egui::Shape::LineSegment { points, stroke } if stroke.color == palette.rule
                    && points[0].x == inset && points[1].x == 430. - inset
                    && points[0].y == points[1].y
            )));
            let buttons: Vec<_> = output
                .shapes
                .iter()
                .filter_map(|s| match &s.shape {
                    egui::Shape::Rect(r)
                        if r.fill == palette.action_background
                            && r.stroke.color == palette.action_border =>
                    {
                        Some(r.rect)
                    }
                    _ => None,
                })
                .collect();
            assert!(buttons.is_empty(), "{}", tool.label());
            let has_label = |label: &str| {
                output
                    .shapes
                    .iter()
                    .any(|s| matches!(&s.shape, egui::Shape::Text(t) if t.galley.text() == label))
            };
            assert!(!has_label(tr("Open PDF", "打开 PDF")));
            assert!(!has_label(tr("Back to Reader", "返回阅读器")));
            assert!(has_label(tr("Feedback", "反馈")));
            assert!(!has_label(tr("Clear", "清空")));
        }
    }
}

#[cfg(test)]
#[test]
fn keeps_the_watermark_form_between_workspace_switches() {
    let context = egui::Context::default();
    let mut reader = Reader::new(Err("test"), VecDeque::new(), None, &context);
    reader.choose_workspace(Tool::Watermark);
    assert!(reader.watermark.is_some());

    for tool in [Tool::Reader, Tool::Organize, Tool::Images] {
        reader.choose_workspace(tool);
        assert!(
            matches!(
                reader.drafts.get(&Tool::Watermark),
                Some(ToolDraft::Watermark(_))
            ),
            "switching tools discarded the draft"
        );
        reader.choose_workspace(Tool::Watermark);
        assert!(reader.watermark.is_some());
    }
}

#[cfg(test)]
#[test]
#[ignore = "requires the PDFium 7350 shared library"]
fn removing_watermark_source_keeps_both_reader_tabs_and_allows_reuse() {
    let engine = pdf::test_engine();
    let directory = tempfile::tempdir().unwrap();
    let first = directory.path().join("first.pdf");
    let second = directory.path().join("second.pdf");
    let mut sample = engine.create_new_pdf().unwrap();
    sample
        .pages_mut()
        .create_page_at_end(pdfium_render::prelude::PdfPagePaperSize::a4())
        .unwrap();
    sample.save_to_file(&first).unwrap();
    std::fs::copy(&first, &second).unwrap();

    let context = egui::Context::default();
    super::localization::install_fonts(&context);
    let _ = context.run(
        egui::RawInput {
            max_texture_side: Some(4096),
            ..Default::default()
        },
        |_| {},
    );
    let mut reader = Reader::new(Ok(&engine), VecDeque::new(), None, &context);
    reader.open(&context, first, None);
    reader.open(&context, second.clone(), None);
    reader.choose_workspace(Tool::Watermark);
    let mut draw = |events| {
        context.run(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(480.0, 370.0),
                )),
                events,
                ..Default::default()
            },
            |context| {
                reader.show_workspace_header(context, &Palette::new(context));
                egui::CentralPanel::default().show(context, |ui| {
                    reader.show_watermark_tool(ui, context);
                });
            },
        )
    };
    let _ = draw(Vec::new());
    let _ = draw(Vec::new());
    let close = context
        .read_response(workspace::source_close_id())
        .expect("the watermark source has a close button")
        .rect
        .center();
    let pointer = |pressed| egui::Event::PointerButton {
        pos: close,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    let _ = draw(vec![egui::Event::PointerMoved(close), pointer(true)]);
    let _ = draw(vec![pointer(false)]);
    let empty = draw(Vec::new());
    let empty_label = tr("Choose or drop a file", "选择文件或拖到此处");
    assert!(empty.shapes.iter().any(|shape| matches!(
        &shape.shape, egui::Shape::Text(text) if text.galley.job.text == empty_label
    )));
    assert!(reader.source_index().is_none());
    assert_eq!(reader.documents.len(), 2);
    assert_eq!(reader.active, Some(1));
    reader.open(&context, second.clone(), None);
    assert_eq!(reader.documents.len(), 2);
    assert!(reader.workspace == Tool::Watermark);
    assert!(reader.source_index().is_some());
    assert_eq!(
        reader.active_document().unwrap().path,
        second.canonicalize().unwrap()
    );
}

#[cfg(test)]
#[test]
#[ignore = "requires the PDFium 7350 shared library"]
fn reopening_a_pdf_shows_a_toast_and_preserves_the_edited_tab() {
    let engine = pdf::test_engine();
    let directory = tempfile::tempdir().unwrap();
    let first = directory.path().join("sample.pdf");
    let other = directory.path().join("other");
    std::fs::create_dir(&other).unwrap();
    let mut sample = engine.create_new_pdf().unwrap();
    sample
        .pages_mut()
        .create_page_at_end(pdfium_render::prelude::PdfPagePaperSize::a4())
        .unwrap();
    sample.save_to_file(&first).unwrap();
    let second = other.join("sample.pdf");
    std::fs::copy(&first, &second).unwrap();

    let context = egui::Context::default();
    super::localization::install_fonts(&context);
    let _ = context.run(
        egui::RawInput {
            max_texture_side: Some(4096),
            ..Default::default()
        },
        |_| {},
    );
    let mut reader = Reader::new(Ok(engine), VecDeque::new(), None, &context);
    reader.open(&context, first.clone(), None);
    reader.apply_edit(&context, pdf::Edit::RotatePage).unwrap();
    reader.choose_workspace(Tool::Merge);
    reader.pending_inputs.push_back(second);
    reader.open_pending_inputs(&context);
    assert!(reader.workspace == Tool::Reader);
    assert!(reader.pdf_tool.is_none());
    assert_eq!(reader.active, Some(1));
    assert!(reader.success_notice.is_none());

    for (tool, path) in [
        (Tool::Pages, other.join("../sample.pdf")),
        (Tool::Watermark, first),
    ] {
        reader.choose_workspace(tool);
        reader.pending_inputs.push_back(path);
        reader.open_pending_inputs(&context);
        assert!(reader.workspace == Tool::Reader);
        assert!(reader.batch_options.is_none());
        assert_eq!(reader.documents.len(), 2);
        assert_eq!(reader.active, Some(0));
        assert!(reader.active_document().unwrap().dirty());
        assert_eq!(
            reader.success_notice.take().unwrap().0,
            tr("File already open", "文件已打开")
        );
    }
    reader.choose_workspace(Tool::Pages);
    assert_eq!(reader.source_index(), Some(0));
    assert_eq!(reader.active, Some(0));
    reader.choose_workspace(Tool::Watermark);
    assert_eq!(reader.source_index(), Some(0));
    reader.choose_workspace(Tool::Reader);
    reader.undo_edit(&context);
    assert!(!reader.active_document().unwrap().dirty());
    reader.close_tab(&context, 0);
    reader.choose_workspace(Tool::Watermark);
    assert_eq!(reader.source_index(), Some(0));
    reader.choose_workspace(Tool::Pages);
    assert_eq!(reader.source_index(), Some(0));
    assert_eq!(
        reader.source_document().unwrap().path,
        other.join("sample.pdf").canonicalize().unwrap()
    );
}

#[cfg(test)]
#[test]
#[ignore = "requires the PDFium 7350 shared library"]
fn tool_sidebar_expands_only_when_leaving_the_last_document() {
    let engine = pdf::test_engine();
    let directory = tempfile::tempdir().unwrap();
    let first = directory.path().join("first.pdf");
    let second = directory.path().join("second.pdf");
    let mut sample = engine.create_new_pdf().unwrap();
    sample
        .pages_mut()
        .create_page_at_end(pdfium_render::prelude::PdfPagePaperSize::a4())
        .unwrap();
    sample.save_to_file(&first).unwrap();
    std::fs::copy(&first, &second).unwrap();
    let context = egui::Context::default();
    let _ = context.run(
        egui::RawInput {
            max_texture_side: Some(4096),
            ..Default::default()
        },
        |_| {},
    );
    let mut reader = Reader::new(Ok(engine), [first.clone()].into(), None, &context);
    reader.preferred_rail_visible = false;
    assert!(reader.rail_visible);
    reader.open_pending_inputs(&context);
    assert!(!reader.rail_visible);
    reader.open(&context, second, None);
    assert!(!reader.rail_visible);
    reader.toggle_tool_sidebar();
    reader.open(&context, first.clone(), None);
    assert!(reader.rail_visible);
    reader.toggle_tool_sidebar();
    reader.close_tab(&context, 0);
    assert!(!reader.rail_visible);
    reader.close_tab(&context, 0);
    assert!(reader.rail_visible);
    assert!(!reader.preferred_rail_visible);
    reader.open(&context, first, None);
    assert!(!reader.rail_visible);
}

#[cfg(test)]
#[test]
fn restores_the_saved_tool_sidebar_visibility_and_page_layout() {
    #[derive(Default)]
    struct TestStorage(HashMap<String, String>);

    impl eframe::Storage for TestStorage {
        fn get_string(&self, key: &str) -> Option<String> {
            self.0.get(key).cloned()
        }

        fn set_string(&mut self, key: &str, value: String) {
            self.0.insert(key.into(), value);
        }

        fn flush(&mut self) {}
    }

    let context = egui::Context::default();
    let mut storage = TestStorage::default();
    let mut reader = Reader::new(Err("test"), VecDeque::new(), Some(&storage), &context);
    assert!(reader.rail_visible);
    assert_eq!(reader.page_layout, PageLayout::Single);
    for (visible, layout) in [(false, PageLayout::Two), (true, PageLayout::Cover)] {
        reader.page_layout = layout;
        #[cfg(target_os = "macos")]
        reader.handle_native_menu_command(&context, super::macos_open::MenuCommand::ToggleSidebar);
        #[cfg(not(target_os = "macos"))]
        reader.toggle_tool_sidebar();
        assert_eq!(reader.rail_visible, visible);
        eframe::App::save(&mut reader, &mut storage);
        let reopened = Reader::new(Err("test"), VecDeque::new(), Some(&storage), &context);
        assert!(reopened.rail_visible);
        assert_eq!(reopened.preferred_rail_visible, visible);
        assert_eq!(reopened.page_layout, layout);
    }
}

#[test]
#[ignore = "requires the PDFium 7350 shared library"]
fn save_as_recovers_collapsed_height_after_reopening() {
    let engine = pdf::test_engine();
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("sample.pdf");
    let mut sample = engine.create_new_pdf().unwrap();
    sample
        .pages_mut()
        .create_page_at_end(pdfium_render::prelude::PdfPagePaperSize::a4())
        .unwrap();
    sample.save_to_file(&path).unwrap();

    let context = egui::Context::default();
    super::localization::install_fonts(&context);
    let mut reader = Reader::new(Ok(engine), VecDeque::new(), None, &context);
    let measure = |reader: &mut Reader<'_>| {
        for _ in 0..2 {
            let _ = context.run(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(900.0, 700.0),
                    )),
                    max_texture_side: Some(4096),
                    ..Default::default()
                },
                |context| reader.show_password_save(context),
            );
        }
        context.memory(|memory| {
            memory
                .area_rect(egui::Id::new("password-save"))
                .unwrap()
                .height()
        })
    };
    let _ = context.run(
        egui::RawInput {
            max_texture_side: Some(4096),
            ..Default::default()
        },
        |context| reader.open(context, path.clone(), None),
    );
    reader.begin_password_save(true);
    let collapsed = measure(&mut reader);
    reader.password_save.as_mut().unwrap().require_password = true;
    let expanded = measure(&mut reader);
    assert!(expanded > collapsed + 70.0, "{expanded} vs {collapsed}");

    reader.password_save = None;
    let _ = context.run(egui::RawInput::default(), |_| {});
    reader.begin_password_save(true);
    let reopened = measure(&mut reader);
    assert_eq!(reopened, collapsed);
}

#[cfg(test)]
#[test]
#[ignore = "requires the PDFium 7350 shared library"]
fn confirmed_seal_reopens_on_single_click() {
    let engine = pdf::test_engine();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("page.pdf");
    let mut pdf = engine.create_new_pdf().unwrap();
    pdf.pages_mut()
        .create_page_at_end(pdfium_render::prelude::PdfPagePaperSize::a4())
        .unwrap();
    pdf.save_to_file(&path).unwrap();
    let image = dir.path().join("seal.png");
    image::RgbaImage::from_pixel(64, 64, image::Rgba([210, 0, 0, 255]))
        .save(&image)
        .unwrap();
    let ctx = egui::Context::default();
    super::localization::install_fonts(&ctx);
    let mut reader = Reader::new(Ok(engine), VecDeque::new(), None, &ctx);
    let mut frame = eframe::Frame::_new_kittest();
    let mut draw = |reader: &mut Reader<'_>, events| {
        ctx.run(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(1100., 750.),
                )),
                max_texture_side: Some(4096),
                events,
                ..Default::default()
            },
            |ctx| eframe::App::update(reader, ctx, &mut frame),
        )
    };
    draw(&mut reader, vec![]);
    reader.open(&ctx, path.clone(), None);
    draw(&mut reader, vec![]);
    draw(&mut reader, vec![]);
    let size = reader.documents[0].page_sizes[0];
    reader.insert_seal = Some(
        super::watermark::InsertSeal::new(&ctx, &image, 0, size, Orientation::Original, false)
            .unwrap(),
    );
    let output = draw(&mut reader, vec![]);
    assert!(reader.editing_allowed() && reader.workspace_can_switch());
    let pos = output
        .shapes
        .iter()
        .find_map(|shape| match &shape.shape {
            egui::Shape::Path(p) if p.closed && p.points.len() == 4 && p.stroke.width == 1.0 => {
                Some(p.points[0].lerp(p.points[2], 0.5))
            }
            _ => None,
        })
        .unwrap();
    // Locate the same PDF point using the rendered page quad after changing the view.
    let paper = |output: &egui::FullOutput| {
        output
            .shapes
            .iter()
            .find_map(|shape| match &shape.shape {
                egui::Shape::Mesh(m)
                    if m.vertices.len() == 4
                        && m.calc_bounds().width() > 325.
                        && m.calc_bounds().height() > 300. =>
                {
                    let v = &m.vertices;
                    Some((v[0].pos, v[1].pos - v[0].pos, v[3].pos - v[0].pos))
                }
                _ => None,
            })
            .unwrap()
    };
    let (origin, x, y) = paper(&output);
    let unit = (pos - origin) / egui::vec2(x.x, y.y);
    let nav = &mut reader.documents[0].navigation;
    let thumb = ctx.load_texture(
        "cached-page",
        egui::ColorImage::new([2, 2], egui::Color32::WHITE),
        Default::default(),
    );
    nav.store_thumbnail(0, Some(thumb.clone()));
    reader.finish_seal(&ctx, true);
    assert!(reader.error.is_none(), "{:?}", reader.error);
    let nav = &reader.documents[0].navigation;
    assert_eq!(nav.thumbnail(0).unwrap().id(), thumb.id());
    assert!(nav.missing_thumbnails().any(|page| page == 0));
    draw(&mut reader, vec![]);
    let button = |pressed| egui::Event::PointerButton {
        pos,
        pressed,
        button: egui::PointerButton::Primary,
        modifiers: egui::Modifiers::NONE,
    };
    draw(
        &mut reader,
        vec![egui::Event::PointerMoved(pos), button(true)],
    );
    draw(&mut reader, vec![button(false)]);
    assert!(
        reader
            .insert_seal
            .as_ref()
            .is_some_and(|s| s.preview.is_some()),
        "{:?}",
        reader.error
    );
    reader.finish_seal(&ctx, true);
    assert_eq!(reader.documents[0].undo.len(), 1);
    reader.save_tab(0).unwrap();
    reader.close_tab(&ctx, 0);
    reader.open(&ctx, path, None);
    draw(&mut reader, vec![]);
    draw(&mut reader, vec![]);
    draw(
        &mut reader,
        vec![egui::Event::PointerMoved(pos), button(true)],
    );
    // A press followed by motion should grab the seal before text selection starts.
    let dest = pos + egui::vec2(36., 24.);
    draw(&mut reader, vec![egui::Event::PointerMoved(dest)]);
    draw(
        &mut reader,
        vec![egui::Event::PointerButton {
            pos: dest,
            pressed: false,
            button: egui::PointerButton::Primary,
            modifiers: egui::Modifiers::NONE,
        }],
    );
    assert!(
        reader.insert_seal.as_ref().is_some_and(|s| s.changed()),
        "{:?}",
        reader.error
    );
    reader.documents[0]
        .navigation
        .store_thumbnail(0, Some(thumb.clone()));
    reader.finish_seal(&ctx, true);
    assert!(reader.error.is_none(), "{:?}", reader.error);
    let nav = &mut reader.documents[0].navigation;
    assert_eq!(nav.thumbnail(0).unwrap().id(), thumb.id());
    assert!(nav.missing_thumbnails().any(|page| page == 0));
    nav.store_thumbnail(0, Some(thumb.clone()));
    assert!(!nav.missing_thumbnails().any(|page| page == 0));
    reader.undo_edit(&ctx);
    let nav = &reader.documents[0].navigation;
    assert_eq!(nav.thumbnail(0).unwrap().id(), thumb.id());
    assert!(nav.missing_thumbnails().any(|page| page == 0));
    for (orientation, zoom, offset) in [
        (Orientation::Original, Zoom::Fixed(1.), 0.15),
        (Orientation::Right, Zoom::FitPage, 0.),
    ] {
        let doc = &mut reader.documents[0];
        doc.orientation = orientation;
        doc.zoom = zoom;
        doc.scroll_anchor = Some((0, offset));
        draw(&mut reader, vec![]);
        let output = draw(&mut reader, vec![]);
        let (origin, x, y) = paper(&output);
        let at = origin + x * unit.x + y * unit.y;
        let pointer = |pressed| egui::Event::PointerButton {
            pos: at,
            pressed,
            button: egui::PointerButton::Primary,
            modifiers: egui::Modifiers::NONE,
        };
        draw(
            &mut reader,
            vec![egui::Event::PointerMoved(at), pointer(true), pointer(false)],
        );
        assert!(
            reader.insert_seal.is_some(),
            "{orientation:?} {at:?} {:?}",
            reader.error
        );
        reader.finish_seal(&ctx, false);
    }
}

#[cfg(test)]
#[test]
#[ignore = "requires the PDFium 7350 shared library"]
fn reader_toolbar_fits_compact_window() {
    let engine = pdf::test_engine();
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("toolbar.pdf");
    let mut sample = engine.create_new_pdf().unwrap();
    for _ in 0..6 {
        sample
            .pages_mut()
            .create_page_at_end(pdfium_render::prelude::PdfPagePaperSize::a4())
            .unwrap();
    }
    sample.save_to_file(&path).unwrap();
    let context = egui::Context::default();
    super::localization::install_fonts(&context);
    let _ = context.run(
        egui::RawInput {
            max_texture_side: Some(4096),
            ..Default::default()
        },
        |_| {},
    );
    let mut reader = Reader::new(Ok(engine), VecDeque::new(), None, &context);
    reader.open(&context, path, None);
    reader.rail_visible = false;
    let mut frame = eframe::Frame::_new_kittest();
    for width in [680., 829., 800., 1000., 680.] {
        let output = context.run(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(width, 600.),
                )),
                max_texture_side: Some(4096),
                ..Default::default()
            },
            |ctx| eframe::App::update(&mut reader, ctx, &mut frame),
        );
        // The toolbar background must cover both rows even on the first frame.
        let toolbar =
            egui::containers::panel::PanelState::load(&context, egui::Id::new("reader-controls"))
                .unwrap()
                .rect;
        assert!(
            output.shapes.iter().any(|shape| matches!(&shape.shape,
                egui::Shape::Rect(r) if r.fill == Palette::new(&context).paper
                    && r.rect.contains_rect(toolbar) && shape.clip_rect.contains_rect(toolbar)
            )),
            "toolbar clipped at width {width}: {toolbar:?}"
        );
        // The presentation button is vector drawn. The other 17 toolbar
        // buttons use 16-point images. Count the largest aligned group.
        let icons = output
            .shapes
            .iter()
            .filter_map(|shape| match &shape.shape {
                egui::Shape::Rect(r)
                    if r.brush.is_some() && r.rect.size() == egui::Vec2::splat(16.) =>
                {
                    Some(r.rect.center())
                }
                _ => None,
            })
            .collect::<Vec<_>>();
        let mut row = icons
            .iter()
            .map(|p| icons.iter().filter(|q| q.y == p.y).collect::<Vec<_>>())
            .max_by_key(Vec::len)
            .unwrap();
        assert_eq!(
            row.len(),
            if width == 680. { 13 } else { 17 },
            "width {width}"
        );
        row.sort_by(|a, b| a.x.total_cmp(&b.x));
        assert!(row.last().unwrap().x < width);
        assert!(row
            .windows(2)
            .all(|pair| pair[1].x - pair[0].x >= workspace::READER_CONTROL_WIDTH));
    }
}

#[test]
fn tabs_shrink_long_titles_before_scrolling() {
    let mut widths = [110.0, 215.0, 215.0];
    fit_tab_widths(&mut widths, 450.0);
    assert_eq!(widths, [110.0, 160.0, 160.0]);
    fit_tab_widths(&mut widths, 349.0);
    assert_eq!(widths, [110.0; 3]);
}

#[cfg(test)]
#[test]
#[ignore = "requires the PDFium 7350 shared library"]
fn compact_tabs_keep_both_controls_visible_when_tabs_overflow() {
    let engine = pdf::test_engine();
    let directory = tempfile::tempdir().unwrap();
    let mut sample = engine.create_new_pdf().unwrap();
    sample
        .pages_mut()
        .create_page_at_end(pdfium_render::prelude::PdfPagePaperSize::a4())
        .unwrap();
    let context = egui::Context::default();
    super::localization::install_fonts(&context);
    let _ = context.run(
        egui::RawInput {
            max_texture_side: Some(4096),
            ..Default::default()
        },
        |_| {},
    );
    let mut reader = Reader::new(Ok(engine), VecDeque::new(), None, &context);
    for name in [
        "first-document.pdf",
        "项目费用审批表十二月汇总.pdf",
        "26112000001872589636.pdf",
    ] {
        let path = directory.path().join(name);
        sample.save_to_file(&path).unwrap();
        reader.open(&context, path, None);
    }
    assert_eq!(reader.documents.len(), 3);
    let initial_visibility = reader.rail_visible;
    let draw = |reader: &mut Reader, width, events| {
        context.run(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(width, 300.0),
                )),
                events,
                ..Default::default()
            },
            |ctx| reader.show_tabs(ctx),
        )
    };
    let controls = |frame: egui::FullOutput| {
        frame
            .shapes
            .iter()
            .filter_map(|s| match &s.shape {
                egui::Shape::Rect(rect) if rect.brush.is_some() => Some(rect.rect),
                _ => None,
            })
            .collect::<Vec<_>>()
    };
    let first = draw(&mut reader, 1000.0, vec![]);
    let active = first
        .shapes
        .iter()
        .find_map(|s| match &s.shape {
            egui::Shape::Rect(r) if r.corner_radius.nw == 8 && r.corner_radius.sw == 0 => {
                Some(r.rect)
            }
            _ => None,
        })
        .expect("active tab");
    let center = active.right_center() - egui::vec2(18., 0.);
    let hover = draw(&mut reader, 1000., vec![egui::Event::PointerMoved(center)]);
    assert!(hover.shapes.iter().any(|s| matches!(&s.shape,
        egui::Shape::Rect(r) if r.rect.center() == center && r.rect.size() == egui::Vec2::splat(20.) && r.corner_radius == egui::CornerRadius::same(5)
    )));
    let wide = controls(first);
    let compact = draw(&mut reader, 450.0, vec![]);
    assert!(compact.shapes.iter().any(|shape| match &shape.shape {
        egui::Shape::Text(text) => {
            let name = text.galley.text();
            name.starts_with('2')
                && name.contains('…')
                && name.ends_with("6.pdf")
                && text.galley.size().x <= 71.0
        }
        _ => false,
    }));
    assert_eq!(reader.tab_offset, 0.0);
    assert!(compact.shapes.iter().any(|shape| match &shape.shape {
        egui::Shape::Text(text) => {
            let name = text.galley.text();
            name.starts_with('项')
                && name.contains('…')
                && name.ends_with("总.pdf")
                && text.galley.size().x <= 71.0
        }
        _ => false,
    }));
    let _ = draw(&mut reader, 449.0, vec![]);
    assert!(reader.tab_offset > 0.0);
    let narrow = controls(draw(&mut reader, 320.0, vec![]));
    assert_eq!(wide.len(), 2);
    assert_eq!(narrow.len(), 2);
    assert_eq!(narrow[0], wide[0]);
    assert!((narrow[0].center().x - 23.5).abs() <= 0.5);
    assert_eq!(narrow[0].center().y, 20.0);
    assert_eq!(narrow[1].center().y, 23.0);
    assert_eq!(wide[1].center().y, narrow[1].center().y);
    assert!((narrow[1].center().x - 291.5).abs() <= 0.5);
    assert!(wide[1].left() > 320.0 && wide[1].right() < 800.0);
    let click = |pos, pressed| egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    let press = |reader: &mut Reader, pos| {
        let _ = draw(
            reader,
            320.0,
            vec![egui::Event::PointerMoved(pos), click(pos, true)],
        );
        let _ = draw(reader, 320.0, vec![click(pos, false)]);
    };
    let end = reader.tab_offset;
    assert!(end > 0.0);
    press(&mut reader, egui::pos2(230.0, 23.0));
    let _ = draw(&mut reader, 320.0, vec![]);
    assert!(reader.tab_offset < end);
    press(&mut reader, egui::pos2(257.0, 23.0));
    assert!((reader.tab_offset - end).abs() < 1.0);
    reader.activate(&context, Some(0));
    let _ = draw(&mut reader, 320.0, vec![]);
    assert_eq!(reader.tab_offset, 0.0);
    let _ = draw(
        &mut reader,
        320.0,
        vec![
            egui::Event::PointerMoved(egui::pos2(110.0, 23.0)),
            egui::Event::MouseWheel {
                unit: egui::MouseWheelUnit::Point,
                delta: egui::vec2(0.0, -5.0),
                modifiers: egui::Modifiers::NONE,
            },
        ],
    );
    assert!(reader.tab_offset > 0.0);
    reader.activate(&context, Some(2));
    let _ = draw(&mut reader, 320.0, vec![]);
    assert!((reader.tab_offset - end).abs() < 1.0);
    press(&mut reader, narrow[0].center());
    assert_ne!(reader.rail_visible, initial_visibility);
    let first = draw(&mut reader, 1000., vec![]);
    let point = first
        .shapes
        .iter()
        .find_map(|s| match &s.shape {
            egui::Shape::Text(t) if t.galley.text().starts_with("first") => {
                Some(t.visual_bounding_rect().center())
            }
            _ => None,
        })
        .expect("inactive tab title");
    let hover = draw(&mut reader, 1000., vec![egui::Event::PointerMoved(point)]);
    let hovered_tab = |output: &egui::FullOutput| {
        output
            .shapes
            .iter()
            .find_map(|s| match &s.shape {
                egui::Shape::Rect(r)
                    if r.rect.contains(point)
                        && r.fill == Palette::new(&context).rail_hover
                        && r.corner_radius
                            == egui::CornerRadius {
                                nw: 8,
                                ne: 8,
                                sw: 0,
                                se: 0,
                            } =>
                {
                    Some(r.rect)
                }
                _ => None,
            })
            .expect("whole tab hover")
    };
    let tab = hovered_tab(&hover);
    let close = tab.right_center() - egui::vec2(if tab.width() < 140. { 15. } else { 18. }, 0.);
    let over_close = draw(&mut reader, 1000., vec![egui::Event::PointerMoved(close)]);
    assert_eq!(hovered_tab(&over_close), tab);
    assert!(over_close.shapes.iter().any(|s| matches!(&s.shape,
        egui::Shape::Rect(r) if r.rect.center() == close && r.rect.size() == egui::Vec2::splat(20.) &&
        r.fill != Palette::new(&context).rail_hover && tab.contains_rect(r.rect)
    )));
    let current = reader.active_document().unwrap().path.clone();
    let _ = draw(&mut reader, 1000., vec![click(close, true)]);
    let _ = draw(&mut reader, 1000., vec![click(close, false)]);
    assert_eq!(reader.documents.len(), 2);
    assert_eq!(reader.active_document().unwrap().path, current);
}

#[test]
fn print_dialog_ignores_backdrop_but_accepts_escape() {
    let ctx = egui::Context::default();
    let pos = egui::pos2(4., 4.);
    let click = |pressed| egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    let run = |events| {
        let mut result = (false, false);
        let _ = ctx.run(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(800., 600.),
                )),
                events,
                ..Default::default()
            },
            |ctx| {
                let modal = egui::Modal::new(egui::Id::new("print-preview"))
                    .show(ctx, |ui| ui.set_min_size(egui::vec2(400., 300.)));
                result = (
                    modal.backdrop_response.clicked(),
                    workspace::dialog_escape(&modal),
                );
            },
        );
        result
    };
    run(vec![]);
    run(vec![egui::Event::PointerMoved(pos)]);
    run(vec![]);
    run(vec![egui::Event::PointerMoved(pos), click(true)]);
    assert_eq!(run(vec![click(false)]), (true, false));
    assert_eq!(
        run(vec![egui::Event::Key {
            key: egui::Key::Escape,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE
        }]),
        (false, true)
    );
}
