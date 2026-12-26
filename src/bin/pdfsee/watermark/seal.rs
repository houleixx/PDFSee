use super::*;
mod canvas;
#[cfg(test)]
mod large_document;

#[derive(Clone, Copy, PartialEq)]
pub(crate) struct Seal {
    right: bool,
    width: u8,
    position: u8,
    inset: u8,
    group: u8,
    grouped: bool,
    clear_white: bool,
    opacity: u8,
    rotation: i16,
    tilt: i16,
    stagger: bool,
    band: (usize, usize),
    rotated: Option<Rect>,
}

impl Default for Seal {
    fn default() -> Self {
        Self {
            right: true,
            width: 40,
            position: 50,
            inset: 0,
            group: 5,
            grouped: false,
            clear_white: true,
            opacity: 100,
            rotation: 0,
            tilt: 0,
            stagger: false,
            band: (0, 1),
            rotated: None,
        }
    }
}

pub(super) const POINTS_PER_MM: f32 = 72. / 25.4;
const MAX_SPREAD_MM: u8 = 200;

impl Seal {
    // Avoid leaving a complete, reusable seal on a single trailing page.
    fn part(self, index: usize, total: usize) -> (usize, usize) {
        if total < 2 || !self.grouped {
            return (index, total);
        }
        let group = self.group as usize;
        let mut start = index / group * group;
        let mut end = (start + group).min(total);
        if total % group == 1 {
            let split = if group == 2 { total } else { total - 2 };
            if index >= split {
                start = split;
                end = total;
            } else if index >= total - group - 1 {
                start = total - group - 1;
                end = split;
            }
        }
        (index - start, end - start)
    }

    fn on_page(mut self, index: usize, total: usize) -> Self {
        self.band = (0, 1);
        if self.grouped && self.stagger && total > 1 {
            let group = self.group as usize;
            let groups = if group == 2 {
                total / 2
            } else {
                total.div_ceil(group)
            };
            let (part, _) = self.part(index, total);
            self.band = ((index - part).div_ceil(group).min(groups - 1), groups);
        }
        self
    }

    fn fraction(self) -> f32 {
        (self.band.0 as f32 + self.position as f32 / 100.) / self.band.1 as f32
    }
    fn margin(self, height: f32) -> f32 {
        let distance = if (self.tilt > 0) == self.right {
            1. - self.fraction()
        } else {
            self.fraction()
        };
        self.inset as f32 * POINTS_PER_MM
            + f32::from(self.tilt.abs()).to_radians().tan() * height.max(0.) * distance
    }

    fn extent(self, img: &RgbaImage) -> Rect {
        self.rotated.unwrap_or_else(|| {
            Rect::from_center_size(
                egui::Pos2::ZERO,
                egui::vec2(img.width() as f32, img.height() as f32),
            )
        })
    }

    pub(crate) fn slice(self, stamp: &Stamp, index: usize, total: usize) -> Result<Stamp, String> {
        let Ink::Image(img) = &stamp.ink else {
            return Err("Missing image".into());
        };
        let seal = self.on_page(index, total);
        let (part, count) = seal.part(index, total);
        let extent = seal.extent(img);
        let width = extent.width().round() as usize;
        if count < 2 || count > width {
            return Err(tr(
                "Use smaller groups or a wider image.",
                "请减少每组页数或使用分辨率更高的图片。",
            )
            .into());
        }
        let boundary = |i: usize| (i * width / count) as u32;
        let x = boundary(part);
        let w = boundary(part + 1) - x;
        let mut piece = if seal.rotation == 0 {
            image::imageops::crop_imm(img, x, 0, w, img.height()).to_image()
        } else {
            // Sample in the coordinate system of the whole rotated image so that
            // adjacent slices share a continuous edge, even for uneven widths.
            let inv = egui::emath::Rot2::from_angle(-f32::from(seal.rotation).to_radians());
            let size = egui::vec2(img.width() as f32, img.height() as f32);
            RgbaImage::from_fn(w, extent.height() as u32, |dx, y| {
                let p = extent.min.to_vec2() + egui::vec2((x + dx) as f32 + 0.5, y as f32 + 0.5);
                let uv = (inv * p) / size + Vec2::splat(0.5);
                stamp
                    .sample(uv.x, uv.y)
                    .map_or(Rgba([0; 4]), |([r, g, b], a)| Rgba([r, g, b, a]))
            })
        };
        seal.remove_white(&mut piece);
        Ok(Stamp {
            placement: Placement::Edge(seal),
            ink: Ink::Image(piece),
            opacity: self.opacity,
            size: self.dimensions(img, count),
        })
    }

    pub(super) fn remove_white(self, image: &mut RgbaImage) {
        if self.clear_white {
            for pixel in image.pixels_mut() {
                // Only remove near-white matte. Never increase existing alpha.
                let white = pixel[0].min(pixel[1]).min(pixel[2]);
                if white > 180 {
                    let coverage = 245u8.saturating_sub(white) as u16;
                    pixel[3] = ((pixel[3] as u16 * coverage + 32) / 65) as u8;
                }
            }
        }
    }

    fn dimensions(self, img: &RgbaImage, count: usize) -> Vec2 {
        let width = self.width as f32 * POINTS_PER_MM;
        let size = self.extent(img).size() * (width / img.width() as f32);
        egui::vec2(size.x / count as f32, size.y)
    }

    fn place(&mut self, point: egui::Pos2, rect: Rect, height: f32) {
        self.right = point.x >= rect.center().x;
        let travel = rect.height() - height;
        if travel > 0. {
            let fraction = (point.y - rect.top() - height * 0.5) / travel;
            self.position = (((fraction * self.band.1 as f32 - self.band.0 as f32).clamp(0., 1.))
                * 100.)
                .round() as u8;
        }
    }

    pub(super) fn fits(self, size: Vec2, page: Vec2) -> bool {
        size.x + self.margin(page.y - size.y) <= page.x && size.y <= page.y
    }
    pub(super) fn center(self, size: Vec2, page: Vec2) -> Vec2 {
        let x = (page.x - size.x) * 0.5 - self.margin(page.y - size.y);
        egui::vec2(
            if self.right { x } else { -x },
            (page.y - size.y) * (self.fraction() - 0.5),
        )
    }
}

#[derive(Default, Clone)]
struct Layer {
    seal: Seal,
    picture: Option<Picture>,
    textures: Vec<Option<Blend>>,
    outline: Option<(bool, Vec<Vec2>)>,
    drag_limit_mm: Option<u8>,
}

impl Layer {
    // Only the endpoints of each ink row can be extremal after rotation.
    // Cache them so angle changes never resample a full raster on the UI thread.
    fn rotated_bounds(&mut self, angle: i16, clear: bool) -> Option<Rect> {
        if angle == 0 {
            return None;
        }
        if self.outline.as_ref().map(|o| o.0) != Some(clear) {
            let Ink::Image(img) = &self.picture.as_ref()?.stamp.ink else {
                return None;
            };
            let center = egui::vec2(img.width() as f32, img.height() as f32) * 0.5;
            let mut ends = Vec::new();
            for (y, row) in img.rows().enumerate() {
                let ink = |p: &Rgba<u8>| p[3] > 0 && (!clear || p[0].min(p[1]).min(p[2]) < 245);
                if let Some(left) = row.clone().position(ink) {
                    let right = img.width() as usize - row.rev().position(ink).unwrap();
                    for x in [left, right] {
                        for y in [y, y + 1] {
                            ends.push(egui::vec2(x as f32, y as f32) - center);
                        }
                    }
                }
            }
            self.outline = Some((clear, ends));
        }
        let points = &self.outline.as_ref()?.1;
        let rot = egui::emath::Rot2::from_angle(f32::from(angle).to_radians());
        let mut rect = Rect::NOTHING;
        for &p in points {
            rect.extend_with((rot * p).to_pos2());
        }
        if points.is_empty() {
            return None;
        }
        let size = (rect.size() - Vec2::splat(0.0005))
            .ceil()
            .max(Vec2::splat(1.));
        Some(Rect::from_center_size(rect.center(), size))
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Default)]
enum Arrangement {
    #[default]
    Free,
    Vertical,
    Diagonal,
}

pub(crate) struct SealLayout {
    arrangement: Arrangement,
    angle: u8,
    reverse: bool,
    layers: Vec<Layer>,
    selected: usize,
    stacked: bool,
    manual_spread_mm: Option<u16>,
    stack_height: f32,
    stack_pages: usize,
    pub(super) append: bool,
    pub(super) sheets: std::collections::HashMap<u16, Option<(egui::TextureHandle, RgbaImage)>>,
}

impl Default for SealLayout {
    fn default() -> Self {
        Self {
            arrangement: Arrangement::Free,
            angle: 6,
            reverse: false,
            layers: vec![Layer::default()],
            selected: 0,
            stacked: true,
            manual_spread_mm: None,
            stack_height: 0.,
            stack_pages: 0,
            append: false,
            sheets: Default::default(),
        }
    }
}

impl SealLayout {
    fn current(&self) -> &Layer {
        &self.layers[self.selected]
    }
    pub(super) fn stamp(&self) -> Option<&Stamp> {
        self.current().picture.as_ref().map(|p| &p.stamp)
    }
    pub(super) fn picture_mut(&mut self) -> &mut Option<Picture> {
        &mut self.layers[self.selected].picture
    }
    // Reserve the full rotated footprint, including the largest diagonal
    // displacement. Switching groups must not move already placed seals.
    fn footprint_mm(&self, layer: &Layer, seal: Seal) -> f32 {
        let size = layer.image().map_or(
            Vec2::splat(f32::from(seal.width) * POINTS_PER_MM),
            |image| seal.dimensions(image, 1),
        );
        let seal = Seal { inset: 0, ..seal };
        let tilt = [0, self.stack_pages.saturating_sub(1)]
            .into_iter()
            .map(|i| {
                seal.on_page(i, self.stack_pages)
                    .margin(self.stack_height - size.y)
            })
            .fold(0., f32::max);
        (size.x + tilt) / POINTS_PER_MM
    }

    fn minimum_spread(&self) -> u16 {
        let width = self
            .layers
            .iter()
            .filter(|layer| layer.picture.is_some())
            .map(|layer| self.footprint_mm(layer, layer.seal))
            .fold(1., f32::max);
        (width - 0.0001).ceil() as u16
    }

    fn inset_limit(&self, layer: &Layer) -> u8 {
        let page_limit = layer.drag_limit_mm.unwrap_or(MAX_SPREAD_MM);
        self.manual_spread_mm.map_or(page_limit, |mm| {
            let remaining = f32::from(mm) - self.footprint_mm(layer, layer.seal);
            page_limit.min((remaining + 0.0001).floor() as u8)
        })
    }

    fn constrain_spread(&mut self) {
        if let Some(mm) = self.manual_spread_mm {
            self.manual_spread_mm = Some(mm.max(self.minimum_spread()));
            for i in 0..self.layers.len() {
                let limit = self.inset_limit(&self.layers[i]);
                self.layers[i].seal.inset = self.layers[i].seal.inset.min(limit);
            }
        }
    }

    fn update(&mut self, mut seal: Seal) {
        let old = self.current().seal;
        if old.rotation != seal.rotation || old.clear_white != seal.clear_white {
            seal.rotated =
                self.layers[self.selected].rotated_bounds(seal.rotation, seal.clear_white);
        }
        seal.tilt = if self.arrangement == Arrangement::Diagonal {
            self.angle as i16 * if self.reverse { -1 } else { 1 }
        } else {
            0
        };
        if let Some(mm) = self.manual_spread_mm {
            let fits =
                |candidate| self.footprint_mm(self.current(), candidate) <= f32::from(mm) + 0.0001;
            // A diagonal row gains horizontal offset as it moves vertically.
            // Stop at the last valid position instead of widening a locked stack.
            if seal.position != old.position && !fits(seal) && fits(old) {
                while seal.position != old.position && !fits(seal) {
                    seal.position = if seal.position < old.position {
                        seal.position + 1
                    } else {
                        seal.position - 1
                    };
                }
            }
            if seal.width != old.width || seal.rotation != old.rotation {
                while seal.width > 10 && !fits(seal) {
                    seal.width -= 1;
                }
                if !fits(seal) && fits(old) {
                    seal.width = old.width;
                    seal.rotation = old.rotation;
                    seal.rotated = old.rotated;
                }
            }
        }
        self.layers[self.selected].seal = seal;
        for layer in &mut self.layers {
            layer.seal.grouped = seal.grouped;
            layer.seal.group = seal.group;
            layer.seal.right = seal.right;
            layer.seal.tilt = seal.tilt;
            layer.seal.stagger = seal.stagger;
        }
        self.constrain_spread();
    }
    pub(super) fn import(&mut self, picture: Picture, append: bool) {
        if append && self.stamp().is_some() {
            let mut seal = self.current().seal;
            seal.clear_white = true;
            seal.rotation = 0;
            seal.rotated = None;
            seal.opacity = 100;
            self.add(Layer {
                seal,
                picture: Some(picture),
                textures: Vec::new(),
                outline: None,
                drag_limit_mm: None,
            });
        } else {
            let layer = &mut self.layers[self.selected];
            layer.picture = Some(picture);
            layer.textures.clear();
            layer.outline = None;
            layer.seal.rotated = layer.rotated_bounds(layer.seal.rotation, layer.seal.clear_white);
        }
    }
    fn add(&mut self, mut layer: Layer) {
        // Place new seals in the largest free interval without moving existing ones.
        let mut positions = vec![0, 100];
        positions.extend(self.layers.iter().map(|l| l.seal.position));
        positions.sort_unstable();
        let gap = positions.windows(2).max_by_key(|p| p[1] - p[0]).unwrap();
        layer.seal.position = gap[0] + (gap[1] - gap[0]) / 2;
        self.selected = self.layers.len();
        self.layers.push(layer);
        if self.arrangement != Arrangement::Free {
            self.distribute();
        }
    }
    fn distribute(&mut self) {
        let count = self.layers.len();
        let mut order: Vec<_> = (0..count).collect();
        order.sort_by_key(|&i| self.layers[i].seal.position);
        for (i, index) in order.into_iter().enumerate() {
            self.layers[index].seal.position = ((i + 1) * 100 / (count + 1)) as u8;
        }
    }
    fn remove(&mut self) {
        if self.layers.len() == 1 {
            *self = Self::default();
        } else {
            self.layers.remove(self.selected);
            self.selected = self.selected.min(self.layers.len() - 1);
            if self.arrangement != Arrangement::Free {
                self.distribute();
            }
        }
    }
    fn controls(&mut self, ui: &mut Ui, palette: &workspace::Palette) -> bool {
        // Reserve the same action row before and after the first upload.
        let loaded = self.stamp().is_some();
        let count = self.layers.len();
        let mut changed = false;
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 4.;
            let width = (ui.available_width() - 12. - 16.) / 4.;
            let mut action = |label: &str, enabled, extra: f32| {
                ui.add_enabled(
                    enabled,
                    workspace::outline_button(label, palette, egui::vec2(width + extra, 27.)),
                )
                .clicked()
            };
            if action(tr("Add…", "添加…"), true, 0.) {
                self.append = true;
            }
            if action(tr("Copy", "复制"), loaded, 0.) {
                self.add(self.current().clone());
                changed = true;
            }
            if action(tr("Distribute", "均匀排列"), count > 1, 16.) {
                self.distribute();
                changed = true;
            }
            if action(tr("Delete", "删除"), loaded, 0.) {
                self.remove();
                changed = true;
            }
        });
        if self.layers.len() > 1 {
            let count = self.layers.len();
            let name = |i: usize| {
                if chinese_ui() {
                    format!("印章 {} / {count}", i + 1)
                } else {
                    format!("Seal {} / {count}", i + 1)
                }
            };
            workspace::field_combo(
                ui,
                "seal-selector",
                ui.available_width(),
                name(self.selected),
                |ui| {
                    for i in 0..count {
                        workspace::field_option(ui, &mut self.selected, i, name(i));
                    }
                },
                false,
            );
        }
        if changed {
            ui.ctx().request_repaint();
        }
        changed
    }
    pub(super) fn export_layers(&self) -> Self {
        Self {
            layers: self
                .layers
                .iter()
                .map(|layer| Layer {
                    seal: layer.seal,
                    picture: layer.picture.as_ref().map(|picture| Picture {
                        filename: picture.filename.clone(),
                        stamp: picture.stamp.clone(),
                        thumbnail: None,
                    }),
                    ..Default::default()
                })
                .collect(),
            ..Default::default()
        }
    }

    pub(crate) fn write(
        &self,
        doc: &PdfDocument<'_>,
        pages: &[u16],
        progress: &crate::background::Progress,
    ) -> Result<(), String> {
        use std::borrow::Cow;
        let mut layers = Vec::with_capacity(self.layers.len());
        for layer in &self.layers {
            let picture = layer.picture.as_ref().ok_or("Missing seal")?;
            let mut stamp = Cow::Borrowed(&picture.stamp);
            let mut seal = layer.seal;
            // Match the GPU texture: remove matte before interpolation.
            if seal.rotation != 0 && seal.clear_white {
                if let Ink::Image(image) = &mut stamp.to_mut().ink {
                    seal.remove_white(image);
                }
                seal.clear_white = false;
            }
            layers.push((seal, stamp));
        }

        // PDFium regenerates the page content stream on commit. Place all
        // layers in paint order before committing, once per page.
        let mut slices = Vec::with_capacity(layers.len());
        for (index, &page) in pages.iter().enumerate() {
            progress.check()?;
            slices.clear();
            for (seal, stamp) in &layers {
                let slice = seal.slice(stamp, index, pages.len())?;
                let image = slice.export_image();
                slices.push((slice, image));
            }
            Stamp::write_page(
                doc,
                page,
                slices.iter().map(|(s, image)| (s, image)),
                0,
                false,
            )
            .map_err(|err| err.to_string())?;
            progress.advance();
        }
        Ok(())
    }
}

fn parameter<T: egui::emath::Numeric>(
    ui: &mut Ui,
    palette: &workspace::Palette,
    label: &str,
    amount: &mut T,
    range: std::ops::RangeInclusive<T>,
    unit: &str,
) {
    let width = (ui.available_width() - 78. - STYLE_VALUE_WIDTH).max(36.);
    ui.horizontal(|ui| {
        ui.spacing_mut().slider_width = width;
        ui.spacing_mut().item_spacing.x = 8.;
        ui.allocate_ui_with_layout(
            egui::vec2(62., 24.),
            egui::Layout::left_to_right(egui::Align::Center),
            |ui| {
                ui.set_min_width(62.);
                ui.label(label);
            },
        );
        slider_with_value(ui, amount, range, unit, palette);
    });
}

impl Form {
    pub(crate) fn seal() -> Self {
        Self {
            kind: WatermarkKind::Image,
            seal: Some(SealLayout::default()),
            angle: 0,
            ..Default::default()
        }
    }

    pub(super) fn seal_settings(
        &mut self,
        ui: &mut Ui,
        current: u16,
        count: u16,
        page_sizes: &[Vec2],
    ) -> (Result<Vec<u16>, String>, Option<String>) {
        let row_gap = ui.spacing().item_spacing.y;
        let old = self.seal.as_ref().unwrap().current().seal;
        let changed = old != Seal::default()
            || self.seal.as_ref().unwrap().manual_spread_mm.is_some()
            || self.active_stamp().is_some()
            || self.picture_error.is_some()
            || self.scope != Scope::All
            || !self.range.is_empty();
        if workspace::heading_with_reset(ui, panel_title(tr("Seal image", "印章图片")), changed)
        {
            *self = Self {
                source: self.source.take(),
                source_revision: self.source_revision,
                page: self.page,
                ..Self::seal()
            };
        }

        let palette = workspace::Palette::new(ui.ctx());
        self.picture_field(ui);
        let layout = self.seal.as_mut().unwrap();
        if layout.controls(ui, &palette) {
            self.picture_error = None;
        }
        self.choose_picture |= layout.append;
        let mut seal = layout.current().seal;
        workspace::form_checkbox(
            ui,
            &mut seal.clear_white,
            tr("Remove white background", "去除白色背景"),
        );
        panel_section(ui, tr("Placement", "盖章位置"));
        workspace::segments(
            ui,
            &mut seal.right,
            &[
                (false, tr("Left edge", "左侧页边")),
                (true, tr("Right edge", "右侧页边")),
            ],
            egui::vec2(ui.available_width(), 28.),
        );
        let show_arrangement = layout.layers.len() > 1 || seal.grouped;
        if show_arrangement {
            if workspace::segments(
                ui,
                &mut layout.arrangement,
                &[
                    (Arrangement::Free, tr("Free", "自由")),
                    (Arrangement::Vertical, tr("Vertical", "纵向")),
                    (Arrangement::Diagonal, tr("Diagonal", "斜向")),
                ],
                egui::vec2(ui.available_width(), 28.),
            ) {
                if layout.arrangement != Arrangement::Free {
                    layout.distribute();
                    for l in &mut layout.layers {
                        l.seal.inset = seal.inset;
                    }
                    seal.position = layout.current().seal.position;
                }
                seal.stagger = layout.arrangement == Arrangement::Diagonal && seal.grouped;
            }
            if layout.arrangement == Arrangement::Diagonal {
                workspace::segments(
                    ui,
                    &mut layout.reverse,
                    &[
                        (false, tr("Down right", "向右下倾斜")),
                        (true, tr("Down left", "向左下倾斜")),
                    ],
                    egui::vec2(ui.available_width(), 26.),
                );
            }
        }
        ui.add_space(2.);
        ui.spacing_mut().item_spacing.y = row_gap - 2.;
        if show_arrangement && layout.arrangement == Arrangement::Diagonal {
            parameter(
                ui,
                &palette,
                tr("Tilt", "排列倾角"),
                &mut layout.angle,
                1..=15,
                "°",
            );
        }
        let inset_limit = layout.inset_limit(layout.current());
        for (label, amount, range, unit) in [
            (tr("Width", "印章宽度"), &mut seal.width, 10..=80, " mm"),
            (tr("Position", "垂直位置"), &mut seal.position, 0..=100, "%"),
            (
                tr("Inset", "边缘内缩"),
                &mut seal.inset,
                0..=inset_limit,
                " mm",
            ),
            (tr("Opacity", "不透明度"), &mut seal.opacity, 5..=100, "%"),
        ] {
            if range.start() == range.end() {
                *amount = *range.start();
                ui.add_enabled_ui(false, |ui| {
                    parameter(ui, &palette, label, amount, 0..=1, unit)
                });
            } else {
                parameter(ui, &palette, label, amount, range, unit);
            }
        }
        parameter(
            ui,
            &palette,
            tr("Rotate", "印章旋转"),
            &mut seal.rotation,
            -180..=180,
            "°",
        );
        ui.spacing_mut().item_spacing.y = row_gap;
        ui.add_space(2.);
        panel_section(ui, tr("Page range", "盖章范围"));
        let scope = self.scope;
        workspace::segments(
            ui,
            &mut self.scope,
            &[
                (Scope::All, tr("All pages", "全部页面")),
                (Scope::Custom, tr("Page range", "指定页码")),
            ],
            egui::vec2(ui.available_width(), 28.),
        );
        let field = (self.scope == Scope::Custom).then(|| {
            workspace::form_input(
                ui,
                &mut self.range,
                tr("e.g. 1-5, 8", "例如 1-5, 8"),
                false,
                workspace::ERROR_INSET,
            )
        });
        ui.horizontal(|ui| {
            ui.set_min_height(24.);
            if workspace::form_checkbox(ui, &mut seal.grouped, tr("Group pages", "分组盖章"))
                .changed()
            {
                seal.stagger = seal.grouped && layout.arrangement == Arrangement::Diagonal;
                if !seal.grouped && layout.layers.len() == 1 {
                    layout.arrangement = Arrangement::Free;
                }
            }
            if seal.grouped {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = 5.;
                    ui.add_sized(
                        [60., 24.],
                        egui::DragValue::new(&mut seal.group)
                            .range(2..=100)
                            .suffix(tr(" pages", " 页")),
                    );
                    ui.label(tr("Per group", "每组"));
                });
            }
        });
        if seal.grouped {
            workspace::form_checkbox(ui, &mut seal.stagger, tr("Stagger groups", "各组错位盖章"));
        }
        ui.colored_label(
            palette.secondary_label,
            tr(
                "Image only, not a digital signature.",
                "图片盖章不具备数字签名验证功能。",
            ),
        );
        if !seal.grouped && layout.layers.len() == 1 {
            layout.arrangement = Arrangement::Free;
        }
        layout.update(seal);
        let pages = self.pages(current, count).and_then(|pages| {
            if pages.len() < 2 {
                return Err(tr("Select at least two pages.", "请至少选择两页。").into());
            }
            let n = seal
                .part(0, pages.len())
                .1
                .max(seal.part(pages.len() - 1, pages.len()).1);
            let layout = self.seal.as_mut().unwrap();
            layout.stack_height = pages
                .iter()
                .filter_map(|&i| page_sizes.get(i as usize))
                .map(|s| s.y)
                .fold(0., f32::max);
            layout.stack_pages = pages.len();
            layout.constrain_spread();
            for layer in &mut layout.layers {
                layer.drag_limit_mm = None;
                let Some(picture) = &layer.picture else {
                    continue;
                };
                let Ink::Image(img) = &picture.stamp.ink else {
                    continue;
                };
                let seal = layer.seal;
                for (index, &page) in pages.iter().enumerate() {
                    let seal = seal.on_page(index, pages.len());
                    let (_, parts) = seal.part(index, pages.len());
                    let size = seal.dimensions(img, parts);
                    let Some(&bounds) = page_sizes.get(page as usize) else {
                        continue;
                    };
                    // The narrowest page or widest slice limits the whole drag.
                    let available =
                        bounds.x - size.x - Seal { inset: 0, ..seal }.margin(bounds.y - size.y);
                    let limit = (available / POINTS_PER_MM).floor() as u8;
                    layer.drag_limit_mm =
                        Some(layer.drag_limit_mm.unwrap_or(MAX_SPREAD_MM).min(limit));
                    if !seal.fits(size, bounds) {
                        return Err(if chinese_ui() {
                            format!("印章超出第 {} 页，请减小宽度或内缩距离。", page + 1)
                        } else {
                            format!("Seal exceeds page {}. Reduce width or inset.", page + 1)
                        });
                    }
                }
                if n > seal.extent(img).width() as usize {
                    return Err(tr("Use smaller groups.", "图片宽度不足，请减少每组页数。").into());
                }
            }
            if layout
                .layers
                .iter()
                .any(|l| l.seal.width as f32 / (n as f32) < 1.)
            {
                ui.colored_label(
                    palette.accent,
                    tr(
                        "Slices under 1 mm. Use smaller groups.",
                        "每片不足 1 mm，建议减少每组页数。",
                    ),
                );
            }
            Ok(pages)
        });
        if let (Some(field), Err(reason)) = (&field, &pages) {
            workspace::field_error(ui, field, reason)
        }
        if scope != self.scope || field.is_some_and(|r| r.changed()) {
            if let Ok(pages) = &pages {
                self.page = pages[0];
            }
        }
        (pages, self.picture_error.clone())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preview_snaps_to_edges_and_clamps_to_paper() {
        let mut seal = Seal::default();
        let rect = Rect::from_min_size(egui::pos2(20., 30.), egui::vec2(300., 400.));
        for (x, y, right, pos) in [
            (50., 0., false, 0),
            (310., 150., true, 25),
            (80., 500., false, 100),
        ] {
            seal.place(egui::pos2(x, y), rect, 80.);
            assert_eq!((seal.right, seal.position), (right, pos));
            let center = rect.center() + seal.center(egui::vec2(10., 80.), rect.size());
            assert_eq!(center.y, y.clamp(70., 390.));
            assert_eq!(center.x, if right { 315. } else { 25. });
        }
    }

    #[test]
    fn diagonal_groups_keep_each_seam_aligned_and_reverse_direction() {
        for right in [true, false] {
            for tilt in [-8, 8] {
                let seal = Seal {
                    right,
                    tilt,
                    group: 20,
                    grouped: true,
                    stagger: true,
                    ..Default::default()
                };
                let centers: Vec<_> = (0..60)
                    .map(|i| {
                        seal.on_page(i, 60)
                            .center(egui::vec2(6., 110.), egui::vec2(595., 842.))
                    })
                    .collect();
                for chunk in centers.chunks(20) {
                    assert!(chunk.iter().all(|p| *p == chunk[0]));
                }
                let delta = centers[40] - centers[0];
                assert!(delta.y > 0.);
                assert!((delta.x / delta.y - f32::from(tilt).to_radians().tan()).abs() < 1e-5);
            }
        }
        let seal = Seal {
            group: 5,
            grouped: true,
            stagger: true,
            ..Default::default()
        };
        assert_eq!(seal.on_page(8, 11).band, (1, 3));
        assert_eq!(seal.on_page(9, 11).band, (2, 3));
    }

    #[test]
    fn rotated_slices_reassemble_in_order() {
        let img = RgbaImage::from_fn(6, 4, |x, y| Rgba([x as u8 * 30, y as u8 * 30, 10, 255]));
        let mut layer = Layer {
            picture: Some(Picture {
                filename: String::new(),
                stamp: Stamp::from_image(DynamicImage::ImageRgba8(img.clone()), 40, 100),
                thumbnail: None,
            }),
            ..Default::default()
        };
        layer.seal.rotation = 90;
        layer.seal.rotated = layer.rotated_bounds(90, true);
        let expected = image::imageops::rotate90(&img);
        let mut x = 0;
        for i in 0..3 {
            let part = layer
                .seal
                .slice(&layer.picture.as_ref().unwrap().stamp, i, 3)
                .unwrap();
            let Ink::Image(slice) = part.ink else {
                panic!()
            };
            for (dx, y, pixel) in slice.enumerate_pixels() {
                assert_eq!(pixel, expected.get_pixel(x + dx, y));
            }
            x += slice.width();
        }
        assert_eq!(x, expected.width());
    }

    #[test]
    fn groups_cover_selected_pages_without_singletons() {
        for group in 2..=20 {
            let seal = Seal {
                grouped: true,
                group,
                ..Default::default()
            };
            for n in 2..100 {
                let mut start = 0;
                while start < n {
                    let (part, count) = seal.part(start, n);
                    assert_eq!(part, 0);
                    assert!(count >= 2 && start + count <= n);
                    for i in 0..count {
                        assert_eq!(seal.part(start + i, n), (i, count));
                    }
                    start += count;
                }
            }
        }
    }

    #[test]
    fn white_jpeg_matte_is_removed_without_fading_red_ink() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("sample.jpg");
        let img = image::RgbImage::from_fn(100, 100, |_, y| {
            if y < 50 {
                image::Rgb([252, 251, 250])
            } else {
                image::Rgb([196, 14, 12])
            }
        });
        img.save(&path).unwrap();
        let mut form = Form::seal();
        form.load_picture(&path);
        let piece = form
            .seal
            .as_ref()
            .unwrap()
            .current()
            .seal
            .slice(form.active_stamp().unwrap(), 0, 2)
            .unwrap();
        let Ink::Image(pixels) = piece.ink else {
            panic!()
        };
        assert_eq!(pixels.get_pixel(12, 5)[3], 0);
        assert_eq!(pixels.get_pixel(12, 92)[3], 255);
        assert_eq!(piece.opacity, 100);
    }

    #[test]
    fn slices_preserve_alpha_and_optional_white_background() {
        let mut image = RgbaImage::new(5, 1);
        for (p, a) in image.pixels_mut().zip([0, 128, 255, 255, 255]) {
            *p = Rgba([190, 12, 20, a])
        }
        image.put_pixel(4, 0, Rgba([255; 4]));
        let stamp = Stamp::from_image(DynamicImage::ImageRgba8(image), 30, 100);
        for clear_white in [true, false] {
            let seal = Seal {
                clear_white,
                ..Default::default()
            };
            let mut alpha = vec![];
            for i in 0..2 {
                let piece = seal.slice(&stamp, i, 2).unwrap();
                let Ink::Image(img) = piece.ink else { panic!() };
                alpha.extend(img.pixels().map(|p| p[3]));
            }
            assert_eq!(alpha, [0, 128, 255, 255, if clear_white { 0 } else { 255 }]);
        }
    }

    #[test]
    #[ignore = "requires PDFium 7350"]
    fn three_seals_follow_group_edges_and_export_the_same_in_manual_and_auto() {
        let engine = pdf::test_engine();
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("eight.pdf");
        let mut fixture = engine.create_new_pdf().unwrap();
        for _ in 0..8 {
            fixture
                .pages_mut()
                .create_page_at_end(PdfPagePaperSize::a4())
                .unwrap();
        }
        fixture.save_to_file(&path).unwrap();
        let input = pdf::Document::open(engine, &path, None).unwrap();
        let sizes = input.reader_page_sizes();
        let pages = [0, 1, 2, 3, 4, 5, 6, 7];
        let mut form = Form::seal();
        for (i, rgb) in [[240, 10, 30], [20, 180, 25], [30, 45, 220]]
            .into_iter()
            .enumerate()
        {
            let file = dir.path().join(format!("{i}.png"));
            RgbaImage::from_pixel(128, 128, Rgba([rgb[0], rgb[1], rgb[2], 255]))
                .save(&file)
                .unwrap();
            form.accept_dropped_picture(&[file]);
            let layout = form.seal.as_mut().unwrap();
            layout.update(Seal {
                width: [28, 39, 23][i],
                position: [20, 50, 80][i],
                inset: [43, 34, 37][i],
                opacity: [100, 75, 55][i],
                rotation: [0, 90, -90][i],
                ..Default::default()
            });
        }
        let layout = form.seal.as_mut().unwrap();
        assert_eq!(layout.layers.len(), 3);
        layout.stack_height = sizes[0].y;
        layout.stack_pages = 8;
        let auto = layout.spread() / POINTS_PER_MM;
        assert!((auto - (34. + 39.)).abs() < 0.01, "{auto}");
        for right in [false, true] {
            let layout = form.seal.as_mut().unwrap();
            layout.arrangement = Arrangement::Diagonal;
            layout.reverse = right;
            layout.update(Seal {
                right,
                grouped: true,
                group: 4,
                stagger: true,
                ..layout.current().seal
            });
            for start in [0, 4] {
                for layer in &mut layout.layers {
                    layer.seal = layer.seal.on_page(start, 8);
                }
                let spread = layout.spread();
                for layer in &layout.layers {
                    let picture = layer.picture.as_ref().unwrap();
                    let piece = layer.seal.slice(&picture.stamp, start, 8).unwrap();
                    let center = layer.seal.center(piece.size, sizes[0]);
                    let reach = sizes[0].x * 0.5 - center.x.abs() + 3.5 * piece.size.x;
                    assert!(spread + 0.01 >= reach);
                }
            }
            let mut reference = Vec::new();
            for manual in [None, Some(145)] {
                form.seal.as_mut().unwrap().manual_spread_mm = manual;
                let output = dir.path().join(format!("{right}-{}.pdf", manual.is_some()));
                let (staged, _) = input.edited(engine, None, 0, form.edit(&pages)).unwrap();
                staged.save_edited_copy(&path, &output).unwrap();
                let saved = pdf::Document::open(engine, &output, None).unwrap();
                for (index, &page) in pages.iter().enumerate() {
                    let actual = saved.render_watermark_preview(page).unwrap();
                    if manual.is_some() {
                        assert_eq!(actual, reference[index]);
                        continue;
                    }
                    let base = input.render_watermark_preview(page).unwrap();
                    for layer in &form.seal.as_ref().unwrap().layers {
                        let slice = layer
                            .seal
                            .slice(&layer.picture.as_ref().unwrap().stamp, index, 8)
                            .unwrap();
                        let ([x, y], patch) = slice.composite(&base, sizes[index], 0, false);
                        let (dx, dy) = (patch.width() / 2, patch.height() / 2);
                        let pixel = actual.get_pixel(x + dx, y + dy);
                        assert_ne!(pixel, base.get_pixel(x + dx, y + dy));
                        assert!(pixel
                            .0
                            .iter()
                            .zip(patch.get_pixel(dx, dy).0)
                            .all(|(a, b)| a.abs_diff(b) < 8));
                    }
                    reference.push(actual);
                }
            }
            form.seal.as_mut().unwrap().manual_spread_mm = None;
        }
    }

    #[test]
    #[ignore = "requires PDFium 7350"]
    fn saved_seal_matches_preview_on_colored_rotated_pages() {
        let engine = pdf::test_engine();
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("input.pdf");
        let output = dir.path().join("copy.pdf");
        let mut fixture = engine.create_new_pdf().unwrap();
        for i in 0..3 {
            let font = fixture.fonts_mut().helvetica();
            let mut page = fixture
                .pages_mut()
                .create_page_at_end(PdfPagePaperSize::a4())
                .unwrap();
            let bounds = page.page_size();
            page.objects_mut()
                .create_path_object_rect(bounds, None, None, Some(PdfColor::new(70, 125, 155, 255)))
                .unwrap();
            page.objects_mut()
                .create_text_object(
                    PdfPoints::new(30.),
                    PdfPoints::new(320.),
                    "Sample text",
                    font,
                    PdfPoints::new(20.),
                )
                .unwrap();
            if i == 2 {
                page.set_rotation(PdfPageRenderRotation::Degrees90);
            }
        }
        fixture.save_to_file(&path).unwrap();
        let source = std::fs::read(&path).unwrap();
        let input = pdf::Document::open(engine, &path, None).unwrap();
        let mut form = Form::seal();
        let img = RgbaImage::from_fn(160, 160, |x, y| {
            if (x < 80 && (20..50).contains(&y)) || (x >= 80 && (105..145).contains(&y)) {
                Rgba([238, 25, 15, 255])
            } else {
                Rgba([255; 4])
            }
        });
        let picture = dir.path().join("test.png");
        img.save(&picture).unwrap();
        form.load_picture(&picture);
        let sizes = input.reader_page_sizes();
        let ctx = Context::default();
        crate::localization::install_fonts(&ctx);
        workspace::install_styles(&ctx);
        for (theme, width, height) in [
            (egui::Theme::Dark, 430., 360.),
            (egui::Theme::Light, 795., 562.),
        ] {
            ctx.set_theme(theme);
            let screen = Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(width, height));
            let mut draw = || {
                ctx.run(
                    egui::RawInput {
                        screen_rect: Some(screen),
                        max_texture_side: Some(4096),
                        ..Default::default()
                    },
                    |ctx| {
                        egui::CentralPanel::default().show(ctx, |ui| {
                            form.show(ui, &input, 0, &sizes);
                        });
                    },
                )
            };
            draw();
            let frame = draw();
            let text = |label: &str| {
                frame
                    .shapes
                    .iter()
                    .find_map(|s| match &s.shape {
                        egui::Shape::Text(t) if t.galley.text() == label => {
                            Some(t.visual_bounding_rect())
                        }
                        _ => None,
                    })
                    .unwrap_or_else(|| panic!("missing {label}"))
            };
            let label = text(tr("Width", "印章宽度"));
            let value = text("40 mm");
            let track = frame
                .shapes
                .iter()
                .find_map(|s| match &s.shape {
                    egui::Shape::Rect(r)
                        if (r.rect.height() - 4.).abs() < 0.2
                            && (r.rect.center().y - label.center().y).abs() < 4.
                            && r.rect.width() > 60. =>
                    {
                        Some(r.rect)
                    }
                    _ => None,
                })
                .expect("seal width slider");
            assert!(label.right() < track.left() && track.right() < value.left());
            assert!(screen.contains_rect(text(workspace::Tool::Seal.export_action())));
        }
        // Only the surrounding surface is rounded. The page image extends
        // to all four corners, including the edge where slices are painted.
        for theme in [egui::Theme::Light, egui::Theme::Dark] {
            ctx.set_theme(theme);
            for mut tool in [Form::default(), Form::seal()] {
                tool.opening = false;
                let output = ctx.run(
                    egui::RawInput {
                        screen_rect: Some(Rect::from_min_size(
                            egui::Pos2::ZERO,
                            egui::vec2(520., 620.),
                        )),
                        max_texture_side: Some(4096),
                        ..Default::default()
                    },
                    |ctx| {
                        egui::CentralPanel::default()
                            .show(ctx, |ui| tool.preview(ui, &input, &[0, 1, 2], 480., 570.));
                    },
                );
                let fill = if theme == egui::Theme::Dark {
                    workspace::Palette::new(&ctx).reader
                } else {
                    Color32::from_rgb(235, 237, 240)
                };
                assert!(output.shapes.iter().any(|s|matches!(&s.shape,egui::Shape::Rect(r) if r.fill==fill && r.rect.height()>=570. && r.corner_radius==egui::CornerRadius::same(10))));
                let id = tool.preview.as_ref().unwrap().texture.id();
                assert!(output.shapes.iter().any(|s|matches!(&s.shape,egui::Shape::Mesh(m) if m.texture_id==id && m.vertices.len()==4 && m.vertices.iter().all(|v|s.clip_rect.contains(v.pos)))));
            }
        }
        let pages = [0, 2];
        let (staged, _) = input.edited(engine, None, 0, form.edit(&pages)).unwrap();
        staged.save_edited_copy(&path, &output).unwrap();
        let saved = pdf::Document::open(engine, &output, None).unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), source);
        assert_eq!(
            saved.render_watermark_preview(1).unwrap(),
            input.render_watermark_preview(1).unwrap()
        );
        for (i, page) in pages.into_iter().enumerate() {
            assert!(saved.page_text(page).unwrap().contains("Sample text"));
            let (w, h) = input.page_size(page).unwrap();
            let base = input.render_watermark_preview(page).unwrap();
            let slice = form
                .seal
                .as_ref()
                .unwrap()
                .current()
                .seal
                .slice(form.active_stamp().unwrap(), i, 2)
                .unwrap();
            let ([x, y], patch) = slice.composite(&base, egui::vec2(w as f32, h as f32), 0, false);
            let actual = saved.render_watermark_preview(page).unwrap();
            assert_eq!(x + patch.width(), actual.width());
            for row in [10, 35, 80, 120, 152] {
                let dx = patch.width() / 2;
                let dy = patch.height() * row / 160;
                let expected = patch.get_pixel(dx, dy);
                let pixel = actual.get_pixel(x + dx, y + dy);
                assert!(
                    expected
                        .0
                        .iter()
                        .zip(pixel.0)
                        .all(|(a, b)| a.abs_diff(b) < 8),
                    "{i} {row} {expected:?} {pixel:?}"
                );
            }
        }
        // Reopen a second export and check two independently placed images,
        // including the rotated page and a gap in the selected page range.
        let second = dir.path().join("blue.png");
        RgbaImage::from_pixel(96, 96, Rgba([15, 30, 245, 255]))
            .save(&second)
            .unwrap();
        form.accept_dropped_picture(&[second]);
        let layout = form.seal.as_mut().unwrap();
        assert_eq!(layout.layers.len(), 2);
        layout.layers[0].seal.position = 12;
        layout.layers[1].seal.position = 78;
        layout.layers[1].seal.width = 27;
        layout.layers[1].seal.opacity = 66;
        layout.arrangement = Arrangement::Diagonal;
        layout.update(Seal {
            rotation: 23,
            ..layout.current().seal
        });
        assert_eq!(layout.layers[0].seal.rotation, 0);
        assert!(layout.layers[1].seal.rotated.is_some());
        // Exercise the actual slider and canvas in one egui pass. The texture
        // coordinates must change before mouse-up in both preview modes.
        for stacked in [true, false] {
            form.seal.as_mut().unwrap().stacked = stacked;
            let mut frame = |events| {
                ctx.run(
                    egui::RawInput {
                        events,
                        screen_rect: Some(Rect::from_min_size(
                            egui::Pos2::ZERO,
                            egui::vec2(920., 920.),
                        )),
                        max_texture_side: Some(4096),
                        ..Default::default()
                    },
                    |ctx| {
                        egui::CentralPanel::default().show(ctx, |ui| {
                            form.show(ui, &input, 0, &sizes);
                        });
                    },
                )
            };
            frame(vec![]);
            let before = frame(vec![]);
            let row_center = |label: &str| {
                before
                    .shapes
                    .iter()
                    .find_map(|s| match &s.shape {
                        egui::Shape::Text(t) if t.galley.text() == label => {
                            Some(t.pos.y + t.galley.size().y * 0.5)
                        }
                        _ => None,
                    })
                    .unwrap_or_else(|| panic!("missing {label}"))
            };
            let rows = [
                tr("Tilt", "排列倾角"),
                tr("Width", "印章宽度"),
                tr("Position", "垂直位置"),
                tr("Inset", "边缘内缩"),
                tr("Opacity", "不透明度"),
                tr("Rotate", "印章旋转"),
            ]
            .map(row_center);
            for pair in rows.windows(2) {
                assert!((pair[1] - pair[0] - 30.).abs() <= 1., "{rows:?}");
            }
            let y = *rows.last().unwrap();
            let track = before
                .shapes
                .iter()
                .find_map(|s| match &s.shape {
                    egui::Shape::Rect(r)
                        if r.rect.height() == 4.
                            && r.rect.width() > 90.
                            && (r.rect.center().y - y).abs() < 4. =>
                    {
                        Some(r.rect)
                    }
                    _ => None,
                })
                .unwrap();
            let mesh = |output: &egui::FullOutput| {
                output
                    .shapes
                    .iter()
                    .find_map(|s| match &s.shape {
                        egui::Shape::Mesh(mesh)
                            if mesh.vertices.len() == 4
                                && mesh.vertices[0].pos.x > 320.
                                && (mesh.vertices[0].pos.y - mesh.vertices[1].pos.y).abs()
                                    > 0.1 =>
                        {
                            Some(mesh.vertices[0].pos)
                        }
                        _ => None,
                    })
                    .unwrap()
            };
            let press = track.center() + egui::vec2(15., 0.);
            let end = track.center() - egui::vec2(11., 0.);
            let button = |pos, pressed| egui::Event::PointerButton {
                pos,
                pressed,
                button: egui::PointerButton::Primary,
                modifiers: Default::default(),
            };
            let down = frame(vec![egui::Event::PointerMoved(press), button(press, true)]);
            let moving = frame(vec![egui::Event::PointerMoved(end)]);
            assert_ne!(mesh(&down), mesh(&moving));
            frame(vec![button(end, false)]);
            let free = before
                .shapes
                .iter()
                .find_map(|s| match &s.shape {
                    egui::Shape::Text(t) if t.galley.text() == tr("Free", "自由") => {
                        Some(t.visual_bounding_rect().center())
                    }
                    _ => None,
                })
                .unwrap();
            frame(vec![egui::Event::PointerMoved(free), button(free, true)]);
            frame(vec![button(free, false)]);
            let free_frame = frame(vec![]);
            let origin = mesh(&free_frame);
            let grab = free_frame
                .shapes
                .iter()
                .find_map(|s| match &s.shape {
                    egui::Shape::Mesh(m) if m.vertices.first().is_some_and(|v| v.pos == origin) => {
                        Some(s.clip_rect.center())
                    }
                    _ => None,
                })
                .unwrap();
            let target = grab - egui::vec2(20., 35.);
            frame(vec![egui::Event::PointerMoved(grab), button(grab, true)]);
            let moved = mesh(&frame(vec![egui::Event::PointerMoved(target)]));
            assert!(
                moved.x < origin.x - 15. && moved.y < origin.y - 25.,
                "{stacked}: {origin:?} -> {moved:?}"
            );
            frame(vec![button(target, false)]);
            assert_eq!(mesh(&frame(vec![])), moved);
            let layout = form.seal.as_mut().unwrap();
            assert!(layout.arrangement == Arrangement::Free);
            assert!(layout.current().seal.rotation < 0);
            assert!(layout.current().seal.inset > 0);
            assert_eq!(layout.layers[0].seal.position, 12);
            layout.arrangement = Arrangement::Diagonal;
            layout.update(Seal {
                inset: 0,
                position: 78,
                rotation: 23,
                ..layout.current().seal
            });
        }
        let multi = dir.path().join("multi.pdf");
        let (staged, _) = input.edited(engine, None, 0, form.edit(&pages)).unwrap();
        staged.save_edited_copy(&path, &multi).unwrap();
        let saved = pdf::Document::open(engine, &multi, None).unwrap();
        assert_eq!(
            saved.render_watermark_preview(1).unwrap(),
            input.render_watermark_preview(1).unwrap()
        );
        for (i, page) in pages.into_iter().enumerate() {
            let actual = saved.render_watermark_preview(page).unwrap();
            let base = input.render_watermark_preview(page).unwrap();
            for (j, layer) in form.seal.as_ref().unwrap().layers.iter().enumerate() {
                let slice = layer
                    .seal
                    .slice(&layer.picture.as_ref().unwrap().stamp, i, 2)
                    .unwrap();
                let ([x, y], patch) = slice.composite(&base, sizes[page as usize], 0, false);
                let dx = patch.width() / 2;
                let dy = patch.height()
                    * if j == 1 {
                        80
                    } else if i == 0 {
                        35
                    } else {
                        120
                    }
                    / 160;
                let pixel = actual.get_pixel(x + dx, y + dy);
                assert_ne!(pixel, base.get_pixel(x + dx, y + dy));
                assert!(
                    patch
                        .get_pixel(dx, dy)
                        .0
                        .iter()
                        .zip(pixel.0)
                        .all(|(a, b)| a.abs_diff(b) < 8),
                    "{i} {j} {pixel:?}"
                );
            }
        }
        assert_eq!(std::fs::read(&path).unwrap(), source);
    }
}
