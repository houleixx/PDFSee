use super::*;
use std::{collections::BTreeSet, ops::Range};

#[derive(Default)]
pub(super) struct Grid {
    source: Option<PathBuf>,
    revision: Option<u64>,
    source_version: Option<pdf::SourceVersion>,
    focused: u16,
    selected: BTreeSet<u16>,
    anchor: Option<u16>,
    range: String,
    range_error: Option<String>,
    zoom: i8,
    delete: Option<u16>,
    manual: bool,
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
    Save,
    SaveCopy,
    Extract,
    Back,
    Choose,
    Manual,
}

impl Grid {
    pub(super) fn confirming(&self) -> bool {
        self.delete.is_some() || self.preview_modal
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
                self.range.clear();
                self.range_error = None;
            }
        }
    }

    fn pick(&mut self, page: u16, extend: bool) {
        if let Some(anchor) = self.anchor.filter(|_| extend) {
            self.selected.extend(anchor.min(page)..=anchor.max(page));
        } else {
            if !self.selected.remove(&page) {
                self.selected.insert(page);
            }
            self.anchor = Some(page);
        }
        self.focused = page;
        self.sync_range();
    }

    fn sync_range(&mut self) {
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
        self.range_error = None;
    }

    fn parse_range(&mut self, count: u16) {
        if self.range.trim().is_empty() {
            self.selected.clear();
            self.anchor = None;
            self.range_error = None;
            return;
        }
        match pdfsee::pages::parse(&self.range, usize::from(count)) {
            Ok(pages) => {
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
            let worker = open
                .document
                .reader_snapshot()
                .map_err(|e| e.to_string())
                .and_then(|bytes| {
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
                    Ok(image) => Some(ctx.load_texture(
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

fn paint_page(
    ui: &egui::Ui,
    bounds: egui::Rect,
    size: egui::Vec2,
    texture: Option<&egui::TextureHandle>,
    palette: &Palette,
) {
    let bounds = egui::Rect::from_center_size(bounds.center(), fit(size, bounds.size()));
    let p = ui.painter();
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

fn button(ui: &mut egui::Ui, palette: &Palette, title: &str, primary: bool, enabled: bool) -> bool {
    let ink = if primary {
        egui::Color32::WHITE
    } else {
        palette.action_ink
    };
    let fill = if primary {
        palette.primary
    } else {
        palette.action_background
    };
    let stroke = if primary {
        egui::Stroke::NONE
    } else {
        egui::Stroke::new(1.0_f32, palette.action_border)
    };
    ui.add_enabled_ui(enabled, |ui| {
        ui.add(workspace::button_surface(
            egui::Button::new(egui::RichText::new(title).size(13.).strong().color(ink))
                .min_size(egui::vec2(52., 28.)),
            fill,
            stroke,
        ))
        .clicked()
    })
    .inner
}

impl Reader<'_> {
    pub(super) fn show_page_workspace(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        let organize = self.workspace == Tool::Organize;
        let palette = Palette::new(ctx);
        let interactive = self.modal_allowed();
        if organize && self.organize_grid.manual {
            if button(
                ui,
                &palette,
                tr("Back to thumbnails", "返回缩略图"),
                false,
                interactive,
            ) {
                self.organize_grid.manual = false;
                return;
            }
            egui::ScrollArea::vertical().show(ui, |ui| {
                ui.add_enabled_ui(interactive, |ui| self.show_pdf_tool(ui, ctx));
            });
            return;
        }
        let Some(index) = self.source_index().filter(|&i| i < self.documents.len()) else {
            workspace::tool_intro(ui, self.workspace);
            ui.add_enabled_ui(interactive, |ui| self.tool_source(ui, ctx));
            return;
        };
        let Ok(engine) = self.engine else {
            return;
        };
        let mut grid = if organize {
            std::mem::take(&mut self.organize_grid)
        } else {
            std::mem::take(&mut self.extract_grid)
        };
        let open = &self.documents[index];
        grid.bind(open, organize);
        grid.begin_render(ctx, engine, open);
        let count = open.document.page_count();
        let mut op = None;
        let mut drop_gap = None;
        let mut files_dropped = None;
        let mut visible = 0..0;
        let mut preview_request = None;
        let name = open
            .path
            .file_name()
            .unwrap_or(open.path.as_os_str())
            .to_string_lossy();
        let title = self.workspace.label();
        let sizes = &open.page_sizes;
        let dirty = open.dirty();
        let undo = !open.undo.is_empty();
        let width = ui.available_width();
        let show_side = width >= 630.;
        ui.add_enabled_ui(interactive, |ui| {
            ui.horizontal(|ui| {
                if button(ui,&palette,tr("Back to Reader", "返回阅读器"),false,true) { op = Some(Operation::Back); }
                ui.heading(title);
                ui.label(egui::RichText::new(format!("· {name}")).color(palette.secondary_label));
                if button(ui,&palette,tr("Change PDF", "更换 PDF"),false,true) { op = Some(Operation::Choose); }
            });
            ui.separator();
            ui.horizontal_wrapped(|ui| {
                if organize {
                    if button(ui,&palette,tr("Insert pages", "插入页面"),false,true) { op = Some(Operation::Insert((grid.focused + 1).min(count))); }
                    if button(ui,&palette,tr("Rotate 90°", "旋转 90°"),false,count > 0) { op = Some(Operation::Rotate(grid.focused)); }
                    if button(ui,&palette,tr("Delete", "删除"),false,count > 1) { grid.delete = Some(grid.focused); }
                    if button(ui,&palette,tr("Undo", "撤销"),false,undo)
                        || (interactive && undo && ctx.input_mut(|i| i.consume_key(egui::Modifiers::COMMAND, egui::Key::Z))) { op = Some(Operation::Undo); }
                    if button(ui,&palette,tr("Organize by page number…","按页码整理…"),false,true) { op = Some(Operation::Manual); }
                } else {
                    if button(ui,&palette,tr("Select all", "全选"),false,count > 0) {
                        grid.selected = (0..count).collect();
                        grid.anchor = None;
                        grid.sync_range();
                    }
                    if button(ui,&palette,tr("Clear", "清空"),false,!grid.range.is_empty()) {
                        grid.selected.clear(); grid.anchor = None; grid.sync_range();
                    }
                    ui.label(tr("Page range", "页码范围"));
                    if ui.add(egui::TextEdit::singleline(&mut grid.range).desired_width(132.)
                        .hint_text("2, 4–5, 8")).changed() { grid.parse_range(count); }
                }
                ui.separator();
                if !show_side && button(ui,&palette,tr("Preview","预览"),false,count > 0) {
                    grid.preview_modal = true;
                }
                ui.label(tr("Thumbnails", "缩略图"));
                if button(ui,&palette,"−",false,grid.zoom > -2) { grid.zoom -= 1; }
                if button(ui,&palette,"+",false,grid.zoom < 2) { grid.zoom += 1; }
            });
            if let Some(error) = &grid.range_error { ui.colored_label(palette.accent,error); }
            if let Some(error) = &grid.render_error { ui.colored_label(palette.accent,error); }
            ui.separator();
            let preview_width = if show_side { (width * 0.26).clamp(174.,300.) } else { 0. };
            let height = (ui.available_height() - if width >= 650. { 51. } else { 76. }).max(110.);
            let gap = ui.spacing().item_spacing.x;
            ui.horizontal_top(|ui| {
                let grid_width = (width - preview_width - if show_side { gap } else { 0. }).max(60.);
                ui.allocate_ui_with_layout(egui::vec2(grid_width,height), egui::Layout::top_down(egui::Align::Min), |ui| {
                    ui.set_width(grid_width);
                    let area = ui.max_rect();
                    let grid_id = ui.id().with(if organize { "organize" } else { "extract" }).with(&open.path);
                    #[cfg(test)]
                    { grid.widget_id = Some(grid_id); }
                    let desired = 135. + f32::from(grid.zoom) * 22.;
                    let cols = ((grid_width - 16.) / desired).floor().max(1.) as usize;
                    let cell = ((grid_width - 16.) / cols as f32).clamp(37.,250.);
                    let row_height = cell * 1.17 + 28.;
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
                    egui::ScrollArea::vertical().id_salt(grid_id).max_height(height).min_scrolled_height(height)
                        .auto_shrink([false,false]).drag_to_scroll(false)
                        .show_rows(ui,row_height,rows,|ui,row_range| {
                            visible = row_range.start * cols..(row_range.end * cols).min(usize::from(count));
                            for row in row_range {
                                let (rect, _) = ui.allocate_exact_size(egui::vec2(grid_width - 16.,row_height),egui::Sense::hover());
                                for col in 0..cols {
                                    let n = row * cols + col;
                                    let Some(size) = sizes.get(n).copied() else { break; };
                                    let n = n as u16;
                                    let cell_rect = egui::Rect::from_min_size(rect.min + egui::vec2(col as f32*cell,0.), egui::vec2(cell,row_height)).shrink(4.);
                                    let response = ui.interact(cell_rect,grid_id.with(n),if organize { egui::Sense::click_and_drag() } else { egui::Sense::click() });
                                    let selected = grid.selected.contains(&n);
                                    response.widget_info(|| egui::WidgetInfo::selected(egui::WidgetType::SelectableLabel, ui.is_enabled(), selected, format!("{} {}", tr("Page", "第"), n + 1)));
                                    if selected || response.hovered() {
                                        ui.painter().rect(cell_rect,6,if selected { palette.selected } else { palette.rail_hover },
                                            egui::Stroke::new(1.0_f32,if selected { palette.selected_border } else { palette.rule }),egui::StrokeKind::Inside);
                                    }
                                    let paper_rect = egui::Rect::from_min_max(cell_rect.min + egui::vec2(15.,10.),cell_rect.max - egui::vec2(15.,27.));
                                    paint_page(ui,paper_rect,size,grid.thumbnails.get(&n).and_then(Option::as_ref),&palette);
                                    ui.painter().text(egui::pos2(cell_rect.center().x,cell_rect.bottom()-14.),egui::Align2::CENTER_CENTER,
                                        (n + 1).to_string(),egui::FontId::proportional(13.),
                                        if selected { palette.accent } else { palette.secondary_label });
                                    if !organize {
                                        let check = egui::Rect::from_min_size(cell_rect.right_top() + egui::vec2(-23.,5.),egui::Vec2::splat(16.));
                                        ui.painter().rect(check,4,if selected {palette.primary} else {palette.paper},egui::Stroke::new(1.0_f32,palette.rule),egui::StrokeKind::Inside);
                                        if selected { ui.painter().text(check.center(),egui::Align2::CENTER_CENTER,"✓",egui::FontId::proportional(12.),egui::Color32::WHITE); }
                                    }
                                    if response.clicked() {
                                        if organize { grid.focused = n; grid.selected = [n].into_iter().collect(); }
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
                                            if ui.button(tr("Insert before…","在此页前插入…")).clicked() { op = Some(Operation::Insert(n)); ui.close_menu(); }
                                            if ui.button(tr("Insert after…","在此页后插入…")).clicked() { op = Some(Operation::Insert(n+1)); ui.close_menu(); }
                                            if ui.button(tr("Rotate 90°","旋转 90°")).clicked() { op = Some(Operation::Rotate(n)); ui.close_menu(); }
                                            if ui.add_enabled(count > 1,egui::Button::new(tr("Delete page","删除此页"))).clicked() { grid.delete = Some(n); ui.close_menu(); }
                                        });
                                    } else if !show_side {
                                        response.context_menu(|ui| {
                                            if ui.button(tr("Page preview", "页面预览")).clicked() { grid.focused = n; grid.preview_modal = true; ui.close_menu(); }
                                        });
                                    }
                                }
                            }
                        });
                    if organize && ui.is_enabled() && pointer.is_some_and(|p| area.contains(p)) {
                        let dropped = ctx.input_mut(|input| std::mem::take(&mut input.raw.dropped_files));
                        if !dropped.is_empty() { files_dropped = Some(dropped); }
                    }
                });
                if show_side {
                    ui.allocate_ui_with_layout(egui::vec2(preview_width,height),egui::Layout::top_down(egui::Align::Min),|ui| {
                        ui.set_width(preview_width);
                        ui.strong(tr("Page preview", "页面预览"));
                        ui.label(format!("{} {}",tr("Page", "页码"),grid.focused + 1));
                        if let Some(size) = sizes.get(usize::from(grid.focused)).copied() {
                            preview_request = grid.paint_preview(ui, egui::vec2(preview_width,(height - 65.).max(45.)),size,&palette);
                        }
                    });
                }
            });
            ui.separator();
            ui.horizontal_wrapped(|ui| {
                ui.label(format!("{} {} / {}",tr("Selected","已选"),grid.selected.len(),count));
                if organize {
                    if dirty { ui.weak(tr("Unsaved changes","有未保存的更改")); }
                    if button(ui,&palette,tr("Save As…","另存为…"),false,true) { op = Some(Operation::SaveCopy); }
                    if button(ui,&palette,tr("Save changes","保存更改"),true,dirty) { op = Some(Operation::Save); }
                } else {
                    ui.weak(tr("The original file stays unchanged.","提取不会更改原文件。"));
                    let label = self.workspace.export_action().0;
                    ui.add_enabled_ui(!grid.selected.is_empty() && grid.range_error.is_none(),|ui| {
                        if workspace::action(ui,toolbar_icon!("arrow-right"),label,egui::vec2(150.,28.),false,false).clicked() {
                            op = Some(Operation::Extract);
                        }
                    });
                }
            });
        });
        if grid.preview_modal {
            let modal = workspace::show_dialog(ctx, "page-workspace-preview", |ui| {
                ui.heading(format!(
                    "{} · {}",
                    tr("Page preview", "页面预览"),
                    grid.focused + 1
                ));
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
                button(ui, &palette, tr("Close", "关闭"), false, true)
            });
            if modal.dismissed || modal.inner {
                grid.preview_modal = false;
            }
        }
        grid.queue(visible, preview_request);
        if let Some(page) = grid.delete {
            let modal = workspace::show_dialog(ctx, "confirm-organize-delete", |ui| {
                ui.heading(tr("Delete page?", "删除页面？"));
                ui.label(format!("{} {}", tr("Page", "页码"), page + 1));
                ui.horizontal(|ui| {
                    let cancel = button(ui, &palette, tr("Cancel", "取消"), false, true);
                    let delete = button(ui, &palette, tr("Delete", "删除"), true, true);
                    (cancel, delete)
                })
                .inner
            });
            if modal.inner.1 {
                op = Some(Operation::Delete(page));
            }
            if modal.dismissed || modal.inner.0 || modal.inner.1 {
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
                Operation::Manual => {
                    grid.manual = true;
                    grid.suspend();
                    Ok(())
                }
                Operation::Choose => {
                    self.choose_document();
                    Ok(())
                }
                Operation::Back => {
                    self.activate(ctx, Some(index));
                    self.choose_workspace(Tool::Reader);
                    self.change_page(ctx, grid.focused);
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
        if organize {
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

    fn frame(
        reader: &mut Reader<'_>,
        ctx: &egui::Context,
        events: Vec<egui::Event>,
        modifiers: egui::Modifiers,
    ) {
        let _ = ctx.run(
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
                egui::CentralPanel::default().show(ctx, |ui| reader.show_page_workspace(ui, ctx));
                reader.show_insert_pages(ctx);
            },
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
        // Cancel via the actual dialog, leaving both documents unchanged.
        frame(&mut reader, &ctx, vec![], egui::Modifiers::NONE);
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
