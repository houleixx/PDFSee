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
    for dy in [-4.0, 4.0] {
        ui.painter().line_segment(
            [
                close_center + egui::vec2(-4.0, dy),
                close_center + egui::vec2(4.0, -dy),
            ],
            stroke,
        );
    }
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

impl Tool {
    pub const GROUPS: [((&'static str, &'static str), &'static [Self]); 4] = [
        (("Workspace", "工作区"), &[Self::Reader]),
        (
            ("Page tools", "页面工具"),
            &[
                Self::Merge,
                Self::Split,
                Self::Compress,
                Self::Extract,
                Self::Organize,
                Self::Watermark,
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
                "按列表顺序把多份 PDF 合成一份。",
            ),
            Self::Compress => tr(
                "Save a smaller copy and keep text searchable.",
                "另存较小的副本，保留已有的可搜索文字。",
            ),
            Self::Split => tr(
                "Split a PDF into files with a fixed number of pages.",
                "按每份页数拆分 PDF。",
            ),
            Self::Extract => tr(
                "Save a selected range as a new PDF.",
                "将指定页面提取为一份新 PDF。",
            ),
            Self::Organize => tr(
                "Reorder pages and adjust their orientation.",
                "按指定顺序重排页面，并可调整输出方向。",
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

    pub fn export_action(self) -> (&'static str, f32) {
        match self {
            Self::Reader | Self::Watermark => unreachable!("this workspace has its own actions"),
            Self::Merge => (tr("Merge and Save", "合并并保存"), 128.0),
            Self::Compress => (tr("Compress and Save", "压缩并另存为"), 168.0),
            Self::Split => (tr("Choose Folder and Split", "选择目录并拆分"), 192.0),
            Self::Extract => (tr("Extract and Save", "提取并保存"), 150.0),
            Self::Organize => (tr("Save Organized PDF", "保存整理后的 PDF"), 176.0),
            Self::Pages => (tr("Choose Folder and Export", "选择目录并导出"), 204.0),
            Self::LongImage => (tr("Save Long Image", "保存长图"), 140.0),
            Self::ImagePdf => (tr("Save Image-only PDF", "保存纯图 PDF"), 170.0),
            Self::Slides => (tr("Save PowerPoint", "保存 PPT"), 146.0),
            Self::Word => (tr("Save Word Document", "保存 Word"), 170.0),
            Self::Images | Self::Office => (tr("Convert and Save", "转换并保存"), 150.0),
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

pub const HEADER_BUTTON_HEIGHT: f32 = 24.0;
pub const BUTTON_CORNER_RADIUS: u8 = 6;
const FORM_BUTTON_HEIGHT: f32 = 28.0;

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

pub fn action(
    ui: &mut Ui,
    icon: &'static [u8],
    label: &str,
    size: Vec2,
    accent_icon: bool,
    primary: bool,
) -> egui::Response {
    let palette = Palette::new(ui.ctx());
    let (rect, response) = ui.allocate_exact_size(size, egui::Sense::click());
    let enabled = ui.is_enabled();
    let (fill, ink, border) = if !enabled {
        let ink = if ui.visuals().dark_mode {
            rgb(0xa9a5a5)
        } else {
            rgb(0x575c61)
        };
        (palette.panel, ink, Stroke::new(1.0, palette.action_border))
    } else if primary {
        (palette.primary, Color32::WHITE, Stroke::NONE)
    } else {
        (
            palette.action_background,
            palette.action_ink,
            Stroke::new(1.0, palette.action_border),
        )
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
    let font = egui::FontId::new(13.0, egui::FontFamily::Name("ui-bold".into()));
    let galley = painter.layout_no_wrap(label.to_owned(), font, ink);
    let content_left = rect.center().x - (19.0 + galley.size().x) / 2.0;
    let icon_rect = egui::Rect::from_center_size(
        egui::pos2(content_left + 7.0, rect.center().y),
        Vec2::splat(14.0),
    );
    painter.image(
        texture(ui.ctx(), icon).id(),
        icon_rect,
        egui::Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1.0, 1.0)),
        if accent_icon && enabled {
            palette.icon_accent
        } else {
            ink
        },
    );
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

pub fn rail(ui: &mut Ui, palette: &Palette, active: Tool) -> (Option<Tool>, egui::Response) {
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
                    let (rect, response) = ui.allocate_exact_size(
                        Vec2::new(ui.available_width(), 32.0),
                        egui::Sense::click(),
                    );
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
                    let painter = ui.painter().with_clip_rect(rect);
                    let icon = egui::Rect::from_center_size(
                        egui::pos2(rect.left() + 15.5, rect.center().y),
                        Vec2::splat(15.0),
                    );
                    let (icon_texture, icon, tint) = if selected {
                        let scale = ui.ctx().pixels_per_point();
                        let pixels = (icon.width() * scale).round().max(1.0) as u32;
                        let min = (icon.min.to_vec2() * scale).round() / scale;
                        (
                            selected_rail_icon(
                                ui.ctx(),
                                tool.icon(),
                                palette.icon_accent,
                                fill,
                                pixels,
                            ),
                            egui::Rect::from_min_size(
                                min.to_pos2(),
                                Vec2::splat(pixels as f32 / scale),
                            ),
                            Color32::WHITE,
                        )
                    } else {
                        (texture(ui.ctx(), tool.icon()), icon, ink)
                    };
                    painter.image(
                        icon_texture.id(),
                        icon,
                        egui::Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1.0, 1.0)),
                        tint,
                    );
                    let galley = painter.layout_no_wrap(
                        tool.label().into(),
                        egui::FontId::new(13.0, regular.clone()),
                        ink,
                    );
                    let pos =
                        egui::pos2(rect.left() + 30.0, rect.center().y - galley.size().y / 2.0);
                    painter.galley(pos, galley, ink);
                    button_focus(ui, &response, 7);
                    if response.clicked() {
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
        tr("Files are processed locally", "文件在本机处理"),
        egui::FontId::new(11.0, regular),
        muted,
    );
    (clicked, brand)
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
                                        false,
                                        true,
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
                                    egui::FontId::proportional(13.0),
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
        egui::FontId::new(13.0, egui::FontFamily::Name("ui-bold".into())),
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

pub fn form_label(ui: &mut Ui, text: &str) {
    ui.label(
        RichText::new(text)
            .size(14.0)
            .family(egui::FontFamily::Name("ui-bold".into())),
    );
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

pub fn form_text(ui: &mut Ui, value: &mut String, placeholder: &str) {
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
                .hint_text(placeholder)
                .font(egui::FontId::proportional(13.0))
                .desired_width(f32::INFINITY)
                .min_size(egui::vec2(0.0, 28.0))
                .margin(Margin::symmetric(8, 4))
                .vertical_align(egui::Align::Center),
        );
    });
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
                style
                    .text_styles
                    .insert(egui::TextStyle::Button, egui::FontId::proportional(13.0));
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
        egui::FontId::proportional(13.0),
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

pub fn form_submit(ui: &mut Ui, tool: Tool, enabled: bool) -> bool {
    let (label, width) = tool.export_action();
    ui.add_space(15.0);
    let size = egui::vec2(width.min(ui.available_width()), FORM_BUTTON_HEIGHT);
    ui.add_enabled_ui(enabled, |ui| {
        action(ui, toolbar_icon!("arrow-right"), label, size, false, false).clicked()
    })
    .inner
}

pub fn form_button(ui: &mut Ui, label: &str, width: f32, enabled: bool) -> bool {
    let size = egui::vec2(width.min(ui.available_width()), FORM_BUTTON_HEIGHT);
    ui.allocate_ui_with_layout(size, egui::Layout::top_down(egui::Align::Center), |ui| {
        let response = ui.add_enabled(
            enabled,
            egui::Button::new(
                RichText::new(label)
                    .size(13.0)
                    .family(egui::FontFamily::Name("ui-bold".into())),
            )
            .min_size(size)
            .truncate()
            .corner_radius(BUTTON_CORNER_RADIUS),
        );
        button_focus(ui, &response, BUTTON_CORNER_RADIUS);
        response.clicked()
    })
    .inner
}

/// Mutually exclusive choices share one outline and one divider per boundary.
pub fn segments<T: PartialEq + Copy>(
    ui: &mut Ui,
    value: &mut T,
    choices: &[(T, &str)],
    size: Vec2,
) -> bool {
    let palette = Palette::new(ui.ctx());
    let (outer, _) = ui.allocate_exact_size(size, egui::Sense::hover());
    let old = *value;
    let width = outer.width() / choices.len() as f32;
    for (i, &(choice, label)) in choices.iter().enumerate() {
        let rect = egui::Rect::from_min_size(
            outer.min + egui::vec2(width * i as f32, 0.),
            egui::vec2(width, size.y),
        );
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
        let font = egui::FontId::proportional(if size.y >= 35. { 14. } else { 13. });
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
    }
    for i in 1..choices.len() {
        ui.painter().vline(
            outer.left() + width * i as f32,
            outer.y_range(),
            Stroke::new(1., palette.rule),
        );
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
