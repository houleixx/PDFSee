use super::localization::tr;
use eframe::egui::{
    self, Color32, Frame, Margin, RichText, Stroke, StrokeKind, TextureHandle, Ui, Vec2,
};

pub struct Palette {
    pub paper: Color32,
    pub rail: Color32,
    pub panel: Color32,
    pub reader: Color32,
    pub rule: Color32,
    pub toolbar_stroke: Stroke,
    pub selected: Color32,
    pub accent: Color32,
    pub primary: Color32,
    pub label: Color32,
    pub secondary_label: Color32,
    pub rail_hover: Color32,
    pub selected_border: Color32,
    pub action_background: Color32,
    pub action_ink: Color32,
    pub action_border: Color32,
    pub icon_accent: Color32,
}

impl Palette {
    pub fn new(context: &egui::Context) -> Self {
        Self::for_dark_mode(context.style().visuals.dark_mode)
    }

    pub(super) fn for_dark_mode(dark: bool) -> Self {
        let [paper, rail, panel, reader, rule, selected, accent, primary, rail_hover, selected_border, action_background, action_ink, action_border, icon_accent] =
            if dark {
                [
                    0x18191b, 0x202124, 0x242528, 0x141517, 0x3b3d42, 0x3d292a, 0xffab9f, 0x803923,
                    0x2a2b2e, 0x79504d, 0x6c5f60, 0xffffff, 0x847475, 0xf18e84,
                ]
            } else {
                [
                    0xfafaf9, 0xe9e9e7, 0xf1f1f0, 0xe1e1df, 0xd6d6d4, 0xf7dedb, 0x98251e, 0xa63927,
                    0xdedfdd, 0xebc3bf, 0xfafafa, 0x141a20, 0xd6d6d4, 0xb52a20,
                ]
            }
            .map(rgb);
        let channel = if dark { 255 } else { 0 };
        Self {
            paper,
            rail,
            panel,
            reader,
            rule,
            toolbar_stroke: Stroke::new(1.0, if dark { rule } else { Color32::from_gray(0xEA) }),
            selected,
            accent,
            primary,
            label: Color32::from_rgba_unmultiplied(channel, channel, channel, 216),
            secondary_label: Color32::from_rgba_unmultiplied(
                channel,
                channel,
                channel,
                if dark { 140 } else { 127 },
            ),
            rail_hover,
            selected_border,
            action_background,
            action_ink,
            action_border,
            icon_accent,
        }
    }

    pub fn frame(&self, fill: Color32, x: i8, y: i8) -> Frame {
        Frame::new()
            .fill(fill)
            .inner_margin(Margin::symmetric(x, y))
    }
}

pub(super) const DIALOG_BACKDROP: Color32 = Color32::from_black_alpha(77);

const CLOSE_SIZE: f32 = 28.0;
const CLOSE_INSET: f32 = 7.0;

pub(super) fn paint_close(painter: &egui::Painter, center: egui::Pos2, stroke: Stroke) {
    for dy in [-4.0, 4.0] {
        painter.line_segment(
            [center + egui::vec2(-4.0, dy), center + egui::vec2(4.0, -dy)],
            stroke,
        );
    }
}

pub(super) fn dialog_close(ui: &mut Ui, bounds: egui::Rect) -> bool {
    let palette = Palette::new(ui.ctx());
    let label = tr("Close", "关闭");
    let close_center = bounds.shrink(CLOSE_INSET + CLOSE_SIZE / 2.0).right_top();
    let close_rect = egui::Rect::from_center_size(close_center, Vec2::splat(CLOSE_SIZE));
    let close = ui.interact(
        close_rect,
        ui.id().with("dialog-close"),
        egui::Sense::click(),
    );
    close.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, label));
    let active = close.hovered() || close.has_focus() || close.is_pointer_button_down_on();
    if active {
        ui.painter().rect_filled(close_rect, 6, palette.rail);
    }
    let stroke = egui::Stroke::new(
        1.35,
        if active {
            palette.label
        } else {
            palette.secondary_label
        },
    );
    paint_close(ui.painter(), close_center, stroke);
    close.on_hover_text(label).clicked()
}

pub(super) fn dialog_frame(context: &egui::Context) -> Frame {
    let border = if context.style().visuals.dark_mode {
        Stroke::NONE
    } else {
        Stroke::new(0.5, Color32::from_rgb(218, 215, 209))
    };
    Frame::popup(&context.style())
        .fill(Palette::new(context).paper)
        .stroke(border)
        .shadow(egui::epaint::Shadow::NONE)
        .corner_radius(12)
        .inner_margin(24)
}

pub(super) struct DialogResponse<T> {
    pub inner: T,
    pub dismissed: bool,
    pub backdrop_clicked: bool,
    pub is_top_modal: bool,
}

pub(super) fn show_dialog<T>(
    context: &egui::Context,
    id: &'static str,
    content: impl FnOnce(&mut Ui) -> T,
) -> DialogResponse<T> {
    show_dialog_with_close(context, id, true, content)
}

pub(super) fn show_dialog_with_close<T>(
    context: &egui::Context,
    id: &'static str,
    can_close: bool,
    content: impl FnOnce(&mut Ui) -> T,
) -> DialogResponse<T> {
    let frame = dialog_frame(context);
    let mut close = false;
    let modal = egui::Modal::new(egui::Id::new(id))
        .frame(frame)
        .backdrop_color(DIALOG_BACKDROP)
        .show(context, |ui| {
            let inner = content(ui);
            // Auto-sized dialogs only know their actual right edge after layout.
            if can_close {
                close = dialog_close(ui, frame.fill_rect(ui.min_rect()));
            }
            inner
        });
    DialogResponse {
        dismissed: can_close && (dialog_escape(&modal) || close),
        backdrop_clicked: modal.backdrop_response.clicked(),
        is_top_modal: modal.is_top_modal,
        inner: modal.inner,
    }
}

// Escape dismisses a dropdown first, matching egui's modal keyboard behavior.
pub(super) fn dialog_escape<T>(modal: &egui::ModalResponse<T>) -> bool {
    modal.is_top_modal
        && !modal.any_popup_open
        && modal
            .response
            .ctx
            .input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape))
}

#[cfg(test)]
pub(super) fn assert_modal_dismissal(mut show: impl FnMut(&egui::Context) -> bool) {
    let ctx = egui::Context::default();
    crate::localization::install_fonts(&ctx);
    let mut frame = |events| {
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(800., 600.),
            )),
            events,
            ..Default::default()
        };
        let mut visible = false;
        let _ = ctx.run(input, |ctx| visible = show(ctx));
        visible
    };
    let pos = egui::pos2(4., 4.);
    let click = |pressed| egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    frame(vec![]);
    frame(vec![egui::Event::PointerMoved(pos)]);
    frame(vec![]);
    frame(vec![egui::Event::PointerMoved(pos), click(true)]);
    assert!(frame(vec![click(false)]));
    assert!(!frame(vec![egui::Event::Key {
        key: egui::Key::Escape,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: egui::Modifiers::NONE,
    }]));
}

pub(super) fn dialog_heading(ui: &mut Ui, title: &str) {
    // Leave room for the corner button even when a long title wraps.
    Frame::new()
        .inner_margin(Margin {
            right: 20,
            ..Default::default()
        })
        .show(ui, |ui| {
            ui.label(
                RichText::new(title)
                    .size(18.0)
                    .family(egui::FontFamily::Name("ui-bold".into()))
                    .color(Palette::new(ui.ctx()).label),
            );
        });
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub enum Tool {
    Reader,
    Merge,
    Split,
    Compress,
    Extract,
    Organize,
    Watermark,
    Seal,
    Pages,
    LongImage,
    ImagePdf,
    Slides,
    Word,
    Images,
    Office,
}

macro_rules! rail_icon {
    ($name:literal) => {
        include_bytes!(concat!("../../../resources/icons/sidebar/", $name, ".png"))
    };
}

macro_rules! toolbar_icon {
    ($name:literal) => {
        include_bytes!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/resources/icons/toolbar/",
            $name,
            ".png"
        ))
    };
}

pub(crate) use toolbar_icon;
pub(super) const INSERT_SEAL_ICON: &[u8] = rail_icon!("stamp");

impl Tool {
    pub const GROUPS: [((&'static str, &'static str), &'static [Self]); 4] = [
        (("Workspace", "工作区"), &[Self::Reader]),
        (
            ("Page tools", "页面工具"),
            &[
                Self::Merge,
                Self::Split,
                Self::Extract,
                Self::Organize,
                Self::Watermark,
                Self::Seal,
                Self::Compress,
            ],
        ),
        (
            ("PDF conversion", "PDF 转换"),
            &[
                Self::Pages,
                Self::LongImage,
                Self::ImagePdf,
                Self::Slides,
                Self::Word,
            ],
        ),
        (("Create PDF", "生成 PDF"), &[Self::Images, Self::Office]),
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Reader => tr("Read PDF", "阅读 PDF"),
            Self::Merge => tr("Merge PDFs", "合并 PDF"),
            Self::Compress => tr("Compress PDF", "压缩 PDF"),
            Self::Split => tr("Split PDF", "拆分 PDF"),
            Self::Extract => tr("Extract Pages", "提取页面"),
            Self::Organize => tr("Organize Pages", "整理页面"),
            Self::Seal => tr("Cross-page Seal", "骑缝章"),
            Self::Watermark => tr("Add Watermark", "添加水印"),
            Self::Pages => tr("PDF to Images", "PDF 逐页转图"),
            Self::LongImage => tr("PDF to Long Image", "PDF 转长图"),
            Self::ImagePdf => tr("Rasterize PDF", "PDF 转纯图 PDF"),
            Self::Slides => tr("PDF to PowerPoint", "PDF 转 PPT"),
            Self::Word => tr("PDF to Word", "PDF 转 Word"),
            Self::Images => tr("Images to PDF", "图片转 PDF"),
            Self::Office => tr("Documents to PDF", "文档转 PDF"),
        }
    }

    pub fn description(self) -> &'static str {
        match self {
            Self::Reader => "",
            Self::Merge => tr(
                "Combine multiple PDFs into one file.",
                "拖动缩略图调整文件顺序，合并为一份 PDF。",
            ),
            Self::Compress => tr(
                "Save a smaller copy and keep text searchable.",
                "另存较小的副本，保留已有的可搜索文字。",
            ),
            Self::Split => tr(
                "Split manually, by page count or by range.",
                "手动设置分割线，或按页数、页码范围拆分 PDF。",
            ),
            Self::Extract => tr(
                "Save a selected range as a new PDF.",
                "将指定页面提取为一份新 PDF。",
            ),
            Self::Organize => tr(
                "Reorder pages and adjust their orientation.",
                "按指定顺序重排页面，并可调整输出方向。",
            ),
            Self::Seal => tr(
                "Split a seal across page edges.",
                "将印章分片盖在多页 PDF 的边缘。",
            ),
            Self::Watermark => tr(
                "Add a text or image watermark to PDF pages.",
                "为 PDF 页面添加文字或图片水印。",
            ),
            Self::Pages => tr(
                "Export each selected page as an image.",
                "将指定页面逐页导出为图片。",
            ),
            Self::LongImage => tr(
                "Join selected pages into one tall image.",
                "将指定页面合成一张长图。",
            ),
            Self::ImagePdf => tr(
                "Export selected pages as an image-only PDF.",
                "将指定页面导出为纯图 PDF。",
            ),
            Self::Slides => tr(
                "Convert PDF pages to PowerPoint slides.",
                "将 PDF 页面转换为 PPT 幻灯片。",
            ),
            Self::Word => tr(
                "Export PDF text to a Word document.",
                "将 PDF 文字导出为可编辑的 Word 文档。",
            ),
            Self::Images => tr(
                "Combine images into a single PDF.",
                "将多张图片合成为一份 PDF。",
            ),
            Self::Office => tr("Convert a document to PDF.", "将文档转换为 PDF。"),
        }
    }

    pub fn export_action(self) -> &'static str {
        match self {
            Self::Reader | Self::Watermark => unreachable!("this workspace has its own actions"),
            Self::Seal => tr("Save sealed copy", "另存盖章副本"),
            Self::Merge => tr("Merge and Save", "合并并保存"),
            Self::Compress => tr("Compress and Save", "压缩并另存为"),
            Self::Split => tr("Split and save", "拆分并保存"),
            Self::Extract => tr("Extract and Save", "提取并保存"),
            Self::Organize => tr("Save Organized PDF", "保存整理后的 PDF"),
            Self::Pages => tr("Choose Folder and Export", "选择目录并导出"),
            Self::LongImage => tr("Save Long Image", "保存长图"),
            Self::ImagePdf => tr("Save Image-only PDF", "保存纯图 PDF"),
            Self::Slides => tr("Save PowerPoint", "保存 PPT"),
            Self::Word => tr("Save Word Document", "保存 Word"),
            Self::Images | Self::Office => tr("Convert and Save", "转换并保存"),
        }
    }

    pub fn icon(self) -> &'static [u8] {
        match self {
            Self::Reader => rail_icon!("book-open"),
            Self::Merge => rail_icon!("layers"),
            Self::Compress => rail_icon!("compress"),
            Self::Split => rail_icon!("scissors"),
            Self::Extract => rail_icon!("files"),
            Self::Organize => rail_icon!("layout-grid"),
            Self::Seal => rail_icon!("seam-seal"),
            Self::Watermark => rail_icon!("watermark"),
            Self::Pages => rail_icon!("images"),
            Self::LongImage => rail_icon!("rectangle-vertical"),
            Self::ImagePdf => rail_icon!("file-image"),
            Self::Slides => rail_icon!("presentation"),
            Self::Word => rail_icon!("file-text"),
            Self::Images => rail_icon!("image-plus"),
            Self::Office => rail_icon!("file-type"),
        }
    }
}

// The texture cache and tint check use the address of each embedded asset.
pub(super) static NOTE_MARKER: &[u8] = include_bytes!("../../../resources/icons/pdfsee-note.png");

pub(super) static LOGO: &[u8] = include_bytes!("../../../resources/icons/pdfsee-icon.png");

pub(super) fn texture(context: &egui::Context, bytes: &'static [u8]) -> TextureHandle {
    let key = egui::Id::new(("workspace-icon", bytes.as_ptr() as usize));
    let cached = context.data(|data| data.get_temp::<TextureHandle>(key));
    cached.unwrap_or_else(|| {
        let mut pixels = image::load_from_memory(bytes)
            .expect("embedded workspace icon")
            .into_rgba8();
        if !std::ptr::eq(bytes, LOGO) && !std::ptr::eq(bytes, NOTE_MARKER) {
            for pixel in pixels.pixels_mut() {
                pixel.0[..3].fill(255);
            }
        }
        let image = egui::ColorImage::from_rgba_unmultiplied(
            [pixels.width() as usize, pixels.height() as usize],
            pixels.as_raw(),
        );
        let handle = context.load_texture("workspace-icon", image, egui::TextureOptions::LINEAR);
        context.data_mut(|data| data.insert_temp(key, handle.clone()));
        handle
    })
}

pub fn image(context: &egui::Context, bytes: &'static [u8], size: f32) -> egui::Image<'static> {
    egui::Image::new((texture(context, bytes).id(), Vec2::splat(size)))
        .fit_to_exact_size(Vec2::splat(size))
}

pub const READER_CONTROL_WIDTH: f32 = 27.0;

fn control_button(ui: &Ui, icon: &'static [u8]) -> egui::Button<'static> {
    let image = image(ui.ctx(), icon, 16.0).tint(ui.visuals().text_color());
    egui::Button::image(image).min_size(Vec2::splat(READER_CONTROL_WIDTH))
}

pub fn control(ui: &mut Ui, icon: &'static [u8], label: &str) -> egui::Response {
    let button = control_button(ui, icon);
    ui.add(button_surface(button, Color32::TRANSPARENT, Stroke::NONE))
        .on_hover_text(label)
}

pub fn toggle_control(
    ui: &mut Ui,
    icon: &'static [u8],
    label: &str,
    selected: bool,
) -> egui::Response {
    let palette = Palette::new(ui.ctx());
    let (button, fill) = if selected {
        (
            egui::Button::image(image(ui.ctx(), icon, 16.0).tint(palette.icon_accent))
                .min_size(Vec2::splat(READER_CONTROL_WIDTH)),
            palette.selected,
        )
    } else {
        (control_button(ui, icon), Color32::TRANSPARENT)
    };
    ui.add(button_surface(button, fill, Stroke::NONE))
        .on_hover_text(label)
}

pub fn reader_menu(
    ui: &mut Ui,
    icon: &'static [u8],
    contents: impl FnOnce(&mut Ui),
) -> egui::Response {
    let background = ui.painter().add(egui::Shape::Noop);
    let menu = egui::menu::menu_custom_button(ui, control_button(ui, icon).frame(false), contents);
    let response = menu.response;
    if response.enabled() {
        let palette = Palette::new(ui.ctx());
        let (hover, press) = button_feedback(Color32::TRANSPARENT, palette.rail_hover, false);
        let fill = if menu.inner.is_some() || response.is_pointer_button_down_on() {
            press
        } else if response.hovered() {
            hover
        } else {
            Color32::TRANSPARENT
        };
        ui.painter().set(
            background,
            egui::Shape::rect_filled(response.rect, BUTTON_CORNER_RADIUS, fill),
        );
        if menu.inner.is_none() {
            button_focus(ui, &response, BUTTON_CORNER_RADIUS);
        }
    }
    response
}

#[derive(Clone, Copy)]
pub struct SidebarWidth {
    key: &'static str,
    default: f32,
    min: f32,
    max: f32,
    value: f32,
}

impl SidebarWidth {
    pub fn load(
        storage: Option<&dyn eframe::Storage>,
        key: &'static str,
        default: f32,
        min: f32,
        max: f32,
    ) -> Self {
        let value = storage
            .and_then(|storage| storage.get_string(key))
            .and_then(|value| value.parse::<f32>().ok())
            .filter(|value| value.is_finite())
            .map_or(default, |value| value.clamp(min, max));
        Self {
            key,
            default,
            min,
            max,
            value,
        }
    }

    pub fn save(self, storage: &mut dyn eframe::Storage) {
        storage.set_string(self.key, self.value.to_string());
    }

    pub fn show(
        mut self,
        context: &egui::Context,
        frame: Frame,
        contents: impl FnOnce(&mut Ui),
    ) -> Self {
        let available = context.available_rect();
        let edge = available.left() + self.value.min(available.width());
        let handle = egui::Rect::from_min_max(
            egui::pos2(edge - 6.0, available.top()),
            egui::pos2(edge, available.bottom()),
        );
        egui::SidePanel::left(self.key)
            .exact_width(self.value)
            .resizable(false)
            .frame(frame)
            .show(context, |ui| {
                contents(ui);
                let divider = ui.interact(
                    handle,
                    ui.id().with("resize"),
                    egui::Sense::click_and_drag(),
                );
                if divider.hovered() || divider.dragged() {
                    context.set_cursor_icon(egui::CursorIcon::ResizeHorizontal);
                }
                let next = if divider.double_clicked_by(egui::PointerButton::Primary) {
                    self.default
                } else if divider.dragged_by(egui::PointerButton::Primary) {
                    let delta = if divider.drag_started() {
                        context.input(|input| {
                            match (input.pointer.press_origin(), input.pointer.interact_pos()) {
                                (Some(start), Some(current)) => current.x - start.x,
                                _ => 0.0,
                            }
                        })
                    } else {
                        divider.drag_delta().x
                    };
                    (self.value + delta).clamp(self.min, self.max)
                } else {
                    return;
                };
                if self.value != next {
                    self.value = next;
                    context.request_repaint();
                }
            });
        self
    }
}

fn rgb(value: u32) -> Color32 {
    Color32::from_rgb((value >> 16) as u8, (value >> 8) as u8, value as u8)
}

const RESET_SIZE: Vec2 = Vec2::new(72., 28.);

fn reset_button(ui: &mut Ui, changed: bool) -> bool {
    ui.add_enabled(changed, |ui: &mut Ui| {
        action(
            ui,
            toolbar_icon!("rotate-cw"),
            tr("Reset", "重置"),
            RESET_SIZE,
            ActionStyle::MirroredIcon,
        )
    })
    .on_hover_text(tr(
        "Reset this tool and keep the files",
        "重置当前工具，保留文件",
    ))
    .clicked()
}

pub(super) fn settings_heading(ui: &mut Ui, title: &str, changed: bool) -> bool {
    heading_with_reset(ui, form_title(title), changed)
}

pub(super) fn heading_with_reset(ui: &mut Ui, title: RichText, changed: bool) -> bool {
    let reset = ui
        .horizontal(|ui| {
            ui.set_height(RESET_SIZE.y);
            ui.label(title);
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                reset_button(ui, changed)
            })
            .inner
        })
        .inner;
    ui.add_space(4.);
    reset
}

pub(super) fn remove_all_button(ui: &mut Ui) -> egui::Response {
    text_action(ui, tr("Remove all", "移除全部"), false, true)
}

pub(super) fn source_close_id() -> egui::Id {
    egui::Id::new("remove-tool-source")
}

fn source_close_button(ui: &mut Ui, rect: egui::Rect) -> bool {
    let response = ui.interact(rect, source_close_id(), egui::Sense::click());
    let p = Palette::new(ui.ctx());
    let pressed = response.is_pointer_button_down_on();
    let hovered = response.hovered() || pressed;
    if hovered {
        ui.painter().rect_filled(
            egui::Rect::from_center_size(rect.center(), Vec2::splat(20.)),
            5,
            if pressed { p.rule } else { p.rail_hover },
        );
    }
    button_focus(ui, &response, 5);
    let ink = if hovered { p.label } else { p.secondary_label };
    paint_close(ui.painter(), rect.center(), Stroke::new(1.2, ink));
    response.widget_info(|| {
        egui::WidgetInfo::labeled(
            egui::WidgetType::Button,
            response.enabled(),
            tr("Remove PDF", "移除 PDF"),
        )
    });
    response
        .on_hover_text(tr(
            "Remove from this tool only. Keep the PDF open in the reader.",
            "仅从当前工具移除，阅读器中的 PDF 保持打开",
        ))
        .clicked()
}

pub(super) fn form_source_removed(ui: &mut Ui, name: &str) -> bool {
    ui.horizontal(|ui| {
        ui.label(tr("Source PDF:", "源 PDF："));
        let width = (ui.available_width() - 22. - ui.spacing().item_spacing.x).max(1.);
        ui.allocate_ui(egui::vec2(width, 22.), |ui| {
            ui.add(egui::Label::new(name).truncate())
                .on_hover_text(name);
        });
        let (_, rect) = ui.allocate_space(Vec2::splat(22.));
        source_close_button(ui, rect)
    })
    .inner
}

pub(super) enum DocumentAction {
    Remove,
    Replace,
}

pub(super) fn document_bar(ui: &mut Ui, name: &str) -> Option<DocumentAction> {
    let palette = Palette::new(ui.ctx());
    let replace_label = tr("Replace PDF…", "更换 PDF…");
    let height = 26.0;
    let icons_only = ui.available_width() < 300.;
    let replace_width = text_action_width(ui, replace_label, false) + 19.;
    let actions_width = if icons_only { 32. } else { replace_width };
    let name_font = egui::TextStyle::Body.resolve(ui.style());
    let name_width = ui
        .painter()
        .layout_no_wrap(name.to_owned(), name_font.clone(), palette.label)
        .size()
        .x
        .ceil()
        .min(
            (ui.available_width() - actions_width - 58. - 2. * ui.spacing().item_spacing.x)
                .clamp(0.0, 340.0),
        );
    let (tab, _) =
        ui.allocate_exact_size(egui::vec2(name_width + 58.0, height), egui::Sense::hover());
    let badge = egui::Rect::from_center_size(
        egui::pos2(tab.left() + 16.0, tab.center().y),
        egui::vec2(21.0, 15.0),
    );
    ui.painter().rect_filled(badge, 3, palette.accent);
    ui.painter().text(
        badge.center(),
        egui::Align2::CENTER_CENTER,
        "PDF",
        egui::FontId::proportional(9.0),
        palette.paper,
    );
    let name_rect = egui::Rect::from_min_size(
        tab.min + egui::vec2(32.0, 0.0),
        egui::vec2(name_width, height),
    );
    let mut name_layout =
        egui::text::LayoutJob::simple(name.to_owned(), name_font, palette.label, name_width);
    name_layout.wrap.max_rows = 1;
    name_layout.wrap.break_anywhere = true;
    let galley = ui.painter().layout_job(name_layout);
    let ink_center = galley.rows.first().map_or(galley.size().y * 0.5, |row| {
        row.visuals.mesh_bounds.center().y
    });
    ui.painter().with_clip_rect(name_rect).galley(
        egui::pos2(name_rect.left(), name_rect.center().y - ink_center),
        galley,
        palette.label,
    );
    ui.interact(
        name_rect,
        ui.id().with("tool-source-name"),
        egui::Sense::hover(),
    )
    .on_hover_text(name);
    let close_rect = egui::Rect::from_center_size(
        egui::pos2(tab.right() - 13.0, tab.center().y),
        Vec2::splat(22.0),
    );
    let close = source_close_button(ui, close_rect);
    let replace = replace_pdf_button(ui, replace_label, icons_only).clicked();
    if close {
        Some(DocumentAction::Remove)
    } else if replace {
        Some(DocumentAction::Replace)
    } else {
        None
    }
}

pub(super) fn thumbnail_background(ui: &Ui, palette: &Palette) {
    ui.painter().rect_filled(ui.max_rect(), 6, palette.panel);
}

pub(super) fn grid_toolbar_separator(ui: &mut Ui) {
    // Match the gap between the header controls and the toolbar.
    let spacing = (12. - ui.spacing().item_spacing.y).max(0.);
    ui.add(
        egui::Separator::default()
            .horizontal()
            .spacing(2. * spacing),
    );
}

pub(super) fn page_grid_frame() -> egui::Frame {
    egui::Frame::new().inner_margin(egui::Margin {
        top: 2,
        ..egui::Margin::same(TOOL_CONTENT_MARGIN)
    })
}

pub(super) fn outline_button<'a>(
    label: &'a str,
    palette: &Palette,
    size: egui::Vec2,
) -> impl egui::Widget + 'a {
    button_surface(
        egui::Button::new(label).min_size(size),
        palette.action_background,
        egui::Stroke::new(1.0, palette.action_border),
    )
}

pub const TOOL_CONTENT_MARGIN: i8 = 18;
pub const BUTTON_CORNER_RADIUS: u8 = 6;
pub(super) const DIALOG_BUTTON_HEIGHT: f32 = 32.0;

fn shade_button(fill: Color32, strength: f32) -> Color32 {
    let shade = |channel: u8| (f32::from(channel) * strength).round() as u8;
    Color32::from_rgb(shade(fill.r()), shade(fill.g()), shade(fill.b()))
}

pub(super) fn button_feedback(fill: Color32, hover: Color32, primary: bool) -> (Color32, Color32) {
    if fill == Color32::TRANSPARENT {
        (hover, shade_button(hover, 0.9))
    } else if primary {
        (shade_button(fill, 0.79), shade_button(fill, 0.68))
    } else {
        (shade_button(fill, 0.95), shade_button(fill, 0.87))
    }
}

pub fn button_surface(
    button: egui::Button<'_>,
    fill: Color32,
    border: Stroke,
) -> impl egui::Widget + '_ {
    move |ui: &mut Ui| {
        let palette = Palette::for_dark_mode(ui.visuals().dark_mode);
        let (hover, press) = button_feedback(fill, palette.rail_hover, fill == palette.primary);
        ui.scope(|ui| {
            let widgets = &mut ui.visuals_mut().widgets;
            if fill == Color32::TRANSPARENT {
                widgets.noninteractive.weak_bg_fill = fill;
                widgets.noninteractive.bg_stroke = border;
            }
            for (visual, color) in [
                (&mut widgets.inactive, fill),
                (&mut widgets.hovered, hover),
                (&mut widgets.active, press),
                (&mut widgets.open, press),
            ] {
                visual.weak_bg_fill = color;
                visual.bg_stroke = border;
                visual.expansion = 0.0;
            }
            let response = ui.add(button.corner_radius(BUTTON_CORNER_RADIUS));
            button_focus(ui, &response, BUTTON_CORNER_RADIUS);
            response
        })
        .inner
    }
}

pub fn button_focus(ui: &Ui, response: &egui::Response, radius: u8) {
    if response.enabled()
        && response.has_focus()
        && !response.hovered()
        && !response.is_pointer_button_down_on()
    {
        ui.painter().rect_stroke(
            response.rect.shrink(2.0),
            radius.saturating_sub(2),
            ui.visuals().selection.stroke,
            StrokeKind::Inside,
        );
    }
}

pub(super) fn action_font(ui: &Ui, primary: bool) -> egui::FontId {
    if primary {
        if let Some(font) = ui
            .style()
            .text_styles
            .get(&egui::TextStyle::Name("primary-action".into()))
        {
            return font.clone();
        }
    }
    egui::TextStyle::Button.resolve(ui.style())
}

fn action_colors(
    palette: &Palette,
    dark: bool,
    primary: bool,
    enabled: bool,
) -> (Color32, Color32, Stroke) {
    if !enabled {
        let ink = if dark { rgb(0xa9a5a5) } else { rgb(0x575c61) };
        (palette.panel, ink, Stroke::new(1.0, palette.action_border))
    } else if primary {
        (palette.primary, Color32::WHITE, Stroke::NONE)
    } else {
        (
            palette.action_background,
            palette.action_ink,
            Stroke::new(1.0, palette.action_border),
        )
    }
}

/// The tool body may already have the standard inset. Keep the divider and
/// button baseline anchored to the panel regardless of the scrolling content.
pub(super) struct ToolFooter {
    bounds: egui::Rect,
    compact: bool,
}

impl ToolFooter {
    const BUTTON_HEIGHT: f32 = 34.;
    const PADDING: f32 = 10.;
    const STATUS_HEIGHT: f32 = 22.;

    pub fn new(ui: &Ui, inset: i8) -> Self {
        let mut bounds = ui.max_rect().expand(f32::from(inset));
        let compact = bounds.width() < 550.;
        bounds.min.y = bounds.bottom()
            - Self::BUTTON_HEIGHT
            - 2. * Self::PADDING
            - if compact { Self::STATUS_HEIGHT } else { 0. };
        Self { bounds, compact }
    }

    pub fn body_height(&self, ui: &Ui) -> f32 {
        (self.bounds.top() - ui.cursor().top() - ui.spacing().item_spacing.y).max(0.)
    }

    pub fn show(&self, ui: &mut Ui, status: &str, buttons: impl FnOnce(&mut Ui)) {
        let p = Palette::new(ui.ctx());
        ui.painter().rect_filled(self.bounds, 0, p.paper);
        let content = self
            .bounds
            .shrink2(egui::vec2(f32::from(TOOL_CONTENT_MARGIN), Self::PADDING));
        ui.painter().hline(
            content.x_range(),
            self.bounds.top(),
            Stroke::new(1., p.rule),
        );
        let mut row = content;
        row.min.y = row.bottom() - Self::BUTTON_HEIGHT;
        let mut actions = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(row)
                .layout(egui::Layout::right_to_left(egui::Align::Center)),
        );
        actions.spacing_mut().button_padding = egui::vec2(12., 6.);
        actions.spacing_mut().item_spacing.x = 8.;
        buttons(&mut actions);
        if !status.is_empty() {
            let mut region = content;
            if self.compact {
                region.max.y = row.top() - 4.;
            } else {
                region.max.x = actions.available_rect_before_wrap().right();
            }
            if region.width() > 0. {
                let mut info = ui.new_child(
                    egui::UiBuilder::new()
                        .max_rect(region)
                        .layout(egui::Layout::left_to_right(egui::Align::Center)),
                );
                info.add(
                    egui::Label::new(RichText::new(status).size(12.).color(p.secondary_label))
                        .truncate(),
                )
                .on_hover_text(status);
            }
        }
    }

    pub fn button(ui: &mut Ui, label: &str, primary: bool, enabled: bool) -> bool {
        let p = Palette::new(ui.ctx());
        let (fill, ink, border) = action_colors(&p, ui.visuals().dark_mode, primary, enabled);
        let button = egui::Button::new(
            RichText::new(label)
                .font(action_font(ui, primary))
                .color(ink),
        )
        .min_size(egui::vec2(0., Self::BUTTON_HEIGHT))
        .truncate();
        ui.add_enabled(enabled, button_surface(button, fill, border))
            .clicked()
    }

    pub fn save_buttons(ui: &mut Ui, can_save: bool, can_copy: bool) -> (bool, bool) {
        let label = if ui.available_width() < 360. {
            tr("Save changes", "保存到原文档")
        } else {
            tr("Save to Current Document", "保存到原文档")
        };
        let save = Self::button(ui, label, true, can_save);
        let copy = Self::button(ui, tr("Save As…", "另存为…"), false, can_copy);
        (save, copy)
    }

    pub fn export(&self, ui: &mut Ui, status: &str, tool: Tool, enabled: bool) -> bool {
        let mut clicked = false;
        self.show(ui, status, |ui| {
            clicked = Self::button(ui, tool.export_action(), true, enabled);
        });
        clicked
    }
}

pub(super) fn text_action_width(ui: &Ui, label: &str, primary: bool) -> f32 {
    let width = ui
        .painter()
        .layout_no_wrap(
            label.to_owned(),
            action_font(ui, primary),
            ui.visuals().text_color(),
        )
        .size()
        .x;
    (width + 20.).max(52.)
}

pub(super) fn text_action(
    ui: &mut Ui,
    label: &str,
    primary: bool,
    enabled: bool,
) -> egui::Response {
    let palette = Palette::new(ui.ctx());
    let colors = action_colors(
        &palette,
        ui.visuals().dark_mode,
        primary,
        enabled && ui.is_enabled(),
    );
    styled_text_action(ui, label, primary, enabled, colors, 0.)
}

pub(super) fn accent_text_action(ui: &mut Ui, label: &str) -> egui::Response {
    let p = Palette::new(ui.ctx());
    let colors = (p.selected, p.accent, Stroke::new(1., p.selected_border));
    styled_text_action(ui, label, false, true, colors, 8.)
}

fn styled_text_action(
    ui: &mut Ui,
    label: &str,
    primary: bool,
    enabled: bool,
    (fill, ink, border): (Color32, Color32, Stroke),
    extra_width: f32,
) -> egui::Response {
    let text = RichText::new(label)
        .font(action_font(ui, primary))
        .color(ink);
    let size = Vec2::new(text_action_width(ui, label, primary) + extra_width, 28.);
    ui.allocate_ui_with_layout(
        size,
        egui::Layout::left_to_right(egui::Align::Center),
        |ui| {
            ui.add_enabled(
                enabled,
                button_surface(egui::Button::new(text).min_size(size), fill, border),
            )
        },
    )
    .inner
}

fn plus_bars(rect: egui::Rect, scale: f32) -> [egui::Rect; 2] {
    // Keep both strokes on whole device pixels, even beside fractional-width text.
    let size = rect.width() * scale;
    let thickness = (size / 12.).round().max(1.);
    let arm = ((size * 2. / 3. - thickness) / 2.).round();
    let origin = (rect.center().to_vec2() * scale - Vec2::splat(thickness / 2.)).round();
    let core = egui::Rect::from_min_size(origin.to_pos2() / scale, Vec2::splat(thickness / scale));
    [
        core.expand2(egui::vec2(arm / scale, 0.)),
        core.expand2(egui::vec2(0., arm / scale)),
    ]
}

pub(super) fn feedback_link(ui: &mut Ui, compact: bool) -> egui::Response {
    let palette = Palette::new(ui.ctx());
    let label = tr("Feedback", "反馈");
    let font = action_font(ui, false);
    let galley = ui
        .painter()
        .layout_no_wrap(label.into(), font, Color32::PLACEHOLDER);
    let width = if compact {
        28.
    } else {
        galley.size().x.ceil() + 31.
    };
    let (rect, response) = ui.allocate_exact_size(egui::vec2(width, 26.), egui::Sense::click());
    let active = response.hovered() || response.has_focus() || response.is_pointer_button_down_on();
    let ink = if active {
        palette.icon_accent
    } else {
        palette.label
    };
    let icon = egui::Rect::from_center_size(
        egui::pos2(rect.left() + 14., rect.center().y),
        Vec2::splat(16.),
    );
    image(ui.ctx(), toolbar_icon!("message-square-text"), 16.)
        .tint(ink)
        .paint_at(ui, icon);
    if !compact {
        let pos = egui::pos2(icon.right() + 5., rect.center().y - galley.size().y / 2.);
        ui.painter().galley(pos, galley, ink);
    }
    response
        .widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Link, ui.is_enabled(), label));
    button_focus(ui, &response, BUTTON_CORNER_RADIUS);
    let response = response.on_hover_cursor(egui::CursorIcon::PointingHand);
    if compact {
        response.on_hover_text(label)
    } else {
        response
    }
}

fn replace_pdf_button(ui: &mut Ui, label: &str, compact: bool) -> egui::Response {
    let icon = toolbar_icon!("folder-open");
    if compact {
        let palette = Palette::new(ui.ctx());
        let button = egui::Button::image(image(ui.ctx(), icon, 14.).tint(palette.icon_accent))
            .min_size(Vec2::splat(26.));
        return ui
            .add(button_surface(
                button,
                palette.action_background,
                Stroke::new(1., palette.action_border),
            ))
            .on_hover_text(label);
    }
    let width = text_action_width(ui, label, false) + 19.;
    action(
        ui,
        icon,
        label,
        egui::vec2(width, 26.),
        ActionStyle::AccentIcon,
    )
}

pub(super) enum ActionStyle {
    Selected,
    Normal,
    MirroredIcon,
    AccentIcon,
    Primary,
}

pub(super) fn action(
    ui: &mut Ui,
    icon: &'static [u8],
    label: &str,
    size: Vec2,
    style: ActionStyle,
) -> egui::Response {
    let primary = matches!(style, ActionStyle::Primary);
    let palette = Palette::new(ui.ctx());
    let (rect, response) = ui.allocate_exact_size(size, egui::Sense::click());
    let enabled = ui.is_enabled();
    let (fill, ink, border) = match style {
        ActionStyle::Selected => (
            palette.selected,
            palette.accent,
            Stroke::new(1., palette.selected_border),
        ),
        _ => action_colors(&palette, ui.visuals().dark_mode, primary, enabled),
    };
    let (hover, press) = button_feedback(fill, palette.rail_hover, primary);
    let fill = if enabled && response.is_pointer_button_down_on() {
        press
    } else if enabled && response.hovered() {
        hover
    } else {
        fill
    };
    let painter = ui.painter().with_clip_rect(rect);
    painter.rect(rect, BUTTON_CORNER_RADIUS, fill, border, StrokeKind::Inside);
    let font = action_font(ui, primary);
    let galley = painter.layout_no_wrap(label.to_owned(), font, ink);
    let content_left = rect.center().x - (19.0 + galley.size().x) / 2.0;
    let icon_rect = egui::Rect::from_center_size(
        egui::pos2(content_left + 7.0, rect.center().y),
        Vec2::splat(14.0),
    );
    let tint = if matches!(style, ActionStyle::AccentIcon) && enabled {
        palette.icon_accent
    } else {
        ink
    };
    let mut uv = egui::Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1., 1.));
    if matches!(style, ActionStyle::MirroredIcon) {
        std::mem::swap(&mut uv.min.x, &mut uv.max.x);
    }
    painter.image(texture(ui.ctx(), icon).id(), icon_rect, uv, tint);
    let top = rect.center().y - galley.size().y / 2.0;
    painter.galley(egui::pos2(content_left + 19.0, top), galley, ink);
    response.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, enabled, label));
    button_focus(ui, &response, BUTTON_CORNER_RADIUS);
    response
}

fn selected_rail_icon(
    context: &egui::Context,
    bytes: &'static [u8],
    foreground: Color32,
    background: Color32,
    pixels: u32,
) -> TextureHandle {
    let key = egui::Id::new((
        "selected-rail-icon",
        bytes.as_ptr() as usize,
        foreground,
        background,
        pixels,
    ));
    if let Some(texture) = context.data(|data| data.get_temp::<TextureHandle>(key)) {
        return texture;
    }

    let mask = image::load_from_memory(bytes)
        .expect("embedded rail icon")
        .into_rgba8();
    let coverage = image::GrayImage::from_fn(mask.width(), mask.height(), |x, y| {
        image::Luma([mask.get_pixel(x, y)[3]])
    });
    let coverage = image::imageops::resize(
        &coverage,
        pixels,
        pixels,
        image::imageops::FilterType::Triangle,
    );
    // Composite coverage in sRGB before uploading so edge pixels blend into the selected row.
    let colors = coverage
        .pixels()
        .map(|pixel| {
            let alpha = u16::from(pixel[0]);
            let blend = |ink: u8, fill: u8| {
                ((u16::from(ink) * alpha + u16::from(fill) * (255 - alpha) + 127) / 255) as u8
            };
            Color32::from_rgb(
                blend(foreground.r(), background.r()),
                blend(foreground.g(), background.g()),
                blend(foreground.b(), background.b()),
            )
        })
        .collect();
    let texture = context.load_texture(
        "selected-rail-icon",
        egui::ColorImage {
            size: [pixels as usize; 2],
            pixels: colors,
        },
        egui::TextureOptions::NEAREST,
    );
    context.data_mut(|data| data.insert_temp(key, texture.clone()));
    texture
}

pub fn paint_gear(ui: &Ui, center: egui::Pos2, color: Color32) {
    let line = Stroke::new(1.45, color);
    ui.painter().circle_stroke(center, 2.45, line);
    let points = (0..32)
        .map(|n| {
            let angle = std::f32::consts::TAU * (n as f32 - 0.5) / 32.;
            center + Vec2::angled(angle) * if n % 4 < 2 { 8. } else { 6. }
        })
        .collect();
    ui.painter().add(egui::Shape::closed_line(points, line));
}

pub(super) fn rail_background(
    ui: &Ui,
    palette: &Palette,
    response: &egui::Response,
    selected: bool,
) -> Color32 {
    let rect = response.rect;
    let fill = if selected {
        palette.selected
    } else {
        palette.rail_hover
    };
    let (hover, press) = button_feedback(fill, palette.rail_hover, false);
    let fill = if response.is_pointer_button_down_on() {
        press
    } else if selected && response.hovered() {
        hover
    } else {
        fill
    };
    if selected || response.hovered() {
        ui.painter().rect(
            rect,
            7.0,
            fill,
            if selected {
                Stroke::new(1.0, palette.selected_border)
            } else {
                Stroke::NONE
            },
            StrokeKind::Inside,
        );
    }
    fill
}

pub(super) fn rail_item(
    ui: &mut Ui,
    palette: &Palette,
    label: &str,
    bytes: Option<&'static [u8]>,
    selected: bool,
) -> egui::Response {
    let ink = if ui.visuals().dark_mode {
        rgb(0xe8e9eb)
    } else {
        rgb(0x141a20)
    };
    let (rect, response) =
        ui.allocate_exact_size(Vec2::new(ui.available_width(), 32.0), egui::Sense::click());
    let fill = rail_background(ui, palette, &response, selected);
    let painter = ui.painter().with_clip_rect(rect);
    let icon = egui::Rect::from_center_size(
        egui::pos2(rect.left() + 15.5, rect.center().y),
        Vec2::splat(15.0),
    );
    if let Some(bytes) = bytes {
        let (icon_texture, icon, tint) = if selected {
            let scale = ui.ctx().pixels_per_point();
            let pixels = (icon.width() * scale).round().max(1.0) as u32;
            let min = (icon.min.to_vec2() * scale).round() / scale;
            (
                selected_rail_icon(ui.ctx(), bytes, palette.icon_accent, fill, pixels),
                egui::Rect::from_min_size(min.to_pos2(), Vec2::splat(pixels as f32 / scale)),
                Color32::WHITE,
            )
        } else {
            (texture(ui.ctx(), bytes), icon, ink)
        };
        painter.image(
            icon_texture.id(),
            icon,
            egui::Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1.0, 1.0)),
            tint,
        );
    } else {
        paint_gear(
            ui,
            icon.center(),
            if selected { palette.icon_accent } else { ink },
        );
    }
    let galley = painter.layout_no_wrap(
        label.into(),
        egui::FontId::new(13.0, egui::FontFamily::Proportional),
        ink,
    );
    let pos = egui::pos2(rect.left() + 30.0, rect.center().y - galley.size().y / 2.0);
    painter.galley(pos, galley, ink);
    button_focus(ui, &response, 7);
    response
}

pub fn rail(ui: &mut Ui, palette: &Palette, active: Tool) -> (Option<Tool>, egui::Response, bool) {
    let mut clicked = None;
    let regular = egui::FontFamily::Proportional;
    let emphasized = egui::FontFamily::Name("ui-bold".into());
    let (ink, muted) = if ui.visuals().dark_mode {
        (rgb(0xe8e9eb), rgb(0xb5b8bf))
    } else {
        (rgb(0x141a20), rgb(0x575c61))
    };
    let brand = ui
        .horizontal(|ui| {
            ui.add_space(4.0);
            ui.add(image(ui.ctx(), LOGO, 28.0));
            let title = RichText::new("PDFSee")
                .size(27.0)
                .color(ink)
                .family(egui::FontFamily::Name("brand".into()));
            // Keep the brand inside the allocated panel when the sidebar is narrowed.
            ui.add(egui::Label::new(title).truncate());
        })
        .response;
    ui.add_space(16.0 - ui.spacing().item_spacing.y);
    let footer_bottom = ui.max_rect().bottom();
    let footer_top = footer_bottom - 29.5;
    let footer = egui::Rect::from_x_y_ranges(ui.max_rect().x_range(), footer_top..=footer_bottom);
    let list_height = (footer_top - ui.next_widget_position().y).max(0.0);
    egui::ScrollArea::vertical()
        .max_height(list_height)
        .auto_shrink([false, false])
        .show(ui, |ui| {
            // Keep the scroll area's extra paint margin out of the fixed footer.
            let mut clip = ui.clip_rect();
            clip.max.y = clip.max.y.min(footer_top);
            ui.set_clip_rect(clip);
            ui.spacing_mut().item_spacing.y = 0.0;
            for ((english, chinese), tools) in Tool::GROUPS {
                ui.add_space(11.0);
                let (heading, _) = ui.allocate_exact_size(
                    Vec2::new(ui.available_width(), 16.5),
                    egui::Sense::hover(),
                );
                let format = egui::text::TextFormat {
                    font_id: egui::FontId::new(11.0, emphasized.clone()),
                    extra_letter_spacing: 0.99,
                    color: muted,
                    ..Default::default()
                };
                let mut job = egui::text::LayoutJob::default();
                job.append(tr(english, chinese), 0.0, format);
                let painter = ui.painter().with_clip_rect(heading);
                let galley = painter.layout_job(job);
                let pos = egui::pos2(
                    heading.left() + 7.0,
                    heading.center().y - galley.size().y / 2.0,
                );
                painter.galley(pos, galley, muted);
                ui.add_space(4.0);
                for (index, &tool) in tools.iter().enumerate() {
                    if index > 0 {
                        ui.add_space(3.0);
                    }
                    let selected = tool == active;
                    if rail_item(ui, palette, tool.label(), Some(tool.icon()), selected).clicked() {
                        clicked = Some(tool);
                    }
                }
            }
        });
    ui.painter().rect_filled(footer, 0, palette.rail);
    ui.painter()
        .hline(footer.x_range(), footer_top, Stroke::new(1.0, palette.rule));
    ui.painter().text(
        egui::pos2(ui.max_rect().left() + 8.0, footer_bottom - 8.25),
        egui::Align2::LEFT_CENTER,
        if footer.width() < 180. {
            tr("Processed locally", "文件在本机处理")
        } else {
            tr("Files are processed locally", "文件在本机处理")
        },
        egui::FontId::new(11.0, regular),
        muted,
    );
    let center = egui::pos2(footer.right() - 13., footer_bottom - 9.);
    let gear = ui
        .interact(
            egui::Rect::from_center_size(center, Vec2::splat(26.)),
            ui.id().with("settings"),
            egui::Sense::click(),
        )
        .on_hover_text(tr("Settings", "设置"));
    if gear.hovered() || gear.has_focus() {
        ui.painter().rect_filled(gear.rect, 5, palette.rail_hover);
    }
    paint_gear(ui, center, ink);
    (clicked, brand, gear.clicked())
}

pub fn welcome(ui: &mut Ui, palette: &Palette, show_drop_frame: bool) -> (bool, Option<Tool>) {
    let mut open = false;
    let mut tool = None;
    let width = (ui.available_width() - 44.0).clamp(0.0, 790.0);
    let content_height = 410.0;
    let top = ((ui.available_height() - content_height) * 0.5 - 22.0).max(26.0);
    egui::ScrollArea::vertical()
        .auto_shrink([false, false])
        .show(ui, |ui| {
            ui.add_space(top);
            ui.vertical_centered(|ui| {
                ui.allocate_ui_with_layout(
                    Vec2::new(width, content_height),
                    egui::Layout::top_down(egui::Align::Min),
                    |ui| {
                        ui.set_width(width);
                        let card = Frame::new()
                            .fill(if show_drop_frame {
                                palette.panel
                            } else {
                                Color32::TRANSPARENT
                            })
                            .corner_radius(15)
                            .inner_margin(Margin::same(18))
                            .show(ui, |ui| {
                                ui.set_min_size(Vec2::new((width - 38.0).max(0.0), 292.0));
                                ui.vertical_centered(|ui| {
                                    ui.add_space(9.0);
                                    ui.add(image(ui.ctx(), LOGO, 106.0));
                                    ui.add_space(12.0);
                                    ui.heading(
                                        RichText::new(tr("Open a PDF", "打开一份 PDF"))
                                            .size(36.0)
                                            .family(egui::FontFamily::Name("ui-bold".into()))
                                            .color(palette.label),
                                    );
                                    ui.label(
                                        RichText::new(tr(
                                            "Drop a file here, or choose one from your computer.",
                                            "将文件拖到此处，或从电脑选择文件。",
                                        ))
                                        .size(14.0)
                                        .color(palette.secondary_label),
                                    );
                                    ui.add_space(19.0);
                                    open = action(
                                        ui,
                                        toolbar_icon!("folder-open"),
                                        tr("Choose PDF File", "选择 PDF 文件"),
                                        Vec2::new(176.0, 30.0),
                                        ActionStyle::Primary,
                                    )
                                    .clicked();
                                    ui.add_space(7.0);
                                    ui.label(
                                        RichText::new(if cfg!(target_os = "macos") {
                                            "⌘ O"
                                        } else {
                                            "Ctrl+O"
                                        })
                                        .monospace()
                                        .weak(),
                                    );
                                });
                            });
                        if show_drop_frame {
                            dashed_border(ui, card.response.rect, palette.rule);
                        }
                        ui.add_space(16.0);
                        ui.label(
                            RichText::new(tr("Quick tools", "常用工具"))
                                .size(13.0)
                                .strong(),
                        );
                        ui.add_space(4.0);
                        ui.columns(3, |columns| {
                            for (ui, item) in
                                columns
                                    .iter_mut()
                                    .zip([Tool::Merge, Tool::Split, Tool::Images])
                            {
                                let width = ui.available_width();
                                let (rect, response) = ui.allocate_exact_size(
                                    Vec2::new(width, 32.0),
                                    egui::Sense::click(),
                                );
                                let painter = ui.painter().with_clip_rect(rect);
                                painter.rect(
                                    rect,
                                    7.0,
                                    if response.is_pointer_button_down_on() {
                                        shade_button(palette.paper, 0.87)
                                    } else if response.hovered() {
                                        palette.panel
                                    } else {
                                        palette.paper
                                    },
                                    Stroke::new(1.0, palette.rule),
                                    StrokeKind::Inside,
                                );
                                let icon = egui::Rect::from_center_size(
                                    egui::pos2(rect.left() + 17.0, rect.center().y),
                                    Vec2::splat(15.0),
                                );
                                painter.image(
                                    texture(ui.ctx(), item.icon()).id(),
                                    icon,
                                    egui::Rect::from_min_max(
                                        egui::Pos2::ZERO,
                                        egui::pos2(1.0, 1.0),
                                    ),
                                    palette.accent,
                                );
                                painter.text(
                                    egui::pos2(rect.left() + 32.0, rect.center().y),
                                    egui::Align2::LEFT_CENTER,
                                    item.label(),
                                    action_font(ui, false),
                                    ui.visuals().text_color(),
                                );
                                painter.text(
                                    egui::pos2(rect.right() - 11.0, rect.center().y),
                                    egui::Align2::RIGHT_CENTER,
                                    "↗",
                                    egui::FontId::proportional(14.0),
                                    ui.visuals().weak_text_color(),
                                );
                                button_focus(ui, &response, 7);
                                if response.clicked() {
                                    tool = Some(item);
                                }
                            }
                        });
                    },
                );
            });
        });
    (open, tool)
}

fn dashed_border(ui: &Ui, rect: egui::Rect, color: Color32) {
    let rect = rect.shrink(0.5);
    let radius = 14.0;
    let centers = [
        rect.right_top() + egui::vec2(-radius, radius),
        rect.right_bottom() - egui::vec2(radius, radius),
        rect.left_bottom() + egui::vec2(radius, -radius),
        rect.left_top() + egui::vec2(radius, radius),
    ];
    let mut points = Vec::with_capacity(33);
    for (corner, center) in centers.into_iter().enumerate() {
        for step in 0..=7 {
            let angle = (corner as f32 - 1.0 + step as f32 / 7.0) * std::f32::consts::FRAC_PI_2;
            points.push(center + radius * egui::vec2(angle.cos(), angle.sin()));
        }
    }
    points.push(points[0]);
    ui.painter().extend(egui::Shape::dashed_line(
        &points,
        Stroke::new(1.0, color),
        4.0,
        4.0,
    ));
}

pub fn install_styles(context: &egui::Context) {
    for theme in [egui::Theme::Light, egui::Theme::Dark] {
        let (fill, accent) = if theme == egui::Theme::Dark {
            (
                Color32::from_rgb(61, 41, 42),
                Color32::from_rgb(255, 171, 159),
            )
        } else {
            (
                Color32::from_rgb(247, 222, 219),
                Color32::from_rgb(152, 37, 30),
            )
        };
        context.style_mut_of(theme, |style| {
            let rule = if theme == egui::Theme::Dark {
                rgb(0x3b3d42)
            } else {
                rgb(0xd6d6d4)
            };
            style.visuals.widgets.noninteractive.bg_stroke = Stroke::new(1.0, rule);
            let widgets = &mut style.visuals.widgets;
            let border = widgets.inactive.bg_stroke;
            for state in [
                &mut widgets.inactive,
                &mut widgets.hovered,
                &mut widgets.active,
                &mut widgets.open,
            ] {
                state.expansion = 0.0;
                state.bg_stroke = border;
                state.corner_radius = BUTTON_CORNER_RADIUS.into();
            }
            style.visuals.selection.bg_fill = fill;
            style.visuals.selection.stroke = Stroke::new(1.0, accent);
        });
    }
}

pub fn tool_intro(ui: &mut Ui, tool: Tool) {
    let palette = Palette::new(ui.ctx());
    let (badge, _) = ui.allocate_exact_size(Vec2::splat(38.0), egui::Sense::hover());
    ui.painter().rect_filled(badge, 8.0, palette.selected);
    let icon = egui::Rect::from_center_size(badge.center(), Vec2::splat(20.0));
    ui.painter().image(
        texture(ui.ctx(), tool.icon()).id(),
        icon,
        egui::Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1.0, 1.0)),
        palette.accent,
    );
    ui.add_space(4.0);
    ui.label(
        RichText::new(tool.label())
            .size(28.0)
            .family(egui::FontFamily::Name("ui-bold".into())),
    );
    ui.add_space(4.0);
    ui.label(
        RichText::new(tool.description())
            .size(13.0)
            .color(palette.label),
    );
    ui.add_space(16.0);
}

pub(super) fn picture_choice(ui: &mut Ui, height: f32) -> bool {
    let palette = Palette::new(ui.ctx());
    let (rect, response) = ui.allocate_exact_size(
        Vec2::new(ui.available_width(), height),
        egui::Sense::click(),
    );
    ui.painter().rect_filled(rect, 7., palette.panel);
    dashed_border(ui, rect, palette.rule);
    let label = tr("Choose an image or drop it here", "选择图片或拖到此处");
    let title = ui
        .painter()
        .layout_no_wrap(label.into(), action_font(ui, true), palette.accent);
    let start = rect.center() - egui::vec2((title.size().x + 22.) / 2., 9.);
    ui.painter().image(
        texture(ui.ctx(), toolbar_icon!("upload")).id(),
        egui::Rect::from_center_size(start + egui::vec2(8., 0.), Vec2::splat(16.)),
        egui::Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1., 1.)),
        palette.accent,
    );
    ui.painter().galley(
        start + egui::vec2(22., -title.size().y / 2.),
        title,
        palette.accent,
    );
    ui.painter().text(
        rect.center() + egui::vec2(0., 10.),
        egui::Align2::CENTER_CENTER,
        "PNG · JPG",
        egui::FontId::proportional(11.),
        palette.secondary_label,
    );
    button_focus(ui, &response, 7);
    response
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .clicked()
}

pub fn file_choice(ui: &mut Ui, label: &str, kind: &str) -> bool {
    let palette = Palette::new(ui.ctx());
    let (rect, response) =
        ui.allocate_exact_size(Vec2::new(ui.available_width(), 90.0), egui::Sense::click());
    ui.painter().rect_filled(rect, 9.0, palette.panel);
    dashed_border(ui, rect, palette.rule);
    let offset = if kind.is_empty() { -16.0 } else { -24.0 };
    let upload =
        egui::Rect::from_center_size(rect.center() + egui::vec2(0.0, offset), Vec2::splat(16.0));
    ui.painter().image(
        texture(ui.ctx(), toolbar_icon!("upload")).id(),
        upload,
        egui::Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1.0, 1.0)),
        palette.accent,
    );
    ui.painter().text(
        rect.center() + egui::vec2(0.0, offset + 25.0),
        egui::Align2::CENTER_CENTER,
        label,
        action_font(ui, true),
        palette.accent,
    );
    ui.painter().text(
        rect.center() + egui::vec2(0.0, 24.0),
        egui::Align2::CENTER_CENTER,
        kind,
        egui::FontId::proportional(11.0),
        palette.secondary_label,
    );
    button_focus(ui, &response, 9);
    let clicked = response.clicked();
    ui.add_space(12.0);
    clicked
}

pub(super) fn form_title(text: &str) -> RichText {
    RichText::new(text)
        .size(14.0)
        .family(egui::FontFamily::Name("ui-bold".into()))
}

pub fn form_label(ui: &mut Ui, text: &str) {
    ui.label(form_title(text));
    ui.add_space(4.0);
}

pub fn form_checkbox(ui: &mut Ui, checked: &mut bool, label: &str) -> egui::Response {
    let palette = Palette::new(ui.ctx());
    ui.scope(|ui| {
        let visuals = ui.visuals_mut();
        visuals.override_text_color = Some(palette.label);
        for (state, outline) in [
            (&mut visuals.widgets.inactive, palette.secondary_label),
            (&mut visuals.widgets.hovered, palette.accent),
            (&mut visuals.widgets.active, palette.accent),
        ] {
            state.corner_radius = egui::CornerRadius::same(3);
            state.expansion = 0.0;
            let border = if *checked { palette.primary } else { outline };
            state.bg_fill = if *checked {
                palette.primary
            } else {
                palette.paper
            };
            state.bg_stroke = Stroke::new(1.25, border);
            state.fg_stroke = Stroke::new(1.5, Color32::WHITE);
        }
        ui.checkbox(checked, label)
    })
    .inner
}

// Plain hint strings inherit override_text_color in egui, just like typed text.
pub(super) fn field_hint(ui: &Ui, text: impl Into<String>) -> RichText {
    let color = if ui.visuals().dark_mode {
        rgb(0x999da3)
    } else {
        rgb(0x707378)
    };
    RichText::new(text).color(color)
}

// Reserve space inside validated fields so errors never move the surrounding controls.
pub(super) const ERROR_INSET: i8 = 22;

pub(super) fn field_error(ui: &Ui, field: &egui::Response, message: &str) {
    field_error_with_suffix(ui, field, message, 0.);
}

pub(super) fn field_error_with_suffix(ui: &Ui, field: &egui::Response, message: &str, suffix: f32) {
    // egui 0.31 TextEdit returns the inner text rect, excluding the icon gutter.
    let rect = ui
        .ctx()
        .read_response(field.id)
        .map_or(field.interact_rect, |r| r.rect);
    if !ui.is_rect_visible(rect) {
        return;
    }
    let ink = Palette::new(ui.ctx()).accent;
    let painter = ui.painter().with_clip_rect(rect);
    painter.rect_stroke(
        rect,
        BUTTON_CORNER_RADIUS,
        Stroke::new(1.5, ink),
        StrokeKind::Inside,
    );
    let center = rect.right_center() - egui::vec2(12. + suffix, 0.);
    painter.circle_stroke(center, 6., Stroke::new(1.3, ink));
    painter.vline(
        center.x,
        center.y - 3.0..=center.y + 0.6,
        Stroke::new(1.5, ink),
    );
    painter.circle_filled(center + egui::vec2(0., 2.8), 0.9, ink);
    if field.hovered() || field.has_focus() {
        egui::show_tooltip_for(
            ui.ctx(),
            field.layer_id,
            field.id.with("error"),
            &rect,
            |ui| {
                ui.set_max_width(300.);
                ui.colored_label(ink, message);
            },
        );
    }
}

pub(super) struct Digits<'a>(pub &'a mut String);

impl egui::TextBuffer for Digits<'_> {
    fn is_mutable(&self) -> bool {
        true
    }
    fn as_str(&self) -> &str {
        self.0
    }
    fn insert_text(&mut self, text: &str, index: usize) -> usize {
        // Reject mixed pastes as a whole so "1-3" never becomes 13.
        let text = text.trim();
        if text.bytes().all(|c| c.is_ascii_digit()) {
            self.0.insert_text(text, index)
        } else {
            0
        }
    }
    fn delete_char_range(&mut self, range: std::ops::Range<usize>) {
        self.0.delete_char_range(range);
    }
}

pub fn form_text(ui: &mut Ui, value: &mut String, placeholder: &str) -> egui::Response {
    form_input(ui, value, placeholder, false, 8)
}

pub(super) fn form_password(ui: &mut Ui, value: &mut String, placeholder: &str) -> egui::Response {
    form_input(ui, value, placeholder, true, ERROR_INSET)
}

pub(super) fn form_input(
    ui: &mut Ui,
    value: &mut dyn egui::TextBuffer,
    placeholder: &str,
    masked: bool,
    right_padding: i8,
) -> egui::Response {
    ui.scope(|ui| {
        outlined_field_style(ui);
        let focus_border = if ui.visuals().dark_mode {
            rgb(0x8a8d93)
        } else {
            rgb(0x92928e)
        };
        ui.visuals_mut().selection.stroke = Stroke::new(1.0, focus_border);
        ui.add(
            egui::TextEdit::singleline(value)
                .password(masked)
                .hint_text(field_hint(ui, placeholder))
                .font(egui::FontId::proportional(13.0))
                .desired_width(f32::INFINITY)
                .min_size(egui::vec2(0.0, 28.0))
                .margin(Margin {
                    right: right_padding,
                    ..Margin::symmetric(8, 4)
                })
                .vertical_align(egui::Align::Center),
        )
    })
    .inner
}

pub fn form_combo(
    ui: &mut Ui,
    id: &'static str,
    selected: impl Into<egui::WidgetText>,
    options: impl FnOnce(&mut Ui),
) {
    field_combo(ui, id, ui.available_width(), selected, options, true);
}

pub fn outlined_field_style(ui: &mut Ui) {
    let palette = Palette::new(ui.ctx());
    let widgets = &mut ui.visuals_mut().widgets;
    for (visual, fill) in [
        (&mut widgets.inactive, palette.action_background),
        (&mut widgets.hovered, palette.panel),
        (&mut widgets.active, palette.panel),
        (&mut widgets.open, palette.action_background),
    ] {
        visual.weak_bg_fill = fill;
        visual.bg_fill = fill;
        visual.bg_stroke = Stroke::new(1.0, palette.rule);
        visual.corner_radius = 6.into();
        visual.expansion = 0.0;
    }
}

pub fn reader_field_style(ui: &mut Ui) {
    if !ui.visuals().dark_mode {
        outlined_field_style(ui);
        return;
    }

    let visuals = ui.visuals_mut();
    let fill = rgb(0x27292d);
    let border = rgb(0x494c52);
    let focus = rgb(0x91959e);
    let ink = rgb(0xe8e9eb);
    visuals.extreme_bg_color = fill;
    visuals.selection.stroke = Stroke::new(1.0, focus);
    visuals.override_text_color = Some(ink);
    visuals.window_fill = fill;
    visuals.window_stroke = Stroke::new(1.0, border);
    let widgets = &mut visuals.widgets;
    for (state, background, outline) in [
        (&mut widgets.inactive, fill, border),
        (&mut widgets.hovered, rgb(0x32353a), rgb(0x656870)),
        (&mut widgets.active, fill, focus),
        (&mut widgets.open, rgb(0x303237), focus),
    ] {
        state.bg_fill = background;
        state.weak_bg_fill = background;
        state.bg_stroke = Stroke::new(1.0, outline);
        state.fg_stroke.color = ink;
        state.corner_radius = 6.into();
        state.expansion = 0.0;
    }
}

// egui positions popups globally but normally takes their width from local
// coordinates. Project the field width too, so both edges stay aligned.
#[cfg(any(windows, all(unix, not(target_os = "macos"))))]
pub(crate) fn print_dropdown(
    ui: &mut Ui,
    id: &str,
    label: String,
    options: impl FnOnce(&mut Ui),
    height: f32,
    inset: f32,
) {
    let popup = ui.make_persistent_id(id);
    let (rect, mut response) = ui.allocate_exact_size(
        egui::vec2(ui.available_width(), height),
        egui::Sense::click(),
    );
    response.widget_info(|| {
        egui::WidgetInfo::labeled(egui::WidgetType::ComboBox, ui.is_enabled(), &label)
    });
    if response.clicked() {
        ui.memory_mut(|m| m.toggle_popup(popup));
    }
    let open = ui.memory(|m| m.is_popup_open(popup));
    let visuals = ui.style().interact(&response);
    let ink = ui.visuals().text_color();
    ui.painter().rect(
        rect,
        6,
        visuals.weak_bg_fill,
        visuals.bg_stroke,
        egui::StrokeKind::Inside,
    );
    let text = egui::WidgetText::from(label).into_galley(
        ui,
        Some(egui::TextWrapMode::Truncate),
        rect.width() - inset - 38.,
        egui::FontId::proportional(if height > 36. { 15. } else { 14. }),
    );
    ui.painter().galley(
        rect.left_center() + egui::vec2(inset, -text.size().y / 2.),
        text,
        ink,
    );
    paint_combo_arrow(
        ui,
        egui::Rect::from_center_size(
            rect.right_center() - egui::vec2(20., 0.),
            egui::Vec2::splat(16.),
        ),
        visuals,
        open,
        5.,
    );
    if !open {
        return;
    }
    let transform = ui
        .ctx()
        .layer_transform_to_global(ui.layer_id())
        .unwrap_or_default();
    let global = transform * rect;
    response.rect.set_width(global.width());
    let screen = ui.ctx().screen_rect();
    let above = global.top() - screen.top();
    let below = screen.bottom() - global.bottom();
    let side = if below < 210. && above > below {
        egui::AboveOrBelow::Above
    } else {
        egui::AboveOrBelow::Below
    };
    egui::popup::popup_above_or_below_widget(
        ui,
        popup,
        &response,
        side,
        egui::PopupCloseBehavior::CloseOnClick,
        |ui| {
            ui.spacing_mut().item_spacing.y = 0.;
            ui.spacing_mut().interact_size.y = 28.;
            egui::ScrollArea::vertical()
                .max_height((above.max(below) - 20.).min(250.))
                .show(ui, options);
        },
    );
}

pub fn field_combo(
    ui: &mut Ui,
    id: &'static str,
    width: f32,
    selected: impl Into<egui::WidgetText>,
    options: impl FnOnce(&mut Ui),
    form: bool,
) {
    let height = if form { 32.0 } else { 28.0 };
    let selected = selected.into();
    ui.allocate_ui_with_layout(
        egui::vec2(width, height),
        egui::Layout::top_down(egui::Align::Min),
        |ui| {
            if form {
                outlined_field_style(ui);
                let (fill, border, ink) = if ui.visuals().dark_mode {
                    (rgb(0x2c2e32), rgb(0x656870), rgb(0xe8e9eb))
                } else {
                    (rgb(0xfdfdfc), rgb(0xcececb), rgb(0x141a20))
                };
                let widgets = &mut ui.visuals_mut().widgets;
                for state in [
                    &mut widgets.inactive,
                    &mut widgets.hovered,
                    &mut widgets.active,
                    &mut widgets.open,
                ] {
                    state.weak_bg_fill = fill;
                    state.bg_fill = fill;
                    state.bg_stroke = Stroke::new(1.0, border);
                    state.fg_stroke = Stroke::new(1.0, ink);
                }
                widgets.hovered.weak_bg_fill = shade_button(fill, 0.95);
                widgets.active.weak_bg_fill = shade_button(fill, 0.87);
                let style = ui.style_mut();
                style.spacing.menu_margin = Margin::same(5);
                style.visuals.menu_corner_radius = 6.into();
                style.visuals.window_fill = fill;
                style.visuals.window_stroke = Stroke::new(1.0, border);
            } else {
                reader_field_style(ui);
            }
            let text_height = selected
                .clone()
                .into_galley(
                    ui,
                    Some(egui::TextWrapMode::Extend),
                    f32::INFINITY,
                    egui::TextStyle::Button,
                )
                .size()
                .y;
            let content_height = text_height.max(ui.spacing().icon_width);
            ui.spacing_mut().button_padding =
                egui::vec2(9.0, ((height - content_height) / 2.0).max(0.0));
            ui.spacing_mut().interact_size.y = height;
            egui::ComboBox::from_id_salt(id)
                .width(width)
                .selected_text(selected)
                .truncate()
                .icon(move |ui, rect, visuals, is_open, _| {
                    let half_width = if form { 5.0 } else { 4.0 };
                    paint_combo_arrow(ui, rect, visuals, is_open, half_width);
                })
                .show_ui(ui, |ui| {
                    ui.spacing_mut().item_spacing.y = 0.0;
                    ui.spacing_mut().interact_size.y = if form { 28.0 } else { 22.0 };
                    options(ui);
                });
        },
    );
}

pub(super) fn paint_combo_arrow(
    ui: &Ui,
    rect: egui::Rect,
    visuals: &egui::style::WidgetVisuals,
    is_open: bool,
    half_width: f32,
) {
    let center = rect.center();
    let half_height = if is_open {
        -half_width / 2.0
    } else {
        half_width / 2.0
    };
    ui.painter().add(egui::Shape::line(
        vec![
            center + egui::vec2(-half_width, -half_height),
            center + egui::vec2(0.0, half_height),
            center + egui::vec2(half_width, -half_height),
        ],
        visuals.fg_stroke,
    ));
}

pub fn radio_value<T: PartialEq>(
    ui: &mut Ui,
    current: &mut T,
    value: T,
    label: impl Into<egui::WidgetText>,
) -> egui::Response {
    let palette = Palette::new(ui.ctx());
    let selected = *current == value;
    ui.scope(|ui| {
        let outline = if selected {
            palette.accent
        } else {
            palette.secondary_label
        };
        let visuals = ui.visuals_mut();
        visuals.override_text_color = Some(palette.label);
        for state in [
            &mut visuals.widgets.inactive,
            &mut visuals.widgets.active,
            &mut visuals.widgets.hovered,
        ] {
            state.bg_fill = palette.paper;
            state.bg_stroke = egui::Stroke::new(1.25, outline);
            state.fg_stroke.color = palette.accent;
            state.expansion = 0.0;
        }
        ui.radio_value(current, value, label)
    })
    .inner
}

/// Use a common width so the space after short labels is clickable too.
pub fn radio_menu<T: Copy + PartialEq, const N: usize>(
    ui: &mut Ui,
    current: &mut T,
    options: [(T, &str); N],
) -> bool {
    let palette = Palette::new(ui.ctx());
    let font = egui::TextStyle::Button.resolve(ui.style());
    let rows = options.map(|(value, label)| {
        let text = ui
            .painter()
            .layout_no_wrap(label.into(), font.clone(), Color32::PLACEHOLDER);
        (value, text)
    });
    let width = rows
        .iter()
        .map(|(_, text)| text.size().x)
        .fold(0., f32::max)
        .ceil()
        + 38.;
    let mut clicked = false;
    ui.spacing_mut().item_spacing.y = 2.;
    for (value, text) in rows {
        let selected = *current == value;
        let size = egui::vec2(width, (text.size().y + 10.).max(27.));
        let (rect, response) = ui.allocate_exact_size(size, egui::Sense::click());
        response.widget_info(|| {
            egui::WidgetInfo::selected(
                egui::WidgetType::RadioButton,
                ui.is_enabled(),
                selected,
                text.text(),
            )
        });
        let painter = ui.painter();
        let hovered = response.hovered() || response.has_focus();
        let center = egui::pos2(rect.left() + 13., rect.center().y);
        let ink = if selected {
            palette.accent
        } else {
            palette.label
        };
        let outline = if selected || hovered {
            palette.accent
        } else {
            palette.secondary_label
        };
        let width = if hovered { 1.5 } else { 1.0 };
        painter.circle_stroke(center, 5.5, Stroke::new(width, outline));
        if selected {
            painter.circle_filled(center, 3., palette.accent);
        }
        painter.galley(
            egui::pos2(rect.left() + 27., rect.center().y - text.size().y / 2.),
            text,
            ink,
        );
        if response.clicked() {
            *current = value;
            clicked = true;
        }
    }
    clicked
}

pub fn field_option<T: PartialEq>(
    ui: &mut Ui,
    current: &mut T,
    value: T,
    label: impl Into<egui::WidgetText>,
) {
    let selected = *current == value;
    let (rect, response) = ui.allocate_exact_size(
        egui::vec2(ui.available_width(), ui.spacing().interact_size.y),
        egui::Sense::click(),
    );
    let label = label.into();
    response.widget_info(|| {
        egui::WidgetInfo::selected(
            egui::WidgetType::SelectableLabel,
            ui.is_enabled(),
            selected,
            label.text(),
        )
    });
    let hovered = response.hovered() || response.has_focus();
    let painter = ui.painter();
    let ink = if hovered {
        painter.rect_filled(rect, 4.0, Color32::from_rgb(45, 105, 209));
        Color32::WHITE
    } else {
        ui.visuals().text_color()
    };
    if selected {
        let tick = egui::pos2(rect.left() + 10.0, rect.center().y);
        painter.add(egui::Shape::line(
            vec![
                tick + egui::vec2(-4.0, 0.0),
                tick + egui::vec2(-1.5, 2.5),
                tick + egui::vec2(4.0, -3.5),
            ],
            Stroke::new(1.7, ink),
        ));
    }
    let text = label.into_galley(
        ui,
        Some(egui::TextWrapMode::Truncate),
        (rect.width() - 27.0).max(0.0),
        action_font(ui, false),
    );
    painter.galley(
        egui::pos2(rect.left() + 21.0, rect.center().y - text.size().y / 2.0),
        text,
        ink,
    );
    if response.clicked() {
        *current = value;
    }
}

pub fn form_hint(ui: &mut Ui, text: &str) {
    let muted = if ui.visuals().dark_mode {
        rgb(0xb5b8bf)
    } else {
        rgb(0x575c61)
    };
    ui.label(RichText::new(text).size(12.0).color(muted));
}

pub(super) fn current_pdf_button(ui: &mut Ui, enabled: bool) -> bool {
    text_action(
        ui,
        tr("Use Current PDF", "使用正在阅读的 PDF"),
        false,
        enabled,
    )
    .clicked()
}

pub(super) fn current_pdf_choice(ui: &mut Ui, enabled: bool) -> bool {
    ui.add_space(10.);
    let clicked = current_pdf_button(ui, enabled);
    ui.add_space(8.);
    clicked
}

pub(super) fn dialog_button(
    ui: &mut Ui,
    label: &str,
    primary: bool,
    enabled: bool,
) -> egui::Response {
    dialog_action(ui, label, primary, enabled, false)
}

pub(super) fn discard_button(ui: &mut Ui, label: &str) -> egui::Response {
    dialog_action(ui, label, false, true, true)
}

pub(super) fn dialog_button_width(ui: &Ui, label: &str, primary: bool) -> f32 {
    let width = ui
        .painter()
        .layout_no_wrap(label.into(), action_font(ui, primary), Color32::WHITE)
        .size()
        .x;
    (width.ceil() + 28.).max(72.).min(ui.max_rect().width())
}

fn dialog_action(
    ui: &mut Ui,
    label: &str,
    primary: bool,
    enabled: bool,
    destructive: bool,
) -> egui::Response {
    let p = Palette::new(ui.ctx());
    let (fill, ink, border) = action_colors(
        &p,
        ui.visuals().dark_mode,
        primary,
        enabled && ui.is_enabled(),
    );
    let ink = if destructive && ui.is_enabled() {
        p.accent
    } else {
        ink
    };
    let font = action_font(ui, primary);
    let size = egui::vec2(
        dialog_button_width(ui, label, primary),
        DIALOG_BUTTON_HEIGHT,
    );
    let button = egui::Button::new(RichText::new(label).font(font).color(ink))
        .min_size(size)
        .truncate();
    // Reserve the full label width before the surface creates its own UI.
    // Otherwise a wrapping footer can place the next button outside the dialog.
    ui.allocate_ui_with_layout(size, egui::Layout::top_down(egui::Align::Center), |ui| {
        ui.add_enabled(enabled, button_surface(button, fill, border))
    })
    .inner
}

pub(super) fn dialog_footer<R>(ui: &mut Ui, buttons: impl FnOnce(&mut Ui) -> R) -> R {
    ui.add_space(12.);
    ui.allocate_ui_with_layout(
        egui::vec2(ui.available_width(), DIALOG_BUTTON_HEIGHT),
        egui::Layout::right_to_left(egui::Align::Center).with_main_wrap(true),
        |ui| {
            ui.spacing_mut().item_spacing = egui::vec2(8., 8.);
            buttons(ui)
        },
    )
    .inner
}

pub(super) fn confirm_buttons(ui: &mut Ui, label: &str, enabled: bool) -> (egui::Response, bool) {
    dialog_footer(ui, |ui| {
        let confirm = dialog_button(ui, label, true, enabled);
        let cancel = dialog_button(ui, tr("Cancel", "取消"), false, true).clicked();
        (confirm, cancel)
    })
}

#[derive(Default, Clone, Copy, PartialEq, Eq)]
pub(super) struct ThumbnailZoom(i8);

impl ThumbnailZoom {
    fn percent(self) -> i32 {
        100 + 15 * i32::from(self.0)
    }

    // Scale the paper, leaving the caption, padding and split handles at their
    // original size. Reflow columns only after computing the new paper width.
    pub fn grid(self, width: f32, tool: Tool) -> (usize, Vec2, f32) {
        let gutter = if tool == Tool::Split { 20. } else { 0. };
        let (minimum, max_default, padding) = if tool == Tool::Merge {
            (156., 260., egui::vec2(34., 71.))
        } else {
            (135. + gutter, 250., egui::vec2(38. + gutter, 45.))
        };
        let normal_cols = (width / minimum).floor().max(1.);
        let normal = (width / normal_cols)
            .min(max_default)
            .min(padding.x + (width - padding.x).max(0.) / 1.3);
        let height = if tool == Tool::Merge {
            normal * 1.08 + 58.
        } else {
            (normal - gutter) * 1.17 + 28.
        };
        let paper = (egui::vec2(normal, height) - padding).max(Vec2::splat(1.));
        let cell = paper * (self.percent() as f32 / 100.) + padding;
        let cols = ((width + 0.001) / cell.x).floor().max(1.) as usize;
        (cols, cell, ((width - cell.x * cols as f32) * 0.5).max(0.))
    }

    const CONTROL_WIDTH: f32 = 106.;
    const GROUP_GAP: f32 = 18.;

    fn label_width(ui: &Ui) -> f32 {
        ui.painter()
            .layout_no_wrap(
                tr("Thumbnails", "缩略图").into(),
                action_font(ui, false),
                Palette::new(ui.ctx()).label,
            )
            .size()
            .x
            + 8.
    }

    // Measure from the end of the last action, including both group gaps.
    pub fn toolbar_width(ui: &Ui, compact: bool) -> f32 {
        let label = if compact { 0. } else { Self::label_width(ui) };
        Self::CONTROL_WIDTH + label + RESET_SIZE.x + 2. * Self::GROUP_GAP
    }

    // Keep zoom and reset together, without indenting a wrapped row.
    pub fn toolbar_end(&mut self, ui: &mut Ui, changed: bool) -> bool {
        let gap = ui.spacing().item_spacing.x;
        let remaining = ui.available_size_before_wrap().x + gap;
        let full = Self::toolbar_width(ui, false);
        let small = Self::toolbar_width(ui, true);
        let compact = remaining < full && remaining >= small;
        if remaining >= small {
            ui.add_space(Self::GROUP_GAP - gap);
        } else {
            ui.end_row();
        }
        let width = (if compact { small } else { full }) - Self::GROUP_GAP;
        ui.allocate_ui_with_layout(
            egui::vec2(width, RESET_SIZE.y),
            egui::Layout::left_to_right(egui::Align::Center),
            |ui| {
                self.show(ui, compact);
                ui.add_space(Self::GROUP_GAP - gap);
                reset_button(ui, changed || *self != Self::default())
            },
        )
        .inner
    }

    fn show(&mut self, ui: &mut Ui, compact: bool) -> egui::Rect {
        let p = Palette::new(ui.ctx());
        let width = Self::CONTROL_WIDTH + if compact { 0. } else { Self::label_width(ui) };
        let (group, id) = ui.allocate_exact_size(egui::vec2(width, 28.), egui::Sense::hover());
        let outer = egui::Rect::from_min_max(
            group.right_top() - egui::vec2(Self::CONTROL_WIDTH, 0.),
            group.max,
        );
        if !compact {
            ui.painter().text(
                group.left_center(),
                egui::Align2::LEFT_CENTER,
                tr("Thumbnails", "缩略图"),
                action_font(ui, false),
                p.label,
            );
        }
        let edges = [
            outer.left(),
            outer.left() + 28.,
            outer.right() - 28.,
            outer.right(),
        ];
        let mut next = self.0;
        for (i, tip) in [
            tr("Smaller thumbnails", "缩小缩略图"),
            tr("Reset thumbnails to 100%", "恢复默认缩略图大小"),
            tr("Larger thumbnails", "放大缩略图"),
        ]
        .into_iter()
        .enumerate()
        {
            let rect = egui::Rect::from_x_y_ranges(edges[i]..=edges[i + 1], outer.y_range());
            let enabled = ui.is_enabled()
                && match i {
                    0 => self.0 > -2,
                    2 => self.0 < 2,
                    _ => true,
                };
            let response = ui.interact(
                rect,
                id.id.with(i),
                if enabled {
                    egui::Sense::click()
                } else {
                    egui::Sense::hover()
                },
            );
            response
                .widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, enabled, tip));
            let painter = ui.painter().with_clip_rect(rect);
            let fill = if !enabled {
                p.panel
            } else if response.is_pointer_button_down_on() {
                p.selected
            } else if response.hovered() {
                p.rail_hover
            } else {
                p.action_background
            };
            painter.rect_filled(outer, BUTTON_CORNER_RADIUS, fill);
            let ink = if enabled {
                p.action_ink
            } else {
                p.secondary_label
            };
            if i == 1 {
                painter.text(
                    rect.center(),
                    egui::Align2::CENTER_CENTER,
                    format!("{}%", self.percent()),
                    action_font(ui, false),
                    ink,
                );
            } else {
                let [horizontal, vertical] = plus_bars(
                    egui::Rect::from_center_size(rect.center(), Vec2::splat(16.)),
                    ui.ctx().pixels_per_point(),
                );
                painter.rect_filled(horizontal, 0, ink);
                if i == 2 {
                    painter.rect_filled(vertical, 0, ink);
                }
            }
            if enabled {
                if response.clicked() {
                    next = match i {
                        0 => self.0 - 1,
                        2 => self.0 + 1,
                        _ => 0,
                    };
                }
                button_focus(ui, &response, 4);
                response
                    .on_hover_cursor(egui::CursorIcon::PointingHand)
                    .on_hover_text(tip);
            }
        }
        self.0 = next;
        for x in [edges[1], edges[2]] {
            ui.painter()
                .vline(x, outer.y_range(), Stroke::new(1., p.rule));
        }
        ui.painter().rect_stroke(
            outer,
            BUTTON_CORNER_RADIUS,
            Stroke::new(1., p.action_border),
            StrokeKind::Inside,
        );
        outer
    }
}

/// Mutually exclusive choices share one outline and one divider per boundary.
pub fn segments<T: PartialEq + Copy>(
    ui: &mut Ui,
    value: &mut T,
    choices: &[(T, &str)],
    size: Vec2,
) -> bool {
    segments_with_widths(ui, value, choices, size, &[])
}

pub fn segments_with_widths<T: PartialEq + Copy>(
    ui: &mut Ui,
    value: &mut T,
    choices: &[(T, &str)],
    size: Vec2,
    widths: &[f32],
) -> bool {
    let palette = Palette::new(ui.ctx());
    let (outer, _) = ui.allocate_exact_size(size, egui::Sense::hover());
    let old = *value;
    let equal = outer.width() / choices.len() as f32;
    let mut left = outer.left();
    for (i, &(choice, label)) in choices.iter().enumerate() {
        let width = widths.get(i).copied().unwrap_or(equal);
        let rect =
            egui::Rect::from_min_size(egui::pos2(left, outer.top()), egui::vec2(width, size.y));
        let response = ui
            .interact(rect, ui.next_auto_id().with(i), egui::Sense::click())
            .on_hover_cursor(egui::CursorIcon::PointingHand);
        if response.clicked() {
            *value = choice;
        }
        let selected = choice == *value;
        response.widget_info(|| {
            egui::WidgetInfo::selected(
                egui::WidgetType::SelectableLabel,
                ui.is_enabled(),
                selected,
                label,
            )
        });
        let painter = ui.painter().with_clip_rect(rect);
        let fill = if selected {
            palette.selected
        } else if response.hovered() {
            palette.rail_hover
        } else {
            palette.action_background
        };
        painter.rect_filled(outer, 6, fill);
        let ink = if selected {
            palette.accent
        } else {
            palette.label
        };
        let font = egui::FontId::new(
            if size.y >= 35. { 14. } else { 13. },
            action_font(ui, false).family,
        );
        let text = painter.layout_no_wrap(label.to_owned(), font, ink);
        if text.size().x > width - 4. {
            response.clone().on_hover_text(label);
        }
        painter.galley(rect.center() - text.size() * 0.5, text, ink);
        if response.has_focus() && !response.hovered() {
            painter.rect_stroke(
                rect.shrink(2.),
                3,
                Stroke::new(1., palette.secondary_label),
                StrokeKind::Inside,
            );
        }
        left += width;
    }
    left = outer.left();
    for i in 0..choices.len().saturating_sub(1) {
        left += widths.get(i).copied().unwrap_or(equal);
        ui.painter()
            .vline(left, outer.y_range(), Stroke::new(1., palette.rule));
    }
    ui.painter().rect_stroke(
        outer,
        6,
        Stroke::new(1., palette.action_border),
        StrokeKind::Inside,
    );
    old != *value
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn feedback_link_keeps_its_bounds_and_responds_to_hover_and_click() {
        let ctx = egui::Context::default();
        install_styles(&ctx);
        for compact in [false, true] {
            let draw = |events| {
                let mut bounds = egui::Rect::NOTHING;
                let mut clicked = false;
                let output = ctx.run(
                    egui::RawInput {
                        events,
                        ..Default::default()
                    },
                    |ctx| {
                        egui::CentralPanel::default().show(ctx, |ui| {
                            let link = feedback_link(ui, compact);
                            bounds = link.rect;
                            clicked = link.clicked();
                        });
                    },
                );
                (bounds, clicked, output)
            };
            let (bounds, _, _) = draw(vec![egui::Event::PointerGone]);
            let pos = bounds.center();
            let (hovered, _, output) = draw(vec![egui::Event::PointerMoved(pos)]);
            assert_eq!(hovered, bounds);
            assert_eq!(
                output.platform_output.cursor_icon,
                egui::CursorIcon::PointingHand
            );
            let accent = Palette::new(&ctx).icon_accent;
            let underline = output.shapes.iter().any(|s| matches!(&s.shape, egui::Shape::LineSegment {stroke, points} if stroke.color == accent && points[0].y == points[1].y));
            assert!(!underline);
            let click = |pressed| egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            };
            draw(vec![click(true)]);
            assert!(draw(vec![click(false)]).1);
        }
    }

    #[test]
    fn replace_pdf_has_a_visible_border_before_hover() {
        let ctx = egui::Context::default();
        install_styles(&ctx);
        for theme in [egui::Theme::Light, egui::Theme::Dark] {
            ctx.set_theme(theme);
            let mut buttons = Vec::new();
            let output = ctx.run(egui::RawInput::default(), |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    for compact in [false, true] {
                        buttons.push(replace_pdf_button(ui, "PDF", compact).rect);
                    }
                });
            });
            let palette = Palette::new(&ctx);
            for button in buttons {
                assert!(output.shapes.iter().any(|shape| matches!(&shape.shape,
                    egui::Shape::Rect(r) if r.rect == button && r.fill == palette.action_background
                    && r.stroke == Stroke::new(1., palette.action_border)
                )), "missing border at {button:?}");
            }
        }
    }

    #[test]
    fn dialog_actions_share_size_alignment_and_disabled_state() {
        let ctx = egui::Context::default();
        crate::localization::install_fonts(&ctx);
        install_styles(&ctx);
        for theme in [egui::Theme::Light, egui::Theme::Dark] {
            ctx.set_theme(theme);
            for enabled in [true, false] {
                let mut confirm = egui::Rect::NOTHING;
                let mut cancel = egui::Rect::NOTHING;
                let output = ctx.run(Default::default(), |ctx| {
                    egui::CentralPanel::default().show(ctx, |ui| {
                        ui.set_width(300.);
                        let right = ui.max_rect().right();
                        dialog_footer(ui, |ui| {
                            let response = dialog_button(ui, "完成", true, enabled);
                            assert_eq!(response.enabled(), enabled);
                            confirm = response.rect;
                            cancel = dialog_button(ui, "取消", false, true).rect;
                        });
                        assert_eq!(confirm.right(), right);
                    });
                });
                let p = Palette::new(&ctx);
                assert_eq!(confirm.height(), DIALOG_BUTTON_HEIGHT);
                assert_eq!(confirm.y_range(), cancel.y_range());
                assert_eq!(confirm.left() - cancel.right(), 8.);
                for rect in [confirm, cancel] {
                    let button = output
                        .shapes
                        .iter()
                        .find_map(|shape| match &shape.shape {
                            egui::Shape::Rect(r) if r.rect == rect => Some(r),
                            _ => None,
                        })
                        .expect("dialog button");
                    assert_eq!(
                        button.corner_radius,
                        egui::CornerRadius::same(BUTTON_CORNER_RADIUS)
                    );
                    assert_eq!(button.fill == p.primary, rect == confirm && enabled);
                    if rect == cancel {
                        assert_eq!(button.stroke.color, p.action_border);
                    }
                }
            }
        }
    }

    #[test]
    fn action_weights_follow_role_for_mixed_labels() {
        let ctx = egui::Context::default();
        crate::localization::install_fonts(&ctx);
        install_styles(&ctx);
        for theme in [egui::Theme::Light, egui::Theme::Dark] {
            ctx.set_theme(theme);
            let output = ctx.run(egui::RawInput::default(), |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    dialog_heading(ui, "整理 PDF");
                    text_action(ui, "旋转 90°", false, true);
                    text_action(ui, "添加 PDF", false, true);
                    ToolFooter::button(ui, "另存为…", false, true);
                    ToolFooter::button(ui, "保存 PDF", true, false);
                    confirm_buttons(ui, "插入页面", true);
                });
            });
            for (label, family) in [
                ("整理 PDF", "ui-bold"),
                ("旋转 90°", "dialog-body"),
                ("添加 PDF", "dialog-body"),
                ("另存为…", "dialog-body"),
                ("保存 PDF", "ui-medium"),
                ("插入页面", "ui-medium"),
            ] {
                let actual = output.shapes.iter().find_map(|s| match &s.shape {
                    egui::Shape::Text(t) if t.galley.text() == label => {
                        Some(&t.galley.job.sections[0].format.font_id.family)
                    }
                    _ => None,
                });
                assert_eq!(
                    actual,
                    Some(&egui::FontFamily::Name(family.into())),
                    "{label}"
                );
            }
        }
    }

    #[test]
    fn thumbnail_zoom_wraps_resets_and_stops_at_limits() {
        let ctx = egui::Context::default();
        crate::localization::install_fonts(&ctx);
        for theme in [egui::Theme::Light, egui::Theme::Dark] {
            ctx.set_theme(theme);
            let mut zoom = ThumbnailZoom::default();
            let mut draw = |events| {
                let mut rect = egui::Rect::NOTHING;
                let _ = ctx.run(
                    egui::RawInput {
                        screen_rect: Some(egui::Rect::from_min_size(
                            egui::Pos2::ZERO,
                            egui::vec2(350., 150.),
                        )),
                        events,
                        ..Default::default()
                    },
                    |ctx| {
                        egui::CentralPanel::default().show(ctx, |ui| {
                            ui.horizontal_wrapped(|ui| {
                                ui.allocate_exact_size(egui::vec2(250., 28.), egui::Sense::hover());
                                rect = zoom.show(ui, false);
                            });
                        });
                    },
                );
                (rect, zoom.percent())
            };
            let (rect, percent) = draw(vec![]);
            assert_eq!(percent, 100);
            assert!(rect.top() >= 28. && rect.right() <= 350.);
            for (dx, expected) in [
                (39., 115),
                (39., 130),
                (39., 130),
                (0., 100),
                (-39., 85),
                (-39., 70),
                (-39., 70),
                (0., 100),
            ] {
                let pos = rect.center() + egui::vec2(dx, 0.);
                let click = |pressed| egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: egui::Modifiers::NONE,
                };
                draw(vec![egui::Event::PointerMoved(pos), click(true)]);
                assert_eq!(draw(vec![click(false)]).1, expected);
            }
        }
        for tool in [Tool::Merge, Tool::Split, Tool::Extract, Tool::Organize] {
            for width in [200., 298., 555., 826.] {
                let mut last = 0.;
                for level in -2..=2 {
                    let (cols, cell, offset) = ThumbnailZoom(level).grid(width, tool);
                    assert!(cell.x > last);
                    assert!(offset + cols as f32 * cell.x <= width + 0.001);
                    last = cell.x;
                }
            }
        }
    }

    #[test]
    fn plus_strokes_match_at_fractional_display_scales() {
        let rect = egui::Rect::from_center_size(egui::pos2(40.73, 18.), Vec2::splat(14.));
        for scale in [1., 1.25, 1.5, 1.75, 2., 3.] {
            let [h, v] = plus_bars(rect, scale);
            assert!((h.height() - v.width()).abs() < 0.001);
            assert!((h.width() - v.height()).abs() < 0.001);
            for bar in [h, v] {
                for edge in [bar.left(), bar.right(), bar.top(), bar.bottom()] {
                    let px = edge * scale;
                    assert!((px - px.round()).abs() < 0.001);
                }
            }
        }
    }

    #[test]
    fn empty_fields_distinguish_examples_from_entered_text() {
        let ctx = egui::Context::default();
        install_styles(&ctx);
        for theme in [egui::Theme::Light, egui::Theme::Dark] {
            ctx.set_theme(theme);
            let output = ctx.run(egui::RawInput::default(), |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    ui.visuals_mut().override_text_color = Some(Palette::new(ctx).label);
                    reader_field_style(ui);
                    form_text(ui, &mut String::new(), "1-3, 5");
                    form_text(ui, &mut "1-3, 5".to_owned(), "1-3, 5");
                });
            });
            let colors: Vec<_> = output
                .shapes
                .iter()
                .filter_map(|s| match &s.shape {
                    egui::Shape::Text(t) if t.galley.text() == "1-3, 5" => {
                        let ink = t.galley.job.sections[0].format.color;
                        Some(if ink == Color32::PLACEHOLDER {
                            t.fallback_color
                        } else {
                            ink
                        })
                    }
                    _ => None,
                })
                .collect();
            assert_eq!(colors.len(), 2);
            if theme == egui::Theme::Dark {
                assert!(colors[0].r() < colors[1].r(), "{colors:?}");
            } else {
                assert!(colors[0].r() > colors[1].r(), "{colors:?}");
            }
        }
    }

    #[test]
    fn dialog_corner_closes_only_cancellable_dialogs() {
        let ctx = egui::Context::default();
        crate::localization::install_fonts(&ctx);
        for dark in [false, true] {
            ctx.set_visuals(if dark {
                egui::Visuals::dark()
            } else {
                egui::Visuals::light()
            });
            let style = dialog_frame(&ctx);
            assert_eq!(style.shadow, egui::epaint::Shadow::NONE);
            assert_eq!(
                style.stroke,
                if dark {
                    Stroke::NONE
                } else {
                    Stroke::new(0.5, Color32::from_rgb(218, 215, 209))
                }
            );
            for can_close in [true, false] {
                let draw = |events| {
                    let mut dismissed = false;
                    let _ = ctx.run(
                        egui::RawInput {
                            events,
                            ..Default::default()
                        },
                        |ctx| {
                            let response =
                                show_dialog_with_close(ctx, "corner-test", can_close, |ui| {
                                    dialog_heading(ui, "Dialog");
                                    ui.allocate_space(Vec2::new(280., 60.));
                                });
                            dismissed = response.dismissed;
                        },
                    );
                    dismissed
                };
                for _ in 0..3 {
                    assert!(!draw(vec![]));
                }
                let corner = ctx
                    .memory(|m| m.area_rect("corner-test").unwrap())
                    .right_top();
                let click = |inset: f32| {
                    let pos = corner + egui::vec2(-inset, inset);
                    let pointer = |pressed| egui::Event::PointerButton {
                        pos,
                        button: egui::PointerButton::Primary,
                        pressed,
                        modifiers: egui::Modifiers::NONE,
                    };
                    assert!(!draw(vec![egui::Event::PointerMoved(pos), pointer(true)]));
                    draw(vec![pointer(false)])
                };
                assert!(!click(5.));
                assert_eq!(click(9.), can_close);
                assert_eq!(click(33.), can_close);
                assert!(!click(37.));
            }
        }
    }

    #[test]
    fn reader_fields_share_a_neutral_dark_surface_and_keep_the_light_style() {
        let context = egui::Context::default();
        install_styles(&context);
        for theme in [egui::Theme::Dark, egui::Theme::Light] {
            context.set_theme(theme);
            let frame = context.run(Default::default(), |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    ui.scope(|ui| {
                        reader_field_style(ui);
                        let mut page = 1;
                        ui.add_sized(egui::vec2(48.0, 28.0), egui::DragValue::new(&mut page));
                        if theme == egui::Theme::Dark {
                            let visuals = ui.visuals();
                            let widgets = &visuals.widgets;
                            assert_eq!(visuals.extreme_bg_color, widgets.inactive.bg_fill);
                            assert_ne!(widgets.hovered.bg_fill, widgets.inactive.bg_fill);
                            assert_eq!(widgets.open.bg_stroke, visuals.selection.stroke);
                            assert_eq!(widgets.active.bg_stroke, visuals.selection.stroke);
                        }
                    });
                    field_combo(ui, "zoom", 104.0, "100%", |_| {}, false);
                });
            });
            let fill = if theme == egui::Theme::Dark {
                rgb(0x27292d)
            } else {
                Palette::new(&context).action_background
            };
            let fields = frame
                .shapes
                .iter()
                .filter(
                    |shape| matches!(&shape.shape, egui::Shape::Rect(rect) if rect.fill == fill),
                )
                .count();
            assert_eq!(fields, 2, "{theme:?}");
        }
    }

    #[test]
    fn radio_selection_uses_theme_accent_in_both_themes() {
        for theme in [egui::Theme::Light, egui::Theme::Dark] {
            let context = egui::Context::default();
            context.set_theme(theme);
            let mut current = 1;
            let output = context.run(Default::default(), |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    radio_menu(ui, &mut current, [(0, "Single"), (1, "Two")]);
                });
            });
            let palette = Palette::for_dark_mode(theme == egui::Theme::Dark);
            assert!(!output.shapes.iter().any(|shape| matches!(
                &shape.shape, egui::Shape::Rect(rect) if rect.fill == palette.selected
            )));
            let circles: Vec<_> = output
                .shapes
                .iter()
                .filter_map(|shape| match &shape.shape {
                    egui::Shape::Circle(circle) => Some(circle),
                    _ => None,
                })
                .collect();
            assert_eq!(circles.len(), 3);
            assert!(circles[1].center.y - circles[0].center.y >= 29.);
            assert_eq!(circles[1].radius, 5.5);
            assert_eq!(circles[0].stroke.color, palette.secondary_label);
            assert_eq!(circles[1].stroke.color, palette.accent);
            assert_eq!(circles[2].fill, palette.accent);
        }
    }

    #[test]
    fn layout_menu_accepts_clicks_past_short_labels() {
        let ctx = egui::Context::default();
        let mut current = 1;
        let mut target = egui::Pos2::ZERO;
        for press in [None, Some(true), Some(false)] {
            let mut input = egui::RawInput::default();
            if let Some(pressed) = press {
                input.events.push(egui::Event::PointerMoved(target));
                input.events.push(egui::Event::PointerButton {
                    pos: target,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: Default::default(),
                });
            }
            let _ = ctx.run(input, |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    let top = ui.cursor().top();
                    let menu = ui.scope(|ui| {
                        radio_menu(
                            ui,
                            &mut current,
                            [(0, "Single"), (1, "Two pages with cover")],
                        )
                    });
                    target = egui::pos2(menu.response.rect.right() - 5., top + 13.);
                });
            });
        }
        assert_eq!(current, 0);
    }

    #[test]
    fn source_close_hover_is_square_and_stays_within_the_target() {
        let ctx = egui::Context::default();
        let rect = egui::Rect::from_center_size(egui::pos2(45., 45.), Vec2::splat(22.));
        for pointer in [egui::Pos2::ZERO, rect.center(), egui::Pos2::ZERO] {
            let output = ctx.run(
                egui::RawInput {
                    events: vec![egui::Event::PointerMoved(pointer)],
                    ..Default::default()
                },
                |ctx| {
                    egui::CentralPanel::default().show(ctx, |ui| {
                        source_close_button(ui, rect);
                    });
                },
            );
            let hover = Palette::new(&ctx).rail_hover;
            assert_eq!(
                output.shapes.iter().any(|shape| matches!(&shape.shape,
                    egui::Shape::Rect(r) if r.fill == hover && r.rect == rect.shrink(1.)
                )),
                rect.contains(pointer)
            );
        }
    }

    #[test]
    fn export_menu_button_has_no_idle_fill() {
        let context = egui::Context::default();
        let frame = |pointer| {
            let mut rect = egui::Rect::NOTHING;
            let mut hover = Color32::TRANSPARENT;
            let output = context.run(
                egui::RawInput {
                    events: vec![egui::Event::PointerMoved(pointer)],
                    ..Default::default()
                },
                |context| {
                    egui::CentralPanel::default().show(context, |ui| {
                        hover = Palette::new(context).rail_hover;
                        rect = reader_menu(ui, toolbar_icon!("download"), |_| {}).rect;
                    });
                },
            );
            let fills: Vec<_> = output
                .shapes
                .iter()
                .filter_map(|shape| match &shape.shape {
                    egui::Shape::Rect(shape)
                        if shape.rect == rect && shape.fill != Color32::TRANSPARENT =>
                    {
                        Some(shape.fill)
                    }
                    _ => None,
                })
                .collect();
            (rect, fills, hover)
        };
        let outside = egui::pos2(500.0, 500.0);
        let (rect, fills, _) = frame(outside);
        assert!(fills.is_empty());
        let (_, fills, hover) = frame(rect.center());
        assert_eq!(fills, [hover]);
        assert!(frame(outside).1.is_empty());
    }

    #[test]
    fn tool_footers_align_across_panel_insets_and_window_sizes() {
        let ctx = egui::Context::default();
        crate::localization::install_fonts(&ctx);
        install_styles(&ctx);
        for theme in [egui::Theme::Light, egui::Theme::Dark] {
            ctx.set_theme(theme);
            for width in [350., 826.] {
                let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(width, 370.));
                for inset in [0, TOOL_CONTENT_MARGIN] {
                    let output = ctx.run(
                        egui::RawInput {
                            screen_rect: Some(screen),
                            ..Default::default()
                        },
                        |ctx| {
                            let p = Palette::new(ctx);
                            egui::CentralPanel::default()
                                .frame(p.frame(p.paper, inset, inset))
                                .show(ctx, |ui| {
                                    let footer = ToolFooter::new(ui, inset);
                                    footer.show(ui, "Status", |ui| {
                                        ToolFooter::save_buttons(ui, true, true);
                                    });
                                });
                        },
                    );
                    let p = Palette::new(&ctx);
                    let button = |fill| {
                        output
                            .shapes
                            .iter()
                            .find_map(|shape| match &shape.shape {
                                egui::Shape::Rect(r)
                                    if r.fill == fill && r.rect.height() == 34. =>
                                {
                                    Some(r.rect)
                                }
                                _ => None,
                            })
                            .unwrap()
                    };
                    let save = button(p.primary);
                    let copy = button(p.action_background);
                    let margin = f32::from(TOOL_CONTENT_MARGIN);
                    assert_eq!(save.right(), width - margin);
                    assert!(output.shapes.iter().any(|shape| matches!(&shape.shape,
                        egui::Shape::LineSegment { points, stroke } if stroke.color == p.rule
                            && points[0].x == margin && points[1].x == save.right()
                            && points[0].y == save.top() - ToolFooter::PADDING
                                - if width < 550. { ToolFooter::STATUS_HEIGHT } else { 0. }
                    )));
                    assert_eq!(save.bottom(), screen.bottom() - 10.);
                    assert_eq!(save.left() - copy.right(), 8.);
                    assert_eq!(save.y_range(), copy.y_range());
                    let status = output
                        .shapes
                        .iter()
                        .find_map(|shape| match &shape.shape {
                            egui::Shape::Text(t) if t.galley.text() == "Status" => {
                                Some(t.visual_bounding_rect())
                            }
                            _ => None,
                        })
                        .unwrap();
                    assert!((status.left() - 18.).abs() < 2.);
                    if width < 550. {
                        assert!(status.bottom() < save.top());
                    } else {
                        assert!(status.right() < copy.left());
                    }
                }
            }
        }
    }

    #[test]
    fn primary_button_darkens_on_hover_without_changing_bounds() {
        let context = egui::Context::default();
        let frame = |pointer| {
            let mut rect = egui::Rect::NOTHING;
            let mut primary = Color32::TRANSPARENT;
            let output = context.run(
                egui::RawInput {
                    events: vec![egui::Event::PointerMoved(pointer)],
                    ..Default::default()
                },
                |context| {
                    egui::CentralPanel::default().show(context, |ui| {
                        primary = Palette::new(context).primary;
                        let button = egui::Button::new("Test").min_size(egui::vec2(76.0, 24.0));
                        rect = ui.add(button_surface(button, primary, Stroke::NONE)).rect;
                    });
                },
            );
            let fill = output.shapes.iter().find_map(|shape| match &shape.shape {
                egui::Shape::Rect(shape) if shape.rect == rect => Some(shape.fill),
                _ => None,
            });
            (rect, fill, primary)
        };
        let (rect, fill, primary) = frame(egui::pos2(500.0, 500.0));
        assert_eq!(fill, Some(primary));
        let (hover_rect, fill, _) = frame(rect.center());
        assert_eq!(hover_rect, rect);
        assert_eq!(fill, Some(shade_button(primary, 0.79)));
    }

    #[test]
    fn scrolling_tools_stay_above_the_opaque_footer() {
        let context = egui::Context::default();
        crate::localization::install_fonts(&context);
        for theme in [egui::Theme::Light, egui::Theme::Dark] {
            context.set_theme(theme);
            let palette = Palette::new(&context);
            for delta in [0.0, -17.0, -38.0] {
                let frame = context.run(
                    egui::RawInput {
                        screen_rect: Some(egui::Rect::from_min_size(
                            egui::Pos2::ZERO,
                            egui::vec2(200., 470.),
                        )),
                        events: vec![
                            egui::Event::PointerMoved(egui::pos2(90., 200.)),
                            egui::Event::MouseWheel {
                                unit: egui::MouseWheelUnit::Point,
                                delta: egui::vec2(0., delta),
                                modifiers: egui::Modifiers::NONE,
                            },
                        ],
                        ..Default::default()
                    },
                    |ctx| {
                        egui::CentralPanel::default().show(ctx, |ui| {
                            rail(ui, &palette, Tool::Reader);
                        });
                    },
                );
                let top = frame
                    .shapes
                    .iter()
                    .find_map(|s| match &s.shape {
                        egui::Shape::Rect(r) if r.fill == palette.rail && r.fill.a() == 255 => {
                            Some(r.rect.top())
                        }
                        _ => None,
                    })
                    .unwrap();
                for s in &frame.shapes {
                    if let egui::Shape::Text(t) = &s.shape {
                        if Tool::GROUPS.iter().any(|(_, tools)| {
                            tools.iter().any(|tool| tool.label() == t.galley.text())
                        }) {
                            assert!(s.clip_rect.bottom() <= top);
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn sidebar_drag_and_double_click_resize_the_divider() {
        let context = egui::Context::default();
        let mut width = SidebarWidth::load(None, "test-sidebar", 200.0, 156.0, 300.0);
        let mut time = 0.0;
        let mut frame = |events| {
            time += 0.05;
            let _ = context.run(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(800.0, 600.0),
                    )),
                    events,
                    time: Some(time),
                    ..Default::default()
                },
                |context| {
                    width = width.show(context, Frame::new().inner_margin(15), |_| {});
                },
            );
            width.value
        };
        let point = |x| egui::pos2(x, 100.0);
        let button = |x, pressed| egui::Event::PointerButton {
            pos: point(x),
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        assert_eq!(frame(vec![]), 200.0);
        frame(vec![egui::Event::PointerMoved(point(198.0))]);
        frame(vec![button(198.0, true)]);
        assert_eq!(frame(vec![egui::Event::PointerMoved(point(258.0))]), 260.0);
        frame(vec![button(258.0, false)]);

        for _ in 0..2 {
            frame(vec![button(258.0, true)]);
            frame(vec![button(258.0, false)]);
        }
        assert_eq!(frame(vec![]), 200.0);
    }
}
