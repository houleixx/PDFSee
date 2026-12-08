use super::{
    localization::{chinese_ui, tr},
    pdf, workspace,
};
use eframe::egui::{self, Color32, Context, Rect, Ui, Vec2};
use image::{imageops::sample_bilinear, DynamicImage, GrayImage, Rgba, RgbaImage};
use pdfium_render::prelude::*;
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Scope {
    #[default]
    All,
    Current,
    Custom,
}

#[derive(Clone, PartialEq)]
struct Style {
    text: String,
    size: u8,
    opacity: u8,
    color: [u8; 3],
}

impl Default for Style {
    fn default() -> Self {
        Self {
            text: tr(
                "Internal material\nFor review only\nDo not distribute",
                "内部资料\n仅供审阅\n请勿外传",
            )
            .into(),
            size: 26,
            opacity: 30,
            color: [152, 37, 30],
        }
    }
}

const DESIGN_PAGE_WIDTH: f32 = 290.0;
const RASTER_SCALE: f32 = 4.0;

pub(super) struct Stamp {
    coverage: GrayImage,
    size: Vec2,
    color: [u8; 3],
    opacity: u8,
}

impl Stamp {
    fn new(context: &Context, style: &Style) -> Result<Self, &'static str> {
        if style.text.trim().is_empty() {
            return Err(tr("Enter watermark text.", "请输入水印文字。"));
        }
        let font = egui::FontId::new(
            RASTER_SCALE * f32::from(style.size),
            egui::FontFamily::Name("ui-bold".into()),
        );
        context.fonts(|fonts| {
            if !style
                .text
                .chars()
                .filter(|ch| !ch.is_whitespace())
                .all(|ch| fonts.has_glyph(&font, ch))
            {
                return Err(tr(
                    "Some characters are unavailable in the installed fonts.",
                    "当前字体缺少部分水印文字。",
                ));
            }
            let line_height = font.size * 1.32;
            let mut job = egui::text::LayoutJob::simple(
                style.text.replace("\r\n", "\n"),
                font,
                Color32::WHITE,
                DESIGN_PAGE_WIDTH * 0.9 * RASTER_SCALE,
            );
            job.sections[0].format.line_height = Some(line_height);
            job.halign = egui::Align::Center;
            let galley = fonts.layout_job(job);
            let bounds = galley.rows.iter().fold(galley.rect, |bounds, row| {
                bounds.union(row.visuals.mesh_bounds)
            });
            let density = fonts
                .pixels_per_point()
                .min(2048.0 / bounds.size().max_elem());
            let mut coverage = GrayImage::new(
                (bounds.width() * density).ceil().max(1.0) as u32,
                (bounds.height() * density).ceil().max(1.0) as u32,
            );
            let atlas = fonts.texture_atlas();
            let atlas = atlas.lock();
            let atlas = atlas.image();
            for row in &galley.rows {
                let visuals = &row.visuals;
                // Egui stores each glyph as four vertices with UVs in atlas pixels.
                for quad in
                    visuals.mesh.vertices[visuals.glyph_vertex_range.clone()].chunks_exact(4)
                {
                    let first = quad[0];
                    let last = quad[3];
                    let from = (first.pos - bounds.min) * density;
                    let to = (last.pos - bounds.min) * density;
                    let span = to - from;
                    for y in
                        from.y.floor().max(0.0) as u32..(to.y.ceil() as u32).min(coverage.height())
                    {
                        for x in from.x.floor().max(0.0) as u32
                            ..(to.x.ceil() as u32).min(coverage.width())
                        {
                            let u = (x as f32 + 0.5 - from.x) / span.x;
                            let v = (y as f32 + 0.5 - from.y) / span.y;
                            if !(0.0..1.0).contains(&u) || !(0.0..1.0).contains(&v) {
                                continue;
                            }
                            let sx = (first.uv.x + u * (last.uv.x - first.uv.x)) as usize;
                            let sy = (first.uv.y + v * (last.uv.y - first.uv.y)) as usize;
                            let alpha = (atlas[(sx, sy)] * 255.0).round() as u8;
                            let pixel = &mut coverage.get_pixel_mut(x, y)[0];
                            *pixel = (*pixel).max(alpha);
                        }
                    }
                }
            }
            Ok(Self {
                coverage,
                size: bounds.size() / RASTER_SCALE,
                color: style.color,
                opacity: style.opacity,
            })
        })
    }

    // Corners in displayed page coordinates, measured from the page center.
    fn corners(&self, page_size: Vec2, angle: i16) -> [Vec2; 4] {
        let rotation = egui::emath::Rot2::from_angle(f32::from(angle).to_radians());
        let half = self.size * 0.5;
        let corners = [
            rotation * egui::vec2(-half.x, -half.y),
            rotation * egui::vec2(half.x, -half.y),
            rotation * egui::vec2(-half.x, half.y),
            rotation * egui::vec2(half.x, half.y),
        ];
        let extent = corners[0].abs().max(corners[1].abs()) * 2.0;
        // The controls use the design's preview units. Apply the same proportion on the PDF page.
        let scale = (page_size * 0.9 / extent)
            .min_elem()
            .min(page_size.x / DESIGN_PAGE_WIDTH);
        corners.map(|corner| corner * scale)
    }

    fn alpha(&self, coverage: u8) -> u8 {
        ((u16::from(coverage) * u16::from(self.opacity) + 50) / 100) as u8
    }

    fn composite(&self, page: &RgbaImage, page_size: Vec2, angle: i16) -> ([u32; 2], RgbaImage) {
        let size = egui::vec2(page.width() as f32, page.height() as f32);
        let corners = self
            .corners(page_size, angle)
            .map(|offset| (offset / page_size + Vec2::splat(0.5)) * size);
        let [origin, top_right, bottom_left, _] = corners;
        let right = top_right - origin;
        let down = bottom_left - origin;
        let determinant = right.x * down.y - right.y * down.x;
        let min = corners
            .into_iter()
            .fold(Vec2::splat(f32::INFINITY), Vec2::min);
        let max = corners.into_iter().fold(Vec2::ZERO, Vec2::max).min(size);
        let left = min.x.floor().max(0.0) as u32;
        let top = min.y.floor().max(0.0) as u32;
        let width = max.x.ceil() as u32 - left;
        let height = max.y.ceil() as u32 - top;
        let stride = page.width() as usize * 4;
        let start = left as usize * 4;
        let end = start + width as usize * 4;
        let mut pixels = Vec::with_capacity(width as usize * height as usize * 4);
        for row in page
            .as_raw()
            .chunks_exact(stride)
            .skip(top as usize)
            .take(height as usize)
        {
            pixels.extend_from_slice(&row[start..end]);
        }
        let mut patch = RgbaImage::from_raw(width, height, pixels).expect("RGBA patch dimensions");
        for (x, y, pixel) in patch.enumerate_pixels_mut() {
            let offset = egui::vec2((left + x) as f32 + 0.5, (top + y) as f32 + 0.5) - origin;
            let u = (offset.x * down.y - offset.y * down.x) / determinant;
            let v = (right.x * offset.y - right.y * offset.x) / determinant;
            let Some(sample) = sample_bilinear(&self.coverage, u, v) else {
                continue;
            };
            // PDF uses normal source-over blending in the page's RGB space.
            let coverage = u32::from(self.alpha(sample[0]));
            for (channel, ink) in pixel.0[..3].iter_mut().zip(self.color) {
                *channel =
                    ((u32::from(ink) * coverage + u32::from(*channel) * (255 - coverage) + 127)
                        / 255) as u8;
            }
        }
        ([left, top], patch)
    }

    pub(super) fn write(
        &self,
        document: &PdfDocument<'_>,
        pages: &[u16],
        angle: i16,
    ) -> Result<(), PdfiumError> {
        let [red, green, blue] = self.color;
        let image = DynamicImage::ImageRgba8(RgbaImage::from_fn(
            self.coverage.width(),
            self.coverage.height(),
            |x, y| {
                Rgba([
                    red,
                    green,
                    blue,
                    self.alpha(self.coverage.get_pixel(x, y)[0]),
                ])
            },
        ));
        for &index in pages {
            let mut page = document.pages().get(index.into())?;
            let size = egui::vec2(page.width().value, page.height().value);
            if !size.is_finite() || size.min_elem() <= 0.0 {
                return Err(PdfiumError::ImageSizeOutOfBounds);
            }
            // Map the displayed page into PDF space, including an existing page rotation or crop.
            let pixels = (size * (2048.0 / size.max_elem()))
                .round()
                .max(Vec2::splat(1.0));
            let config = PdfRenderConfig::new().set_target_size(pixels.x as i32, pixels.y as i32);
            let point = |x, y| {
                page.pixels_to_points(x, y, &config)
                    .map(|(x, y)| egui::vec2(x.value, y.value))
            };
            let top_left = point(0, 0)?;
            let horizontal = point(pixels.x as i32, 0)? - top_left;
            let vertical = point(0, pixels.y as i32)? - top_left;
            let [tl, _, bl, br] = self.corners(size, angle).map(|corner| {
                top_left
                    + horizontal * (0.5 + corner.x / size.x)
                    + vertical * (0.5 + corner.y / size.y)
            });
            let right = br - bl;
            let up = tl - bl;
            let mut object = PdfPageImageObject::new(document, &image)?;
            object.reset_matrix(PdfMatrix::new(right.x, right.y, up.x, up.y, bl.x, bl.y))?;
            page.objects_mut().add_image_object(object)?;
        }
        Ok(())
    }
}

struct Preview {
    page: u16,
    texture: egui::TextureHandle,
    image: RgbaImage,
    drag_image: Option<RgbaImage>,
    marked: Option<PreviewPatch>,
    size: Vec2,
}

struct PreviewPatch {
    angle: i16,
    draft: bool,
    origin: [u32; 2],
    base_size: Vec2,
    texture: egui::TextureHandle,
}

pub(super) struct Form {
    style: Style,
    angle: i16,
    scope: Scope,
    range: String,
    source: Option<PathBuf>,
    page: u16,
    preview: Option<Preview>,
    stamp: Option<(Style, Stamp)>,
    confirming: bool,
    show_preview: bool,
}

impl Default for Form {
    fn default() -> Self {
        Self {
            style: Style::default(),
            angle: -28,
            scope: Scope::All,
            range: String::new(),
            source: None,
            page: 0,
            preview: None,
            stamp: None,
            confirming: false,
            show_preview: true,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Action {
    SaveCurrent,
    SaveCopy,
}

impl Form {
    pub(super) fn confirming(&self) -> bool {
        self.confirming
    }

    pub(super) fn set_source(&mut self, path: &Path, page: u16) {
        if self.source.as_deref() != Some(path) {
            self.source = Some(path.to_owned());
            self.page = page;
            self.preview = None;
            self.confirming = false;
        }
    }

    pub(super) fn edit<'a>(&'a self, pages: &'a [u16]) -> pdf::Edit<'a> {
        let (_, stamp) = self.stamp.as_ref().expect("validated watermark");
        pdf::Edit::Watermark {
            pages,
            stamp,
            angle: self.angle,
        }
    }

    pub(super) fn pages(&self, current: u16, count: u16) -> Result<Vec<u16>, String> {
        match self.scope {
            Scope::All => Ok((0..count).collect()),
            Scope::Current => Ok(vec![current]),
            Scope::Custom if self.range.trim().is_empty() => {
                Err(tr("Enter a page range.", "请输入页码范围。").into())
            }
            Scope::Custom => {
                let mut pages = pdfsee::pages::parse(&self.range, usize::from(count))?;
                pages.sort_unstable();
                pages.dedup();
                Ok(pages.into_iter().map(|page| page as u16).collect())
            }
        }
    }

    pub(super) fn show(
        &mut self,
        ui: &mut Ui,
        document: &pdf::Document<'_>,
        current: u16,
    ) -> Option<Action> {
        let count = document.page_count();
        if count == 0 {
            ui.label(tr("This PDF has no pages.", "这份 PDF 没有页面。"));
            return None;
        }
        self.page = self.page.min(count - 1);
        let palette = workspace::Palette::new(ui.ctx());
        let wide = ui.available_width() >= 600.0;
        let footer_height = if ui.available_width() < 550.0 {
            90.0
        } else {
            68.0
        };
        let body_height = (ui.available_height() - footer_height).max(0.0);
        let preview_height = (body_height - 74.0).clamp(104.0, 411.0);
        let text_rows = if body_height < 340.0 { 3 } else { 5 };
        let divider_y = ui.cursor().top();
        ui.painter().hline(
            ui.max_rect().x_range(),
            divider_y,
            egui::Stroke::new(1.0, palette.rule),
        );
        let (pages, stamp_error) = egui::ScrollArea::vertical()
            .max_height(body_height)
            .scroll_bar_visibility(if wide {
                egui::scroll_area::ScrollBarVisibility::VisibleWhenNeeded
            } else {
                egui::scroll_area::ScrollBarVisibility::AlwaysVisible
            })
            .auto_shrink(false)
            .show(ui, |ui| {
                let available = ui.available_width();
                if wide {
                    ui.spacing_mut().item_spacing.x = 0.0;
                    ui.horizontal_top(|ui| {
                        let left = (available - 260.0).min(380.0);
                        let settings = ui.allocate_ui_with_layout(
                            egui::vec2(left, 0.0),
                            egui::Layout::top_down(egui::Align::Min),
                            |ui| {
                                ui.set_width(left);
                                egui::Frame::new()
                                    .inner_margin(22)
                                    .show(ui, |ui| {
                                        ui.set_width(left - 44.0);
                                        self.settings(ui, current, count, text_rows)
                                    })
                                    .inner
                            },
                        );
                        ui.painter().vline(
                            settings.response.rect.right(),
                            settings.response.rect.top()
                                ..=settings.response.rect.top() + body_height,
                            egui::Stroke::new(1.0, palette.rule),
                        );
                        ui.allocate_ui_with_layout(
                            egui::vec2(available - left, 0.0),
                            egui::Layout::top_down(egui::Align::Min),
                            |ui| {
                                ui.set_width(available - left);
                                self.preview(
                                    ui,
                                    document,
                                    settings.inner.0.as_deref().unwrap_or_default(),
                                    preview_height,
                                    body_height,
                                );
                            },
                        );
                        settings.inner
                    })
                    .inner
                } else {
                    let result = egui::Frame::new()
                        .inner_margin(egui::Margin::symmetric(20, 14))
                        .show(ui, |ui| {
                            ui.set_width((available - 40.0).max(0.0));
                            let result = self.settings(ui, current, count, text_rows);
                            ui.add_space(8.0);
                            if ui
                                .button(if self.show_preview {
                                    tr("Hide preview", "收起预览")
                                } else {
                                    tr("Show preview", "展开预览")
                                })
                                .clicked()
                            {
                                self.show_preview = !self.show_preview;
                            }
                            result
                        })
                        .inner;
                    if self.show_preview {
                        self.preview(
                            ui,
                            document,
                            result.0.as_deref().unwrap_or_default(),
                            preview_height,
                            0.0,
                        );
                    }
                    result
                }
            })
            .inner;
        let enabled = pages.as_ref().is_ok_and(|pages| !pages.is_empty()) && self.stamp.is_some();
        let status = match (&pages, stamp_error) {
            (_, Some(error)) => error.to_owned(),
            (Err(error), _) => error.clone(),
            (Ok(pages), _) => {
                if chinese_ui() {
                    format!("应用于 {} 页", pages.len())
                } else {
                    format!("Apply to {} pages", pages.len())
                }
            }
        };
        let mut action = None;
        egui::Frame::new()
            .inner_margin(egui::Margin::symmetric(20, 12))
            .show(ui, |ui| {
                let divider_y = ui.cursor().top() - 12.0;
                ui.painter().hline(
                    ui.max_rect().x_range().expand(20.0),
                    divider_y,
                    egui::Stroke::new(1.0, palette.rule),
                );
                let compact = ui.available_width() < 510.0;
                if compact {
                    ui.add(
                        egui::Label::new(
                            egui::RichText::new(&status)
                                .size(12.0)
                                .color(palette.secondary_label),
                        )
                        .truncate(),
                    );
                    ui.add_space(5.0);
                }
                ui.allocate_ui_with_layout(
                    egui::vec2(ui.available_width(), 38.0),
                    egui::Layout::right_to_left(egui::Align::Center),
                    |ui| {
                        ui.spacing_mut().button_padding = egui::vec2(13.0, 8.0);
                        ui.spacing_mut().item_spacing.x = 8.0;
                        if ui
                            .add_enabled(
                                enabled,
                                workspace::button_surface(
                                    egui::Button::new(
                                        egui::RichText::new(tr(
                                            "Save to Current Document",
                                            "保存到当前文档",
                                        ))
                                        .color(Color32::WHITE),
                                    )
                                    .min_size(egui::vec2(0.0, 38.0)),
                                    palette.primary,
                                    egui::Stroke::NONE,
                                ),
                            )
                            .clicked()
                        {
                            self.confirming = true;
                        }
                        if ui
                            .add_enabled(
                                enabled,
                                outline_button(
                                    tr("Save As…", "另存为…"),
                                    &palette,
                                    egui::vec2(0.0, 38.0),
                                ),
                            )
                            .clicked()
                        {
                            action = Some(Action::SaveCopy);
                        }
                        if ui
                            .add(outline_button(
                                tr("Reset", "重置"),
                                &palette,
                                egui::vec2(0.0, 38.0),
                            ))
                            .clicked()
                        {
                            self.style = Style::default();
                            self.angle = -28;
                            self.scope = Scope::All;
                            self.range.clear();
                            self.page = current;
                        }
                        if !compact {
                            ui.with_layout(
                                egui::Layout::left_to_right(egui::Align::Center),
                                |ui| {
                                    ui.add(
                                        egui::Label::new(
                                            egui::RichText::new(&status)
                                                .size(12.0)
                                                .color(palette.secondary_label),
                                        )
                                        .truncate(),
                                    );
                                },
                            );
                        }
                    },
                );
            });
        if self.confirming {
            let dialog = workspace::dialog_card(ui.ctx(), "save-watermark").show(ui.ctx(), |ui| {
                workspace::dialog_heading(ui, tr("Save to Current Document", "保存到当前文档"));
                ui.label(tr(
                    "Write the watermark to the current PDF?",
                    "将水印写入当前 PDF？",
                ));
                ui.horizontal_wrapped(|ui| {
                    let cancel = ui.button(tr("Cancel", "取消")).clicked();
                    let save = ui
                        .add_enabled(enabled, egui::Button::new(tr("Save", "保存")))
                        .clicked();
                    (cancel, save)
                })
                .inner
            });
            let (cancel, save) = dialog.inner;
            if cancel || save || dialog.should_close() {
                self.confirming = false;
            }
            if save {
                action = Some(Action::SaveCurrent);
            }
        }
        action
    }

    fn settings(
        &mut self,
        ui: &mut Ui,
        current: u16,
        count: u16,
        text_rows: usize,
    ) -> (Result<Vec<u16>, String>, Option<&'static str>) {
        ui.spacing_mut().item_spacing.y = 4.0;
        workspace::form_label(ui, tr("Watermark text", "水印文字"));
        ui.scope(|ui| {
            workspace::outlined_field_style(ui);
            ui.visuals_mut().selection.stroke = egui::Stroke::new(1.0, Color32::GRAY);
            ui.add(
                egui::TextEdit::multiline(&mut self.style.text)
                    .desired_width(f32::INFINITY)
                    .desired_rows(text_rows)
                    .margin(egui::Margin::symmetric(8, 6))
                    .char_limit(120)
                    .hint_text(tr("Internal use only", "仅供内部使用")),
            );
        });
        ui.weak(tr(
            "Press Enter for a new line. Up to 120 characters.",
            "按回车换行，最多 120 字。",
        ));
        ui.add_space(8.0);
        let labels = [
            tr("Font size", "字号"),
            tr("Opacity", "不透明度"),
            tr("Rotation", "旋转"),
            tr("Text color", "文字颜色"),
        ];
        let tag_width = labels
            .iter()
            .map(|label| {
                ui.painter()
                    .layout_no_wrap(
                        (*label).into(),
                        egui::TextStyle::Body.resolve(ui.style()),
                        Color32::WHITE,
                    )
                    .size()
                    .x
            })
            .fold(0.0, f32::max);
        let angle = &mut self.angle;
        let slider_width = (ui.available_width() - tag_width - 60.0).clamp(32.0, 230.0);
        let palette = workspace::Palette::new(ui.ctx());
        egui::Grid::new("watermark-style")
            .min_col_width(0.0)
            .spacing(egui::vec2(9.0, 7.0))
            .show(ui, |ui| {
                ui.spacing_mut().slider_width = slider_width;
                style_label(ui, labels[0], tag_width);
                style_slider(ui, &mut self.style.size, 12..=42, &palette);
                ui.label(self.style.size.to_string());
                ui.end_row();
                style_label(ui, labels[1], tag_width);
                style_slider(ui, &mut self.style.opacity, 5..=100, &palette);
                ui.label(format!("{}%", self.style.opacity));
                ui.end_row();
                style_label(ui, labels[2], tag_width);
                style_slider(ui, angle, -90..=90, &palette);
                ui.label(format!("{angle}°"));
                ui.end_row();
                style_label(ui, labels[3], tag_width);
                style_color(ui, &mut self.style.color, &palette);
                ui.end_row();
            });
        ui.add_space(4.0);
        ui.separator();
        ui.add_space(6.0);
        workspace::form_label(ui, tr("Apply to", "应用范围"));
        let label = |scope| match scope {
            Scope::All => {
                if chinese_ui() {
                    format!("全部 {count} 页")
                } else {
                    format!("All {count} pages")
                }
            }
            Scope::Current => {
                if chinese_ui() {
                    format!("当前页（第 {} 页）", current + 1)
                } else {
                    format!("Current page ({})", current + 1)
                }
            }
            Scope::Custom => tr("Custom pages", "指定页码").into(),
        };
        workspace::form_combo(ui, "watermark-scope", label(self.scope), |ui| {
            for scope in [Scope::All, Scope::Current, Scope::Custom] {
                workspace::field_option(ui, &mut self.scope, scope, label(scope));
            }
        });
        if self.scope == Scope::Custom {
            ui.add_space(8.0);
            workspace::form_label(ui, tr("Page range", "页码范围"));
            workspace::form_text(
                ui,
                &mut self.range,
                tr("For example: 1, 3-5", "例如 1, 3-5"),
            );
        }
        let mut error = None;
        if !self
            .stamp
            .as_ref()
            .is_some_and(|(style, _)| *style == self.style)
        {
            if let Some(preview) = &mut self.preview {
                preview.marked = None;
            }
            if let Some((style, stamp)) = self
                .stamp
                .as_mut()
                .filter(|(style, _)| style.size == self.style.size && style.text == self.style.text)
            {
                stamp.opacity = self.style.opacity;
                stamp.color = self.style.color;
                style.opacity = self.style.opacity;
                style.color = self.style.color;
            } else {
                self.stamp = None;
                if !self.style.text.trim().is_empty() {
                    match Stamp::new(ui.ctx(), &self.style) {
                        Ok(stamp) => self.stamp = Some((self.style.clone(), stamp)),
                        Err(reason) => error = Some(reason),
                    }
                }
            }
        }
        (self.pages(current, count), error)
    }

    fn preview(
        &mut self,
        ui: &mut Ui,
        document: &pdf::Document<'_>,
        pages: &[u16],
        max_height: f32,
        stage_height: f32,
    ) {
        let palette = workspace::Palette::new(ui.ctx());
        egui::Frame::new()
            .fill(palette.reader)
            .inner_margin(18)
            .show(ui, |ui| {
                ui.set_min_height((stage_height - 36.0).max(0.0));
                ui.vertical_centered(|ui| {
                    if !self
                        .preview
                        .as_ref()
                        .is_some_and(|preview| preview.page == self.page)
                    {
                        self.preview = document
                            .page_size(self.page)
                            .and_then(|(width, height)| {
                                let rendered = document.render_watermark_preview(self.page)?;
                                Ok(Preview {
                                    page: self.page,
                                    texture: preview_texture(ui.ctx(), &rendered),
                                    image: rendered,
                                    drag_image: None,
                                    marked: None,
                                    size: egui::vec2(width as f32, height as f32),
                                })
                            })
                            .ok();
                    }
                    if let Some(preview) = &mut self.preview {
                        let factor = (ui.available_width().min(DESIGN_PAGE_WIDTH) / preview.size.x)
                            .min(max_height / preview.size.y);
                        let size = preview.size * factor;
                        ui.add_space(((stage_height - 80.0 - size.y) * 0.5).max(0.0));
                        let (rect, _) = ui.allocate_exact_size(size, egui::Sense::hover());
                        let shadow = egui::Shadow {
                            offset: [0, 4],
                            blur: 18,
                            spread: 0,
                            color: Color32::from_black_alpha(32),
                        };
                        ui.painter().add(shadow.as_shape(rect, 0));
                        let uv = Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1.0, 1.0));
                        let painter = ui.painter().with_clip_rect(rect);
                        painter.image(preview.texture.id(), rect, uv, Color32::WHITE);
                        if let Some((_, stamp)) =
                            self.stamp.as_ref().filter(|_| pages.contains(&self.page))
                        {
                            let dragging = ui.input(|input| input.pointer.primary_down());
                            if !preview.marked.as_ref().is_some_and(|patch| {
                                patch.angle == self.angle && (!patch.draft || dragging)
                            }) {
                                let base = if dragging {
                                    preview
                                        .drag_image
                                        .get_or_insert_with(|| drag_preview(&preview.image))
                                } else {
                                    &preview.image
                                };
                                let (origin, image) =
                                    stamp.composite(base, preview.size, self.angle);
                                preview.marked = Some(PreviewPatch {
                                    angle: self.angle,
                                    draft: dragging,
                                    origin,
                                    base_size: egui::vec2(
                                        base.width() as f32,
                                        base.height() as f32,
                                    ),
                                    texture: preview_texture(ui.ctx(), &image),
                                });
                            }
                            if let Some(patch) = &preview.marked {
                                let [x, y] = patch.origin;
                                let scale = rect.size() / patch.base_size;
                                let patch_rect = Rect::from_min_size(
                                    rect.min + egui::vec2(x as f32, y as f32) * scale,
                                    patch.texture.size_vec2() * scale,
                                );
                                painter.image(patch.texture.id(), patch_rect, uv, Color32::WHITE);
                            }
                        }
                    } else {
                        ui.label(tr("Preview unavailable.", "无法显示预览。"));
                    }
                    ui.add_space(8.0);
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 0.0;
                        ui.add_space(((ui.available_width() - 183.0) * 0.5).max(0.0));
                        egui::Frame::new()
                            .fill(palette.rail)
                            .stroke(egui::Stroke::new(1.0, palette.rule))
                            .corner_radius(8)
                            .inner_margin(3)
                            .show(ui, |ui| {
                                ui.horizontal(|ui| {
                                    ui.spacing_mut().item_spacing.x = 6.0;
                                    if ui
                                        .add_enabled(
                                            self.page > 0,
                                            outline_button("‹", &palette, egui::vec2(24.0, 26.0)),
                                        )
                                        .on_hover_text(tr("Previous page", "上一页"))
                                        .clicked()
                                    {
                                        self.page -= 1;
                                    }
                                    let mark = if pages.contains(&self.page) && self.stamp.is_some()
                                    {
                                        tr("Watermarked", "有水印")
                                    } else {
                                        tr("No watermark", "无水印")
                                    };
                                    ui.add_sized(
                                        [115.0, 28.0],
                                        egui::Label::new(format!(
                                            "{} / {} · {mark}",
                                            self.page + 1,
                                            document.page_count(),
                                        )),
                                    );
                                    if ui
                                        .add_enabled(
                                            self.page + 1 < document.page_count(),
                                            outline_button("›", &palette, egui::vec2(24.0, 26.0)),
                                        )
                                        .on_hover_text(tr("Next page", "下一页"))
                                        .clicked()
                                    {
                                        self.page += 1;
                                    }
                                });
                            });
                    });
                });
            });
    }
}

fn drag_preview(image: &RgbaImage) -> RgbaImage {
    let scale = (320.0 / image.width() as f32)
        .min(450.0 / image.height() as f32)
        .min(1.0);
    let width = ((image.width() as f32 * scale).round() as u32).max(1);
    let height = ((image.height() as f32 * scale).round() as u32).max(1);
    RgbaImage::from_fn(width, height, |x, y| {
        let source_x = (x * image.width() + image.width() / 2) / width;
        let source_y = (y * image.height() + image.height() / 2) / height;
        *image.get_pixel(source_x, source_y)
    })
}

fn preview_texture(context: &Context, image: &RgbaImage) -> egui::TextureHandle {
    context.load_texture(
        "watermark-preview",
        egui::ColorImage::from_rgba_unmultiplied(
            [image.width() as usize, image.height() as usize],
            image.as_raw(),
        ),
        egui::TextureOptions::LINEAR,
    )
}

fn style_label(ui: &mut Ui, label: &str, width: f32) {
    ui.allocate_ui_with_layout(
        egui::vec2(width, ui.text_style_height(&egui::TextStyle::Body)),
        egui::Layout::right_to_left(egui::Align::Center),
        |ui| ui.add(egui::Label::new(label).extend()),
    );
}

fn style_color(ui: &mut Ui, color: &mut [u8; 3], palette: &workspace::Palette) {
    let (rect, response) = ui.allocate_exact_size(egui::vec2(50.0, 27.0), egui::Sense::click());
    response.widget_info(|| egui::WidgetInfo::new(egui::WidgetType::ColorButton));
    let popup_id = response.id.with("watermark-color");
    if response.clicked() {
        ui.memory_mut(|memory| memory.toggle_popup(popup_id));
    }
    let mut swatch = Color32::from_rgb(color[0], color[1], color[2]);
    let placement = if ui.ctx().screen_rect().bottom() - rect.bottom() >= 225.0 {
        egui::AboveOrBelow::Below
    } else {
        egui::AboveOrBelow::Above
    };
    egui::popup::popup_above_or_below_widget(
        ui,
        popup_id,
        &response,
        placement,
        egui::PopupCloseBehavior::CloseOnClickOutside,
        |ui| {
            let mut picker = ui
                .data_mut(|data| data.get_temp::<ColorPicker>(popup_id))
                .unwrap_or_else(|| ColorPicker::new(swatch));
            if response.clicked() || picker.color != swatch {
                picker.set_color(swatch);
                picker.refresh_values();
            }
            picker.show(ui, palette);
            swatch = picker.color;
            ui.data_mut(|data| data.insert_temp(popup_id, picker));
        },
    );
    *color = [swatch.r(), swatch.g(), swatch.b()];
    let fill = if response.hovered() {
        palette.panel
    } else {
        palette.action_background
    };
    ui.painter().rect(
        rect,
        5,
        fill,
        egui::Stroke::new(1.0, palette.action_border),
        egui::StrokeKind::Inside,
    );
    ui.painter()
        .rect_filled(rect.shrink2(egui::vec2(5.0, 4.0)), 2, swatch);
    workspace::button_focus(ui, &response, 5);
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ColorFormat {
    Hex,
    Rgb,
}

#[derive(Clone)]
struct ColorPicker {
    color: Color32,
    hsv: egui::ecolor::HsvaGamma,
    hex: String,
    rgb: [String; 3],
    format: ColorFormat,
}

impl ColorPicker {
    fn new(color: Color32) -> Self {
        Self {
            color,
            hsv: color.into(),
            hex: color_hex(color),
            rgb: color_channels(color).map(|value| value.to_string()),
            format: ColorFormat::Hex,
        }
    }

    fn refresh_values(&mut self) {
        self.hex = color_hex(self.color);
        self.rgb = color_channels(self.color).map(|value| value.to_string());
    }

    fn set_color(&mut self, color: Color32) {
        let mut hsv = egui::ecolor::HsvaGamma::from(color);
        if hsv.s == 0.0 {
            hsv.h = self.hsv.h;
        }
        self.hsv = hsv;
        self.color = color;
    }

    fn show(&mut self, ui: &mut Ui, palette: &workspace::Palette) {
        ui.set_width(185.0);
        ui.spacing_mut().item_spacing.y = 8.0;
        let (field, field_response) =
            ui.allocate_exact_size(egui::vec2(185.0, 108.0), egui::Sense::click_and_drag());
        let (hue, hue_response) =
            ui.allocate_exact_size(egui::vec2(185.0, 12.0), egui::Sense::click_and_drag());

        if let Some(point) = field_response.interact_pointer_pos() {
            self.hsv.s = egui::remap_clamp(point.x, field.x_range(), 0.0..=1.0);
            self.hsv.v = egui::remap_clamp(point.y, field.y_range(), 1.0..=0.0);
            self.color = self.hsv.into();
            self.refresh_values();
        }
        if let Some(point) = hue_response.interact_pointer_pos() {
            self.hsv.h = egui::remap_clamp(point.x, hue.x_range(), 0.0..=1.0);
            self.color = self.hsv.into();
            self.refresh_values();
        }

        let painter = ui.painter();
        paint_color_gradient(painter, field, 1, 12, |s, y| {
            egui::ecolor::HsvaGamma {
                s,
                v: 1.0 - y,
                ..self.hsv
            }
            .into()
        });
        paint_color_gradient(painter, hue, 6, 1, |h, _| {
            egui::ecolor::HsvaGamma {
                h,
                s: 1.0,
                v: 1.0,
                a: 1.0,
            }
            .into()
        });
        let marker = egui::pos2(
            egui::lerp(field.x_range(), self.hsv.s),
            egui::lerp(field.y_range(), 1.0 - self.hsv.v),
        );
        painter.circle(
            marker,
            5.0,
            self.color,
            egui::Stroke::new(1.5, Color32::WHITE),
        );
        painter.circle_stroke(
            marker,
            6.0,
            egui::Stroke::new(0.75, Color32::from_black_alpha(90)),
        );
        let hue_x = egui::lerp(hue.x_range(), self.hsv.h);
        let hue_marker =
            Rect::from_center_size(egui::pos2(hue_x, hue.center().y), egui::vec2(6.0, 15.0));
        painter.rect(
            hue_marker,
            2,
            Color32::WHITE,
            egui::Stroke::new(1.0, palette.secondary_label),
            egui::StrokeKind::Inside,
        );

        ui.horizontal(|ui| {
            for (format, label) in [(ColorFormat::Hex, "HEX"), (ColorFormat::Rgb, "RGB")] {
                let selected = self.format == format;
                let fill = if selected {
                    palette.selected
                } else {
                    palette.action_background
                };
                let border = if selected {
                    palette.selected_border
                } else {
                    palette.action_border
                };
                let ink = if selected {
                    palette.accent
                } else {
                    palette.label
                };
                if ui
                    .add(workspace::button_surface(
                        egui::Button::new(egui::RichText::new(label).size(12.0).color(ink))
                            .min_size(egui::vec2(40.0, 24.0)),
                        fill,
                        egui::Stroke::new(1.0, border),
                    ))
                    .clicked()
                {
                    self.format = format;
                    self.refresh_values();
                }
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let (rect, _) =
                    ui.allocate_exact_size(egui::vec2(24.0, 24.0), egui::Sense::hover());
                ui.painter().rect(
                    rect,
                    5,
                    self.color,
                    egui::Stroke::new(1.0, palette.rule),
                    egui::StrokeKind::Inside,
                );
            });
        });

        ui.scope(|ui| {
            workspace::outlined_field_style(ui);
            ui.visuals_mut().selection.stroke = egui::Stroke::new(1.0, Color32::GRAY);
            match self.format {
                ColorFormat::Hex => {
                    let response = ui.add(
                        egui::TextEdit::singleline(&mut self.hex)
                            .horizontal_align(egui::Align::Center)
                            .vertical_align(egui::Align::Center)
                            .font(egui::TextStyle::Monospace)
                            .desired_width(ui.available_width())
                            .min_size(egui::vec2(0.0, 26.0))
                            .margin(egui::Margin::symmetric(8, 4))
                            .char_limit(7),
                    );
                    if response.changed() {
                        if let Some(color) = parse_color_hex(&self.hex) {
                            self.set_color(color);
                            self.rgb = color_channels(color).map(|value| value.to_string());
                        }
                    }
                    if response.lost_focus() {
                        self.hex = color_hex(self.color);
                    }
                }
                ColorFormat::Rgb => {
                    let mut channels = color_channels(self.color);
                    ui.columns(3, |columns| {
                        for (index, (ui, label)) in
                            columns.iter_mut().zip(["R", "G", "B"]).enumerate()
                        {
                            let label = ui.label(
                                egui::RichText::new(label)
                                    .size(12.0)
                                    .color(palette.secondary_label),
                            );
                            let response = ui
                                .add(
                                    egui::TextEdit::singleline(&mut self.rgb[index])
                                        .horizontal_align(egui::Align::Center)
                                        .vertical_align(egui::Align::Center)
                                        .font(egui::TextStyle::Monospace)
                                        .desired_width(ui.available_width())
                                        .min_size(egui::vec2(0.0, 26.0))
                                        .margin(egui::Margin::symmetric(6, 4))
                                        .char_limit(3),
                                )
                                .labelled_by(label.id);
                            if response.changed() {
                                if let Some(value) = parse_color_channel(&self.rgb[index]) {
                                    channels[index] = value;
                                }
                            }
                            if response.lost_focus() {
                                self.rgb[index] = channels[index].to_string();
                            }
                        }
                    });
                    let color = Color32::from_rgb(channels[0], channels[1], channels[2]);
                    if color != self.color {
                        self.set_color(color);
                        self.hex = color_hex(color);
                    }
                }
            }
        });
    }
}

fn color_channels(color: Color32) -> [u8; 3] {
    [color.r(), color.g(), color.b()]
}

fn parse_color_channel(text: &str) -> Option<u8> {
    if !text.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    text.parse().ok()
}

fn paint_color_gradient(
    painter: &egui::Painter,
    rect: Rect,
    columns: u32,
    rows: u32,
    sample: impl Fn(f32, f32) -> Color32,
) {
    let mut mesh = egui::Mesh::default();
    for row in 0..=rows {
        for column in 0..=columns {
            let x = column as f32 / columns as f32;
            let y = row as f32 / rows as f32;
            mesh.colored_vertex(
                egui::pos2(egui::lerp(rect.x_range(), x), egui::lerp(rect.y_range(), y)),
                sample(x, y),
            );
            if row < rows && column < columns {
                let index = row * (columns + 1) + column;
                let next_row = index + columns + 1;
                mesh.add_triangle(index, index + 1, next_row);
                mesh.add_triangle(index + 1, next_row + 1, next_row);
            }
        }
    }
    painter.add(egui::Shape::mesh(mesh));
}

fn color_hex(color: Color32) -> String {
    format!("#{:02X}{:02X}{:02X}", color.r(), color.g(), color.b())
}

fn parse_color_hex(text: &str) -> Option<Color32> {
    let text = text.strip_prefix('#').unwrap_or(text);
    if text.len() != 6 || !text.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return None;
    }
    let rgb = u32::from_str_radix(text, 16).ok()?;
    Some(Color32::from_rgb(
        (rgb >> 16) as u8,
        (rgb >> 8) as u8,
        rgb as u8,
    ))
}

fn style_slider<T: egui::emath::Numeric>(
    ui: &mut Ui,
    value: &mut T,
    range: std::ops::RangeInclusive<T>,
    palette: &workspace::Palette,
) {
    let previous = *value;
    let domain = range.start().to_f64() as f32..=range.end().to_f64() as f32;
    // Keep egui's drag, keyboard, and accessibility behavior while painting the theme's track and thumb.
    let response = ui
        .scope(|ui| {
            let widgets = &mut ui.visuals_mut().widgets;
            for state in [
                &mut widgets.inactive,
                &mut widgets.hovered,
                &mut widgets.active,
            ] {
                state.bg_fill = Color32::TRANSPARENT;
                state.fg_stroke = egui::Stroke::NONE;
            }
            ui.add(
                egui::Slider::new(value, range)
                    .step_by(1.0)
                    .show_value(false)
                    .trailing_fill(false)
                    .handle_shape(egui::style::HandleShape::Circle),
            )
        })
        .inner;
    if response.drag_stopped() {
        // The pointer may shift as the button comes up. Keep the last pressed-frame value.
        *value = previous;
    }
    if response.drag_started() || response.clicked() {
        response.request_focus();
    }
    let rect = response.rect;
    let radius = rect.height() / 2.5;
    let x = egui::lerp(
        rect.x_range().shrink(radius),
        egui::remap_clamp(value.to_f64() as f32, domain, 0.0..=1.0),
    );
    let track = Rect::from_center_size(rect.center(), egui::vec2(rect.width(), 6.0));
    let painter = ui.painter();
    painter.rect_filled(track, 3, palette.rule);
    painter.rect_filled(
        Rect::from_min_max(track.min, egui::pos2(x, track.max.y)),
        3,
        palette.accent,
    );
    let center = egui::pos2(x, rect.center().y);
    painter.circle_filled(center, radius, palette.accent);
    if response.has_focus() {
        painter.circle_stroke(
            center,
            radius + 2.0,
            egui::Stroke::new(1.0, palette.secondary_label),
        );
    }
}

fn outline_button<'a>(
    label: &'a str,
    palette: &workspace::Palette,
    size: egui::Vec2,
) -> impl egui::Widget + 'a {
    workspace::button_surface(
        egui::Button::new(label).min_size(size),
        palette.action_background,
        egui::Stroke::new(1.0, palette.action_border),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn color_hex_round_trips_and_rejects_incomplete_input() {
        let brick_red = Color32::from_rgb(152, 37, 30);
        assert_eq!(color_hex(brick_red), "#98251E");
        assert_eq!(parse_color_hex("#98251e"), Some(brick_red));
        assert_eq!(parse_color_hex("98251E"), Some(brick_red));
        for invalid in ["", "#982", "+12345", "0000é", "#GGGGGG", "1234567"] {
            assert_eq!(parse_color_hex(invalid), None);
        }
    }

    #[test]
    fn rgb_channels_accept_only_values_in_range() {
        for (text, expected) in [("0", 0), ("064", 64), ("255", 255)] {
            assert_eq!(parse_color_channel(text), Some(expected));
        }
        for invalid in ["", "-1", "+1", "256", "3.5"] {
            assert_eq!(parse_color_channel(invalid), None);
        }
        let mut picker = ColorPicker::new(Color32::WHITE);
        picker.set_color(Color32::from_rgb(23, 95, 136));
        picker.refresh_values();
        assert_eq!(picker.rgb, ["23", "95", "136"]);
        assert_eq!(picker.hex, "#175F88");
    }

    #[test]
    fn slider_thumb_uses_theme_color_and_tracks_pointer_and_keyboard() {
        let context = Context::default();
        let mut value = 26_i16;
        let mut run = |events| {
            context.run(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(400.0, 100.0),
                    )),
                    events,
                    ..Default::default()
                },
                |context| {
                    egui::CentralPanel::default().show(context, |ui| {
                        ui.spacing_mut().slider_width = 200.0;
                        let palette = workspace::Palette::new(context);
                        style_slider(ui, &mut value, 12..=42, &palette);
                    });
                },
            )
        };
        let thumb = |output: egui::FullOutput| {
            let accent = workspace::Palette::new(&context).accent;
            output
                .shapes
                .into_iter()
                .find_map(|shape| match shape.shape {
                    egui::Shape::Circle(circle) if circle.fill == accent => Some(circle.center),
                    _ => None,
                })
                .expect("solid theme-colored thumb")
        };
        let slider_center = thumb(run(vec![]));
        let right = slider_center + egui::vec2(60.0, 0.0);
        let click = |pos, pressed| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        run(vec![
            egui::Event::PointerMoved(slider_center),
            click(slider_center, true),
        ]);
        let dragged = thumb(run(vec![egui::Event::PointerMoved(right)]));
        assert!((dragged.x - right.x).abs() < 5.0);
        let release = right - egui::vec2(9.0, 0.0);
        let released = thumb(run(vec![
            egui::Event::PointerMoved(release),
            click(release, false),
        ]));
        assert_eq!(released, dragged, "the slider moved after the drag ended");
        let keyed = thumb(run(vec![egui::Event::Key {
            key: egui::Key::ArrowLeft,
            physical_key: Some(egui::Key::ArrowLeft),
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        }]));
        assert!(keyed.x < dragged.x);
    }

    #[test]
    #[ignore = "requires the PDFium 7350 shared library"]
    fn saves_multiline_watermark_to_selected_pages_and_fits_small_windows() {
        let engine = pdf::test_engine();
        let directory = tempfile::tempdir().unwrap();
        let source = directory.path().join("source.pdf");
        let copy = directory.path().join("copy.pdf");
        let mut fixture = engine.create_new_pdf().unwrap();
        for index in 0..3 {
            fixture
                .pages_mut()
                .create_page_at_end(PdfPagePaperSize::a4())
                .unwrap();
            if index == 2 {
                fixture
                    .pages()
                    .get(index)
                    .unwrap()
                    .set_rotation(PdfPageRenderRotation::Degrees90);
            }
        }
        fixture.save_to_file(&source).unwrap();
        let original = std::fs::read(&source).unwrap();
        let (document, version) = pdf::Document::open_tracked(engine, &source, None).unwrap();
        let context = Context::default();
        super::super::localization::install_fonts(&context);
        let mut form = Form {
            scope: Scope::Custom,
            range: "3, 1, 3".into(),
            ..Default::default()
        };
        assert_eq!(
            form.style.text,
            tr(
                "Internal material\nFor review only\nDo not distribute",
                "内部资料\n仅供审阅\n请勿外传",
            )
        );
        for size in [egui::vec2(1000.0, 650.0), egui::vec2(460.0, 350.0)] {
            for _ in 0..2 {
                let output = context.run(
                    egui::RawInput {
                        max_texture_side: Some(4096),
                        screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, size)),
                        ..Default::default()
                    },
                    |context| {
                        egui::CentralPanel::default().show(context, |ui| {
                            form.show(ui, &document, 0);
                        });
                    },
                );
                if let Some(text) = output.shapes.iter().find_map(|shape| match &shape.shape {
                    egui::Shape::Text(text)
                        if text.galley.job.text
                            == tr("Save to Current Document", "保存到当前文档") =>
                    {
                        Some(text)
                    }
                    _ => None,
                }) {
                    assert!(
                        text.pos.y + text.galley.size().y <= size.y,
                        "save action below viewport"
                    );
                    assert!(
                        text.pos.x + text.galley.size().x <= size.x,
                        "save action outside viewport"
                    );
                } else {
                    panic!(
                        "save action missing at {size:?}: {:?}",
                        output
                            .shapes
                            .iter()
                            .filter_map(|shape| match &shape.shape {
                                egui::Shape::Text(text) => Some((&text.galley.job.text, text.pos)),
                                _ => None,
                            })
                            .collect::<Vec<_>>()
                    );
                }
            }
        }
        // Rotate through several drag frames, then release for a full-resolution patch.
        let mut uploaded = 0;
        let screen = Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1000.0, 650.0));
        let pointer = |pressed| egui::Event::PointerButton {
            pos: egui::pos2(1.0, 1.0),
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        let original_angle = form.angle;
        for (frame_index, angle) in [-24, -17, -11, 4, 12, 18].into_iter().enumerate() {
            form.angle = angle;
            let frame = context.run(
                egui::RawInput {
                    screen_rect: Some(screen),
                    events: if frame_index == 0 {
                        vec![pointer(true)]
                    } else {
                        Vec::new()
                    },
                    ..Default::default()
                },
                |context| {
                    egui::CentralPanel::default().show(context, |ui| {
                        form.show(ui, &document, 0);
                    });
                },
            );
            uploaded += frame
                .textures_delta
                .set
                .iter()
                .map(|(_, delta)| {
                    let [width, height] = delta.image.size();
                    width * height
                })
                .sum::<usize>();
            assert!(
                form.preview
                    .as_ref()
                    .unwrap()
                    .marked
                    .as_ref()
                    .unwrap()
                    .draft
            );
        }
        assert!(
            (1..6 * 870 * 1233 / 12).contains(&uploaded),
            "rotation uploads too much texture data"
        );
        form.angle = original_angle;
        let _ = context.run(
            egui::RawInput {
                screen_rect: Some(screen),
                events: vec![pointer(false)],
                ..Default::default()
            },
            |context| {
                egui::CentralPanel::default().show(context, |ui| {
                    form.show(ui, &document, 0);
                });
            },
        );
        let patch = form.preview.as_ref().unwrap().marked.as_ref().unwrap();
        assert!(!patch.draft);
        assert_eq!(patch.angle, original_angle);
        let pages = form.pages(0, 3).unwrap();
        assert_eq!(pages, [0, 2]);
        let (_, stamp) = form.stamp.as_ref().unwrap();
        let coverage = &stamp.coverage;
        assert!(coverage
            .rows()
            .take(coverage.height() as usize / 2)
            .flatten()
            .any(|pixel| pixel[0] > 165));
        assert!(coverage
            .rows()
            .skip(coverage.height() as usize / 2)
            .flatten()
            .any(|pixel| pixel[0] > 165));

        let (staged, _) = document.edited(engine, None, 0, form.edit(&pages)).unwrap();
        staged.save_edited_copy(&source, &copy).unwrap();
        assert_eq!(std::fs::read(&source).unwrap(), original);
        let reopened = pdf::Document::open(engine, &copy, None).unwrap();
        for page in 0..3 {
            let before = document.render_reader_page(page, true).unwrap();
            let after = reopened.render_reader_page(page, true).unwrap();
            assert_eq!(before.size, after.size);
            let changed = before
                .pixels
                .chunks_exact(4)
                .zip(after.pixels.chunks_exact(4))
                .filter(|(before, after)| before != after)
                .count();
            if page == 1 {
                assert_eq!(changed, 0);
            } else {
                assert!(changed > 100 && changed < before.size[0] * before.size[1] / 10);
                assert!(after
                    .pixels
                    .chunks_exact(4)
                    .any(|pixel| pixel[0] > pixel[1] && pixel[1] >= 165));
            }
        }
        for page in [0, 2] {
            let base = document.render_watermark_preview(page).unwrap();
            let (width, height) = document.page_size(page).unwrap();
            let (_, preview) =
                stamp.composite(&base, egui::vec2(width as f32, height as f32), form.angle);
            let saved = reopened.render_watermark_preview(page).unwrap();
            let darkest =
                |image: &RgbaImage| image.pixels().min_by_key(|pixel| pixel[1]).unwrap().0;
            let preview_ink = darkest(&preview);
            let saved_ink = darkest(&saved);
            for (channel, expected) in [224, 189, 187].into_iter().enumerate() {
                assert!(
                    preview_ink[channel].abs_diff(expected) <= 2,
                    "unexpected preview color: {preview_ink:?}"
                );
                assert!(
                    saved_ink[channel].abs_diff(preview_ink[channel]) <= 3,
                    "preview {preview_ink:?} differs from saved {saved_ink:?}"
                );
            }
        }
        staged.save_in_place(&source, version).unwrap();
        assert_ne!(std::fs::read(&source).unwrap(), original);
        assert!(staged.save_in_place(&source, version).is_err());
    }
}
