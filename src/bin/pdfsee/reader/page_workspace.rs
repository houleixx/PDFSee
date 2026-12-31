use super::*;
use std::{collections::BTreeSet, ops::Range};

#[derive(Default)]
pub(super) struct Grid {
    source: Option<PathBuf>,
    revision: Option<u64>,
    source_version: Option<pdf::SourceVersion>,
    pub(super) focused: u16,
    selected: BTreeSet<u16>,
    explicit_order: Option<Vec<u16>>,
    anchor: Option<u16>,
    range: String,
    range_error: Option<String>,
    zoom: workspace::ThumbnailZoom,
    delete: Option<u16>,
    pub(super) confirm_reset: bool,
    pub(super) manual: bool,
    preview_modal: bool,
    worker: Option<reader_render::Worker>,
    thumbnails: HashMap<u16, Option<egui::TextureHandle>>,
    preview: Option<(RenderRequest, Option<egui::TextureHandle>)>,
    render_error: Option<String>,
    #[cfg(test)]
    widget_id: Option<egui::Id>,
}

#[derive(Clone)]
struct DraggedPage {
    grid: egui::Id,
    page: u16,
}

#[derive(Clone, Copy)]
enum Operation {
    Insert(u16),
    Move(super::super::page_order::PageMove),
    Delete(u16),
    Rotate(u16),
    Undo,
    Reset,
    Save,
    SaveCopy,
    Extract,
    Split,
    Manual,
}

impl Grid {
    pub(super) fn confirming(&self) -> bool {
        self.confirm_reset || self.delete.is_some() || self.preview_modal
    }

    pub(super) fn suspend(&mut self) {
        self.worker = None;
        self.thumbnails.clear();
        self.preview = None;
    }

    fn bind(&mut self, open: &OpenDocument<'_>, organize: bool) {
        let changed_document = self.source.as_ref() != Some(&open.path);
        if changed_document
            || self.source_version != Some(open.source_version)
            || self.revision != Some(open.revision)
        {
            self.suspend();
            self.delete = None;
            self.preview_modal = false;
            self.render_error = None;
            self.source = Some(open.path.clone());
            self.source_version = Some(open.source_version);
            self.revision = Some(open.revision);
            let count = open.document.page_count();
            if changed_document {
                self.focused = open.page;
            } else {
                self.focused = self.focused.min(count.saturating_sub(1));
            }
            self.anchor = None;
            if organize {
                self.selected.clear();
                if count > 0 {
                    self.selected.insert(self.focused);
                }
            } else {
                self.selected.clear();
                self.explicit_order = None;
                self.range.clear();
                self.range_error = None;
            }
        }
    }

    fn pick(&mut self, page: u16, extend: bool) {
        let start = self.anchor.filter(|_| extend);
        if start.is_none() {
            self.anchor = Some(page);
        }
        if start.is_none() && self.selected.remove(&page) {
            if let Some(order) = &mut self.explicit_order {
                order.retain(|&p| p != page);
            }
        } else {
            let anchor = start.unwrap_or(page);
            for p in anchor.min(page)..=anchor.max(page) {
                if self.selected.insert(p) {
                    if let Some(order) = &mut self.explicit_order {
                        order.push(p);
                    }
                }
            }
        }
        self.focused = page;
        self.sync_range();
    }

    fn sync_range(&mut self) {
        self.range_error = None;
        if let Some(order) = &self.explicit_order {
            self.range = order
                .iter()
                .map(|p| (p + 1).to_string())
                .collect::<Vec<_>>()
                .join(", ");
            return;
        }
        let mut spans: Vec<(u16, u16)> = Vec::new();
        for &page in &self.selected {
            let number = page + 1;
            if let Some((_, end)) = spans
                .last_mut()
                .filter(|(_, end)| end.saturating_add(1) == number)
            {
                *end = number;
            } else {
                spans.push((number, number));
            }
        }
        self.range = spans
            .into_iter()
            .map(|(a, b)| {
                if a == b {
                    a.to_string()
                } else {
                    format!("{a}-{b}")
                }
            })
            .collect::<Vec<_>>()
            .join(", ");
    }

    fn parse_range(&mut self, count: u16) {
        self.explicit_order = None;
        if self.range.trim().is_empty() {
            self.selected.clear();
            self.anchor = None;
            self.range_error = None;
            return;
        }
        match pdfsee::pages::parse(&self.range, usize::from(count)) {
            Ok(pages) => {
                // Keep manually entered repetitions and descending ranges when adding thumbnails.
                if pages.windows(2).any(|pair| pair[0] >= pair[1]) {
                    self.explicit_order = Some(pages.iter().map(|&p| p as u16).collect());
                }
                self.selected = pages.iter().map(|&p| p as u16).collect();
                if !self.selected.contains(&self.focused) {
                    self.focused = pages[0] as u16;
                }
                self.anchor = None;
                self.range_error = None;
            }
            Err(error) => {
                self.selected.clear();
                self.range_error = Some(error);
            }
        }
    }

    fn begin_render(&mut self, ctx: &egui::Context, engine: &Arc<Pdfium>, open: &OpenDocument<'_>) {
        if self.worker.is_none() && self.render_error.is_none() {
            let worker = open.render_snapshot().and_then(|bytes| {
                reader_render::Worker::start(
                    Arc::clone(engine),
                    bytes,
                    open.password.clone(),
                    ctx.clone(),
                )
                .map_err(|e| e.to_string())
            });
            match worker {
                Ok(worker) => self.worker = Some(worker),
                Err(error) => self.render_error = Some(error),
            }
        }
        if let Some(worker) = &self.worker {
            while let Some((request, result)) = worker.poll() {
                let image = match result {
                    Ok((image, _)) => Some(ctx.load_texture(
                        "page-workspace",
                        image,
                        egui::TextureOptions::LINEAR,
                    )),
                    Err(error) => {
                        self.render_error.get_or_insert(error);
                        None
                    }
                };
                match request.size {
                    RenderSize::Thumbnail => {
                        self.thumbnails.insert(request.page, image);
                    }
                    _ if request.page == self.focused => self.preview = Some((request, image)),
                    _ => {}
                }
            }
        }
    }

    fn paint_preview(
        &self,
        ui: &mut egui::Ui,
        area: egui::Vec2,
        size: egui::Vec2,
        palette: &Palette,
    ) -> Option<RenderRequest> {
        let (rect, _) = ui.allocate_exact_size(area, egui::Sense::hover());
        ui.painter().rect_filled(rect, 6, palette.reader);
        let bounds = rect.shrink(10.);
        let request =
            reader_render::screen_size(fit(size, bounds.size()), ui.ctx().pixels_per_point()).map(
                |size| RenderRequest {
                    page: self.focused,
                    size: RenderSize::Screen(size),
                },
            );
        let texture = self
            .preview
            .as_ref()
            .filter(|(r, _)| Some(*r) == request)
            .and_then(|(_, t)| t.as_ref())
            .or_else(|| self.thumbnails.get(&self.focused).and_then(Option::as_ref));
        paint_page(ui, bounds, size, texture, palette);
        request
    }

    fn queue(&mut self, visible: Range<usize>, preview: Option<RenderRequest>) {
        self.thumbnails
            .retain(|page, _| visible.contains(&usize::from(*page)));
        if let Some(worker) = &self.worker {
            let mut requests = Vec::new();
            if let Some(preview) =
                preview.filter(|req| self.preview.as_ref().map(|(r, _)| r) != Some(req))
            {
                requests.push(preview);
            }
            requests.extend(visible.filter_map(|page| {
                let page = page as u16;
                (!self.thumbnails.contains_key(&page)).then_some(RenderRequest {
                    page,
                    size: RenderSize::Thumbnail,
                })
            }));
            worker.request(requests);
        }
    }
}

fn fit(size: egui::Vec2, bounds: egui::Vec2) -> egui::Vec2 {
    let scale = (bounds.x / size.x.max(1.))
        .min(bounds.y / size.y.max(1.))
        .max(0.);
    size * scale
}

pub(super) fn paint_page(
    ui: &egui::Ui,
    bounds: egui::Rect,
    size: egui::Vec2,
    texture: Option<&egui::TextureHandle>,
    palette: &Palette,
) {
    let bounds = egui::Rect::from_center_size(bounds.center(), fit(size, bounds.size()));
    let p = ui.painter();
    p.rect_filled(
        bounds.translate(egui::vec2(0., 1.)).expand(1.),
        1.,
        egui::Color32::from_black_alpha(30),
    );
    p.rect(
        bounds,
        2,
        egui::Color32::WHITE,
        egui::Stroke::new(1.0_f32, palette.rule),
        egui::StrokeKind::Outside,
    );
    if let Some(texture) = texture {
        p.image(
            texture.id(),
            bounds,
            egui::Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1., 1.)),
            egui::Color32::WHITE,
        );
    }
}

fn tile_gap(index: u16, pointer: egui::Pos2, tile: egui::Rect) -> u16 {
    index + u16::from(pointer.x >= tile.center().x)
}

fn button(ui: &mut egui::Ui, title: &str, primary: bool, enabled: bool) -> bool {
    workspace::text_action(ui, title, primary, enabled).clicked()
}

impl Reader<'_> {
    pub(super) fn workspace_margin(&self) -> i8 {
        match self.workspace {
            Tool::Watermark | Tool::Seal if self.source_document().is_some() => 0,
            Tool::Merge if matches!(&self.pdf_tool,Some(PdfTool::Merge{paths,..}) if !paths.is_empty()) => {
                0
            }
            Tool::Extract | Tool::Organize | Tool::Split
                if self.job.is_none()
                    && self.source_document().is_some()
                    && !(self.workspace == Tool::Organize && self.organize_grid.manual) =>
            {
                0
            }
            _ => 6,
        }
    }

    pub(super) fn show_page_workspace(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        let organize = self.workspace == Tool::Organize;
        if organize && self.organize_grid.manual {
            self.show_export_form(ui, ctx);
            return;
        }
        let Some(index) = self.source_index().filter(|&i| i < self.documents.len()) else {
            self.empty_pdf_tool(ui, ctx);
            return;
        };
        if organize && self.organize_grid.confirm_reset {
            let dialog = workspace::show_dialog(ctx, "reset-organize", |ui| {
                ui.set_width(350.);
                workspace::dialog_heading(ui, tr("Reset page edits?", "重置页面整理操作？"));
                ui.label(tr("Undo the latest consecutive unsaved page edits. Earlier edits and the saved PDF will be kept.",
                    "将撤销最近连续的未保存整理操作，保留之前的编辑和已保存的文件。"));
                workspace::confirm_buttons(ui, tr("Reset", "重置"), true)
            });
            let (reset, cancel) = dialog.inner;
            if cancel || dialog.dismissed {
                self.organize_grid.confirm_reset = false;
            } else if reset.clicked() {
                self.organize_grid.confirm_reset = false;
                self.reset_page_edits(ctx, index);
                return;
            }
        }
        workspace::page_grid_frame().show(ui, |ui| self.show_page_grid(ui, ctx, index));
    }

    fn show_page_grid(&mut self, ui: &mut egui::Ui, ctx: &egui::Context, index: usize) {
        let organize = self.workspace == Tool::Organize;
        let palette = Palette::new(ctx);
        let interactive = self.modal_allowed();
        let Ok(engine) = self.engine else {
            return;
        };
        let splitting = self.workspace == Tool::Split;
        let mut grid = if splitting {
            std::mem::take(&mut self.split_grid)
        } else if organize {
            std::mem::take(&mut self.organize_grid)
        } else {
            std::mem::take(&mut self.extract_grid)
        };
        let open = &self.documents[index];
        let mut split = match self.pdf_tool.as_mut() {
            Some(PdfTool::Split(settings)) if splitting => {
                if grid.source.as_ref() != Some(&open.path)
                    || grid.revision != Some(open.revision)
                    || grid.source_version != Some(open.source_version)
                {
                    settings.reset_document();
                }
                Some(settings)
            }
            _ => None,
        };
        grid.bind(open, organize);
        grid.begin_render(ctx, engine, open);
        let count = open.document.page_count();
        let mut op = None;
        let mut drop_gap = None;
        let mut files_dropped = None;
        let mut visible = 0..0;
        let mut preview_request = None;
        let sizes = &open.page_sizes;
        let dirty = open.dirty();
        let undo = !open.undo.is_empty();
        let footer = workspace::ToolFooter::new(ui, workspace::TOOL_CONTENT_MARGIN);
        let width = ui.available_width();
        let show_side = width >= 630.;
        ui.add_enabled_ui(interactive, |ui| {
            ui.spacing_mut().interact_size.y = 28.;
            ui.spacing_mut().item_spacing = egui::vec2(6., 5.);
            ui.visuals_mut().override_text_color = Some(palette.label);
            if ui.horizontal_wrapped(|ui| {
                if let Some(settings) = split.as_deref_mut() {
                    settings.toolbar(ui, count, || open.document.bookmarks());
                } else if organize {
                    let labels = [
                        tr("Insert pages", "插入页面"), tr("Rotate 90°", "旋转 90°"),
                        tr("Delete", "删除"), tr("Undo", "撤销"),
                        tr("Organize by page number…","按页码整理…"),
                    ];
                    let icons: [&[u8]; 5] = [
                        toolbar_icon!("page-insert"), toolbar_icon!("rotate-cw"),
                        toolbar_icon!("page-delete"), toolbar_icon!("undo-2"), toolbar_icon!("page-list"),
                    ];
                    let widths = labels.map(|label| workspace::text_action_width(ui, label, false) + 17.);
                    let show_icons = width >= widths.iter().sum::<f32>() + 4. * ui.spacing().item_spacing.x
                        + workspace::ThumbnailZoom::toolbar_width(ui, true);
                    let mut action = |i: usize, enabled| {
                        if !show_icons {
                            return if i == 0 { workspace::accent_text_action(ui, labels[i]).clicked() }
                            else { button(ui, labels[i], false, enabled) };
                        }
                        let style = if i == 0 { workspace::ActionStyle::Selected } else { workspace::ActionStyle::Normal };
                        ui.add_enabled_ui(enabled, |ui| workspace::action(ui, icons[i], labels[i], egui::vec2(widths[i],28.), style)).inner.clicked()
                    };
                    if action(0,true) { op = Some(Operation::Insert((grid.focused + 1).min(count))); }
                    if action(1,count > 0) { op = Some(Operation::Rotate(grid.focused)); }
                    if action(2,count > 1) { grid.delete = Some(grid.focused); }
                    if action(3,undo)
                        || (interactive && undo && ctx.input_mut(|i| i.consume_key(egui::Modifiers::COMMAND, egui::Key::Z))) { op = Some(Operation::Undo); }
                    if action(4,true) { op = Some(Operation::Manual); }
                } else {
                    if button(ui,tr("Select all", "全选"),false,count > 0) {
                        grid.explicit_order = None;
                        grid.selected = (0..count).collect();
                        grid.anchor = None;
                        grid.sync_range();
                    }
                    if button(ui,tr("Clear range", "清空页码"),false,!grid.range.is_empty()) {
                        grid.explicit_order = None;
                        grid.selected.clear(); grid.anchor = None; grid.sync_range();
                    }
                    let label = tr("Page range", "页码范围");
                    let label_width = ui.painter().layout_no_wrap(label.into(), egui::TextStyle::Body.resolve(ui.style()), palette.label).size().x;
                    let width = (label_width + ui.spacing().item_spacing.x + 148.).min(ui.max_rect().width());
                    let field = ui.allocate_ui_with_layout(egui::vec2(width, 28.), egui::Layout::left_to_right(egui::Align::Center), |ui| {
                        ui.label(label);
                        workspace::reader_field_style(ui);
                        ui.add(egui::TextEdit::singleline(&mut grid.range)
                            .desired_width(f32::INFINITY).min_size(egui::vec2(0., 28.))
                            .font(egui::FontId::proportional(13.))
                            .margin(egui::Margin { right: workspace::ERROR_INSET, ..egui::Margin::symmetric(8, 4) })
                            .vertical_align(egui::Align::Center)
                            .hint_text(crate::workspace::field_hint(ui, "2, 4–5, 8")))
                    }).inner;
                    if field.changed() { grid.parse_range(count); }
                    if let Some(error) = &grid.range_error { workspace::field_error(ui, &field, error); }
                }
                if !show_side && button(ui,tr("Preview","预览"),false,count > 0) {
                    grid.preview_modal = true;
                }
                let changed = if let Some(settings) = split.as_deref() {
                        settings.changed()
                    } else if organize {
                        open.organize_base.is_some()
                    } else {
                        !grid.range.is_empty() || !grid.selected.is_empty()
                    };
                grid.zoom.toolbar_end(ui, changed)
            }).inner {
                if organize && open.organize_base.is_some() {
                    grid.confirm_reset = true;
                } else {
                    op = Some(Operation::Reset);
                }
                ctx.request_repaint();
            }
            if let Some(error) = &grid.render_error { ui.colored_label(palette.accent,error); }
            workspace::grid_toolbar_separator(ui);
            let preview_width = if show_side { (width * 0.26).clamp(174.,300.) } else { 0. };
            let height = footer.body_height(ui);
            let gap = ui.spacing().item_spacing.x;
            ui.horizontal_top(|ui| {
                let grid_width = (width - preview_width - if show_side { gap } else { 0. }).max(60.);
                ui.allocate_ui_with_layout(egui::vec2(grid_width,height), egui::Layout::top_down(egui::Align::Min), |ui| {
                    ui.set_width(grid_width);
                    workspace::thumbnail_background(ui, &palette);
                    let area = ui.max_rect();
                    let grid_id = ui.id().with(self.workspace).with(&open.path);
                    #[cfg(test)]
                    { grid.widget_id = Some(grid_id); }
                    let (cols, tile, offset) = grid.zoom.grid(grid_width - 16.,self.workspace);
                    let (cell,row_height) = (tile.x,tile.y);
                    let rows = usize::from(count).div_ceil(cols);
                    let pointer = ctx.input(|i| i.pointer.hover_pos());
                    let file_hover = organize && ctx.input(|i| !i.raw.hovered_files.is_empty());
                    let internal_hover = egui::DragAndDrop::payload::<DraggedPage>(ctx).is_some_and(|drag| drag.grid == grid_id);
                    if let Some(point) = pointer.filter(|p| area.contains(*p) && (file_hover || internal_hover)) {
                        let delta = if point.y < area.top()+22. { 12. } else if point.y > area.top()+height-22. { -12. } else { 0. };
                        if delta != 0. {
                            ui.scroll_with_delta_animation(egui::vec2(0.,delta), egui::style::ScrollAnimation::none());
                            ctx.request_repaint();
                        }
                    }
                    menu_style::popup(ctx, || egui::ScrollArea::vertical().id_salt(grid_id).max_height(height).min_scrolled_height(height)
                        .auto_shrink([false,false]).drag_to_scroll(false)
                        .show_rows(ui,row_height,rows,|ui,row_range| {
                            visible = row_range.start * cols..(row_range.end * cols).min(usize::from(count));
                            for row in row_range {
                                let (rect, _) = ui.allocate_exact_size(egui::vec2(grid_width - 16.,row_height),egui::Sense::hover());
                                for col in 0..cols {
                                    let n = row * cols + col;
                                    let Some(size) = sizes.get(n).copied() else { break; };
                                    let n = n as u16;
                                    let mut cell_rect = egui::Rect::from_min_size(rect.min + egui::vec2(offset + col as f32*cell,0.), egui::vec2(cell,row_height)).shrink(4.);
                                    if splitting {cell_rect.max.x -= 20.;}
                                    let response = ui.interact(cell_rect,grid_id.with(n),if organize { egui::Sense::click_and_drag() } else { egui::Sense::click() });
                                    let selected = if splitting {grid.focused == n} else {grid.selected.contains(&n)};
                                    response.widget_info(|| egui::WidgetInfo::selected(egui::WidgetType::SelectableLabel, ui.is_enabled(), selected, format!("{} {}", tr("Page", "第"), n + 1)));
                                    if selected || response.hovered() {
                                        ui.painter().rect(cell_rect,6,if selected { palette.selected } else { palette.rail_hover },
                                            egui::Stroke::new(1.0_f32,if selected { palette.selected_border } else { palette.rule }),egui::StrokeKind::Inside);
                                    }
                                    let paper_rect = egui::Rect::from_min_max(cell_rect.min + egui::vec2(15.,10.),cell_rect.max - egui::vec2(15.,27.));
                                    paint_page(ui,paper_rect,size,grid.thumbnails.get(&n).and_then(Option::as_ref),&palette);
                                    let (caption, skipped) = split.as_deref().map_or_else(|| ((n+1).to_string(), false), |settings| settings.caption(n));
                                    ui.painter().with_clip_rect(ui.clip_rect().intersect(cell_rect)).text(egui::pos2(cell_rect.center().x,cell_rect.bottom()-14.),egui::Align2::CENTER_CENTER,
                                        caption,egui::FontId::proportional(13.),
                                        if selected { palette.accent } else { palette.secondary_label });
                                    if let Some(settings) = split.as_deref_mut() {
                                        if skipped {
                                            let paper = egui::Rect::from_center_size(paper_rect.center(), fit(size, paper_rect.size()));
                                            ui.painter().rect_filled(paper,2,palette.rule.gamma_multiply(0.55));
                                        }
                                        if n+1 < count {settings.divider(ui,cell_rect,n,count,&palette);}
                                    } else if !organize {
                                        let check = egui::Rect::from_min_size(cell_rect.right_top() + egui::vec2(-23.,5.),egui::Vec2::splat(16.));
                                        ui.painter().rect(check,4,if selected {palette.primary} else {palette.paper},egui::Stroke::new(1.25, if selected { palette.primary } else { palette.secondary_label }),egui::StrokeKind::Inside);
                                        if selected {
                                            let center = check.center();
                                            ui.painter().line(vec![center + egui::vec2(-4.,0.), center + egui::vec2(-1.,3.), center + egui::vec2(4.,-3.)], egui::Stroke::new(1.6, egui::Color32::WHITE));
                                        }
                                    }
                                    if response.clicked() {
                                        if organize || splitting { grid.focused = n; grid.selected = [n].into_iter().collect(); }
                                        else { grid.pick(n,ctx.input(|i| i.modifiers.shift)); }
                                    }
                                    if organize && response.drag_started() {
                                        response.dnd_set_drag_payload(DraggedPage { grid: grid_id, page: n });
                                    }
                                    if organize && ui.is_enabled() {
                                        if let Some(pos) = pointer.filter(|p| cell_rect.expand(4.).contains(*p) && ui.clip_rect().contains(*p)) {
                                            let target = tile_gap(n,pos,cell_rect);
                                            drop_gap = Some(target);
                                            if file_hover || (internal_hover && response.dnd_hover_payload::<DraggedPage>().is_some()) {
                                                let x = if target == n { cell_rect.left() } else { cell_rect.right() };
                                                ui.painter().line_segment([egui::pos2(x,cell_rect.top()),egui::pos2(x,cell_rect.bottom())], egui::Stroke::new(2.0_f32,palette.accent));
                                            }
                                            if let Some(drag) = response.dnd_release_payload::<DraggedPage>().filter(|drag| drag.grid == grid_id) {
                                                if let Some(movement) = super::super::page_order::PageMove::from_gap(drag.page,target) {
                                                    op = Some(Operation::Move(movement));
                                                }
                                            }
                                        }
                                    }
                                    if organize {
                                        response.context_menu(|ui| {
                                            menu_style::rows(ui);
                                            if ui.add(menu_style::button(ui, tr("Insert before…","在此页前插入…"),toolbar_icon!("plus"))).clicked() { op = Some(Operation::Insert(n)); ui.close_menu(); }
                                            if ui.add(menu_style::button(ui, tr("Insert after…","在此页后插入…"),toolbar_icon!("plus"))).clicked() { op = Some(Operation::Insert(n+1)); ui.close_menu(); }
                                            if ui.add(menu_style::button(ui, tr("Rotate 90°","旋转 90°"),toolbar_icon!("rotate-cw"))).clicked() { op = Some(Operation::Rotate(n)); ui.close_menu(); }
                                            if ui.add_enabled(count > 1,menu_style::button(ui, tr("Delete page","删除此页"),toolbar_icon!("close"))).clicked() { grid.delete = Some(n); ui.close_menu(); }
                                        });
                                    } else if !show_side {
                                        response.context_menu(|ui| {
                                            menu_style::rows(ui);
                                            if ui.add(menu_style::button(ui, tr("Page preview", "页面预览"),toolbar_icon!("search"))).clicked() { grid.focused = n; grid.preview_modal = true; ui.close_menu(); }
                                        });
                                    }
                                }
                            }
                        }));
                    if organize && ui.is_enabled() && pointer.is_some_and(|p| area.contains(p)) {
                        let dropped = ctx.input_mut(|input| std::mem::take(&mut input.raw.dropped_files));
                        if !dropped.is_empty() { files_dropped = Some(dropped); }
                    }
                });
                if show_side {
                    ui.allocate_ui_with_layout(egui::vec2(preview_width,height),egui::Layout::top_down(egui::Align::Min),|ui| {
                        ui.set_width(preview_width);
                        workspace::form_label(ui, &format!("{} · {} / {}", tr("Page preview", "页面预览"), grid.focused + 1, count));
                        if let Some(size) = sizes.get(usize::from(grid.focused)).copied() {
                            preview_request = grid.paint_preview(ui, egui::vec2(preview_width,(height - 40.).max(45.)),size,&palette);
                        }
                    });
                }
            });
            if let Some(settings) = split.as_deref() {
                if settings.footer(ui, &footer, count) { op=Some(Operation::Split); }
            } else if organize {
                let mut status=format!("{} {} / {}",tr("Page","页码"),grid.focused+1,count);
                if dirty {status.push_str(tr(" · Unsaved changes"," · 有未保存的更改"));}
                footer.show(ui,&status,|ui|{
                    let (save,copy)=workspace::ToolFooter::save_buttons(ui,dirty,true);
                    if save { op=Some(Operation::Save); }
                    if copy { op=Some(Operation::SaveCopy); }
                });
            } else {
                let status=format!("{} {} / {} · {}",tr("Selected","已选"),grid.selected.len(),count,tr("Original unchanged","原文件保持不变"));
                if footer.export(ui,&status,Tool::Extract,!grid.selected.is_empty() && grid.range_error.is_none()) {
                    op=Some(Operation::Extract);
                }
            }
        });
        if grid.preview_modal {
            let modal = workspace::show_dialog(ctx, "page-workspace-preview", |ui| {
                workspace::dialog_heading(
                    ui,
                    &format!("{} · {}", tr("Page preview", "页面预览"), grid.focused + 1),
                );
                let screen = ctx.screen_rect();
                if let Some(size) = sizes.get(usize::from(grid.focused)).copied() {
                    preview_request = grid.paint_preview(
                        ui,
                        egui::vec2(
                            (screen.width() - 92.).clamp(170., 500.),
                            (screen.height() - 150.).clamp(150., 640.),
                        ),
                        size,
                        &palette,
                    );
                }
                workspace::dialog_footer(ui, |ui| {
                    workspace::dialog_button(ui, tr("Close", "关闭"), false, true).clicked()
                })
            });
            if modal.dismissed || modal.inner {
                grid.preview_modal = false;
            }
        }
        grid.queue(visible, preview_request);
        if let Some(page) = grid.delete {
            let mut open = true;
            if editing::confirm_delete_page(ctx, page, &mut open) {
                op = Some(Operation::Delete(page));
                grid.delete = None;
            } else if !open {
                grid.delete = None;
            }
        }
        if let Some(dropped) = files_dropped {
            let files: Vec<_> = dropped.into_iter().filter_map(|file| file.path).collect();
            if !files.is_empty()
                && files.iter().all(|p| {
                    crate::image_convert::supports(p)
                        || p.extension()
                            .is_some_and(|ext| ext.eq_ignore_ascii_case("pdf"))
                })
            {
                self.error = self
                    .prepare_insert(
                        ctx,
                        index,
                        drop_gap.unwrap_or((grid.focused + 1).min(count)),
                        files,
                    )
                    .err();
            } else {
                self.error = Some(
                    tr(
                        "Drop PDF, PNG or JPEG files.",
                        "请拖入 PDF、PNG 或 JPEG 文件。",
                    )
                    .into(),
                );
            }
        }
        if let Some(op) = op {
            let result = match op {
                Operation::Reset => {
                    self.reset_tool_settings();
                    return;
                }
                Operation::Manual => {
                    grid.manual = true;
                    grid.suspend();
                    Ok(())
                }
                Operation::Insert(gap) => {
                    self.choose_insert_at(index, gap);
                    Ok(())
                }
                Operation::Move(movement) => self
                    .apply_edit_at(ctx, index, pdf::Edit::MovePage(movement))
                    .map(|()| {
                        grid.focused = movement.to;
                    }),
                Operation::Delete(page) => self
                    .apply_edit_at(ctx, index, pdf::Edit::DeletePage(page))
                    .map(|()| {
                        grid.focused = page.min(self.documents[index].document.page_count() - 1);
                    }),
                Operation::Rotate(page) => {
                    self.apply_edit_at(ctx, index, pdf::Edit::RotateAt(page))
                }
                Operation::Undo => {
                    self.undo_edit_at(ctx, index);
                    self.organize_grid = grid;
                    return;
                }
                Operation::Save => self.save_tab(index),
                Operation::SaveCopy => {
                    let target = insert_pages::Target::new(index, &self.documents[index]);
                    self.choose_file(self.copy_dialog(index, "organized"), move |r, ctx, path| {
                        let i = target.resolve(r)?;
                        r.validate_copy_path(&path)?;
                        r.save_copy_for_tab(ctx, i, path)
                    });
                    Ok(())
                }
                Operation::Split => {
                    self.choose_tool_output();
                    Ok(())
                }
                Operation::Extract => {
                    let pages = pdfsee::pages::parse(&grid.range, usize::from(count));
                    pages.map(|pages| {
                        let target = insert_pages::Target::new(index, &self.documents[index]);
                        self.choose_file(
                            self.copy_dialog(index, "selected-pages"),
                            move |r, ctx, path| {
                                let i = target.resolve(r)?;
                                r.validate_copy_path(&path)?;
                                let open = &r.documents[i];
                                r.job = Some(batch_export::start_page_export(
                                    Arc::clone(r.engine.map_err(str::to_owned)?),
                                    open.document.export_snapshot()?,
                                    open.password.clone(),
                                    batch_export::PageExport {
                                        source: open.path.clone(),
                                        destination: path,
                                        pages,
                                        rotation: PdfPageRenderRotation::None,
                                    },
                                    ctx.clone(),
                                )?);
                                Ok(())
                            },
                        );
                    })
                }
            };
            self.error = result.err();
        }
        if splitting {
            self.split_grid = grid;
        } else if organize {
            self.organize_grid = grid;
        } else {
            self.extract_grid = grid;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mixed_selection_keeps_explicit_order_and_duplicates() {
        let mut grid = Grid::default();
        grid.range = "3,1,1".into();
        grid.parse_range(3);
        grid.pick(1, false);
        assert_eq!(pdfsee::pages::parse(&grid.range, 3).unwrap(), [2, 0, 0, 1]);
    }

    #[test]
    fn thumbnail_selection_exports_source_order_and_shift_range() {
        let mut grid = Grid::default();
        grid.pick(7, false);
        grid.pick(1, false);
        grid.pick(4, true);
        assert_eq!(grid.range, "2-5, 8");
        assert_eq!(
            pdfsee::pages::parse(&grid.range, 8).unwrap(),
            [1, 2, 3, 4, 7]
        );
        grid.pick(3, false);
        assert_eq!(grid.range, "2-3, 5, 8");
        grid.range = "9".into();
        grid.parse_range(8);
        assert!(grid.selected.is_empty() && grid.range_error.is_some());
        grid.range = "8-6, 2".into();
        grid.parse_range(8);
        assert_eq!(grid.selected.into_iter().collect::<Vec<_>>(), [1, 5, 6, 7]);
    }
}

#[cfg(test)]
mod interaction_tests {
    use super::*;
    use pdfium_render::prelude::{PdfPageObjectsCommon, PdfPagePaperSize, PdfPoints};

    fn fixture(engine: &Pdfium, path: &std::path::Path, widths: &[f32]) {
        let mut doc = engine.create_new_pdf().unwrap();
        for (i, width) in widths.iter().enumerate() {
            let font = doc.fonts_mut().helvetica();
            let mut page = doc
                .pages_mut()
                .create_page_at_end(PdfPagePaperSize::from_points(
                    PdfPoints::new(*width),
                    PdfPoints::new(800.),
                ))
                .unwrap();
            page.objects_mut()
                .create_text_object(
                    PdfPoints::new(30.),
                    PdfPoints::new(60.),
                    &format!("Page {}", i + 1),
                    font,
                    PdfPoints::new(24.),
                )
                .unwrap();
        }
        doc.save_to_file(path).unwrap();
    }

    #[test]
    #[ignore = "requires PDFium 7350"]
    fn cache_pressure_protects_visible_and_bookmarked_pages() {
        let engine = pdf::test_engine();
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("cache.pdf");
        fixture(engine, &path, &[500.; 12]);
        let ctx = test_context();
        let mut reader = Reader::new(Ok(engine), VecDeque::new(), None, &ctx);
        reader.open(&ctx, path, None);
        let open = &mut reader.documents[0];
        open.select_page(&ctx, 4);
        open.pending_bookmark = Some((11, 10..12));
        for page in [2, 3, 4, 5, 6, 7, 10, 11] {
            let image = egui::ColorImage::new([32, 32], egui::Color32::WHITE);
            open.adjacent_pages.insert(
                page,
                (
                    RenderSize::Full,
                    Some(CachedBitmap::Pixels(Arc::new(image))),
                ),
            );
        }
        open.trim_reader_cache(4..6, 4 * 32 * 32 * 4);
        assert!(open.has_bitmap(2) && open.has_bitmap(7));
        open.trim_reader_cache(4..6, 0);
        assert!(!open.has_bitmap(2) && !open.has_bitmap(7));
        for page in [3, 4, 5, 6, 10, 11] {
            assert!(open.has_bitmap(page));
        }
    }

    #[test]
    #[ignore = "requires PDFium 7350"]
    fn sidebar_tracks_scrollbar_before_mouse_release() {
        let engine = pdf::test_engine();
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("drag.pdf");
        fixture(engine, &path, &[500.; 40]);
        let ctx = test_context();
        let mut reader = Reader::new(Ok(engine), VecDeque::new(), None, &ctx);
        let mut frame = eframe::Frame::_new_kittest();
        let mut draw = |reader: &mut Reader<'_>, events| {
            let _ = ctx.run(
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
            );
        };
        draw(&mut reader, vec![]);
        reader.open(&ctx, path, None);
        let x = 1100. - reader.workspace_margin() as f32 - 3.;
        let pos = egui::pos2(x, 300.);
        for _ in 0..8 {
            draw(&mut reader, vec![egui::Event::PointerMoved(pos)]);
        }
        draw(
            &mut reader,
            vec![egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed: true,
                modifiers: Default::default(),
            }],
        );
        for y in [450., 630.] {
            draw(
                &mut reader,
                vec![egui::Event::PointerMoved(egui::pos2(x, y))],
            );
            draw(&mut reader, vec![]);
            draw(&mut reader, vec![]);
            let open = &reader.documents[0];
            let top = open.scroll_anchor.unwrap().0;
            assert!(top > 5, "scrollbar did not move: {top}");
            assert!(
                (top..=top + 1).contains(&usize::from(open.page)),
                "top {top}, active {}",
                open.page
            );
            assert_eq!(open.navigation.visible_selection(), Some(open.page));
        }
    }

    #[test]
    #[ignore = "requires PDFium 7350"]
    fn scroll_preview_upgrades_and_reuses_screen_texture() {
        let engine = pdf::test_engine();
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("scroll.pdf");
        fixture(engine, &path, &[500.; 18]);
        let ctx = test_context();
        let mut reader = Reader::new(Ok(engine), VecDeque::new(), None, &ctx);
        reader.open(&ctx, path, None);
        let open = &mut reader.documents[0];
        let stack = PageStack::new(
            &open.page_sizes,
            egui::vec2(950., 800.),
            open.zoom,
            open.orientation,
            PageLayout::Single,
        );
        open.select_page(&ctx, 14);
        open.nearby_pages = reader_render::cache_range(14..15);
        open.last_fast_scroll = ctx.input(|i| i.time);
        let start = std::time::Instant::now();
        let deadline = start + std::time::Duration::from_secs(10);
        for preview in [true, false] {
            if !preview {
                // Within the idle delay only the active page should sharpen.
                open.last_fast_scroll = ctx.input(|i| i.time) - 0.08;
            }
            open.request_render(&ctx, engine, &stack, 13..15).unwrap();
            while if preview {
                !open.has_bitmap(14) || !open.has_bitmap(13)
            } else {
                open.screen_pages[&14].texture.is_none()
            } {
                assert!(std::time::Instant::now() < deadline);
                assert!(open.poll_render(&ctx).is_none());
                std::thread::sleep(std::time::Duration::from_millis(2));
            }
            assert_eq!(open.texture.is_none(), preview);
            assert!(open.note_hits.contains_key(&(14, preview)));
            if preview {
                assert_eq!(open.adjacent_pages[&14].0, RenderSize::Compact);
            }
        }
        assert_eq!(open.adjacent_pages[&13].0, RenderSize::Compact);
        assert!(open.screen_pages[&13].texture.is_none());
        open.last_fast_scroll = f64::NEG_INFINITY;
        open.request_render(&ctx, engine, &stack, 13..15).unwrap();
        while open.screen_pages[&13].texture.is_none()
            || open.adjacent_pages[&13].0 != RenderSize::Full
        {
            assert!(std::time::Instant::now() < deadline);
            assert!(open.poll_render(&ctx).is_none());
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
        // A screen texture already covers page 13. Painting it should leave the
        // prefetched bitmap in RAM until it becomes the interaction surface.
        let screen_id = open.screen_pages[&13].texture.as_ref().unwrap().id();
        let output = ctx.run(egui::RawInput::default(), |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                open.paint_adjacent_page(ui, 13, ui.max_rect());
            });
        });
        assert!(output
            .shapes
            .iter()
            .any(|s| s.shape.texture_id() == screen_id));
        let Some(CachedBitmap::Pixels(image)) = &open.adjacent_pages[&13].1 else {
            panic!("unused full bitmap was uploaded");
        };
        let pixels = Arc::clone(image);
        open.select_page(&ctx, 13);
        assert!(Arc::ptr_eq(open.page_image.as_ref().unwrap(), &pixels));
        let texture = open.texture.as_ref().unwrap().id();
        let output = ctx.run(egui::RawInput::default(), |_| {});
        assert!(output.textures_delta.set.iter().any(|(id, delta)| {
            *id == texture && matches!(&delta.image, egui::ImageData::Color(image) if Arc::ptr_eq(image, &pixels))
        }));
        let id = open.screen_pages[&14].texture.as_ref().unwrap().id();
        for page in [15, 14] {
            open.select_page(&ctx, page);
            let visible = usize::from(page)..usize::from(page) + 1;
            open.request_render(&ctx, engine, &stack, visible).unwrap();
        }
        assert_eq!(open.screen_pages[&14].texture.as_ref().unwrap().id(), id);
    }

    #[test]
    #[ignore = "requires PDFium 7350"]
    fn custom_paper_survives_save_near_a4() {
        let engine = pdf::test_engine();
        let dir = tempfile::tempdir().unwrap();
        let png = dir.path().join("sample.png");
        image::RgbImage::new(32, 32).save(&png).unwrap();
        let mut doc = engine.create_new_pdf().unwrap();
        let width = 210.5 * 72.0 / 25.4;
        let height = 297.5 * 72.0 / 25.4;
        crate::image_convert::insert(
            &mut doc,
            0,
            &[png],
            crate::image_convert::InsertPaper::Fixed { width, height },
            || Ok(()),
            || {},
        )
        .unwrap();
        let output = dir.path().join("custom.pdf");
        doc.save_to_file(&output).unwrap();
        let saved = pdf::Document::open(engine, &output, None).unwrap();
        let (w, h) = saved.page_size(0).unwrap();
        assert!(
            (w - width).abs() < 0.01 && (h - height).abs() < 0.01,
            "saved {} × {} mm",
            w * 25.4 / 72.,
            h * 25.4 / 72.
        );
    }

    fn frame(
        reader: &mut Reader<'_>,
        ctx: &egui::Context,
        events: Vec<egui::Event>,
        modifiers: egui::Modifiers,
    ) -> egui::FullOutput {
        ctx.run(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(1100., 720.),
                )),
                events,
                modifiers,
                max_texture_side: Some(4096),
                ..Default::default()
            },
            |ctx| {
                reader.show_workspace_header(ctx, &Palette::new(ctx));
                if reader.workspace == Tool::Reader {
                    return;
                }
                egui::CentralPanel::default().show(ctx, |ui| {
                    if reader.workspace == Tool::Merge {
                        reader.show_merge_workspace(ui, ctx)
                    } else if matches!(reader.workspace, Tool::Watermark | Tool::Seal) {
                        reader.show_watermark_tool(ui, ctx);
                    } else if !matches!(
                        reader.workspace,
                        Tool::Extract | Tool::Organize | Tool::Split
                    ) {
                        reader.show_export_form(ui, ctx);
                    } else {
                        reader.show_page_workspace(ui, ctx)
                    }
                });
                reader.show_insert_pages(ctx);
            },
        )
    }

    // Glyph bounds depend on the platform font. Compare the painted buttons
    // for alignment, and separately ensure their text fits inside.
    fn assert_header_links(output: &egui::FullOutput, replace: egui::Rect) {
        let label = |name: &str| {
            output.shapes.iter().find_map(|s| match &s.shape {
                egui::Shape::Text(t) if t.galley.text() == name => Some(t.visual_bounding_rect()),
                _ => None,
            })
        };
        assert!(label(tr("Back to Reader", "返回阅读器")).is_none());
        let feedback = label(tr("Feedback", "反馈")).unwrap();
        assert!(replace.right() < feedback.left() - 21.);
        assert!((replace.center().y - feedback.center().y).abs() < 3.);
    }

    fn button_rect(output: &egui::FullOutput, label: &str, height: f32) -> egui::Rect {
        let text = output
            .shapes
            .iter()
            .rev()
            .find_map(|shape| match &shape.shape {
                egui::Shape::Text(t) if t.galley.text() == label => Some(t.visual_bounding_rect()),
                _ => None,
            })
            .unwrap_or_else(|| panic!("missing {label}"));
        let button = output
            .shapes
            .iter()
            .rev()
            .find_map(|shape| match &shape.shape {
                egui::Shape::Rect(r)
                    if r.rect.height() == height && r.rect.contains(text.center()) =>
                {
                    Some(r.rect)
                }
                _ => None,
            })
            .unwrap_or_else(|| panic!("missing {height} pt button for {label} at {text:?}"));
        assert!(
            button.contains_rect(text),
            "{label} {text:?} outside {button:?}"
        );
        button
    }

    fn click_clear(reader: &mut Reader<'_>, ctx: &egui::Context) {
        let none = egui::Modifiers::NONE;
        if reader.workspace == Tool::Merge {
            frame(reader, ctx, vec![], none);
            let output = frame(reader, ctx, vec![], none);
            let button = button_rect(&output, tr("Remove selected", "移除所选"), 28.);
            click(
                reader,
                ctx,
                button.right_center() - egui::vec2(14., 0.),
                none,
            );
            click_action(reader, ctx, tr("Remove all", "移除全部"));
        } else {
            frame(reader, ctx, vec![], none);
            frame(reader, ctx, vec![], none);
            let close = ctx
                .read_response(workspace::source_close_id())
                .expect("source close button");
            click(reader, ctx, close.rect.center(), none);
        }
    }

    fn click_action(reader: &mut Reader<'_>, ctx: &egui::Context, label: &str) {
        let none = egui::Modifiers::NONE;
        frame(reader, ctx, vec![], none);
        frame(reader, ctx, vec![], none);
        let output = frame(reader, ctx, vec![], none);
        let point = output
            .shapes
            .iter()
            .find_map(|s| match &s.shape {
                egui::Shape::Text(t) if t.galley.text() == label => {
                    Some(t.visual_bounding_rect().center())
                }
                _ => None,
            })
            .unwrap_or_else(|| panic!("missing toolbar action {label}"));
        click(reader, ctx, point, none);
    }

    #[test]
    #[ignore = "requires PDFium 7350"]
    fn sidebar_follows_tabs_and_restores_each_documents_work() {
        let engine = pdf::test_engine();
        let dir = tempfile::tempdir().unwrap();
        let a = dir.path().join("first.pdf");
        let b = dir.path().join("second.pdf");
        fixture(engine, &a, &[400., 410., 420.]);
        fixture(engine, &b, &[510., 520.]);
        let ctx = test_context();
        let mut r = Reader::new(Ok(engine), VecDeque::new(), None, &ctx);
        let draw = |r: &mut Reader<'_>| {
            frame(r, &ctx, vec![], egui::Modifiers::NONE);
        };
        r.open(&ctx, a.clone(), None);
        r.choose_workspace(Tool::Extract);
        draw(&mut r);
        r.extract_grid.range = "3,1".into();
        r.extract_grid.parse_range(3);
        r.choose_workspace(Tool::Split);
        draw(&mut r);
        let Some(PdfTool::Split(split)) = &mut r.pdf_tool else {
            panic!()
        };
        split.mode = split::Mode::Ranges;
        split.ranges = "1-2,3".into();
        split.plan = None;
        r.choose_workspace(Tool::Pages);
        r.batch_options.as_mut().unwrap().range = "2-3".into();
        r.choose_workspace(Tool::Reader);
        r.open(&ctx, b, None);
        for tool in [
            Tool::Extract,
            Tool::Split,
            Tool::Organize,
            Tool::Watermark,
            Tool::Seal,
            Tool::Compress,
            Tool::Pages,
            Tool::ImagePdf,
            Tool::LongImage,
            Tool::Word,
            Tool::Slides,
        ] {
            r.choose_workspace(tool);
            assert_eq!(r.source_index(), Some(1));
            assert_eq!(r.source_document().unwrap().document.page_count(), 2);
            if let Some(batch) = &r.batch_options {
                assert!(batch.range.is_empty());
            }
        }
        r.choose_workspace(Tool::Extract);
        draw(&mut r);
        assert!(r.extract_grid.range.is_empty());
        r.extract_grid.range = "2".into();
        r.extract_grid.parse_range(2);
        r.choose_workspace(Tool::Split);
        draw(&mut r);
        assert!(matches!(&r.pdf_tool, Some(PdfTool::Split(s)) if s.ranges.is_empty()));
        // Replacing a tool's PDF with an already open document restores its draft.
        r.open(&ctx, a, None);
        draw(&mut r);
        assert_eq!(r.source_index(), Some(0));
        assert!(
            matches!(&r.pdf_tool,Some(PdfTool::Split(s)) if s.ranges=="1-2,3" && s.build(3).unwrap().ends==[2,3])
        );
        r.choose_workspace(Tool::Pages);
        assert_eq!(r.batch_options.as_ref().unwrap().range, "2-3");
        r.choose_workspace(Tool::Extract);
        draw(&mut r);
        assert_eq!(r.extract_grid.range, "3,1");
        click_clear(&mut r, &ctx);
        assert!(r.source_index().is_none());
        assert_eq!(r.documents.len(), 2);
        r.choose_workspace(Tool::Reader);
        r.choose_workspace(Tool::Extract);
        draw(&mut r);
        assert!(r.source_index().is_none());
        r.activate(&ctx, Some(1));
        draw(&mut r);
        assert_eq!(r.extract_grid.range, "2");
        r.activate(&ctx, Some(0));
        draw(&mut r);
        assert!(r.source_index().is_none());
        assert!(r.extract_grid.range.is_empty());
        r.close_tab(&ctx, 0);
        assert!(r.source_index().is_none());
        r.use_current_pdf();
        draw(&mut r);
        assert_eq!(r.source_index(), Some(0));
        assert_eq!(r.extract_grid.range, "2");
    }

    #[test]
    #[ignore = "requires PDFium 7350"]
    fn cleared_tools_share_the_current_pdf_action() {
        let engine = pdf::test_engine();
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("current.pdf");
        fixture(engine, &path, &[410.]);
        let ctx = test_context();
        workspace::install_styles(&ctx);
        let mut reader = Reader::new(Ok(engine), VecDeque::new(), None, &ctx);
        reader.open(&ctx, path, None);
        let none = egui::Modifiers::NONE;
        let mut expected = None;
        for tool in [
            Tool::Merge,
            Tool::Split,
            Tool::Extract,
            Tool::Organize,
            Tool::Watermark,
            Tool::Seal,
            Tool::Compress,
            Tool::Pages,
            Tool::LongImage,
            Tool::ImagePdf,
            Tool::Slides,
            Tool::Word,
        ] {
            reader.choose_workspace(tool);
            let title_bounds = |output: &egui::FullOutput| {
                output
                    .shapes
                    .iter()
                    .find_map(|s| match &s.shape {
                        egui::Shape::Text(t) if t.galley.text() == tool.label() => {
                            Some(t.visual_bounding_rect())
                        }
                        _ => None,
                    })
                    .expect("workspace title")
            };
            let output = frame(&mut reader, &ctx, vec![], none);
            let before = title_bounds(&output);
            if matches!(tool, Tool::Watermark | Tool::Seal) {
                let replace = button_rect(&output, tr("Replace PDF…", "更换 PDF…"), 26.);
                assert_header_links(&output, replace);
            }
            click_clear(&mut reader, &ctx);
            let cleared = frame(&mut reader, &ctx, vec![], none);
            assert_eq!(title_bounds(&cleared), before, "{}", tool.label());
            assert_eq!(reader.active, Some(0));
            assert_eq!(reader.documents.len(), 1);
            reader.choose_workspace(tool);
            reader.choose_workspace(Tool::Reader);
            reader.choose_workspace(tool);
            reader.choose_workspace(tool);
            assert_eq!(reader.workspace_margin(), 6);
            frame(&mut reader, &ctx, vec![], none);
            let output = frame(&mut reader, &ctx, vec![], none);
            let labels: Vec<_> = output
                .shapes
                .iter()
                .filter_map(|s| match &s.shape {
                    egui::Shape::Text(t)
                        if t.galley.text() == tr("Use Current PDF", "使用正在阅读的 PDF") =>
                    {
                        Some(t.visual_bounding_rect())
                    }
                    _ => None,
                })
                .collect();
            assert_eq!(labels.len(), 1, "{}", tool.label());
            assert_eq!(
                labels[0],
                *expected.get_or_insert(labels[0]),
                "{}",
                tool.label()
            );
            click(&mut reader, &ctx, labels[0].center(), none);
            if tool == Tool::Merge {
                assert!(
                    matches!(&reader.pdf_tool, Some(PdfTool::Merge { paths, .. }) if paths.len() == 1)
                );
            } else {
                assert_eq!(reader.source_index(), Some(0), "{}", tool.label());
            }
            reader.choose_workspace(Tool::Reader);
            reader.choose_workspace(tool);
            if tool != Tool::Merge {
                assert_eq!(reader.source_index(), Some(0));
            }
            assert_eq!(reader.documents.len(), 1);
        }
    }

    #[test]
    #[ignore = "requires PDFium 7350"]
    fn reset_is_inactive_at_defaults_and_keeps_the_source_and_other_drafts() {
        use crate::compress_pdf::Level;
        let engine = pdf::test_engine();
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("current.pdf");
        fixture(engine, &path, &[410., 520.]);
        let ctx = test_context();
        workspace::install_styles(&ctx);
        let mut reader = Reader::new(Ok(engine), VecDeque::new(), None, &ctx);
        reader.open(&ctx, path, None);
        reader.choose_workspace(Tool::Pages);
        let export = reader.batch_options.as_mut().unwrap();
        export.custom_range = true;
        export.range = "2".into();
        reader.choose_workspace(Tool::Compress);
        let reset = tr("Reset", "重置");
        reader.error = Some("unchanged".into());
        click_action(&mut reader, &ctx, reset);
        assert_eq!(reader.error.as_deref(), Some("unchanged"));
        reader.pdf_tool = Some(PdfTool::Compress(Level::Small));
        click_action(&mut reader, &ctx, reset);
        assert!(matches!(
            reader.pdf_tool,
            Some(PdfTool::Compress(Level::Balanced))
        ));
        assert!(reader.error.is_none());
        assert_eq!(reader.source_index(), Some(0));
        reader.choose_workspace(Tool::Pages);
        assert_eq!(reader.batch_options.as_ref().unwrap().range, "2");
        click_action(&mut reader, &ctx, reset);
        let export = reader.batch_options.as_ref().unwrap();
        assert!(!export.custom_range && export.range.is_empty());
        assert_eq!(reader.source_index(), Some(0));
    }

    #[test]
    #[ignore = "requires PDFium 7350"]
    fn clear_is_local_to_the_tool_tab_and_session() {
        let engine = pdf::test_engine();
        let dir = tempfile::tempdir().unwrap();
        let a = dir.path().join("first.pdf");
        let b = dir.path().join("second.pdf");
        fixture(engine, &a, &[400.]);
        fixture(engine, &b, &[510., 520.]);
        let ctx = test_context();
        let mut reader = Reader::new(Ok(engine), VecDeque::new(), None, &ctx);
        reader.open(&ctx, a.clone(), None);
        for tool in [Tool::Compress, Tool::Merge] {
            reader.choose_workspace(tool);
            reader.clear_workspace();
            reader.choose_workspace(Tool::Reader);
        }
        reader.choose_workspace(Tool::Split);
        assert_eq!(reader.source_index(), Some(0));
        reader.choose_workspace(Tool::Reader);
        reader.open(&ctx, b, None);
        reader.choose_workspace(Tool::Compress);
        assert_eq!(reader.source_index(), Some(1));
        reader.choose_workspace(Tool::Merge);
        let second = reader.active_document().unwrap().path.clone();
        assert!(matches!(&reader.pdf_tool, Some(PdfTool::Merge {paths, ..}) if paths == &[second]));
        reader.clear_workspace();
        reader.choose_workspace(Tool::Reader);
        reader.activate(&ctx, Some(0));
        reader.choose_workspace(Tool::Merge);
        assert!(matches!(&reader.pdf_tool, Some(PdfTool::Merge {paths, ..}) if paths.is_empty()));
        reader.choose_workspace(Tool::Compress);
        assert!(reader.source_index().is_none());
        drop(reader);

        let mut fresh = Reader::new(Ok(engine), VecDeque::new(), None, &ctx);
        fresh.open(&ctx, a, None);
        fresh.choose_workspace(Tool::Compress);
        assert_eq!(fresh.source_index(), Some(0));
        fresh.choose_workspace(Tool::Merge);
        assert!(matches!(&fresh.pdf_tool, Some(PdfTool::Merge {paths, ..}) if paths.len() == 1));
    }

    #[test]
    #[ignore = "requires PDFium 7350"]
    fn compression_can_reuse_the_reader_tab_after_clear_or_tab_change() {
        let engine = pdf::test_engine();
        let dir = tempfile::tempdir().unwrap();
        let first = dir.path().join("first.pdf");
        let second = dir.path().join("second.pdf");
        fixture(engine, &first, &[400.]);
        fixture(engine, &second, &[510., 520.]);
        let original = std::fs::read(&second).unwrap();
        let ctx = test_context();
        let mut reader = Reader::new(Ok(engine), VecDeque::new(), None, &ctx);
        let use_current = |reader: &mut Reader<'_>| {
            let none = egui::Modifiers::NONE;
            let output = frame(reader, &ctx, vec![], none);
            let point = output.shapes.iter().find_map(|shape| match &shape.shape {
                egui::Shape::Text(t)
                    if t.galley.text() == tr("Use Current PDF", "使用正在阅读的 PDF") =>
                {
                    Some(t.visual_bounding_rect().center())
                }
                _ => None,
            });
            if reader.active_document().is_some() && reader.source_document().is_none() {
                click(reader, &ctx, point.expect("current PDF button"), none);
            } else {
                assert!(point.is_none());
            }
        };
        reader.choose_workspace(Tool::Compress);
        use_current(&mut reader);
        assert!(reader.source_document().is_none());
        reader.choose_workspace(Tool::Reader);
        reader.open(&ctx, first, None);
        reader.choose_workspace(Tool::Compress);
        use_current(&mut reader);
        assert_eq!(reader.source_index(), Some(0));
        reader.choose_workspace(Tool::Reader);
        reader.open(&ctx, second.clone(), None);
        reader.choose_workspace(Tool::Compress);
        assert_eq!(reader.source_index(), Some(1));
        reader.pdf_tool = Some(PdfTool::Compress(crate::compress_pdf::Level::Small));
        use_current(&mut reader);
        assert_eq!(reader.source_index(), Some(1));
        assert!(matches!(
            reader.pdf_tool,
            Some(PdfTool::Compress(crate::compress_pdf::Level::Small))
        ));
        reader.choose_workspace(Tool::Reader);
        reader.activate(&ctx, Some(0));
        reader.choose_workspace(Tool::Compress);
        assert!(matches!(
            reader.pdf_tool,
            Some(PdfTool::Compress(crate::compress_pdf::Level::Balanced))
        ));
        reader.activate(&ctx, Some(1));
        assert!(matches!(
            reader.pdf_tool,
            Some(PdfTool::Compress(crate::compress_pdf::Level::Small))
        ));
        click_clear(&mut reader, &ctx);
        assert!(reader.source_document().is_none());
        use_current(&mut reader);
        assert_eq!(reader.source_document().unwrap().document.page_count(), 2);
        assert_eq!(reader.documents.len(), 2);
        assert_eq!(original, std::fs::read(second).unwrap());
    }

    #[test]
    #[ignore = "requires PDFium 7350"]
    fn merge_seeds_once_and_keeps_an_explicitly_empty_list() {
        let engine = pdf::test_engine();
        let dir = tempfile::tempdir().unwrap();
        let a = dir.path().join("a.pdf");
        let b = dir.path().join("b.pdf");
        fixture(engine, &a, &[400.]);
        fixture(engine, &b, &[500., 510.]);
        let ctx = test_context();
        let mut r = Reader::new(Ok(engine), VecDeque::new(), None, &ctx);
        r.open(&ctx, a, None);
        let a = r.active_document().unwrap().path.clone();
        r.choose_workspace(Tool::Merge);
        let paths = |r: &Reader<'_>| match &r.pdf_tool {
            Some(PdfTool::Merge { paths, .. }) => paths.clone(),
            _ => panic!(),
        };
        assert_eq!(paths(&r), [a.clone()]);
        r.choose_workspace(Tool::Reader);
        r.open(&ctx, b, None);
        let b = r.active_document().unwrap().path.clone();
        r.choose_workspace(Tool::Merge);
        assert_eq!(paths(&r), [a.clone()]);
        let none = egui::Modifiers::NONE;
        let output = frame(&mut r, &ctx, vec![], none);
        let button = output
            .shapes
            .iter()
            .find_map(|s| match &s.shape {
                egui::Shape::Text(t)
                    if t.galley.text() == tr("Use Current PDF", "使用正在阅读的 PDF") =>
                {
                    Some(t.visual_bounding_rect().center())
                }
                _ => None,
            })
            .unwrap();
        click(&mut r, &ctx, button, none);
        r.add_current_to_merge();
        assert_eq!(paths(&r), [a.clone(), b.clone()]);
        r.choose_workspace(Tool::Reader);
        r.choose_workspace(Tool::Merge);
        assert_eq!(paths(&r), [a, b.clone()]);
        click_action(&mut r, &ctx, tr("Remove selected", "移除所选"));
        assert_eq!(paths(&r), [b.clone()]);
        click_clear(&mut r, &ctx);
        assert!(paths(&r).is_empty());
        r.choose_workspace(Tool::Reader);
        assert_eq!(r.documents.len(), 2);
        r.choose_workspace(Tool::Merge);
        assert!(paths(&r).is_empty());
        r.add_current_to_merge();
        assert_eq!(paths(&r), [b]);
    }

    #[test]
    #[ignore = "requires PDFium 7350"]
    fn merge_drag_and_manual_split_round_trip() {
        let engine = pdf::test_engine();
        let dir = tempfile::tempdir().unwrap();
        let a = dir.path().join("a.pdf");
        let b = dir.path().join("b.pdf");
        fixture(engine, &a, &[400., 500.]);
        fixture(engine, &b, &[600., 700., 710.]);
        let original = std::fs::read(&a).unwrap();
        let ctx = test_context();
        let mut reader = Reader::new(Ok(engine), VecDeque::new(), None, &ctx);
        reader.choose_workspace(Tool::Merge);
        let Some(PdfTool::Merge { paths, .. }) = &mut reader.pdf_tool else {
            panic!()
        };
        paths.extend([a.clone(), b.clone()]);
        let none = egui::Modifiers::NONE;
        for _ in 0..2 {
            frame(&mut reader, &ctx, vec![], none);
        }
        let from = reader.merge_grid.tiles[0].center();
        let to = reader.merge_grid.tiles[1].right_center() - egui::vec2(20., 0.);
        frame(
            &mut reader,
            &ctx,
            vec![egui::Event::PointerMoved(from), pointer(from, true, none)],
            none,
        );
        for p in [from + egui::vec2(15., 0.), to] {
            frame(&mut reader, &ctx, vec![egui::Event::PointerMoved(p)], none);
        }
        frame(&mut reader, &ctx, vec![pointer(to, false, none)], none);
        let tool = reader.pdf_tool.take().unwrap();
        assert!(matches!(&tool,PdfTool::Merge{paths,..} if paths==&[b.clone(),a.clone()]));
        let merged = dir.path().join("merged.pdf");
        reader
            .write_pdf_tool_output(&ctx, &tool, merged.clone())
            .unwrap();
        reader.job.take().unwrap().wait().unwrap();
        reader.pdf_tool = Some(tool);
        click_action(&mut reader, &ctx, tr("Reset", "重置"));
        assert!(
            matches!(&reader.pdf_tool,Some(PdfTool::Merge{paths,..}) if paths==&[a.clone(),b.clone()])
        );
        reader.choose_workspace(Tool::Reader);
        reader.open(&ctx, merged, None);
        reader.choose_workspace(Tool::Split);
        for _ in 0..2 {
            frame(&mut reader, &ctx, vec![], none);
        }
        let id = reader.split_grid.widget_id.unwrap();
        for n in [0u16, 2, 2, 3] {
            let point =
                ctx.read_response(id.with(n)).unwrap().rect.right_center() + egui::vec2(14., 0.);
            click(&mut reader, &ctx, point, none);
        }
        let tool = reader.pdf_tool.take().unwrap();
        let PdfTool::Split(settings) = &tool else {
            panic!()
        };
        assert_eq!(settings.build(5).unwrap().ends, [1, 4, 5]);
        reader
            .write_pdf_tool_output(&ctx, &tool, dir.path().to_owned())
            .unwrap();
        reader.job.take().unwrap().wait().unwrap();
        for (part, widths) in [
            (1, vec![600.]),
            (2, vec![700., 710., 400.]),
            (3, vec![500.]),
        ] {
            let path = dir.path().join(format!("merged-parts/part-{part:02}.pdf"));
            let doc = pdf::Document::open(engine, &path, None).unwrap();
            let actual: Vec<_> = (0..doc.page_count())
                .map(|i| doc.page_size(i).unwrap().0)
                .collect();
            assert_eq!(actual, widths);
        }
        assert_eq!(original, std::fs::read(a).unwrap());
        reader.pdf_tool = Some(tool);
        click_action(&mut reader, &ctx, tr("Reset", "重置"));
        assert_eq!(reader.source_index(), reader.active);
        assert!(
            matches!(&reader.pdf_tool, Some(PdfTool::Split(settings)) if settings.cuts.is_empty())
        );
    }

    #[test]
    #[ignore = "requires PDFium 7350"]
    fn range_split_exports_only_listed_pages() {
        let engine = pdf::test_engine();
        let dir = tempfile::tempdir().unwrap();
        let input = dir.path().join("ranges.pdf");
        fixture(engine, &input, &[410., 420., 430., 440., 450.]);
        let original = std::fs::read(&input).unwrap();
        let ctx = test_context();
        let mut reader = Reader::new(Ok(engine), VecDeque::new(), None, &ctx);
        reader.open(&ctx, input.clone(), None);
        reader.choose_workspace(Tool::Split);
        frame(&mut reader, &ctx, vec![], egui::Modifiers::NONE);
        let Some(PdfTool::Split(settings)) = &mut reader.pdf_tool else {
            panic!()
        };
        settings.mode = split::Mode::Ranges;
        settings.ranges = "1-2,5-5".into();
        settings.plan = None;
        frame(&mut reader, &ctx, vec![], egui::Modifiers::NONE);
        let tool = reader.pdf_tool.take().unwrap();
        reader
            .write_pdf_tool_output(&ctx, &tool, dir.path().to_owned())
            .unwrap();
        reader.job.take().unwrap().wait().unwrap();
        let parts = dir.path().join("ranges-parts");
        assert_eq!(std::fs::read_dir(&parts).unwrap().count(), 2);
        for (part, widths) in [(1, vec![410., 420.]), (2, vec![450.])] {
            let path = parts.join(format!("part-{part:02}.pdf"));
            let doc = pdf::Document::open(engine, &path, None).unwrap();
            let actual: Vec<_> = (0..doc.page_count())
                .map(|i| doc.page_size(i).unwrap().0)
                .collect();
            assert_eq!(actual, widths);
        }
        assert_eq!(original, std::fs::read(input).unwrap());
    }

    #[test]
    fn copy_toast_delays_then_shows_progress_commit_and_success() {
        use std::time::{Duration, Instant};
        let ctx = test_context();
        let mut reader = Reader::new(Err("test"), VecDeque::new(), None, &ctx);
        let (step, wait) = std::sync::mpsc::channel();
        let (ready, ack) = std::sync::mpsc::channel();
        let timeout = Duration::from_secs(5);
        let mut job = crate::background::Job::start(
            "Sealing",
            Some("test.pdf".into()),
            Some(2001),
            ctx.clone(),
            move |progress| {
                progress.set_completed(1000);
                ready.send(()).unwrap();
                wait.recv_timeout(timeout).unwrap();
                progress.set_completed(2001);
                progress.start_commit()?;
                ready.send(()).unwrap();
                wait.recv_timeout(timeout).unwrap();
                Ok(())
            },
        )
        .unwrap();
        ack.recv_timeout(timeout).unwrap();
        job.toast_since = Some(Instant::now());
        reader.job = Some(job);
        let draw = |reader: &mut Reader| {
            ctx.run(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(640., 480.),
                    )),
                    ..Default::default()
                },
                |ctx| {
                    reader.show_background_job(ctx);
                    reader.show_success_notice(ctx);
                },
            )
        };
        let has_label = |output: &egui::FullOutput, label: &str| {
            output.shapes.iter().any(|s| {
                matches!(&s.shape,
            egui::Shape::Text(t) if t.galley.text() == label)
            })
        };
        let status = "Sealing  1000 / 2001";
        assert!(!has_label(&draw(&mut reader), status));
        reader.job.as_mut().unwrap().toast_since = Some(Instant::now() - Duration::from_secs(1));
        draw(&mut reader);
        let output = draw(&mut reader);
        assert!(has_label(&output, status));
        assert!(output
            .shapes
            .iter()
            .any(|s| matches!(&s.shape, egui::Shape::Rect(r)
            if r.corner_radius == egui::CornerRadius::same(12)
                && r.rect.center().distance(egui::pos2(320.,240.)) < 2.)));
        step.send(()).unwrap();
        ack.recv_timeout(timeout).unwrap();
        assert!(has_label(
            &draw(&mut reader),
            tr("Saving copy…", "正在保存副本…")
        ));
        step.send(()).unwrap();
        let start = Instant::now();
        while reader.job.is_some() {
            draw(&mut reader);
            assert!(start.elapsed() < timeout);
        }
        assert!(has_label(
            &draw(&mut reader),
            tr("Copy saved", "已保存副本")
        ));
    }

    #[test]
    #[ignore = "requires PDFium 7350"]
    fn saving_seal_copy_keeps_the_tool_ready_for_another_export() {
        let engine = pdf::test_engine();
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("source.pdf");
        fixture(engine, &path, &[410., 420.]);
        let original = std::fs::read(&path).unwrap();
        let image = dir.path().join("seal.png");
        image::RgbaImage::from_pixel(80, 80, image::Rgba([200, 20, 20, 255]))
            .save(&image)
            .unwrap();
        let ctx = test_context();
        let mut reader = Reader::new(Ok(engine), VecDeque::new(), None, &ctx);
        reader.open(&ctx, path.clone(), None);
        reader.choose_workspace(Tool::Seal);
        reader.watermark.as_mut().unwrap().load_picture(&image);
        for name in ["first.pdf", "second.pdf"] {
            let output = dir.path().join(name);
            reader.save_watermark_copy(&ctx, 0, output.clone()).unwrap();
            let mut job = reader.job.take().unwrap();
            assert!(job.toast_since.is_some());
            job.wait().unwrap();
            assert_eq!(job.completed(), 2);
            assert!(reader.workspace == Tool::Seal);
            assert!(reader.watermark.is_some());
            assert_eq!(reader.active, Some(0));
            assert_eq!(
                pdf::Document::open(engine, &output, None)
                    .unwrap()
                    .page_count(),
                2
            );
        }
        assert_eq!(std::fs::read(path).unwrap(), original);
    }

    #[test]
    #[ignore = "requires PDFium 7350"]
    fn bookmark_waits_for_visible_pages_and_latest_click_wins() {
        let engine = pdf::test_engine();
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("jump.pdf");
        fixture(engine, &path, &[500.; 8]);
        let ctx = test_context();
        let mut reader = Reader::new(Ok(engine), VecDeque::new(), None, &ctx);
        reader.open(&ctx, path, None);
        let open = &mut reader.documents[0];
        let original = open.texture.as_ref().unwrap().id();
        let height = 360.;
        let stack = PageStack::new(
            &open.page_sizes,
            egui::vec2(800., height),
            open.zoom,
            open.orientation,
            PageLayout::Two,
        );
        let current = stack.visible(0., height);
        open.nearby_pages = current.clone();
        for target in [4, 7] {
            open.pending_bookmark = Some((target, 0..0));
            open.prepare_bookmark(&ctx, &stack, height);
            assert_eq!(open.page, 0);
            assert_eq!(open.texture.as_ref().unwrap().id(), original);
            open.request_render(&ctx, engine, &stack, current.clone())
                .unwrap();
        }
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while open.pending_bookmark.is_some() {
            assert!(std::time::Instant::now() < deadline);
            assert!(open.poll_render(&ctx).is_none());
            open.prepare_bookmark(&ctx, &stack, height);
            if open.pending_bookmark.is_some() {
                assert_eq!(open.texture.as_ref().unwrap().id(), original);
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
        }
        assert_eq!(open.page, 7);
        assert!(open.scroll_to_page);
        assert!(open.has_bitmap(6) && open.has_bitmap(7));
    }

    #[test]
    #[ignore = "requires PDFium 7350"]
    fn bookmark_split_uses_real_outline_and_named_parts() {
        let engine = pdf::test_engine();
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("book.pdf");
        fixture(engine, &path, &[410., 420., 430., 440., 450.]);
        let mut doc = lopdf::Document::load(&path).unwrap();
        let pages = doc.get_pages();
        let entry =
            |title: &str, page| lopdf::Bookmark::new(title.into(), [0.; 3], 0, pages[&page]);
        let root = doc.add_bookmark(entry("A:B", 2), None);
        doc.add_bookmark(entry("Nested", 3), Some(root));
        doc.add_bookmark(entry("A:B", 4), None);
        let outline = doc.build_outline().unwrap();
        doc.catalog_mut().unwrap().set("Outlines", outline);
        doc.save(&path).unwrap();
        let ctx = test_context();
        let mut reader = Reader::new(Ok(engine), VecDeque::new(), None, &ctx);
        reader.open(&ctx, path, None);
        reader.choose_workspace(Tool::Split);
        let Some(PdfTool::Split(settings)) = &mut reader.pdf_tool else {
            panic!()
        };
        settings.mode = split::Mode::Bookmarks;
        frame(&mut reader, &ctx, vec![], egui::Modifiers::NONE);
        let tool = reader.pdf_tool.take().unwrap();
        reader
            .write_pdf_tool_output(&ctx, &tool, dir.path().to_owned())
            .unwrap();
        reader.job.take().unwrap().wait().unwrap();
        let parts = dir.path().join("book-parts");
        assert_eq!(std::fs::read_dir(&parts).unwrap().count(), 3);
        for (name, num) in [("02-A_B.pdf", 2), ("03-A_B.pdf", 4)] {
            let doc = pdf::Document::open(engine, &parts.join(name), None).unwrap();
            assert_eq!(doc.page_count(), 2);
            assert!(doc.page_text(0).unwrap().contains(&format!("Page {num}")));
        }
    }

    #[test]
    #[ignore = "requires PDFium 7350"]
    fn drag_tab_moves_edits_and_page_without_saving() {
        let engine = pdf::test_engine();
        let dir = tempfile::tempdir().unwrap();
        let ctx = test_context();
        ctx.set_embed_viewports(false);
        let mut reader = Reader::new(Ok(engine), VecDeque::new(), None, &ctx);
        for name in ["first.pdf", "second.pdf"] {
            let path = dir.path().join(name);
            fixture(engine, &path, &[410., 420.]);
            reader.open(&ctx, path, None);
        }
        reader.change_page(&ctx, 1);
        reader.apply_edit(&ctx, pdf::Edit::RotatePage).unwrap();
        let draw = |reader: &mut Reader, events| {
            ctx.run(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(900., 500.),
                    )),
                    events,
                    ..Default::default()
                },
                |ctx| reader.show_tabs(ctx),
            )
        };
        let frame = draw(&mut reader, vec![]);
        let start = frame
            .shapes
            .iter()
            .find_map(|s| match &s.shape {
                egui::Shape::Text(t) if t.galley.text() == "second.pdf" => {
                    Some(t.visual_bounding_rect().center())
                }
                _ => None,
            })
            .unwrap();
        let event = |pos, pressed| egui::Event::PointerButton {
            pos,
            pressed,
            button: egui::PointerButton::Primary,
            modifiers: egui::Modifiers::NONE,
        };
        let end = start + egui::vec2(50., 132.);
        draw(
            &mut reader,
            vec![egui::Event::PointerMoved(start), event(start, true)],
        );
        draw(&mut reader, vec![egui::Event::PointerMoved(end)]);
        draw(&mut reader, vec![event(end, false)]);
        let (mut child, _) = reader.take_detached(&ctx, None).unwrap();
        assert_eq!(reader.documents.len(), 1);
        assert_eq!(reader.active, Some(0));
        assert_eq!(child.documents[0].page, 1);
        assert!(child.documents[0].dirty());
        assert!(!child.documents[0].undo.is_empty());
        reader.documents.push(child.documents.pop().unwrap());
        draw(&mut reader, vec![]);
        draw(
            &mut reader,
            vec![
                egui::Event::PointerMoved(start),
                event(start, true),
                egui::Event::PointerMoved(end),
                event(end, false),
            ],
        );
        let (child, _) = reader.take_detached(&ctx, None).unwrap();
        assert_eq!(
            pdf::Document::open(engine, &child.documents[0].path, None)
                .unwrap()
                .page_size(1)
                .unwrap()
                .0,
            420.
        );
    }

    fn test_context() -> egui::Context {
        let ctx = egui::Context::default();
        crate::localization::install_fonts(&ctx);
        let _ = ctx.run(
            egui::RawInput {
                max_texture_side: Some(4096),
                ..Default::default()
            },
            |_| {},
        );
        ctx
    }

    #[test]
    #[ignore = "requires PDFium 7350"]
    fn export_actions_follow_the_form_and_align_with_the_file_picker() {
        let engine = pdf::test_engine();
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("form.pdf");
        fixture(engine, &path, &[410.]);
        let ctx = test_context();
        workspace::install_styles(&ctx);
        let mut reader = Reader::new(Ok(engine), VecDeque::new(), None, &ctx);
        reader.open(&ctx, path, None);
        for tool in [
            Tool::Compress,
            Tool::Pages,
            Tool::LongImage,
            Tool::ImagePdf,
            Tool::Slides,
            Tool::Word,
            Tool::Office,
            Tool::Images,
            Tool::Organize,
        ] {
            reader.choose_workspace(tool);
            for size in [egui::vec2(380., 800.), egui::vec2(800., 900.)] {
                for loaded in [true, false] {
                    if !loaded {
                        reader.clear_workspace();
                    } else if tool == Tool::Office {
                        reader.office_source = Some(dir.path().join("document.docx"));
                    } else if let Some(PdfTool::Images { inputs, .. }) = &mut reader.pdf_tool {
                        inputs.push(dir.path().join("image.png"));
                    } else {
                        reader.use_current_pdf();
                    }
                    if tool == Tool::Organize {
                        reader.organize_grid.manual = true;
                    }
                    let p = Palette::new(&ctx);
                    let frame = ctx.run(
                        egui::RawInput {
                            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
                            ..Default::default()
                        },
                        |ctx| {
                            egui::CentralPanel::default()
                                .frame(p.frame(p.paper, 6, 6))
                                .show(ctx, |ui| reader.show_export_form(ui, ctx));
                        },
                    );
                    let label = frame
                        .shapes
                        .iter()
                        .find_map(|s| match &s.shape {
                            egui::Shape::Text(t) if t.galley.text() == tool.export_action() => {
                                Some(t.visual_bounding_rect().center())
                            }
                            _ => None,
                        })
                        .expect("visible export action");
                    let button = frame
                        .shapes
                        .iter()
                        .find_map(|s| match &s.shape {
                            egui::Shape::Rect(r)
                                if r.rect.contains(label) && r.rect.height() == 34. =>
                            {
                                Some(r)
                            }
                            _ => None,
                        })
                        .expect("standard primary button");
                    let picker = frame
                        .shapes
                        .iter()
                        .find_map(|s| match &s.shape {
                            egui::Shape::Rect(r) if r.rect.height() == 90. => Some(r.rect),
                            _ => None,
                        })
                        .expect("file picker");
                    assert_eq!(button.rect.left(), picker.left());
                    assert!(button.rect.top() > picker.bottom());
                    assert!(button.rect.bottom() < size.y - 40.);
                    assert_eq!(button.fill == p.primary, loaded, "{}", tool.label());
                }
            }
        }
    }

    #[test]
    fn empty_page_tools_align_with_compress_form() {
        let ctx = test_context();
        let mut reader = Reader::new(Err("unused"), VecDeque::new(), None, &ctx);
        for width in [480., 826.] {
            let mut bounds = |tool| {
                reader.choose_workspace(tool);
                let output = ctx.run(
                    egui::RawInput {
                        screen_rect: Some(egui::Rect::from_min_size(
                            egui::Pos2::ZERO,
                            egui::vec2(width, 720.),
                        )),
                        ..Default::default()
                    },
                    |ctx| {
                        egui::CentralPanel::default().show(ctx, |ui| {
                            if tool == Tool::Compress {
                                reader.show_export_form(ui, ctx);
                            } else {
                                reader.show_page_workspace(ui, ctx);
                            }
                        });
                    },
                );
                output
                    .shapes
                    .iter()
                    .find_map(|shape| match &shape.shape {
                        egui::Shape::Rect(r) if r.rect.height() == 90. => Some(r.rect),
                        _ => None,
                    })
                    .expect("file drop area")
            };
            let split = bounds(Tool::Compress);
            assert_eq!(bounds(Tool::Split), split);
            assert_eq!(bounds(Tool::Extract), split);
            assert_eq!(bounds(Tool::Organize), split);
        }
    }

    #[test]
    #[ignore = "requires PDFium 7350"]
    fn page_tools_follow_theme_and_keep_actions_visible() {
        let engine = pdf::test_engine();
        let dir = tempfile::tempdir().unwrap();
        let input = dir
            .path()
            .join(format!("{}.pdf", "long-file-name-".repeat(10)));
        fixture(engine, &input, &[410., 520., 630.]);
        let png = dir.path().join("sample.png");
        image::RgbImage::new(50, 80).save(&png).unwrap();
        for theme in [egui::Theme::Light, egui::Theme::Dark] {
            let ctx = test_context();
            workspace::install_styles(&ctx);
            let mut reader = Reader::new(Ok(engine), VecDeque::new(), None, &ctx);
            ctx.set_theme(theme);
            reader.open(&ctx, input.clone(), None);
            for size in [
                egui::vec2(350., 350.),
                egui::vec2(430., 370.),
                egui::vec2(676., 550.),
                egui::vec2(826., 650.),
            ] {
                let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, size);
                for tool in [Tool::Extract, Tool::Organize, Tool::Split, Tool::Merge] {
                    reader.choose_workspace(tool);
                    if let Some(PdfTool::Merge { paths, .. }) = &mut reader.pdf_tool {
                        *paths = vec![input.clone()];
                    }
                    if let Some(PdfTool::Split(settings)) = &mut reader.pdf_tool {
                        settings.mode = split::Mode::Fixed;
                        settings.plan = None;
                    }
                    let mut draw = || {
                        ctx.run(
                            egui::RawInput {
                                screen_rect: Some(screen),
                                ..Default::default()
                            },
                            |ctx| {
                                let margin = reader.workspace_margin();
                                let palette = Palette::new(ctx);
                                reader.show_workspace_header(ctx, &palette);
                                egui::CentralPanel::default()
                                    .frame(palette.frame(palette.paper, margin, margin))
                                    .show(ctx, |ui| {
                                        if tool == Tool::Merge {
                                            reader.show_merge_workspace(ui, ctx)
                                        } else {
                                            reader.show_page_workspace(ui, ctx)
                                        }
                                    });
                            },
                        )
                    };
                    draw();
                    let output = draw();
                    let palette = Palette::new(&ctx);
                    assert_eq!(ctx.style().visuals.dark_mode, theme == egui::Theme::Dark);
                    let has_fill = |color| {
                        output.shapes.iter().any(|s| {
                            matches!(&s.shape,
                        egui::Shape::Rect(r) if r.fill == color)
                        })
                    };
                    let title = output
                        .shapes
                        .iter()
                        .find_map(|s| match &s.shape {
                            egui::Shape::Text(t) if t.galley.text() == tool.label() => {
                                Some(t.visual_bounding_rect())
                            }
                            _ => None,
                        })
                        .expect("tool title");
                    let inset = f32::from(workspace::TOOL_CONTENT_MARGIN);
                    assert!(output.shapes.iter().any(|shape| matches!(&shape.shape,
                        egui::Shape::Rect(r) if r.fill == palette.panel && r.rect.left() == inset
                            && r.rect.width() > 200. && r.rect.height() > 60.
                    )), "missing thumbnail background for {}", tool.label());
                    let resets: Vec<_> = output
                        .shapes
                        .iter()
                        .filter_map(|s| match &s.shape {
                            egui::Shape::Text(t) if t.galley.text() == tr("Reset", "重置") => {
                                Some(t.visual_bounding_rect())
                            }
                            _ => None,
                        })
                        .collect();
                    assert_eq!(resets.len(), 1);
                    let reset = button_rect(&output, tr("Reset", "重置"), 28.);
                    assert_eq!(reset.width(), 72.);
                    let zoom = output
                        .shapes
                        .iter()
                        .find_map(|s| match &s.shape {
                            egui::Shape::Text(t) if t.galley.text() == "100%" => {
                                Some(t.visual_bounding_rect().center())
                            }
                            _ => None,
                        })
                        .expect("thumbnail zoom");
                    assert!((reset.center().y - zoom.y).abs() < 4.);
                    assert!((reset.left() - zoom.x - 71.).abs() < 3.);
                    if tool != Tool::Merge {
                        assert!(reset.top() > title.bottom());
                    }
                    let right_gap = screen.right() - inset - reset.right();
                    assert!(
                        right_gap >= -1.,
                        "{} reset {reset:?} at {size:?}",
                        tool.label()
                    );
                    let zoom_label = output
                        .shapes
                        .iter()
                        .find_map(|s| match &s.shape {
                            egui::Shape::Text(t)
                                if t.galley.text() == tr("Thumbnails", "缩略图") =>
                            {
                                Some(t.pos.x)
                            }
                            _ => None,
                        })
                        .unwrap_or(zoom.x - 53.);
                    if tool == Tool::Split && size.x >= 676. && crate::localization::chinese_ui() {
                        let mode = output
                            .shapes
                            .iter()
                            .find_map(|s| match &s.shape {
                                egui::Shape::Text(t) if t.galley.text() == "按页数" => {
                                    Some(t.visual_bounding_rect().center())
                                }
                                _ => None,
                            })
                            .unwrap();
                        assert!(
                            reset.y_range().contains(mode.y),
                            "split toolbar wrapped at {size:?}"
                        );
                    }
                    if size.x < 630. {
                        let preview = button_rect(&output, tr("Preview", "预览"), 28.);
                        let expected = if preview.y_range() == reset.y_range() {
                            preview.right() + 18.
                        } else {
                            inset
                        };
                        assert!(
                            (zoom_label - expected).abs() < 1.,
                            "{} zoom at {zoom_label}, expected {expected}",
                            tool.label()
                        );
                    }
                    if tool == Tool::Merge {
                        let add = button_rect(&output, tr("Add PDFs", "添加 PDF"), 28.);
                        assert_eq!(add.min, egui::pos2(inset, 48.));

                        assert!(output.shapes.iter().any(|s| matches!(&s.shape,
                            egui::Shape::Rect(r) if r.rect == add && r.fill == palette.selected
                                && r.stroke.color == palette.selected_border
                        )));
                        let remove = button_rect(&output, tr("Remove selected", "移除所选"), 28.);
                        assert!(!output.shapes.iter().any(|s| matches!(&s.shape, egui::Shape::Text(t) if t.galley.text() == tr("Remove all", "移除全部"))));
                        if size.x > 700. {
                            let settings =
                                button_rect(&output, tr("Merge settings", "合并设置"), 28.);
                            assert!((zoom_label - settings.right() - 18.).abs() < 1.);
                            assert_eq!(add.y_range(), reset.y_range());
                            assert_eq!(remove.y_range(), add.y_range());
                            assert!(add.right() < remove.left());
                        }
                    } else {
                        let badge = output
                            .shapes
                            .iter()
                            .find_map(|s| match &s.shape {
                                egui::Shape::Rect(r)
                                    if r.fill == palette.accent
                                        && r.rect.size() == egui::vec2(21., 15.) =>
                                {
                                    Some(r.rect)
                                }
                                _ => None,
                            })
                            .expect("source PDF badge");
                        assert!(badge.left() > title.right());
                        assert!(
                            (badge.center().y - title.center().y).abs() < 3.,
                            "{badge:?} {title:?}"
                        );
                        if size.x > 700. {
                            let replace =
                                button_rect(&output, tr("Replace PDF…", "更换 PDF…"), 26.);
                            assert!(badge.right() < replace.left());
                            assert_header_links(&output, replace);
                        }
                    }
                    if tool == Tool::Organize {
                        assert!(has_fill(palette.selected));
                    }
                    if size.x > 630. {
                        assert!(has_fill(palette.reader));
                    }
                    let label = if tool == Tool::Split {
                        tr("Split and save", "拆分并保存")
                    } else if matches!(tool, Tool::Extract | Tool::Merge) {
                        tool.export_action()
                    } else {
                        if size.x - 2. * inset < 360. {
                            tr("Save changes", "保存到原文档")
                        } else {
                            tr("Save to Current Document", "保存到原文档")
                        }
                    };
                    let button = button_rect(&output, label, 34.);
                    assert_eq!(button.right(), screen.right() - inset);
                    assert_eq!(button.bottom(), screen.bottom() - 10.);
                    assert!(button.left() >= screen.left() + inset);
                }
            }
            reader.choose_workspace(Tool::Organize);
            reader
                .prepare_insert(&ctx, 0, 1, vec![png.clone(), png.clone()])
                .unwrap();
            let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(680., 470.));
            for _ in 0..3 {
                let _ = ctx.run(
                    egui::RawInput {
                        screen_rect: Some(screen),
                        ..Default::default()
                    },
                    |ctx| reader.show_insert_pages(ctx),
                );
            }
            let confirm = ctx
                .data(|d| d.get_temp::<egui::Rect>(egui::Id::new("test-confirm-insert")))
                .unwrap();
            assert!(screen.contains_rect(confirm), "{confirm:?}");
        }
    }

    fn pointer(pos: egui::Pos2, pressed: bool, modifiers: egui::Modifiers) -> egui::Event {
        egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers,
        }
    }

    fn click(
        reader: &mut Reader<'_>,
        ctx: &egui::Context,
        point: egui::Pos2,
        modifiers: egui::Modifiers,
    ) {
        frame(
            reader,
            ctx,
            vec![
                egui::Event::PointerMoved(point),
                pointer(point, true, modifiers),
            ],
            modifiers,
        );
        frame(
            reader,
            ctx,
            vec![pointer(point, false, modifiers)],
            modifiers,
        );
    }

    #[test]
    #[ignore = "requires PDFium 7350"]
    fn organize_delete_dialog_keeps_cancel_left_and_deletes_only_on_confirmation() {
        let engine = pdf::test_engine();
        let dir = tempfile::tempdir().unwrap();
        let input = dir.path().join("three.pdf");
        fixture(engine, &input, &[410., 520., 630.]);
        let ctx = test_context();
        let mut reader = Reader::new(Ok(engine), VecDeque::new(), None, &ctx);
        reader.open(&ctx, input, None);
        reader.choose_workspace(Tool::Organize);
        let none = egui::Modifiers::NONE;
        frame(&mut reader, &ctx, vec![], none);
        for confirm in [false, true] {
            reader.organize_grid.delete = Some(1);
            frame(&mut reader, &ctx, vec![], none);
            frame(&mut reader, &ctx, vec![], none);
            let output = frame(&mut reader, &ctx, vec![], none);
            let cancel = button_rect(
                &output,
                tr("Cancel", "取消"),
                workspace::DIALOG_BUTTON_HEIGHT,
            );
            let delete = button_rect(
                &output,
                tr("Delete page", "删除页面"),
                workspace::DIALOG_BUTTON_HEIGHT,
            );
            assert!(
                cancel.right() < delete.left() && delete.center().x > ctx.screen_rect().center().x
            );
            assert_eq!(cancel.y_range(), delete.y_range());
            click(
                &mut reader,
                &ctx,
                if confirm {
                    delete.center()
                } else {
                    cancel.center()
                },
                none,
            );
            assert!(reader.organize_grid.delete.is_none());
            assert_eq!(
                reader.documents[0].document.page_count(),
                if confirm { 2 } else { 3 }
            );
        }
        assert_eq!(reader.documents[0].document.page_size(1).unwrap().0, 630.);
    }

    #[test]
    #[ignore = "requires PDFium 7350"]
    fn thumbnails_can_be_clicked_shift_selected_dragged_saved_and_undone() {
        let engine = pdf::test_engine();
        let dir = tempfile::tempdir().unwrap();
        let input = dir.path().join("multiple.pdf");
        fixture(engine, &input, &[450., 500., 550., 600.]);
        let ctx = test_context();
        let mut reader = Reader::new(Ok(engine), VecDeque::new(), None, &ctx);
        reader.open(&ctx, input.clone(), None);
        assert_eq!(reader.documents.len(), 1);
        reader.choose_workspace(Tool::Extract);
        let none = egui::Modifiers::NONE;
        frame(&mut reader, &ctx, vec![], none);
        frame(&mut reader, &ctx, vec![], none);
        let id = reader.extract_grid.widget_id.unwrap();
        let b = ctx.read_response(id.with(1u16)).unwrap().rect.center();
        let d = ctx.read_response(id.with(3u16)).unwrap().rect.center();
        click(&mut reader, &ctx, b, none);
        click(&mut reader, &ctx, d, egui::Modifiers::SHIFT);
        assert_eq!(reader.extract_grid.range, "2-4");
        let output = dir.path().join("extract.pdf");
        let before = std::fs::read(&input).unwrap();
        let doc = &reader.documents[0].document;
        let mut job = batch_export::start_page_export(
            Arc::clone(engine),
            doc.export_snapshot().unwrap(),
            None,
            batch_export::PageExport {
                source: input.clone(),
                destination: output.clone(),
                pages: pdfsee::pages::parse(&reader.extract_grid.range, 4).unwrap(),
                rotation: PdfPageRenderRotation::None,
            },
            ctx.clone(),
        )
        .unwrap();
        job.wait().unwrap();
        let reopened = pdf::Document::open(engine, &output, None).unwrap();
        assert_eq!(reopened.page_count(), 3);
        assert_eq!(reopened.page_size(0).unwrap().0, 500.);
        assert_eq!(reopened.page_size(2).unwrap().0, 600.);
        assert_eq!(std::fs::read(&input).unwrap(), before);

        reader.choose_workspace(Tool::Organize);
        frame(&mut reader, &ctx, vec![], none);
        frame(&mut reader, &ctx, vec![], none);
        let id = reader.organize_grid.widget_id.unwrap();
        let from = ctx.read_response(id.with(0u16)).unwrap().rect.center();
        let last = ctx.read_response(id.with(3u16)).unwrap().rect;
        let to = egui::pos2(last.right() - 12., last.center().y);
        frame(
            &mut reader,
            &ctx,
            vec![egui::Event::PointerMoved(from), pointer(from, true, none)],
            none,
        );
        frame(
            &mut reader,
            &ctx,
            vec![egui::Event::PointerMoved(from + egui::vec2(18., 0.))],
            none,
        );
        frame(&mut reader, &ctx, vec![egui::Event::PointerMoved(to)], none);
        frame(&mut reader, &ctx, vec![pointer(to, false, none)], none);
        let width =
            |reader: &Reader<'_>, page| reader.documents[0].document.page_size(page).unwrap().0;
        assert_eq!(width(&reader, 0), 500.);
        assert_eq!(width(&reader, 3), 450.);
        reader.undo_edit_at(&ctx, 0);
        assert_eq!(width(&reader, 0), 450.);
        reader
            .apply_edit_at(&ctx, 0, pdf::Edit::RotateAt(1))
            .unwrap();
        assert_eq!(width(&reader, 1), 800.);
        reader
            .apply_edit_at(&ctx, 0, pdf::Edit::DeletePage(2))
            .unwrap();
        reader.save_tab(0).unwrap();
        let reopened = pdf::Document::open(engine, &input, None).unwrap();
        assert_eq!(reopened.page_count(), 3);
        assert_eq!(reopened.page_size(1).unwrap().0, 800.);
        assert!(reader.documents[0].organize_base.is_none());
        let saved = reader.documents[0].revision;
        reader
            .apply_edit_at(&ctx, 0, pdf::Edit::DeletePage(0))
            .unwrap();
        reader
            .apply_edit_at(&ctx, 0, pdf::Edit::RotateAt(0))
            .unwrap();
        let reset = tr("Reset", "重置");
        for confirm in [false, true] {
            click_action(&mut reader, &ctx, reset);
            assert!(reader.organize_grid.confirm_reset);
            frame(&mut reader, &ctx, vec![], none);
            frame(&mut reader, &ctx, vec![], none);
            let output = frame(&mut reader, &ctx, vec![], none);
            let label = if confirm {
                reset
            } else {
                tr("Cancel", "取消")
            };
            let button = button_rect(&output, label, workspace::DIALOG_BUTTON_HEIGHT);
            click(&mut reader, &ctx, button.center(), none);
            assert!(!reader.organize_grid.confirm_reset);
            assert_eq!(
                reader.documents[0].document.page_count(),
                if confirm { 3 } else { 2 }
            );
        }
        assert_eq!(reader.documents[0].revision, saved);
        assert_eq!(width(&reader, 1), 800.);
    }

    #[test]
    #[ignore = "requires PDFium 7350"]
    fn image_preview_does_not_mutate_pdf_and_insert_batch_can_be_reopened_and_undone() {
        let engine = pdf::test_engine();
        let dir = tempfile::tempdir().unwrap();
        let input = dir.path().join("mixed.pdf");
        fixture(engine, &input, &[510., 650.]);
        let input2 = dir.path().join("other.pdf");
        fixture(engine, &input2, &[300.]);
        let png = dir.path().join("wide.png");
        image::RgbImage::from_pixel(1600, 900, image::Rgb([30, 70, 130]))
            .save(&png)
            .unwrap();
        let ctx = test_context();
        let mut reader = Reader::new(Ok(engine), VecDeque::new(), None, &ctx);
        reader.open(&ctx, input.clone(), None);
        reader.open(&ctx, input2.clone(), None);
        reader
            .apply_edit_at(&ctx, 0, pdf::Edit::RotateAt(0))
            .unwrap();
        let expected = reader.documents[0].document.page_size(0).unwrap();
        assert_eq!(expected, (800., 510.));
        reader
            .prepare_insert(&ctx, 0, 1, vec![png.clone(), input2.clone(), png.clone()])
            .unwrap();
        assert!(reader.insert_pages.is_some());
        assert_eq!(reader.documents[0].document.page_count(), 2);
        reader.choose_workspace(Tool::Organize);
        frame(&mut reader, &ctx, vec![], egui::Modifiers::NONE);
        let output = frame(&mut reader, &ctx, vec![], egui::Modifiers::NONE);
        let paper_sizes = |output: &egui::FullOutput| {
            output
                .shapes
                .iter()
                .filter_map(|s| match &s.shape {
                    egui::Shape::Text(t) if t.galley.text() == "210 × 297 mm" => {
                        Some(t.visual_bounding_rect())
                    }
                    _ => None,
                })
                .collect::<Vec<_>>()
        };
        let sizes = paper_sizes(&output);
        assert_eq!(sizes.len(), 1);
        click(&mut reader, &ctx, sizes[0].center(), egui::Modifiers::NONE);
        let output = frame(&mut reader, &ctx, vec![], egui::Modifiers::NONE);
        assert_eq!(
            paper_sizes(&output).len(),
            2,
            "clicking the A4 dimensions updates the preview"
        );
        // Cancel via the actual dialog, leaving both documents unchanged.
        frame(
            &mut reader,
            &ctx,
            vec![egui::Event::Key {
                key: egui::Key::Escape,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            }],
            egui::Modifiers::NONE,
        );
        assert!(reader.insert_pages.is_none());
        assert_eq!(reader.documents[0].document.page_count(), 2);
        assert_eq!(reader.documents[1].document.page_count(), 1);
        reader
            .prepare_insert(&ctx, 0, 1, vec![png.clone(), input2, png])
            .unwrap();
        frame(&mut reader, &ctx, vec![], egui::Modifiers::NONE);
        let confirm = ctx
            .data(|d| d.get_temp::<egui::Rect>(egui::Id::new("test-confirm-insert")))
            .unwrap();
        click(&mut reader, &ctx, confirm.center(), egui::Modifiers::NONE);
        assert!(
            reader.insert_pages.is_none(),
            "confirm button should close the insert dialog"
        );
        assert!(reader.error.is_none(), "{:?}", reader.error);
        assert_eq!(reader.documents[0].document.page_count(), 5);
        let output = dir.path().join("confirmed.pdf");
        reader.documents[0]
            .document
            .save_edited_copy(&input, &output)
            .unwrap();
        let saved = pdf::Document::open(engine, &output, None).unwrap();
        assert_eq!(saved.page_size(1).unwrap(), expected);
        assert_eq!(saved.page_size(2).unwrap(), (300., 800.));
        assert_eq!(saved.page_size(3).unwrap(), expected);
        reader.undo_edit_at(&ctx, 0);
        assert_eq!(reader.documents[0].document.page_count(), 2);
        assert_eq!(reader.documents[1].document.page_count(), 1);
    }
}
