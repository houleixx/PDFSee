use super::*;
use crate::merge_pdf::{Bookmarks, Contents, Options};
use std::{path::Path, sync::mpsc};

enum LoadError {
    Password,
    File(String),
}

struct Settings {
    options: Options,
    confirmation: crate::pdf::Password,
    passwords: HashMap<PathBuf, crate::pdf::Password>,
}

impl Settings {
    fn new(options: &Options, passwords: &HashMap<PathBuf, crate::pdf::Password>) -> Self {
        Self {
            options: options.clone(),
            confirmation: options.output_password.clone().unwrap_or_default(),
            passwords: passwords.clone(),
        }
    }

    fn output_error(&self) -> Option<&'static str> {
        let password = self.options.output_password.as_deref()?;
        crate::merge_pdf::password_error(password).or_else(|| {
            (password != self.confirmation.as_str())
                .then(|| tr("Passwords do not match.", "两次输入的密码不一致。"))
        })
    }
}

struct Cover {
    pages: u16,
    bytes: u64,
    texture: Option<egui::TextureHandle>,
}

#[derive(Clone, PartialEq, Eq)]
struct Request {
    path: PathBuf,
    page: Option<u16>,
}

struct Rendered {
    pages: u16,
    bytes: u64,
    image: Option<egui::ColorImage>,
}

fn render(
    engine: &Pdfium,
    request: &Request,
    password: Option<&str>,
) -> Result<Rendered, LoadError> {
    let doc = pdf::Document::open(engine, &request.path, password.filter(|s| !s.is_empty()))
        .map_err(|e| match e {
            PdfiumError::PdfiumLibraryInternalError(PdfiumInternalError::PasswordError) => {
                LoadError::Password
            }
            other => LoadError::File(other.to_string()),
        })?;
    let pages = doc.page_count();
    if pages == 0 {
        return Err(LoadError::File(tr("Empty PDF", "PDF 没有页面").into()));
    }
    let image = match request.page {
        Some(page) => doc.render_watermark_preview(page).ok().map(|img| {
            egui::ColorImage::from_rgba_unmultiplied(
                [img.width() as usize, img.height() as usize],
                img.as_raw(),
            )
        }),
        None => doc.thumbnail(0).ok().map(reader_render::texture_image),
    };
    Ok(Rendered {
        pages,
        bytes: request.path.metadata().map_or(0, |m| m.len()),
        image,
    })
}

// Only one outstanding render, so changing the selection cannot build up a queue of large PDFs.
struct Worker {
    send: mpsc::Sender<(Request, Option<crate::pdf::Password>)>,
    receive: mpsc::Receiver<Result<Rendered, LoadError>>,
    pending: Option<Request>,
}
impl Worker {
    fn start(engine: Arc<Pdfium>, ctx: egui::Context) -> std::io::Result<Self> {
        let (send, input) = mpsc::channel::<(Request, Option<crate::pdf::Password>)>();
        let (output, receive) = mpsc::channel();
        std::thread::Builder::new()
            .name("pdfsee-merge-preview".into())
            .spawn(move || {
                while let Ok((request, password)) = input.recv() {
                    if output
                        .send(render(&engine, &request, password.as_deref()))
                        .is_err()
                    {
                        break;
                    }
                    ctx.request_repaint();
                }
            })?;
        Ok(Self {
            send,
            receive,
            pending: None,
        })
    }
}

#[derive(Default)]
pub(super) struct MergeGrid {
    original_order: InputOrder,
    selected: usize,
    page: u16,
    zoom: workspace::ThumbnailZoom,
    covers: HashMap<PathBuf, Result<Cover, LoadError>>,
    preview: Option<(Request, Option<egui::TextureHandle>)>,
    worker: Option<Worker>,
    settings: Option<Settings>,
    preview_modal: bool,
    #[cfg(test)]
    pub(super) tiles: Vec<egui::Rect>,
}

#[derive(Clone)]
struct DraggedFile(usize);

impl MergeGrid {
    pub fn confirming(&self) -> bool {
        self.settings.is_some() || self.preview_modal
    }
    pub fn suspend(&mut self) {
        self.page = 0;
        self.covers.clear();
        self.preview = None;
        self.worker = None;
    }

    fn update(
        &mut self,
        engine: &Arc<Pdfium>,
        ctx: &egui::Context,
        paths: &[PathBuf],
        passwords: &HashMap<PathBuf, crate::pdf::Password>,
        large: bool,
    ) -> Result<(), String> {
        if self.worker.is_none() {
            self.worker =
                Some(Worker::start(engine.clone(), ctx.clone()).map_err(|e| e.to_string())?);
        }
        let worker = self.worker.as_mut().unwrap();
        if worker.pending.is_some() {
            let result = match worker.receive.try_recv() {
                Ok(r) => r,
                Err(mpsc::TryRecvError::Empty) => return Ok(()),
                Err(_) => return Err(tr("Preview unavailable", "预览不可用").into()),
            };
            let request = worker.pending.take().unwrap();
            let uploaded = result.map(|r| Cover {
                pages: r.pages,
                bytes: r.bytes,
                texture: r.image.map(|image| {
                    ctx.load_texture("merge-page", image, egui::TextureOptions::LINEAR)
                }),
            });
            if request.page.is_some() {
                self.preview = Some((request, uploaded.ok().and_then(|c| c.texture)));
            } else if paths.contains(&request.path) {
                self.covers.insert(request.path, uploaded);
            }
        }
        let path = &paths[self.selected];
        let desired = Request {
            path: path.clone(),
            page: Some(self.page),
        };
        let next = if !self.covers.contains_key(path) {
            Some(Request {
                path: path.clone(),
                page: None,
            })
        } else if large
            && self.covers[path].is_ok()
            && self.preview.as_ref().map(|p| &p.0) != Some(&desired)
        {
            Some(desired)
        } else {
            paths
                .iter()
                .find(|p| !self.covers.contains_key(*p))
                .map(|path| Request {
                    path: path.clone(),
                    page: None,
                })
        };
        if let Some(next) = next {
            let password = passwords.get(&next.path).cloned();
            worker
                .send
                .send((next.clone(), password))
                .map_err(|e| e.to_string())?;
            worker.pending = Some(next);
        }
        Ok(())
    }

    fn file_grid(&mut self, ui: &mut egui::Ui, paths: &mut [PathBuf], height: f32, p: &Palette) {
        let width = ui.available_width() - 16.;
        let (cols, tile_size, offset) = self.zoom.grid(width, Tool::Merge);
        let (cell, row_height) = (tile_size.x, tile_size.y);
        let mut reorder = None;
        let id = ui.id().with("merge-files");
        #[cfg(test)]
        self.tiles.clear();
        egui::ScrollArea::vertical()
            .id_salt(id)
            .max_height(height)
            .min_scrolled_height(height)
            .auto_shrink([false, false])
            .drag_to_scroll(false)
            .show_rows(ui, row_height, paths.len().div_ceil(cols), |ui, rows| {
                if egui::DragAndDrop::has_payload_of_type::<DraggedFile>(ui.ctx()) {
                    if let Some(pos) = ui
                        .input(|i| i.pointer.hover_pos())
                        .filter(|p| ui.clip_rect().contains(*p))
                    {
                        let dy = if pos.y < ui.clip_rect().top() + 24. {
                            12.
                        } else if pos.y > ui.clip_rect().bottom() - 24. {
                            -12.
                        } else {
                            0.
                        };
                        if dy != 0. {
                            ui.scroll_with_delta_animation(
                                egui::vec2(0., dy),
                                egui::style::ScrollAnimation::none(),
                            );
                            ui.ctx().request_repaint();
                        }
                    }
                }
                for row in rows {
                    let (rect, _) =
                        ui.allocate_exact_size(egui::vec2(width, row_height), egui::Sense::hover());
                    for col in 0..cols {
                        let i = row * cols + col;
                        let Some(path) = paths.get(i) else { break };
                        let tile = egui::Rect::from_min_size(
                            rect.min + egui::vec2(offset + col as f32 * cell, 0.),
                            egui::vec2(cell, row_height),
                        )
                        .shrink(4.);
                        #[cfg(test)]
                        self.tiles.push(tile);
                        let response = ui.interact(tile, id.with(i), egui::Sense::click_and_drag());
                        if response.clicked() || response.drag_started() {
                            if self.selected != i {
                                self.page = 0;
                            }
                            self.selected = i;
                        }
                        if response.drag_started() {
                            response.dnd_set_drag_payload(DraggedFile(i));
                        }
                        let selected = i == self.selected;
                        let painter = ui.painter().clone();
                        if selected || response.hovered() {
                            painter.rect(
                                tile,
                                6,
                                if selected { p.selected } else { p.rail_hover },
                                egui::Stroke::new(
                                    1.,
                                    if selected { p.selected_border } else { p.rule },
                                ),
                                egui::StrokeKind::Inside,
                            );
                        }
                        let bounds = egui::Rect::from_min_max(
                            tile.min + egui::vec2(13., 12.),
                            tile.max - egui::vec2(13., 51.),
                        );
                        let meta = match self.covers.get(path) {
                            Some(Ok(cover)) => {
                                if let Some(t) = &cover.texture {
                                    page_workspace::paint_page(
                                        ui,
                                        bounds,
                                        t.size_vec2(),
                                        Some(t),
                                        p,
                                    );
                                }
                                let size = if cover.bytes >= 1048576 {
                                    format!("{:.1} MB", cover.bytes as f64 / 1048576.)
                                } else {
                                    format!("{} KB", cover.bytes.div_ceil(1024))
                                };
                                format!("{} {} · {size}", cover.pages, tr("pages", "页"))
                            }
                            Some(Err(LoadError::Password)) => {
                                tr("Password required", "需要源文件密码").into()
                            }
                            Some(Err(LoadError::File(_))) => {
                                tr("Cannot read file", "无法读取文件").into()
                            }
                            None => tr("Loading…", "正在加载…").into(),
                        };
                        if !matches!(
                            self.covers.get(path),
                            Some(Ok(Cover {
                                texture: Some(_),
                                ..
                            }))
                        ) {
                            workspace::image(ui.ctx(), Tool::Merge.icon(), 30.)
                                .tint(p.secondary_label)
                                .paint_at(
                                    ui,
                                    egui::Rect::from_center_size(
                                        bounds.center(),
                                        egui::Vec2::splat(30.),
                                    ),
                                );
                        }
                        let name = path
                            .file_name()
                            .unwrap_or(path.as_os_str())
                            .to_string_lossy();
                        let text = egui::Rect::from_min_max(
                            egui::pos2(tile.left() + 6., tile.bottom() - 46.),
                            tile.max - egui::vec2(6., 3.),
                        );
                        {
                            let mut ui = ui.new_child(
                                egui::UiBuilder::new()
                                    .max_rect(text)
                                    .layout(egui::Layout::top_down(egui::Align::Center)),
                            );
                            ui.spacing_mut().item_spacing.y = 1.;
                            ui.spacing_mut().interact_size.y = 16.;
                            ui.add(
                                egui::Label::new(
                                    egui::RichText::new(format!("{}. {name}", i + 1))
                                        .size(13.)
                                        .color(if selected { p.accent } else { p.label }),
                                )
                                .truncate()
                                .selectable(false),
                            );
                            ui.add(
                                egui::Label::new(
                                    egui::RichText::new(meta).size(12.).color(p.secondary_label),
                                )
                                .truncate()
                                .selectable(false),
                            );
                        }
                        if response.dnd_hover_payload::<DraggedFile>().is_some() {
                            let after = ui
                                .input(|i| i.pointer.hover_pos())
                                .is_some_and(|pos| pos.x >= tile.center().x);
                            let x = if after { tile.right() } else { tile.left() };
                            painter.vline(x, tile.y_range(), egui::Stroke::new(2., p.accent));
                            if let Some(drag) = response.dnd_release_payload::<DraggedFile>() {
                                reorder = Some((drag.0, i + usize::from(after)));
                            }
                        }
                        response.context_menu(|ui| {
                            menu_style::rows(ui);
                            for (label, icon, enabled, gap) in [
                                (
                                    tr("Move earlier", "向前移动"),
                                    toolbar_icon!("chevron-up").as_slice(),
                                    i > 0,
                                    i.saturating_sub(1),
                                ),
                                (
                                    tr("Move later", "向后移动"),
                                    toolbar_icon!("chevron-down").as_slice(),
                                    i + 1 < paths.len(),
                                    i + 2,
                                ),
                            ] {
                                if ui
                                    .add_enabled(enabled, menu_style::button(ui, label, icon))
                                    .clicked()
                                {
                                    if self.selected != i {
                                        self.page = 0;
                                    }
                                    reorder = Some((i, gap));
                                    ui.close_menu();
                                }
                            }
                        });
                        response.on_hover_ui(|ui| {
                            ui.label(path.display().to_string());
                            ui.weak(tr(
                                "Drag thumbnails to reorder. Drop PDFs here to add more.",
                                "拖动缩略图排序，拖入 PDF 可继续添加。",
                            ));
                        });
                    }
                }
            });
        if let Some((from, gap)) = reorder.filter(|(from, _)| *from < paths.len()) {
            let to = gap - usize::from(from < gap);
            self.original_order.move_file(paths, from, to);
            self.selected = to;
        }
    }

    fn preview(&mut self, ui: &mut egui::Ui, path: &Path, height: f32, p: &Palette) {
        let pages = self
            .covers
            .get(path)
            .and_then(|c| c.as_ref().ok())
            .map_or(0, |c| c.pages);
        ui.horizontal(|ui| {
            if ui
                .add_enabled_ui(self.page > 0, |ui| {
                    workspace::control(
                        ui,
                        toolbar_icon!("chevron-up"),
                        tr("Previous page", "上一页"),
                    )
                    .clicked()
                })
                .inner
            {
                self.page -= 1;
            }
            ui.label(format!(
                "{} / {pages}",
                if pages == 0 { 0 } else { self.page + 1 }
            ));
            if ui
                .add_enabled_ui(self.page + 1 < pages, |ui| {
                    workspace::control(ui, toolbar_icon!("chevron-down"), tr("Next page", "下一页"))
                        .clicked()
                })
                .inner
            {
                self.page += 1;
            }
        });
        let (rect, _) = ui.allocate_exact_size(
            egui::vec2(ui.available_width(), (height - 36.).max(42.)),
            egui::Sense::hover(),
        );
        ui.painter().rect_filled(rect, 6, p.reader);
        if let Some((_, texture)) = self
            .preview
            .as_ref()
            .filter(|(r, _)| r.path == path && r.page == Some(self.page))
        {
            if let Some(t) = texture {
                page_workspace::paint_page(ui, rect.shrink(10.), t.size_vec2(), Some(t), p);
                return;
            }
        }
        let label = if matches!(self.covers.get(path), Some(Err(LoadError::File(_)))) {
            tr("Cannot read file", "无法读取文件")
        } else if matches!(self.covers.get(path), Some(Err(LoadError::Password))) {
            tr("Check merge settings", "请检查合并设置")
        } else if self.worker.as_ref().is_some_and(|w| w.pending.is_some()) {
            tr("Loading…", "正在加载…")
        } else {
            tr("No preview", "暂无预览")
        };
        ui.painter().text(
            rect.center(),
            egui::Align2::CENTER_CENTER,
            label,
            egui::FontId::proportional(13.),
            p.secondary_label,
        );
        if pages > 0
            && !self
                .preview
                .as_ref()
                .is_some_and(|(r, _)| r.path == path && r.page == Some(self.page))
            && self.worker.as_ref().is_some_and(|w| w.pending.is_none())
        {
            ui.ctx().request_repaint();
        }
    }
    fn settings(
        &mut self,
        ctx: &egui::Context,
        paths: &[PathBuf],
        passwords: &mut HashMap<PathBuf, crate::pdf::Password>,
        options: &mut Options,
    ) {
        let Some(draft) = self.settings.as_mut() else {
            return;
        };
        let mut ready = true;
        let response = workspace::show_dialog(ctx, "merge-settings", |ui| {
            ui.set_width((ctx.screen_rect().width() - 100.).clamp(260., 430.));
            workspace::dialog_heading(ui, tr("Merge settings", "合并设置"));
            ui.add_space(10.);
            egui::ScrollArea::vertical()
                .max_height((ctx.screen_rect().height() - 170.).max(130.))
                .show(ui, |ui| {
                    workspace::form_label(ui, tr("Bookmarks", "书签管理"));
                    workspace::form_combo(
                        ui,
                        "merge-bookmarks",
                        draft.options.bookmarks.label(),
                        |ui| {
                            for mode in Bookmarks::ALL {
                                workspace::field_option(
                                    ui,
                                    &mut draft.options.bookmarks,
                                    mode,
                                    mode.label(),
                                );
                            }
                        },
                    );
                    workspace::form_hint(
                        ui,
                        tr(
                            "Bookmarks appear in the reader sidebar.",
                            "书签显示在阅读器侧栏的「目录」中。",
                        ),
                    );
                    ui.add_space(12.);
                    workspace::form_label(ui, tr("Table of contents", "目录生成"));
                    workspace::form_combo(
                        ui,
                        "merge-contents",
                        draft.options.contents.label(),
                        |ui| {
                            for mode in Contents::ALL {
                                workspace::field_option(
                                    ui,
                                    &mut draft.options.contents,
                                    mode,
                                    mode.label(),
                                );
                            }
                        },
                    );
                    workspace::form_hint(
                        ui,
                        tr(
                            "Insert a clickable contents page at the beginning.",
                            "在输出 PDF 开头插入可点击的目录页。",
                        ),
                    );
                    ui.add_space(12.);
                    let mut heading = false;
                    for path in paths {
                        if !matches!(self.covers.get(path), Some(Err(LoadError::Password))) {
                            continue;
                        }
                        if !heading {
                            workspace::form_label(ui, tr("Source passwords", "源文件密码"));
                            workspace::form_hint(
                                ui,
                                tr(
                                    "Only used to open the protected source files.",
                                    "仅用于读取以下加密文件。",
                                ),
                            );
                            heading = true;
                        }
                        ui.push_id(path, |ui| {
                            ui.add(
                                egui::Label::new(
                                    path.file_name()
                                        .unwrap_or(path.as_os_str())
                                        .to_string_lossy(),
                                )
                                .truncate(),
                            )
                            .on_hover_text(path.display().to_string());
                            let value = draft.passwords.entry(path.clone()).or_default();
                            let field = workspace::form_password(
                                ui,
                                value.edit(),
                                tr("Enter source password", "输入源文件的打开密码"),
                            );
                            if !value.is_empty() && passwords.get(path) == Some(value) {
                                workspace::field_error(
                                    ui,
                                    &field,
                                    tr("Incorrect password.", "密码错误，请重新输入。"),
                                );
                                ready = false;
                            }
                            ready &= !value.is_empty() && !value.contains('\0');
                            ui.add_space(8.);
                        });
                    }
                    let mut protect = draft.options.output_password.is_some();
                    if workspace::form_checkbox(
                        ui,
                        &mut protect,
                        tr(
                            "Require a password to open the merged PDF",
                            "为合并后的 PDF 设置打开密码",
                        ),
                    )
                    .changed()
                    {
                        draft.options.output_password = protect.then(Default::default);
                        draft.confirmation = Default::default();
                    }
                    if let Some(password) = &mut draft.options.output_password {
                        ui.add_space(8.);
                        workspace::form_label(ui, tr("Output PDF password", "输出 PDF 密码"));
                        let first = workspace::form_password(
                            ui,
                            password.edit(),
                            tr("Enter a new password", "输入新密码"),
                        );
                        ui.add_space(8.);
                        workspace::form_label(ui, tr("Confirm password", "确认密码"));
                        let second = workspace::form_password(
                            ui,
                            draft.confirmation.edit(),
                            tr("Enter the password again", "再次输入新密码"),
                        );
                        let invalid_password = crate::merge_pdf::password_error(password).is_some();
                        let show_error = !password.is_empty() || !draft.confirmation.is_empty();
                        if let Some(error) = draft.output_error() {
                            ready = false;
                            if show_error && (invalid_password || !draft.confirmation.is_empty()) {
                                workspace::field_error(
                                    ui,
                                    if invalid_password { &first } else { &second },
                                    error,
                                );
                            }
                        }
                    } else {
                        workspace::form_hint(
                            ui,
                            tr(
                                "The merged PDF will open without a password.",
                                "合并后的 PDF 无需密码即可打开。",
                            ),
                        );
                    }
                });
            workspace::confirm_buttons(ui, tr("Done", "完成"), ready)
        });
        let (done, cancel) = response.inner;
        if response.dismissed || cancel {
            self.settings = None;
        } else if done.clicked() && ready {
            let draft = self.settings.take().unwrap();
            for (path, value) in &draft.passwords {
                if passwords.get(path) != Some(value) {
                    self.covers.remove(path);
                    self.preview = None;
                    self.page = 0;
                }
            }
            *passwords = draft.passwords;
            *options = draft.options;
            ctx.request_repaint();
        }
    }
}

fn remove_actions(ui: &mut egui::Ui, p: &Palette) -> (bool, bool) {
    let label = tr("Remove selected", "移除所选");
    let width = workspace::text_action_width(ui, label, false);
    let (rect, id) = ui.allocate_exact_size(egui::vec2(width + 28., 28.), egui::Sense::hover());
    let mid = rect.left() + width;
    let left = egui::Rect::from_min_max(rect.min, egui::pos2(mid, rect.bottom()));
    let right = egui::Rect::from_min_max(egui::pos2(mid, rect.top()), rect.max);
    let remove = ui.interact(left, id.id.with("remove"), egui::Sense::click());
    let mut arrow = ui.interact(right, id.id.with("more"), egui::Sense::click());
    let popup = id.id.with("remove-menu");
    let more = tr("More removal options", "更多移除选项");
    if arrow.clicked() {
        ui.memory_mut(|m| m.toggle_popup(popup));
    }
    let open = ui.memory(|m| m.is_popup_open(popup));
    let (hover, press) = workspace::button_feedback(p.action_background, p.rail_hover, false);
    for (response, title, active) in [(&remove, label, false), (&arrow, more, open)] {
        response.widget_info(|| {
            egui::WidgetInfo::labeled(egui::WidgetType::Button, response.enabled(), title)
        });
        let fill = if response.is_pointer_button_down_on() {
            press
        } else if response.hovered() || active {
            hover
        } else {
            p.action_background
        };
        ui.painter().with_clip_rect(response.rect).rect_filled(
            rect,
            workspace::BUTTON_CORNER_RADIUS,
            fill,
        );
    }
    let stroke = egui::Stroke::new(1., p.action_border);
    ui.painter().rect_stroke(
        rect,
        workspace::BUTTON_CORNER_RADIUS,
        stroke,
        egui::StrokeKind::Inside,
    );
    ui.painter().vline(mid, rect.y_range(), stroke);
    ui.painter().text(
        left.center(),
        egui::Align2::CENTER_CENTER,
        label,
        workspace::action_font(ui, false),
        p.action_ink,
    );
    workspace::image(ui.ctx(), toolbar_icon!("chevron-down"), 14.)
        .tint(p.action_ink)
        .paint_at(
            ui,
            egui::Rect::from_center_size(right.center(), egui::Vec2::splat(14.)),
        );
    workspace::button_focus(ui, &remove, 4);
    workspace::button_focus(ui, &arrow, 4);
    let selected = remove
        .on_hover_text(tr(
            "Remove the selected PDF from this list",
            "仅从合并列表中移除选中的 PDF",
        ))
        .clicked();
    arrow.clone().on_hover_text(more);
    // Anchor the menu to the whole button while only the arrow opens it.
    arrow.rect = rect;
    let all = egui::popup::popup_below_widget(
        ui,
        popup,
        &arrow,
        egui::PopupCloseBehavior::CloseOnClick,
        |ui| {
            menu_style::rows(ui);
            ui.button(tr("Remove all", "移除全部"))
                .on_hover_text(tr(
                    "Keep reader tabs open",
                    "仅移除合并列表中的全部 PDF，保留阅读器标签",
                ))
                .clicked()
        },
    )
    .unwrap_or(false);
    (selected, all)
}

fn append_pdfs(paths: &mut Vec<PathBuf>, files: impl IntoIterator<Item = PathBuf>) {
    for file in files {
        if !file
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("pdf"))
        {
            continue;
        }
        let path = file.canonicalize().unwrap_or(file);
        if !paths.contains(&path) {
            paths.push(path);
        }
    }
}

impl Reader<'_> {
    fn add_merge_files(&mut self, ctx: &egui::Context, files: Vec<PathBuf>) -> Result<(), String> {
        let mut incoming = Vec::new();
        append_pdfs(&mut incoming, files);
        if let Some(PdfTool::Merge { paths, .. }) = &self.pdf_tool {
            incoming.retain(|path| !paths.contains(path));
        }
        self.confirm_inputs(
            ctx,
            incoming,
            tr("Continue merging", "继续合并"),
            |reader, ctx, files| {
                if let Some(PdfTool::Merge { paths, .. }) = &mut reader.pdf_tool {
                    paths.extend(files);
                    ctx.request_repaint();
                }
                Ok(())
            },
        )
    }

    pub(super) fn add_current_to_merge(&mut self) {
        let Some(open) = self.active.and_then(|index| self.documents.get(index)) else {
            return;
        };
        let Some(PdfTool::Merge {
            paths, passwords, ..
        }) = &mut self.pdf_tool
        else {
            return;
        };
        if paths.contains(&open.path) {
            return;
        }
        paths.push(open.path.clone());
        if let Some(password) = &open.password {
            passwords.insert(open.path.clone(), password.clone());
        }
    }

    pub(super) fn show_merge_workspace(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        let enabled = self.modal_allowed();
        let current = self.active.and_then(|index| self.documents.get(index));
        let Some(PdfTool::Merge {
            paths,
            passwords,
            options,
        }) = &mut self.pdf_tool
        else {
            return;
        };
        let p = Palette::new(ctx);
        let grid = &mut self.merge_grid;
        let mut choose = false;
        let mut save = false;
        let mut clear = false;
        let mut reset = false;
        let mut remove = false;
        let mut add_current = false;
        let can_use = current.is_some_and(|doc| !paths.contains(&doc.path));
        ui.add_enabled_ui(enabled, |ui| {
            if paths.is_empty() {
                tool_form(ui, Tool::Merge, &p, |ui| {
                    workspace::tool_intro(ui, Tool::Merge);
                    choose = workspace::file_choice(
                        ui,
                        tr("Add PDFs or drop them here", "添加 PDF 或拖到此处"),
                        tr(
                            "You can also add bookmarks to one file",
                            "也可为单份 PDF 添加书签和目录",
                        ),
                    );
                    if can_use {
                        add_current = workspace::current_pdf_choice(ui, enabled);
                    }
                });
                return;
            }
            workspace::page_grid_frame().show(ui, |ui| {
                grid.selected = grid.selected.min(paths.len() - 1);
                let footer = workspace::ToolFooter::new(ui, workspace::TOOL_CONTENT_MARGIN);
                let wide = ui.available_width() >= 630.;
                if let Ok(engine) = self.engine {
                    if let Err(err) =
                        grid.update(engine, ctx, paths, passwords, wide || grid.preview_modal)
                    {
                        self.error = Some(err);
                    }
                }
                ui.spacing_mut().item_spacing = egui::vec2(6., 5.);
                ui.spacing_mut().interact_size.y = 28.;
                reset = ui
                    .horizontal_wrapped(|ui| {
                        choose =
                            workspace::accent_text_action(ui, tr("Add PDFs", "添加 PDF")).clicked();
                        if can_use {
                            add_current = workspace::current_pdf_button(ui, enabled);
                        }
                        (remove, clear) = remove_actions(ui, &p);
                        if workspace::text_action(ui, tr("Merge settings", "合并设置"), false, true)
                            .clicked()
                        {
                            grid.settings = Some(Settings::new(options, passwords));
                        }
                        if !wide
                            && workspace::text_action(ui, tr("Preview", "预览"), false, true)
                                .clicked()
                        {
                            grid.preview_modal = true;
                        }
                        let changed = grid.original_order.changed()
                            || options.bookmarks != Bookmarks::Discard
                            || options.contents != Contents::None;
                        grid.zoom.toolbar_end(ui, changed)
                    })
                    .inner;
                let failed = grid.covers.values().any(Result::is_err);
                if let Some((path, error)) =
                    paths.iter().find_map(|path| match grid.covers.get(path) {
                        Some(Err(LoadError::File(error))) => Some((path, error)),
                        _ => None,
                    })
                {
                    let name = path
                        .file_name()
                        .unwrap_or(path.as_os_str())
                        .to_string_lossy();
                    ui.colored_label(
                        p.accent,
                        format!("{} {name}", tr("Cannot read", "无法读取")),
                    )
                    .on_hover_text(error);
                } else if failed {
                    ui.colored_label(
                        p.accent,
                        tr(
                            "Enter source passwords in Merge settings.",
                            "请在「合并设置」中输入源文件密码。",
                        ),
                    );
                } else if self
                    .documents
                    .iter()
                    .any(|doc| doc.dirty() && paths.contains(&doc.path))
                {
                    ui.colored_label(
                        p.accent,
                        tr(
                            "Merge uses saved files. Save your edits in the reader to include them.",
                            "合并使用已保存的文件。若要包含未保存的更改，请先在阅读器中保存。",
                        ),
                    );
                }
                workspace::grid_toolbar_separator(ui);
                let width = ui.available_width();
                let preview_width = (width * 0.26).clamp(174., 300.);
                let height = footer.body_height(ui);
                let grid_width = if wide {
                    width - preview_width - ui.spacing().item_spacing.x
                } else {
                    width
                };
                ui.horizontal_top(|ui| {
                    ui.allocate_ui_with_layout(
                        egui::vec2(grid_width, height),
                        egui::Layout::top_down(egui::Align::Min),
                        |ui| {
                            ui.set_width(grid_width);
                            workspace::thumbnail_background(ui, &p);
                            menu_style::popup(ctx, || grid.file_grid(ui, paths, height, &p));
                        },
                    );
                    if wide {
                        ui.allocate_ui_with_layout(
                            egui::vec2(preview_width, height),
                            egui::Layout::top_down(egui::Align::Min),
                            |ui| {
                                ui.set_width(preview_width);
                                workspace::form_label(ui, tr("Page preview", "页面预览"));
                                grid.preview(ui, &paths[grid.selected], height - 36., &p);
                            },
                        );
                    }
                });
                let total: Option<usize> = paths
                    .iter()
                    .map(|path| {
                        grid.covers
                            .get(path)?
                            .as_ref()
                            .ok()
                            .map(|c| usize::from(c.pages))
                    })
                    .sum();
                let count = paths.len();
                let pages = total.map_or_else(|| "–".to_owned(), |n| n.to_string());
                let status = if crate::localization::chinese_ui() {
                    format!("共 {count} 个文件 · {pages} 页")
                } else {
                    format!("{count} files · {pages} pages")
                };
                let status = if options.output_password.is_some() {
                    format!("{status} · {}", tr("Password protected", "输出已设置密码"))
                } else {
                    status
                };
                save = footer.export(ui, &status, Tool::Merge, !failed);
            });
        });
        if grid.settings.is_some() {
            grid.settings(ctx, paths, passwords, options);
        }
        if grid.preview_modal {
            let dialog = workspace::show_dialog(ctx, "merge-preview", |ui| {
                ui.set_width((ctx.screen_rect().width() - 92.).clamp(220., 500.));
                workspace::dialog_heading(ui, tr("Page preview", "页面预览"));
                grid.preview(
                    ui,
                    &paths[grid.selected],
                    (ctx.screen_rect().height() - 160.).clamp(160., 640.),
                    &p,
                );
                workspace::dialog_footer(ui, |ui| {
                    workspace::dialog_button(ui, tr("Close", "关闭"), false, true).clicked()
                })
            });
            if dialog.dismissed || dialog.inner {
                grid.preview_modal = false;
            }
        }
        if clear {
            self.clear_workspace();
            ctx.request_repaint();
            return;
        }
        if reset {
            grid.original_order.restore(paths);
            *grid = MergeGrid::default();
            *options = Options {
                bookmarks: Bookmarks::Discard,
                output_password: options.output_password.take(),
                ..Default::default()
            };
            self.error = None;
            ctx.request_repaint();
            return;
        }
        if remove {
            grid.original_order.remove(grid.selected);
            let removed = paths.remove(grid.selected);
            if !paths.contains(&removed) {
                passwords.remove(&removed);
                grid.covers.remove(&removed);
            }
            grid.preview = None;
            grid.page = 0;
            grid.selected = grid.selected.min(paths.len().saturating_sub(1));
            if paths.is_empty() {
                options.output_password = None;
                *grid = MergeGrid::default();
            }
        }
        if enabled && !grid.confirming() {
            let dropped = ctx.input_mut(|i| std::mem::take(&mut i.raw.dropped_files));
            if !dropped.is_empty() {
                self.error = self
                    .add_merge_files(ctx, dropped.into_iter().filter_map(|f| f.path).collect())
                    .err();
            }
        }
        if remove {
            ctx.request_repaint();
        }
        if add_current {
            self.add_current_to_merge();
            ctx.request_repaint();
        }
        if choose {
            self.choose_files(FileDialog::pdf().multiple(), |reader, ctx, files| {
                reader.add_merge_files(ctx, files)
            });
        } else if save {
            self.choose_tool_output();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn merge_output_requires_matching_nonempty_passwords() {
        let mut settings = Settings::new(&Options::default(), &HashMap::new());
        assert!(settings.output_error().is_none());
        for invalid in [String::new(), "   ".into(), "a\0b".into(), "中".repeat(43)] {
            settings.options.output_password = Some(invalid.clone().into());
            settings.confirmation = invalid.into();
            assert!(settings.output_error().is_some());
        }
        settings.options.output_password = Some("new password".into());
        assert!(settings.output_error().is_some());
        settings.confirmation = "new password".into();
        assert!(settings.output_error().is_none());
    }

    #[test]
    #[ignore = "requires PDFium 7350"]
    fn only_locked_sources_prompt_for_passwords() {
        let engine = pdf::test_engine();
        let dir = tempfile::tempdir().unwrap();
        let plain = dir.path().join("plain.pdf");
        let locked = dir.path().join("locked.pdf");
        let mut doc = engine.create_new_pdf().unwrap();
        doc.pages_mut()
            .create_page_at_end(pdfium_render::prelude::PdfPagePaperSize::a4())
            .unwrap();
        doc.save_to_file(&plain).unwrap();
        pdf::Document::open(engine, &plain, None)
            .unwrap()
            .save_with_opening_password(engine, &locked, None, None, Some("source-pass"))
            .unwrap();
        let check = |path: &Path, password| {
            render(
                engine,
                &Request {
                    path: path.to_path_buf(),
                    page: None,
                },
                password,
            )
        };
        assert!(check(&plain, None).is_ok());
        assert!(matches!(check(&locked, None), Err(LoadError::Password)));
        assert!(matches!(
            check(&locked, Some("wrong")),
            Err(LoadError::Password)
        ));
        assert!(check(&locked, Some("source-pass")).is_ok());
        assert!(matches!(
            check(&dir.path().join("missing.pdf"), None),
            Err(LoadError::File(_))
        ));
    }

    #[test]
    fn merge_dialog_masks_passwords_and_cancels_edits() {
        let ctx = egui::Context::default();
        crate::localization::install_fonts(&ctx);
        workspace::install_styles(&ctx);
        let paths = [PathBuf::from("ordinary.pdf"), PathBuf::from("locked.pdf")];
        let mut options = Options::default();
        let mut passwords = HashMap::new();
        let mut grid = MergeGrid::default();
        let mut draft = Settings::new(&options, &passwords);
        draft.options.output_password = Some("private-test-value".into());
        draft.confirmation = "private-test-value".into();
        draft
            .passwords
            .insert(paths[1].clone(), "source-secret".into());
        grid.settings = Some(draft);
        grid.covers
            .insert(paths[1].clone(), Err(LoadError::Password));
        let mut draw = |events| {
            ctx.run(
                egui::RawInput {
                    events,
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(800., 750.),
                    )),
                    ..Default::default()
                },
                |ctx| grid.settings(ctx, &paths, &mut passwords, &mut options),
            )
        };
        draw(vec![]);
        let output = draw(vec![]);
        let labels: Vec<_> = output
            .shapes
            .iter()
            .filter_map(|s| match &s.shape {
                egui::Shape::Text(t) => Some(t.galley.text()),
                _ => None,
            })
            .collect();
        assert!(labels.contains(&"locked.pdf"));
        assert!(!labels.contains(&"ordinary.pdf"));
        assert!(!labels.contains(&"private-test-value"));
        assert!(!labels.contains(&"source-secret"));
        draw(vec![egui::Event::Key {
            key: egui::Key::Escape,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        }]);
        assert!(grid.settings.is_none());
        assert!(options.output_password.is_none());
        assert!(passwords.is_empty());
    }
}
