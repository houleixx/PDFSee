mod blend;
use blend::{Blend, Quad, Surface};
mod insert;
pub(super) use insert::InsertSeal;
mod seal;
use super::{
    localization::{chinese_ui, tr},
    pdf, workspace,
};
use eframe::egui::{self, Color32, Context, Rect, Ui, Vec2};
use image::{DynamicImage, GrayImage, Rgba, RgbaImage};
use pdfium_render::prelude::*;
use seal::Seal;
pub(super) use seal::SealLayout;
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

#[derive(Clone)]
enum Ink {
    Text { coverage: GrayImage, color: [u8; 3] },
    Image(RgbaImage),
}

#[derive(Clone)]
pub(super) struct Stamp {
    placement: Placement,
    ink: Ink,
    size: Vec2,
    opacity: u8,
}

#[derive(Clone, Copy)]
enum Placement {
    Centered,
    Edge(Seal),
    // Offset from the page center as a fraction of the page dimensions.
    Free(Vec2),
}

fn multiply(ink: u8, paper: u8) -> u8 {
    ((u16::from(ink) * u16::from(paper) + 127) / 255) as u8
}

impl Stamp {
    fn new(context: &Context, style: &Style, raster_scale: f32) -> Result<Self, &'static str> {
        if style.text.trim().is_empty() {
            return Err(tr("Enter watermark text.", "请输入水印文字。"));
        }
        let font = egui::FontId::new(
            raster_scale * f32::from(style.size),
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
                DESIGN_PAGE_WIDTH * 0.9 * raster_scale,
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
                    // Compute the atlas column mapping once for all rows of this glyph.
                    let stride = coverage.width() as usize;
                    let columns: Vec<_> = (from.x.floor().max(0.) as usize
                        ..(to.x.ceil() as usize).min(stride))
                        .filter_map(|x| {
                            let u = (x as f32 + 0.5 - from.x) / span.x;
                            (0.0..1.0)
                                .contains(&u)
                                .then(|| (x, (first.uv.x + u * (last.uv.x - first.uv.x)) as usize))
                        })
                        .collect();
                    for y in from.y.floor().max(0.) as usize
                        ..(to.y.ceil() as usize).min(coverage.height() as usize)
                    {
                        let v = (y as f32 + 0.5 - from.y) / span.y;
                        if !(0.0..1.0).contains(&v) {
                            continue;
                        }
                        let sy = (first.uv.y + v * (last.uv.y - first.uv.y)) as usize;
                        let src = &atlas.pixels[sy * atlas.width()..(sy + 1) * atlas.width()];
                        let dst = &mut coverage.as_mut()[y * stride..(y + 1) * stride];
                        for &(x, sx) in &columns {
                            let alpha = (src[sx] * 255.).round() as u8;
                            dst[x] = dst[x].max(alpha);
                        }
                    }
                }
            }
            Ok(Self {
                placement: Placement::Centered,
                ink: Ink::Text {
                    coverage,
                    color: style.color,
                },
                size: bounds.size() / raster_scale,
                opacity: style.opacity,
            })
        })
    }

    fn from_image(image: DynamicImage, scale: u8, opacity: u8) -> Self {
        let mut image = image.into_rgba8();
        // Bound the raster copied into each PDF page, especially when tiling.
        if image.width().max(image.height()) > 1024 {
            let factor = 1024.0 / image.width().max(image.height()) as f32;
            let width = (image.width() as f32 * factor).round().max(1.0) as u32;
            let height = (image.height() as f32 * factor).round().max(1.0) as u32;
            for pixel in image.pixels_mut() {
                let alpha = u16::from(pixel[3]);
                for channel in &mut pixel.0[..3] {
                    *channel = ((u16::from(*channel) * alpha + 127) / 255) as u8;
                }
            }
            image = image::imageops::resize(
                &image,
                width,
                height,
                image::imageops::FilterType::Lanczos3,
            );
            for pixel in image.pixels_mut() {
                let alpha = u16::from(pixel[3]);
                if alpha != 0 {
                    for channel in &mut pixel.0[..3] {
                        *channel = ((u16::from(*channel) * 255 + alpha / 2) / alpha).min(255) as u8;
                    }
                }
            }
        }
        let size = Self::image_size(&image, scale);
        Self {
            placement: Placement::Centered,
            ink: Ink::Image(image),
            size,
            opacity,
        }
    }

    fn image_size(image: &RgbaImage, scale: u8) -> Vec2 {
        let natural = egui::vec2(image.width() as f32, image.height() as f32);
        natural / natural.max_elem() * (DESIGN_PAGE_WIDTH * f32::from(scale) / 100.0)
    }

    fn sample(&self, u: f32, v: f32) -> Option<([u8; 3], u8)> {
        match &self.ink {
            Ink::Text { coverage, color } => {
                if !(0.0..=1.0).contains(&u) || !(0.0..=1.0).contains(&v) {
                    return None;
                }
                // Sample the one-channel mask directly without converting four RGBA pixels.
                let w = coverage.width() as usize;
                let h = coverage.height() as usize;
                let x = (u * w as f32 - 0.5).clamp(0., (w - 1) as f32);
                let y = (v * h as f32 - 0.5).clamp(0., (h - 1) as f32);
                let (x0, y0) = (x as usize, y as usize);
                let (x1, y1) = ((x0 + 1).min(w - 1), (y0 + 1).min(h - 1));
                let (tx, ty) = (x - x0 as f32, y - y0 as f32);
                let mask = coverage.as_raw();
                let alpha = (1. - tx) * (1. - ty) * f32::from(mask[y0 * w + x0])
                    + (1. - tx) * ty * f32::from(mask[y1 * w + x0])
                    + tx * (1. - ty) * f32::from(mask[y0 * w + x1])
                    + tx * ty * f32::from(mask[y1 * w + x1]);
                Some((*color, alpha.round() as u8))
            }
            Ink::Image(image) => {
                if !(0.0..=1.0).contains(&u) || !(0.0..=1.0).contains(&v) {
                    return None;
                }
                let x = (u * image.width() as f32 - 0.5).clamp(0.0, (image.width() - 1) as f32);
                let y = (v * image.height() as f32 - 0.5).clamp(0.0, (image.height() - 1) as f32);
                let x0 = x.floor() as u32;
                let y0 = y.floor() as u32;
                let x1 = (x0 + 1).min(image.width() - 1);
                let y1 = (y0 + 1).min(image.height() - 1);
                let tx = x.fract();
                let ty = y.fract();
                let mut alpha = 0.0;
                let mut rgb = [0.0; 3];
                // Interpolate premultiplied samples so transparent edges do not pick up a fringe.
                for (x, y, weight) in [
                    (x0, y0, (1.0 - tx) * (1.0 - ty)),
                    (x1, y0, tx * (1.0 - ty)),
                    (x0, y1, (1.0 - tx) * ty),
                    (x1, y1, tx * ty),
                ] {
                    let pixel = image.get_pixel(x, y);
                    let weighted_alpha = f32::from(pixel[3]) * weight;
                    alpha += weighted_alpha;
                    for (channel, source) in rgb.iter_mut().zip(pixel.0) {
                        *channel += f32::from(source) * weighted_alpha;
                    }
                }
                (alpha > 0.0).then(|| {
                    (
                        rgb.map(|channel| (channel / alpha).round() as u8),
                        alpha.round() as u8,
                    )
                })
            }
        }
    }

    // Corners in displayed page coordinates, measured from the page center.
    fn corners(&self, page_size: Vec2, angle: i16, tiled: bool) -> [Vec2; 4] {
        let rotation = egui::emath::Rot2::from_angle(f32::from(angle).to_radians());
        let half = self.size * 0.5;
        let corners = [
            rotation * egui::vec2(-half.x, -half.y),
            rotation * egui::vec2(half.x, -half.y),
            rotation * egui::vec2(-half.x, half.y),
            rotation * egui::vec2(half.x, half.y),
        ];
        match self.placement {
            Placement::Edge(seal) => {
                let center = seal.center(self.size, page_size);
                return corners.map(|corner| corner + center);
            }
            Placement::Free(center) => return corners.map(|corner| corner + center * page_size),
            Placement::Centered => {}
        }
        let extent = corners[0].abs().max(corners[1].abs()) * 2.0;
        // The controls use the design's preview units. Apply the same proportion on the PDF page.
        let limit = if tiled { 0.42 } else { 0.9 };
        let scale = (page_size * limit / extent)
            .min_elem()
            .min(page_size.x / DESIGN_PAGE_WIDTH);
        corners.map(|corner| corner * scale)
    }

    fn placements(&self, page_size: Vec2, angle: i16, tiled: bool) -> Vec<[Vec2; 4]> {
        let corners = self.corners(page_size, angle, tiled);
        if !tiled {
            return vec![corners];
        }
        let extent = corners[0].abs().max(corners[1].abs()) * 2.0;
        let gap = (page_size * 0.05).min(Vec2::splat(22.0 * page_size.x / DESIGN_PAGE_WIDTH));
        let count = ((page_size + gap) / (extent + gap))
            .floor()
            .clamp(Vec2::splat(2.0), egui::vec2(8.0, 12.0));
        let step = page_size / count;
        let mut placements = Vec::with_capacity(count.x as usize * count.y as usize);
        for row in 0..count.y as usize {
            for column in 0..count.x as usize {
                let offset =
                    egui::vec2(column as f32 + 0.5, row as f32 + 0.5) * step - page_size * 0.5;
                placements.push(corners.map(|corner| corner + offset));
            }
        }
        placements
    }

    fn alpha(&self, coverage: u8) -> u8 {
        ((u16::from(coverage) * u16::from(self.opacity) + 50) / 100) as u8
    }

    fn composite(
        &self,
        page: &RgbaImage,
        page_size: Vec2,
        angle: i16,
        tiled: bool,
    ) -> ([u32; 2], RgbaImage) {
        let placements = self.placements(page_size, angle, tiled);
        let size = egui::vec2(page.width() as f32, page.height() as f32);
        let pixels = |corners: [Vec2; 4]| {
            corners.map(|offset| (offset / page_size + Vec2::splat(0.5)) * size)
        };
        if !tiled {
            return self.composite_tile(page, pixels(placements[0]));
        }
        let mut preview = page.clone();
        for corners in placements {
            let ([x, y], patch) = self.composite_tile(page, pixels(corners));
            image::imageops::replace(&mut preview, &patch, i64::from(x), i64::from(y));
        }
        ([0, 0], preview)
    }

    fn composite_tile(&self, page: &RgbaImage, corners: [Vec2; 4]) -> ([u32; 2], RgbaImage) {
        let size = egui::vec2(page.width() as f32, page.height() as f32);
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
            let Some((color, sample)) = self.sample(u, v) else {
                continue;
            };
            // Only seals use Multiply. Keep normal compositing for watermarks.
            let coverage = u32::from(self.alpha(sample));
            if coverage == 0 {
                continue;
            }
            for (channel, ink) in pixel.0[..3].iter_mut().zip(color) {
                let ink = if matches!(self.placement, Placement::Centered) {
                    ink
                } else {
                    multiply(ink, *channel)
                };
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
        tiled: bool,
    ) -> Result<(), PdfiumError> {
        let image = self.export_image();
        for &index in pages {
            Self::write_page(document, index, [(self, &image)], angle, tiled)?;
        }
        Ok(())
    }

    fn export_image(&self) -> DynamicImage {
        DynamicImage::ImageRgba8(match &self.ink {
            Ink::Text {
                coverage,
                color: [red, green, blue],
            } => RgbaImage::from_fn(coverage.width(), coverage.height(), |x, y| {
                Rgba([*red, *green, *blue, self.alpha(coverage.get_pixel(x, y)[0])])
            }),
            Ink::Image(source) => {
                let mut raster = source.clone();
                for pixel in raster.pixels_mut() {
                    pixel[3] = self.alpha(pixel[3]);
                }
                raster
            }
        })
    }

    fn write_page<'a>(
        document: &PdfDocument<'_>,
        index: u16,
        stamps: impl IntoIterator<Item = (&'a Stamp, &'a DynamicImage)>,
        angle: i16,
        tiled: bool,
    ) -> Result<(), PdfiumError> {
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
        page.set_content_regeneration_strategy(PdfPageContentRegenerationStrategy::Manual);
        for (stamp, image) in stamps {
            if let Placement::Edge(seal) = stamp.placement {
                if !seal.fits(stamp.size, size) {
                    return Err(PdfiumError::ImageSizeOutOfBounds);
                }
            }
            for corners in stamp.placements(size, angle, tiled) {
                let [tl, _, bl, br] = corners.map(|corner| {
                    top_left
                        + horizontal * (0.5 + corner.x / size.x)
                        + vertical * (0.5 + corner.y / size.y)
                });
                let right = br - bl;
                let up = tl - bl;
                let mut object = PdfPageImageObject::new(document, image)?;
                if matches!(stamp.placement, Placement::Edge(_)) {
                    object.set_blend_mode(PdfPageObjectBlendMode::Multiply)?;
                }
                object.reset_matrix(PdfMatrix::new(right.x, right.y, up.x, up.y, bl.x, bl.y))?;
                page.objects_mut().add_image_object(object)?;
            }
        }
        page.regenerate_content()?;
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
    tiled: bool,
    draft: bool,
    origin: [u32; 2],
    base_size: Vec2,
    texture: egui::TextureHandle,
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum WatermarkKind {
    #[default]
    Text,
    Image,
}

#[derive(Clone)]
struct Picture {
    filename: String,
    stamp: Stamp,
    thumbnail: Option<egui::TextureHandle>,
}

pub(super) enum CopyPlan {
    Seal(SealLayout),
    Watermark(Stamp, i16, bool),
}

impl CopyPlan {
    pub(super) fn apply(
        &self,
        doc: &PdfDocument<'_>,
        pages: &[u16],
        progress: &crate::background::Progress,
    ) -> Result<(), String> {
        match self {
            Self::Seal(layout) => layout.write(doc, pages, progress),
            Self::Watermark(stamp, angle, tiled) => {
                let image = stamp.export_image();
                for &page in pages {
                    progress.check()?;
                    Stamp::write_page(doc, page, [(stamp, &image)], *angle, *tiled)
                        .map_err(|e| e.to_string())?;
                    progress.advance();
                }
                Ok(())
            }
        }
    }
}

pub(super) struct Form {
    seal: Option<SealLayout>,
    style: Style,
    kind: WatermarkKind,
    choose_picture: bool,
    picture: Option<Picture>,
    picture_size: u8,
    picture_error: Option<String>,
    angle: i16,
    scope: Scope,
    tiled: bool,
    range: String,
    source: Option<PathBuf>,
    source_revision: u64,
    page: u16,
    preview: Option<Preview>,
    stamp: Option<(Style, Stamp)>,
    draft_text_stamp: bool,
    confirming: bool,
    show_preview: bool,
    opening: bool,
}

impl Default for Form {
    fn default() -> Self {
        Self {
            seal: None,
            style: Style::default(),
            kind: WatermarkKind::Text,
            choose_picture: false,
            picture: None,
            picture_size: 30,
            picture_error: None,
            angle: -28,
            scope: Scope::All,
            tiled: false,
            range: String::new(),
            source: None,
            source_revision: 0,
            page: 0,
            preview: None,
            stamp: None,
            draft_text_stamp: false,
            confirming: false,
            show_preview: true,
            opening: true,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Action {
    ChoosePicture { append: bool },
    SaveCurrent,
    SaveCopy,
}

fn panel_title(title: &str) -> egui::RichText {
    workspace::form_title(title).strong()
}

fn panel_section(ui: &mut Ui, title: &str) {
    ui.separator();
    ui.label(panel_title(title));
}

impl Form {
    pub(super) fn confirming(&self) -> bool {
        self.confirming
    }

    pub(super) fn discard_preview(&mut self) {
        if let Some(layout) = &mut self.seal {
            layout.sheets.clear();
        }
        self.preview = None;
        self.opening = true;
    }

    pub(super) fn set_source(&mut self, path: &Path, page: u16, revision: u64) {
        if self.source.as_deref() != Some(path) || self.source_revision != revision {
            self.source = Some(path.to_owned());
            self.source_revision = revision;
            self.page = page;
            self.discard_preview();
            self.confirming = false;
        }
    }

    pub(super) fn copy_plan(&self) -> Result<CopyPlan, String> {
        if let Some(layout) = &self.seal {
            return Ok(CopyPlan::Seal(layout.export_layers()));
        }
        Ok(CopyPlan::Watermark(
            self.active_stamp().ok_or("Missing watermark")?.clone(),
            self.angle,
            self.tiled,
        ))
    }

    fn active_stamp(&self) -> Option<&Stamp> {
        if let Some(layout) = &self.seal {
            return layout.stamp();
        }
        match self.kind {
            WatermarkKind::Text => self.stamp.as_ref().map(|(_, stamp)| stamp),
            WatermarkKind::Image => self.picture.as_ref().map(|picture| &picture.stamp),
        }
    }

    pub(super) fn edit<'a>(&'a self, pages: &'a [u16]) -> pdf::Edit<'a> {
        let stamp = self.active_stamp().expect("validated watermark");
        pdf::Edit::Watermark {
            pages,
            stamp,
            seal: self.seal.as_ref(),
            angle: self.angle,
            tiled: self.tiled,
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
        page_sizes: &[Vec2],
    ) -> Option<Action> {
        let count = document.page_count();
        if count == 0 {
            ui.label(tr("This PDF has no pages.", "这份 PDF 没有页面。"));
            return None;
        }
        self.page = self.page.min(count - 1);
        let wide = ui.available_width() >= 600.0;
        let footer = workspace::ToolFooter::new(ui, 0);
        let body_height = footer.body_height(ui);
        let preview_height = (body_height - 88.0).max(104.0);
        let text_rows = if body_height < 340.0 { 3 } else { 5 };
        let (pages, mut stamp_error) = egui::ScrollArea::vertical()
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
                        let left = (available * 0.37).clamp(290.0, 320.0);
                        let settings = ui.allocate_ui_with_layout(
                            egui::vec2(left, 0.0),
                            egui::Layout::top_down(egui::Align::Min),
                            |ui| {
                                ui.set_width(left);
                                egui::Frame::new()
                                    .inner_margin(workspace::TOOL_CONTENT_MARGIN)
                                    .show(ui, |ui| {
                                        ui.set_width(
                                            left - 2.0 * f32::from(workspace::TOOL_CONTENT_MARGIN),
                                        );
                                        if self.seal.is_some() {
                                            ui.set_height(
                                                (body_height
                                                    - 2. * f32::from(
                                                        workspace::TOOL_CONTENT_MARGIN,
                                                    ))
                                                .max(1.),
                                            );
                                            egui::ScrollArea::vertical()
                                                .id_salt("seal-settings")
                                                .auto_shrink([false, true])
                                                .show(ui, |ui| {
                                                    self.settings(
                                                        ui, current, count, text_rows, page_sizes,
                                                    )
                                                })
                                                .inner
                                        } else {
                                            self.settings(ui, current, count, text_rows, page_sizes)
                                        }
                                    })
                                    .inner
                            },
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
                        .inner_margin(egui::Margin::symmetric(workspace::TOOL_CONTENT_MARGIN, 14))
                        .show(ui, |ui| {
                            ui.set_width(
                                (available - 2. * f32::from(workspace::TOOL_CONTENT_MARGIN))
                                    .max(0.0),
                            );
                            let result = self.settings(ui, current, count, text_rows, page_sizes);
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
        // Present the controls before rasterizing glyphs or rendering the first PDF page.
        let opening = self.opening;
        if opening {
            self.opening = ui.ctx().will_discard();
            ui.ctx().request_repaint();
        }
        if self.seal.is_some() {
            if let Err(reason) = &pages {
                stamp_error = Some(reason.clone());
            }
            if document.signed() && stamp_error.is_none() {
                stamp_error = Some(
                    tr(
                        "Saving may invalidate signatures.",
                        "导出可能导致已有数字签名失效。",
                    )
                    .into(),
                );
            }
        }
        let enabled = !opening
            && (self.seal.is_none() || self.picture_error.is_none())
            && pages.as_ref().is_ok_and(|pages| !pages.is_empty())
            && self.active_stamp().is_some()
            && (self.kind != WatermarkKind::Text || !self.draft_text_stamp);
        let status = match (&pages, stamp_error) {
            (_, Some(error)) => error.to_owned(),
            (Ok(_), _) if self.seal.is_some() && self.active_stamp().is_none() => {
                tr("Choose a seal image to preview.", "请先选择印章图片。").into()
            }
            (Ok(pages), _) if self.scope == Scope::Custom || self.seal.is_some() => {
                if chinese_ui() {
                    format!("应用于 {} 页", pages.len())
                } else {
                    format!("Apply to {} pages", pages.len())
                }
            }
            _ => String::new(),
        };
        let mut action = None;
        footer.show(ui, &status, |ui| {
            if self.seal.is_some() {
                if workspace::ToolFooter::button(
                    ui,
                    workspace::Tool::Seal.export_action(),
                    true,
                    enabled,
                ) {
                    action = Some(Action::SaveCopy);
                }
                return;
            }
            let (save, copy) = workspace::ToolFooter::save_buttons(ui, enabled, enabled);
            if save {
                self.confirming = true;
            }
            if copy {
                action = Some(Action::SaveCopy);
            }
        });
        if self.confirming {
            let dialog = workspace::show_dialog(ui.ctx(), "save-watermark", |ui| {
                ui.set_width(350.);
                workspace::dialog_heading(ui, tr("Save to Current Document", "保存到原文档"));
                ui.label(tr(
                    "Write the watermark to the current PDF?",
                    "将水印写入当前 PDF？",
                ));
                workspace::confirm_buttons(ui, tr("Save", "保存"), enabled)
            });
            let (save, cancel) = dialog.inner;
            let save = save.clicked();
            if cancel || save || dialog.dismissed {
                self.confirming = false;
            }
            if save && !cancel && !dialog.dismissed {
                action = Some(Action::SaveCurrent);
            }
        }
        if std::mem::take(&mut self.choose_picture) {
            return Some(Action::ChoosePicture {
                append: self
                    .seal
                    .as_mut()
                    .is_some_and(|l| std::mem::take(&mut l.append)),
            });
        }
        action
    }

    fn settings(
        &mut self,
        ui: &mut Ui,
        current: u16,
        count: u16,
        text_rows: usize,
        page_sizes: &[Vec2],
    ) -> (Result<Vec<u16>, String>, Option<String>) {
        // Keep both tools compact when the settings viewport is short.
        let row_gap = if ui.clip_rect().height() < 340. {
            6.
        } else {
            8.
        };
        ui.spacing_mut().item_spacing.y = row_gap;
        if self.seal.is_some() {
            return self.seal_settings(ui, current, count, page_sizes);
        }
        let defaults = Self::default();
        let changed = self.style != defaults.style
            || self.kind != defaults.kind
            || self.picture.is_some()
            || self.picture_error.is_some()
            || self.picture_size != defaults.picture_size
            || self.angle != defaults.angle
            || self.scope != defaults.scope
            || self.tiled != defaults.tiled
            || !self.range.is_empty();
        if workspace::heading_with_reset(
            ui,
            panel_title(tr("Watermark settings", "水印设置")),
            changed,
        ) {
            *self = Self {
                source: self.source.take(),
                source_revision: self.source_revision,
                page: self.page,
                show_preview: self.show_preview,
                ..defaults
            };
            ui.ctx().request_repaint();
        }
        let previous_kind = self.kind;
        let palette = workspace::Palette::new(ui.ctx());
        workspace::segments(
            ui,
            &mut self.kind,
            &[
                (WatermarkKind::Text, tr("Text", "文字")),
                (WatermarkKind::Image, tr("Image", "图片")),
            ],
            egui::vec2(ui.available_width(), 28.),
        );
        if previous_kind != self.kind {
            if let Some(preview) = &mut self.preview {
                preview.marked = None;
            }
        }
        let text_mode = self.kind == WatermarkKind::Text;
        if text_mode {
            panel_section(ui, tr("Watermark text", "水印文字"));
            ui.scope(|ui| {
                workspace::outlined_field_style(ui);
                ui.visuals_mut().selection.stroke = egui::Stroke::new(1.0, Color32::GRAY);
                let font = egui::FontId::new(14.0, egui::FontFamily::Name("dialog-body".into()));
                let mut layout = |ui: &Ui, text: &str, wrap_width| {
                    let mut job = egui::text::LayoutJob::simple(
                        text.to_owned(),
                        font.clone(),
                        palette.label,
                        wrap_width,
                    );
                    job.sections[0].format.line_height = Some(21.0);
                    ui.fonts(|fonts| fonts.layout_job(job))
                };
                ui.add(
                    egui::TextEdit::multiline(&mut self.style.text)
                        .font(font.clone())
                        .layouter(&mut layout)
                        .desired_width(f32::INFINITY)
                        .desired_rows(text_rows)
                        .margin(egui::Margin::symmetric(11, 9))
                        .char_limit(120)
                        .hint_text(crate::workspace::field_hint(
                            ui,
                            tr("Internal use only", "仅供内部使用"),
                        )),
                );
            });
            ui.weak(tr(
                "Press Enter for a new line. Up to 120 characters.",
                "按回车换行，最多 120 字。",
            ));
        } else {
            self.picture_field(ui);
        }
        ui.add_space(2.0);
        let labels = [
            if text_mode {
                tr("Font size", "字号")
            } else {
                tr("Size", "大小")
            },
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
        let slider_width =
            (ui.available_width() - tag_width - STYLE_VALUE_WIDTH - 18.).clamp(32., 230.);
        egui::Grid::new("watermark-style")
            .min_col_width(0.0)
            .spacing(egui::vec2(8.0, row_gap - 2.))
            .show(ui, |ui| {
                ui.spacing_mut().slider_width = slider_width;
                style_label(ui, labels[0], tag_width);
                if text_mode {
                    slider_with_value(ui, &mut self.style.size, 12..=42, "", &palette);
                } else {
                    slider_with_value(ui, &mut self.picture_size, 5..=90, "%", &palette);
                }
                ui.end_row();
                style_label(ui, labels[1], tag_width);
                slider_with_value(ui, &mut self.style.opacity, 5..=100, "%", &palette);
                ui.end_row();
                style_label(ui, labels[2], tag_width);
                slider_with_value(ui, &mut self.angle, -90..=90, "°", &palette);
                ui.end_row();
                if text_mode {
                    style_label(ui, labels[3], tag_width);
                    style_color(ui, &mut self.style.color, &palette);
                    ui.end_row();
                }
            });
        workspace::form_checkbox(
            ui,
            &mut self.tiled,
            tr("Tile watermark across the page", "平铺水印"),
        );
        panel_section(ui, tr("Apply to", "应用范围"));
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
        let range_field = (self.scope == Scope::Custom).then(|| {
            ui.label(tr("Page range", "页码范围"));
            workspace::form_input(
                ui,
                &mut self.range,
                tr("For example: 1, 3-5", "例如 1, 3-5"),
                false,
                workspace::ERROR_INSET,
            )
        });
        let pages = self.pages(current, count);
        if let (Some(field), Err(message)) = (range_field, &pages) {
            workspace::field_error(ui, &field, message);
        }
        let mut error = None;
        let draft_text_stamp = ui.input(|input| {
            input.pointer.primary_down()
                && !input.pointer.button_released(egui::PointerButton::Primary)
        }) && (self.draft_text_stamp
            || self
                .stamp
                .as_ref()
                .is_some_and(|(style, _)| style.size != self.style.size));
        if text_mode
            && !self.opening
            && (self.draft_text_stamp != draft_text_stamp
                || !self
                    .stamp
                    .as_ref()
                    .is_some_and(|(style, _)| *style == self.style))
        {
            if let Some(preview) = &mut self.preview {
                preview.marked = None;
            }
            if let Some((style, stamp)) = self.stamp.as_mut().filter(|(style, _)| {
                self.draft_text_stamp == draft_text_stamp
                    && style.size == self.style.size
                    && style.text == self.style.text
            }) {
                stamp.opacity = self.style.opacity;
                if let Ink::Text { color, .. } = &mut stamp.ink {
                    *color = self.style.color;
                }
                style.opacity = self.style.opacity;
                style.color = self.style.color;
            } else {
                self.stamp = None;
                self.draft_text_stamp = draft_text_stamp;
                if !self.style.text.trim().is_empty() {
                    // Use a smaller glyph raster for live feedback, then rebuild at export quality.
                    let raster_scale = if draft_text_stamp { 1.0 } else { RASTER_SCALE };
                    match Stamp::new(ui.ctx(), &self.style, raster_scale) {
                        Ok(stamp) => self.stamp = Some((self.style.clone(), stamp)),
                        Err(reason) => error = Some(reason.into()),
                    }
                }
            }
        }
        if !text_mode {
            error = self.picture_error.clone();
            if let Some(picture) = &mut self.picture {
                if let Ink::Image(image) = &picture.stamp.ink {
                    let size = Stamp::image_size(image, self.picture_size);
                    if size != picture.stamp.size || self.style.opacity != picture.stamp.opacity {
                        picture.stamp.size = size;
                        picture.stamp.opacity = self.style.opacity;
                        if let Some(preview) = &mut self.preview {
                            preview.marked = None;
                        }
                    }
                }
            }
        }
        (pages, error)
    }

    fn picture_field(&mut self, ui: &mut Ui) {
        if self.seal.is_none() {
            panel_section(ui, tr("Watermark image", "水印图片"));
        }
        let palette = workspace::Palette::new(ui.ctx());
        let picture = if let Some(layout) = &mut self.seal {
            layout.picture_mut()
        } else {
            &mut self.picture
        };
        const THUMB: f32 = 36.;
        const PAD_Y: i8 = 6;
        const BORDER: f32 = 1.;
        let choose = if let Some(picture) = picture {
            let width = ui.available_width();
            egui::Frame::new()
                .fill(palette.panel)
                .stroke(egui::Stroke::new(BORDER, palette.rule))
                .corner_radius(7)
                .inner_margin(egui::Margin::symmetric(8, PAD_Y))
                .show(ui, |ui| {
                    ui.set_width((width - 18.0).max(0.0));
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 8.0;
                        let (rect, _) =
                            ui.allocate_exact_size(Vec2::splat(THUMB), egui::Sense::hover());
                        ui.painter().rect_filled(rect, 5, palette.reader);
                        if let Ink::Image(image) = &picture.stamp.ink {
                            let size = egui::vec2(image.width() as f32, image.height() as f32);
                            let fit = size / size.max_elem();
                            let texture = picture.thumbnail.get_or_insert_with(|| {
                                let pixels = (fit * 72.0).round().max(Vec2::splat(1.0));
                                let thumbnail = image::imageops::thumbnail(
                                    image,
                                    pixels.x as u32,
                                    pixels.y as u32,
                                );
                                preview_texture(ui.ctx(), &thumbnail)
                            });
                            ui.painter().image(
                                texture.id(),
                                Rect::from_center_size(rect.center(), fit * 32.0),
                                Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1.0, 1.0)),
                                Color32::WHITE,
                            );
                        }
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            let change = ui
                                .add(workspace::outline_button(
                                    tr("Replace…", "更换…"),
                                    &palette,
                                    egui::vec2(62.0, 28.0),
                                ))
                                .clicked();
                            ui.allocate_ui_with_layout(
                                egui::vec2(ui.available_width(), THUMB),
                                egui::Layout::left_to_right(egui::Align::Center),
                                |ui| {
                                    ui.add(egui::Label::new(&picture.filename).truncate())
                                        .on_hover_text(&picture.filename);
                                },
                            );
                            change
                        })
                        .inner
                    })
                    .inner
                })
                .inner
        } else {
            workspace::picture_choice(ui, THUMB + 2. * (f32::from(PAD_Y) + BORDER))
        };
        self.choose_picture = choose;
    }

    pub(super) fn accept_dropped_picture(&mut self, paths: &[PathBuf]) {
        if self.kind == WatermarkKind::Image {
            for path in paths.iter().filter(|path| {
                path.extension().is_some_and(|extension| {
                    ["png", "jpg", "jpeg"]
                        .iter()
                        .any(|supported| extension.eq_ignore_ascii_case(supported))
                })
            }) {
                if self.seal.is_some() && self.active_stamp().is_some() {
                    self.import_picture(path, true);
                } else {
                    self.load_picture(path);
                }
                if self.seal.is_none() || self.picture_error.is_some() {
                    break;
                }
            }
        }
    }

    pub(super) fn load_picture(&mut self, path: &Path) {
        self.import_picture(path, false)
    }

    pub(super) fn import_picture(&mut self, path: &Path, append: bool) {
        match super::image_convert::decode(path) {
            Ok(image) => {
                let picture = Picture {
                    filename: path
                        .file_name()
                        .unwrap_or(path.as_os_str())
                        .to_string_lossy()
                        .into_owned(),
                    stamp: Stamp::from_image(image, self.picture_size, self.style.opacity),
                    thumbnail: None,
                };
                if let Some(layout) = &mut self.seal {
                    layout.import(picture, append);
                } else {
                    self.picture = Some(picture);
                }
                self.picture_error = None;
                if let Some(preview) = &mut self.preview {
                    preview.marked = None;
                }
            }
            Err(error) => {
                self.picture_error = Some(format!(
                    "{} {error}",
                    tr("Could not open image.", "无法打开图片。")
                ));
            }
        }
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
            .fill(if ui.visuals().dark_mode {
                palette.reader
            } else {
                Color32::from_rgb(235, 237, 240)
            })
            .corner_radius(10)
            .inner_margin(workspace::TOOL_CONTENT_MARGIN)
            .show(ui, |ui| {
                ui.set_min_height((stage_height - 36.0).max(0.0));
                ui.vertical_centered(|ui| {
                    if self.opening {
                        ui.add_space((max_height * 0.5 - 8.).max(0.));
                        ui.add(egui::Spinner::new().size(16.));
                        return;
                    }
                    if let Some(layout) = &mut self.seal {
                        layout.preview(
                            ui,
                            document,
                            pages,
                            &mut self.page,
                            &mut self.preview,
                            max_height,
                        );
                        return;
                    }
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
                                    texture: page_texture(ui.ctx(), rendered.clone()),
                                    image: rendered,
                                    drag_image: None,
                                    marked: None,
                                    size: egui::vec2(width as f32, height as f32),
                                })
                            })
                            .ok();
                    }
                    let stamp = match self.kind {
                        WatermarkKind::Text => self.stamp.as_ref().map(|(_, stamp)| stamp),
                        WatermarkKind::Image => self.picture.as_ref().map(|picture| &picture.stamp),
                    };
                    if let Some(preview) = &mut self.preview {
                        let factor = (ui.available_width() / preview.size.x)
                            .min(max_height / preview.size.y);
                        let size = preview.size * factor;
                        ui.add_space(((stage_height - 88. - size.y) * 0.5).max(0.));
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
                        if let Some(stamp) = stamp.filter(|_| pages.contains(&self.page)) {
                            let dragging = ui.input(|input| {
                                input.pointer.primary_down()
                                    && !input.pointer.button_released(egui::PointerButton::Primary)
                            });
                            if !preview.marked.as_ref().is_some_and(|patch| {
                                patch.angle == self.angle
                                    && patch.tiled == self.tiled
                                    && (!patch.draft || dragging)
                            }) {
                                let base = if dragging {
                                    preview
                                        .drag_image
                                        .get_or_insert_with(|| drag_preview(&preview.image))
                                } else {
                                    &preview.image
                                };
                                let (origin, image) =
                                    stamp.composite(base, preview.size, self.angle, self.tiled);
                                preview.marked = Some(PreviewPatch {
                                    angle: self.angle,
                                    tiled: self.tiled,
                                    draft: dragging,
                                    origin,
                                    base_size: egui::vec2(
                                        base.width() as f32,
                                        base.height() as f32,
                                    ),
                                    texture: page_texture(ui.ctx(), image),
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
                    ui.add_space(8.);
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 0.0;
                        const LABEL: f32 = 115.;
                        const GAP: f32 = 6.;
                        let width = LABEL + 2. * (PAGE_BUTTON_SIDE + GAP + 4.);
                        ui.add_space(((ui.available_width() - width) * 0.5).max(0.0));
                        egui::Frame::new()
                            .fill(palette.rail)
                            .stroke(egui::Stroke::new(1.0, palette.rule))
                            .corner_radius(8)
                            .inner_margin(3)
                            .show(ui, |ui| {
                                ui.horizontal(|ui| {
                                    ui.spacing_mut().item_spacing.x = GAP;
                                    if page_button(ui, &palette, false, self.page > 0) {
                                        self.page -= 1;
                                    }
                                    let applied =
                                        pages.contains(&self.page) && self.active_stamp().is_some();
                                    let mark = if applied {
                                        tr("Watermarked", "有水印")
                                    } else {
                                        tr("No watermark", "无水印")
                                    };
                                    ui.add_sized(
                                        [LABEL, PAGE_BUTTON_SIDE],
                                        egui::Label::new(format!(
                                            "{} / {} · {mark}",
                                            self.page + 1,
                                            document.page_count(),
                                        )),
                                    );
                                    if page_button(
                                        ui,
                                        &palette,
                                        true,
                                        self.page + 1 < document.page_count(),
                                    ) {
                                        self.page += 1;
                                    }
                                });
                            });
                    });
                });
            });
    }
}

const PAGE_BUTTON_SIDE: f32 = 28.;

fn page_button(ui: &mut Ui, palette: &workspace::Palette, next: bool, enabled: bool) -> bool {
    let label = if next {
        tr("Next page", "下一页")
    } else {
        tr("Previous page", "上一页")
    };
    ui.add_enabled(enabled, |ui: &mut Ui| {
        let response = ui.add(workspace::outline_button(
            "",
            palette,
            Vec2::splat(PAGE_BUTTON_SIDE),
        ));
        let center = response.rect.center();
        let dx = if next { 2. } else { -2. };
        ui.painter().add(egui::Shape::line(
            vec![
                center + egui::vec2(-dx, -4.),
                center + egui::vec2(dx, 0.),
                center + egui::vec2(-dx, 4.),
            ],
            egui::Stroke::new(1.5, palette.label),
        ));
        response.widget_info(|| {
            egui::WidgetInfo::labeled(egui::WidgetType::Button, response.enabled(), label)
        });
        response
    })
    .on_hover_text(label)
    .clicked()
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

// The PDF page and its composited patches are opaque. Picture thumbnails may
// have transparency and still need the regular alpha conversion.
fn page_texture(context: &Context, image: RgbaImage) -> egui::TextureHandle {
    let page = pdf::RenderedPage {
        size: [image.width() as usize, image.height() as usize],
        pixels: image.into_raw(),
    };
    context.load_texture(
        "watermark-page",
        crate::reader_render::texture_image(page),
        egui::TextureOptions::LINEAR,
    )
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
    let (rect, response) = ui.allocate_exact_size(egui::vec2(42.0, 24.0), egui::Sense::click());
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
            if workspace::segments(
                ui,
                &mut self.format,
                &[(ColorFormat::Hex, "HEX"), (ColorFormat::Rgb, "RGB")],
                egui::vec2(94., 24.),
            ) {
                self.refresh_values();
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

const STYLE_VALUE_WIDTH: f32 = 60.;

fn slider_with_value<T: egui::emath::Numeric>(
    ui: &mut Ui,
    value: &mut T,
    range: std::ops::RangeInclusive<T>,
    unit: &str,
    palette: &workspace::Palette,
) {
    style_slider(ui, value, range.clone(), palette, SliderFocus::Outline);
    ui.add_sized(
        [STYLE_VALUE_WIDTH, 24.],
        egui::DragValue::new(value).range(range).suffix(unit),
    );
}

enum SliderFocus {
    Outline,
    KeyboardHalo(Color32),
}

fn style_slider<T: egui::emath::Numeric>(
    ui: &mut Ui,
    value: &mut T,
    range: std::ops::RangeInclusive<T>,
    palette: &workspace::Palette,
    focus: SliderFocus,
) {
    let mut proposed = *value;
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
                egui::Slider::new(&mut proposed, range)
                    .step_by(1.0)
                    .show_value(false)
                    .trailing_fill(false)
                    .handle_shape(egui::style::HandleShape::Circle),
            )
        })
        .inner;
    let accepts_pointer = response.is_pointer_button_down_on()
        && ui.input(|input| {
            input.pointer.primary_down()
                && !input.pointer.button_released(egui::PointerButton::Primary)
        });
    // A release and a click elsewhere can arrive in the same frame.
    if !response.drag_stopped() && (response.interact_pointer_pos().is_none() || accepts_pointer) {
        *value = proposed;
    }
    if response.drag_started() || response.clicked() {
        response.request_focus();
    }
    let rect = response.rect;
    let radius = rect.height() / 2.8;
    let x = egui::lerp(
        rect.x_range().shrink(radius),
        egui::remap_clamp(value.to_f64() as f32, domain, 0.0..=1.0),
    );
    let track = Rect::from_center_size(rect.center(), egui::vec2(rect.width(), 4.0));
    let accent = if ui.visuals().dark_mode {
        palette.accent
    } else {
        palette.primary
    };
    let painter = ui.painter();
    painter.rect_filled(track, 3, palette.rule);
    painter.rect_filled(
        Rect::from_min_max(track.min, egui::pos2(x, track.max.y)),
        3,
        accent,
    );
    let center = egui::pos2(x, rect.center().y);
    if response.has_focus() {
        match focus {
            SliderFocus::Outline => {
                painter.circle_stroke(
                    center,
                    radius + 2.0,
                    egui::Stroke::new(1.0, palette.secondary_label),
                );
            }
            SliderFocus::KeyboardHalo(color) => {
                // Preserve keyboard focus after pointer edits without leaving a ring.
                let id = response.id.with("keyboard-halo");
                let pointer = response.is_pointer_button_down_on()
                    || response.clicked()
                    || response.drag_stopped();
                let keyboard = ui.input(|i| {
                    i.events.iter().any(|event| {
                        matches!(
                            event,
                            egui::Event::Key {
                                key: egui::Key::Tab | egui::Key::ArrowLeft | egui::Key::ArrowRight,
                                pressed: true,
                                ..
                            }
                        )
                    })
                });
                // Focus queries read the same context that data_mut locks for writing.
                let gained_focus = response.gained_focus();
                let visible = ui.data_mut(|data| {
                    let visible = data.get_temp_mut_or_default::<bool>(id);
                    if pointer {
                        *visible = false;
                    } else if keyboard || gained_focus {
                        *visible = true;
                    }
                    *visible
                });
                if visible {
                    painter.circle_filled(center, radius + 3., color);
                }
            }
        }
    }
    painter.circle_filled(center, radius, accent);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_preview_matches_bilinear_mask_sampling() {
        let stamp = Stamp {
            placement: Placement::Centered,
            ink: Ink::Text {
                coverage: GrayImage::from_raw(3, 2, vec![0, 78, 255, 189, 16, 64]).unwrap(),
                color: [20, 30, 40],
            },
            size: Vec2::splat(10.),
            opacity: 30,
        };
        let Ink::Text { coverage, .. } = &stamp.ink else {
            unreachable!()
        };
        for x in -1..=33 {
            for y in -1..=33 {
                let (u, v) = (x as f32 / 32., y as f32 / 32.);
                assert_eq!(
                    stamp.sample(u, v).map(|(_, a)| a),
                    image::imageops::sample_bilinear(coverage, u, v).map(|pixel| pixel[0])
                );
            }
        }
    }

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
    fn picture_changes_keep_following_controls_in_place() {
        let dir = tempfile::tempdir().unwrap();
        let image = dir
            .path()
            .join("a-very-long-filename-that-needs-truncation.png");
        DynamicImage::new_rgba8(40, 120).save(&image).unwrap();
        let other = dir.path().join("wide.png");
        DynamicImage::new_rgba8(160, 30).save(&other).unwrap();
        for seal in [false, true] {
            let ctx = Context::default();
            crate::localization::install_fonts(&ctx);
            workspace::install_styles(&ctx);
            let empty = || {
                if seal {
                    Form::seal()
                } else {
                    Form {
                        kind: WatermarkKind::Image,
                        ..Default::default()
                    }
                }
            };
            let mut form = empty();
            let positions = |form: &mut Form| {
                let output = ctx.run(
                    egui::RawInput {
                        screen_rect: Some(Rect::from_min_size(
                            egui::Pos2::ZERO,
                            egui::vec2(270., 850.),
                        )),
                        max_texture_side: Some(4096),
                        ..Default::default()
                    },
                    |ctx| {
                        egui::CentralPanel::default().show(ctx, |ui| {
                            let _ = form.settings(ui, 0, 4, 3, &[]);
                        });
                    },
                );
                let labels = if seal {
                    [
                        tr("Remove white background", "去除白色背景"),
                        tr("Width", "印章宽度"),
                        tr("Page range", "盖章范围"),
                    ]
                } else {
                    [
                        tr("Size", "大小"),
                        tr("Opacity", "不透明度"),
                        tr("Apply to", "应用范围"),
                    ]
                };
                labels.map(|label| {
                    output
                        .shapes
                        .iter()
                        .find_map(|s| match &s.shape {
                            egui::Shape::Text(t) if t.galley.text() == label => Some(t.pos.y),
                            _ => None,
                        })
                        .unwrap_or_else(|| panic!("missing {label}"))
                })
            };
            positions(&mut form);
            let start = positions(&mut form);
            for path in [&image, &other] {
                form.load_picture(path);
                assert!(form.active_stamp().is_some());
                assert_eq!(positions(&mut form), start);
                assert_eq!(positions(&mut form), start);
            }
            assert_eq!(positions(&mut empty()), start);
        }
    }

    #[test]
    fn watermark_values_accept_click_and_typing_in_both_modes() {
        for kind in [WatermarkKind::Text, WatermarkKind::Image] {
            let ctx = Context::default();
            crate::localization::install_fonts(&ctx);
            workspace::install_styles(&ctx);
            let mut form = Form {
                kind,
                opening: false,
                ..Form::default()
            };
            if kind == WatermarkKind::Image {
                form.picture = Some(Picture {
                    filename: "sample.png".into(),
                    stamp: Stamp::from_image(DynamicImage::new_rgba8(80, 40), 30, 30),
                    thumbnail: None,
                });
            }
            let draw = |form: &mut Form, events| {
                ctx.run(
                    egui::RawInput {
                        events,
                        screen_rect: Some(Rect::from_min_size(
                            egui::Pos2::ZERO,
                            egui::vec2(270., 800.),
                        )),
                        max_texture_side: Some(4096),
                        ..Default::default()
                    },
                    |ctx| {
                        egui::CentralPanel::default().show(ctx, |ui| {
                            let _ = form.settings(ui, 0, 4, 3, &[]);
                        });
                    },
                )
            };
            draw(&mut form, vec![]);
            let edit = |form: &mut Form, shown: &str, input: &str| {
                let output = draw(form, vec![]);
                let pos = output
                    .shapes
                    .iter()
                    .find_map(|shape| match &shape.shape {
                        egui::Shape::Text(t) if t.galley.text().replace('−', "-") == shown => {
                            assert!(shape.clip_rect.contains_rect(t.visual_bounding_rect()));
                            Some(t.visual_bounding_rect().center())
                        }
                        _ => None,
                    })
                    .unwrap_or_else(|| panic!("missing {shown}"));
                let click = |pressed| egui::Event::PointerButton {
                    pos,
                    pressed,
                    button: egui::PointerButton::Primary,
                    modifiers: Default::default(),
                };
                draw(
                    form,
                    vec![egui::Event::PointerMoved(pos), click(true), click(false)],
                );
                draw(form, vec![egui::Event::Text(input.into())]);
                draw(
                    form,
                    vec![egui::Event::Key {
                        key: egui::Key::Enter,
                        physical_key: None,
                        pressed: true,
                        repeat: false,
                        modifiers: Default::default(),
                    }],
                );
            };
            if kind == WatermarkKind::Text {
                edit(&mut form, "26", "37");
                assert_eq!(form.stamp.as_ref().unwrap().0.size, 37);
            } else {
                edit(&mut form, "30%", "68");
                assert_eq!(form.picture_size, 68);
                assert_eq!(
                    form.active_stamp().unwrap().size.x,
                    DESIGN_PAGE_WIDTH * 68. / 100.
                );
            }
            edit(&mut form, "30%", "74");
            assert_eq!(form.active_stamp().unwrap().opacity, 74);
            edit(&mut form, "-28°", "-47");
            assert_eq!(form.angle, -47);
            edit(&mut form, "74%", "120");
            assert_eq!(form.style.opacity, 100);
        }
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
                        style_slider(ui, &mut value, 12..=42, &palette, SliderFocus::Outline);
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
        let outside = egui::pos2(390.0, 75.0);
        let released = thumb(run(vec![
            egui::Event::PointerMoved(release),
            click(release, false),
            egui::Event::PointerMoved(outside),
            click(outside, true),
        ]));
        assert_eq!(released, dragged, "the slider moved after the drag ended");
        assert_eq!(thumb(run(vec![click(outside, false)])), dragged);
        // Give the slider keyboard focus again without changing its position.
        run(vec![
            egui::Event::PointerMoved(dragged),
            click(dragged, true),
        ]);
        run(vec![click(dragged, false)]);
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
        form.set_source(&source, 0, 1);
        for size in [egui::vec2(1000.0, 650.0), egui::vec2(460.0, 350.0)] {
            for pass in 0..2 {
                let output = context.run(
                    egui::RawInput {
                        max_texture_side: Some(4096),
                        screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, size)),
                        ..Default::default()
                    },
                    |context| {
                        egui::CentralPanel::default().show(context, |ui| {
                            form.show(ui, &document, 0, &[]);
                        });
                    },
                );
                if size.x == 1000. && pass == 0 {
                    assert!(form.preview.is_none() && form.stamp.is_none());
                } else {
                    assert!(form.preview.is_some() && form.stamp.is_some());
                }
                if let Some(text) = output.shapes.iter().find_map(|shape| match &shape.shape {
                    egui::Shape::Text(text)
                        if text.galley.job.text
                            == tr("Save to Current Document", "保存到原文档") =>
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
        // A changed document needs a fresh page, but the watermark settings survive.
        form.set_source(&source, 0, 1);
        assert!(form.preview.is_some() && !form.opening);
        form.set_source(&source, 0, 2);
        assert!(form.preview.is_none() && form.opening);
        assert_eq!(form.pages(0, 3).unwrap(), [0, 2]);
        for _ in 0..2 {
            let _ = context.run(egui::RawInput::default(), |context| {
                egui::CentralPanel::default().show(context, |ui| {
                    form.show(ui, &document, 0, &[]);
                });
            });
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
                        form.show(ui, &document, 0, &[]);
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
                    form.show(ui, &document, 0, &[]);
                });
            },
        );
        let patch = form.preview.as_ref().unwrap().marked.as_ref().unwrap();
        assert!(!patch.draft);
        assert_eq!(patch.angle, original_angle);
        let original_style = form.style.clone();
        for (size, draft, events) in [
            (40, true, vec![pointer(true)]),
            (41, true, Vec::new()),
            (41, false, vec![pointer(false), pointer(true)]),
            (41, false, vec![pointer(false)]),
        ] {
            form.style.size = size;
            let _ = context.run(
                egui::RawInput {
                    screen_rect: Some(screen),
                    events,
                    ..Default::default()
                },
                |context| {
                    egui::CentralPanel::default().show(context, |ui| {
                        form.show(ui, &document, 0, &[]);
                    });
                },
            );
            let (style, stamp) = form.stamp.as_ref().unwrap();
            assert_eq!(style.size, size);
            let Ink::Text { coverage, .. } = &stamp.ink else {
                panic!("expected a text mask");
            };
            let density = coverage.width() as f32 / stamp.size.x;
            if draft {
                assert!(density <= 1.1, "drag raster density was {density}");
            } else {
                assert!(density >= 4.0, "released raster density was {density}");
            }
        }
        form.style = original_style;
        let _ = context.run(egui::RawInput::default(), |context| {
            egui::CentralPanel::default().show(context, |ui| {
                form.show(ui, &document, 0, &[]);
            });
        });
        let pages = form.pages(0, 3).unwrap();
        assert_eq!(pages, [0, 2]);
        let (_, stamp) = form.stamp.as_ref().unwrap();
        let Ink::Text { coverage, .. } = &stamp.ink else {
            panic!("expected a text mask");
        };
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
        let snapshot = document.watermark_snapshot().unwrap();
        let plan = form.copy_plan().unwrap();
        let background_path = directory.path().join("background.pdf");
        let target = background_path.clone();
        let input = source.clone();
        let selected = pages.clone();
        let mut job = crate::background::Job::start(
            "Watermark",
            Some(target.clone()),
            Some(selected.len()),
            context.clone(),
            move |progress| {
                let staged = pdf::Document::from_snapshot(engine, snapshot, None)
                    .map_err(|e| e.to_string())?;
                staged.apply_copy_plan(&plan, &selected, progress)?;
                progress.start_commit()?;
                staged.save_edited_copy(&input, &target)?;
                Ok(())
            },
        )
        .unwrap();
        job.wait().unwrap();
        assert_eq!(job.completed(), 2);
        let background = pdf::Document::open(engine, &background_path, None).unwrap();
        for page in 0..3 {
            assert_eq!(
                background.render_watermark_preview(page).unwrap(),
                reopened.render_watermark_preview(page).unwrap()
            );
            let before = document.render_reader_page(page, true).unwrap();
            let after = reopened.render_reader_page(page, true).unwrap();
            assert_eq!(before.size, after.size);
            let changed = before
                .pixels
                .chunks_exact(4)
                .zip(after.pixels.chunks_exact(4))
                .enumerate()
                .filter_map(|(index, (before, after))| (before != after).then_some(index));
            if page == 1 {
                assert_eq!(changed.count(), 0);
            } else {
                let (width, height) = document.page_size(page).unwrap();
                let page_size = egui::vec2(width as f32, height as f32);
                let raster_size = egui::vec2(before.size[0] as f32, before.size[1] as f32);
                let bounds =
                    Rect::from_points(&stamp.corners(page_size, form.angle, false).map(|corner| {
                        ((corner / page_size + Vec2::splat(0.5)) * raster_size).to_pos2()
                    }))
                    .expand(3.0);
                let mut count = 0;
                for index in changed {
                    let pixel = egui::pos2(
                        (index % before.size[0]) as f32,
                        (index / before.size[0]) as f32,
                    );
                    assert!(
                        bounds.contains(pixel),
                        "page {page}: changed pixel {pixel:?} outside {bounds:?}"
                    );
                    count += 1;
                }
                assert!(count > 100, "page {page}: only {count} pixels changed");
                assert!(after
                    .pixels
                    .chunks_exact(4)
                    .any(|pixel| pixel[0] > pixel[1] && pixel[1] >= 165));
            }
        }
        for page in [0, 2] {
            let base = document.render_watermark_preview(page).unwrap();
            let (width, height) = document.page_size(page).unwrap();
            let (_, preview) = stamp.composite(
                &base,
                egui::vec2(width as f32, height as f32),
                form.angle,
                false,
            );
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
        form.tiled = true;
        let (tiled, _) = document.edited(engine, None, 0, form.edit(&pages)).unwrap();
        let tiled_path = directory.path().join("tiled.pdf");
        tiled.save_edited_copy(&source, &tiled_path).unwrap();
        let tiled = pdf::Document::open(engine, &tiled_path, None).unwrap();
        let (_, stamp) = form.stamp.as_ref().unwrap();
        for page in [0, 2] {
            let base = document.render_watermark_preview(page).unwrap();
            let (width, height) = document.page_size(page).unwrap();
            let (_, preview) = stamp.composite(
                &base,
                egui::vec2(width as f32, height as f32),
                form.angle,
                true,
            );
            let saved = tiled.render_watermark_preview(page).unwrap();
            for image in [&preview, &saved] {
                let mut quadrants = [0; 4];
                for (x, y, pixel) in image.enumerate_pixels() {
                    if *pixel != *base.get_pixel(x, y) {
                        let quadrant = usize::from(x >= image.width() / 2)
                            + 2 * usize::from(y >= image.height() / 2);
                        quadrants[quadrant] += 1;
                    }
                }
                assert!(quadrants.into_iter().all(|pixels| pixels > 100));
            }
        }
        assert_eq!(
            tiled.render_watermark_preview(1).unwrap(),
            document.render_watermark_preview(1).unwrap()
        );
        let png = directory.path().join("logo.png");
        let jpeg = directory.path().join("logo.jpg");
        let raster = RgbaImage::from_fn(60, 30, |x, _| {
            Rgba(if x < 30 {
                [255, 0, 0, 0]
            } else {
                [0, 80, 200, 255]
            })
        });
        raster.save(&png).unwrap();
        DynamicImage::ImageRgba8(raster)
            .into_rgb8()
            .save(&jpeg)
            .unwrap();
        let jpeg_stamp =
            Stamp::from_image(super::super::image_convert::decode(&jpeg).unwrap(), 30, 50);
        assert_eq!(jpeg_stamp.sample(0.75, 0.5).unwrap().1, 255);
        let png_stamp =
            Stamp::from_image(super::super::image_convert::decode(&png).unwrap(), 30, 50);
        assert!(png_stamp.sample(0.25, 0.5).is_none());
        assert_eq!(png_stamp.sample(0.5, 0.5), Some(([0, 80, 200], 128)));
        assert_eq!(png_stamp.size.x / png_stamp.size.y, 2.0);
        form.accept_dropped_picture(std::slice::from_ref(&png));
        assert!(form.picture.is_none());
        form.kind = WatermarkKind::Image;
        form.style.opacity = 50;
        form.accept_dropped_picture(std::slice::from_ref(&jpeg));
        assert_eq!(
            form.picture.as_ref().unwrap().filename,
            jpeg.file_name().unwrap().to_str().unwrap()
        );
        form.accept_dropped_picture(std::slice::from_ref(&png));
        assert_eq!(
            form.picture.as_ref().unwrap().filename,
            png.file_name().unwrap().to_str().unwrap()
        );
        form.angle = 0;
        form.tiled = false;
        let (with_image, _) = document.edited(engine, None, 0, form.edit(&[0])).unwrap();
        let image_path = directory.path().join("image-watermark.pdf");
        with_image.save_edited_copy(&source, &image_path).unwrap();
        let with_image = pdf::Document::open(engine, &image_path, None).unwrap();
        let base = document.render_watermark_preview(0).unwrap();
        let (width, height) = document.page_size(0).unwrap();
        let ([x, y], preview) = form.active_stamp().unwrap().composite(
            &base,
            egui::vec2(width as f32, height as f32),
            0,
            false,
        );
        let saved = with_image.render_watermark_preview(0).unwrap();
        for column in [preview.width() / 4, preview.width() * 3 / 4] {
            let row = preview.height() / 2;
            let expected = if column < preview.width() / 2 {
                [255, 255, 255]
            } else {
                [127, 167, 227]
            };
            for (channel, value) in expected.into_iter().enumerate() {
                assert!(preview.get_pixel(column, row)[channel].abs_diff(value) <= 2);
                assert!(saved.get_pixel(x + column, y + row)[channel].abs_diff(value) <= 2);
            }
        }
        assert_eq!(
            with_image.render_watermark_preview(1).unwrap(),
            document.render_watermark_preview(1).unwrap()
        );
        staged.save_in_place(&source, version).unwrap();
        assert_ne!(std::fs::read(&source).unwrap(), original);
        assert!(staged.save_in_place(&source, version).is_err());
    }
}
