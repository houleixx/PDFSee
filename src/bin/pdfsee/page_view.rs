use eframe::egui::{self, pos2, vec2, Color32, Pos2, Rect, Vec2};

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Orientation {
    #[default]
    Original,
    Right,
    UpsideDown,
    Left,
}

pub(super) struct PageStack {
    offsets: Vec<f32>,
    sizes: Vec<Vec2>,
    pub size: Vec2,
}

impl PageStack {
    const GAP: f32 = 12.0;

    pub fn new(
        pages: &[Vec2],
        viewport: Vec2,
        zoom: super::zoom::Zoom,
        orientation: Orientation,
    ) -> Self {
        let mut offsets = Vec::with_capacity(pages.len());
        let mut sizes = Vec::with_capacity(pages.len());
        let mut size = Vec2::ZERO;
        for &page in pages {
            let page = zoom.size(viewport, orientation.displayed_size(page));
            offsets.push(size.y);
            sizes.push(page);
            size.x = size.x.max(page.x);
            size.y += page.y + Self::GAP;
        }
        size.y = (size.y - Self::GAP).max(0.0);
        Self {
            offsets,
            sizes,
            size,
        }
    }

    pub fn rect(&self, page: usize, width: f32) -> Rect {
        let size = self.sizes[page];
        Rect::from_min_size(pos2((width - size.x) / 2.0, self.offsets[page]), size)
    }

    pub fn visible(&self, top: f32, bottom: f32) -> std::ops::Range<usize> {
        let first = self
            .offsets
            .partition_point(|offset| *offset <= top)
            .saturating_sub(1);
        let first = if first < self.sizes.len() && self.offsets[first] + self.sizes[first].y < top {
            first + 1
        } else {
            first
        };
        first
            ..self
                .offsets
                .partition_point(|offset| *offset <= bottom)
                .max(first)
    }

    pub fn anchor(&self, offset: f32) -> (usize, f32) {
        let page = self
            .offsets
            .partition_point(|top| *top <= offset)
            .saturating_sub(1);
        (
            page,
            ((offset - self.offsets[page]) / self.sizes[page].y).clamp(0.0, 1.0),
        )
    }

    pub fn most_visible(
        &self,
        visible: std::ops::Range<usize>,
        top: f32,
        bottom: f32,
    ) -> Option<usize> {
        let visible_height = |page: usize| {
            let start = self.offsets[page];
            (start + self.sizes[page].y).min(bottom) - start.max(top)
        };
        visible.max_by(|&a, &b| visible_height(a).total_cmp(&visible_height(b)))
    }

    pub fn offset(&self, page: usize, fraction: f32) -> f32 {
        self.offsets[page] + self.sizes[page].y * fraction
    }
}

impl Orientation {
    pub fn clockwise(self) -> Self {
        match self {
            Self::Original => Self::Right,
            Self::Right => Self::UpsideDown,
            Self::UpsideDown => Self::Left,
            Self::Left => Self::Original,
        }
    }

    pub fn displayed_size(self, size: Vec2) -> Vec2 {
        match self {
            Self::Original | Self::UpsideDown => size,
            Self::Right | Self::Left => vec2(size.y, size.x),
        }
    }

    fn project(self, unit: Vec2) -> Vec2 {
        match self {
            Self::Original => unit,
            Self::Right => vec2(1.0 - unit.y, unit.x),
            Self::UpsideDown => Vec2::splat(1.0) - unit,
            Self::Left => vec2(unit.y, 1.0 - unit.x),
        }
    }

    fn inverse(self) -> Self {
        match self {
            Self::Right => Self::Left,
            Self::Left => Self::Right,
            other => other,
        }
    }

    pub fn paint(self, painter: &egui::Painter, rect: Rect, texture: egui::TextureId) {
        let mut mesh = egui::Mesh::with_texture(texture);
        for (x, y) in [(0.0, 0.0), (1.0, 0.0), (1.0, 1.0), (0.0, 1.0)] {
            mesh.vertices.push(egui::epaint::Vertex {
                pos: rect.min + self.project(vec2(x, y)) * rect.size(),
                uv: pos2(x, y),
                color: Color32::WHITE,
            });
        }
        mesh.indices.extend([0, 1, 2, 0, 2, 3]);
        painter.add(egui::Shape::mesh(mesh));
    }
}

#[derive(Clone, Copy, Debug)]
pub struct PageView {
    pub rect: Rect,
    pixels: Vec2,
    orientation: Orientation,
}

impl PageView {
    pub fn new(rect: Rect, pixels: Vec2, orientation: Orientation) -> Self {
        Self {
            rect,
            pixels,
            orientation,
        }
    }

    pub fn pixel_at(self, point: Pos2) -> (i32, i32) {
        let unit = (point.clamp(self.rect.min, self.rect.max) - self.rect.min) / self.rect.size();
        let pixel = self.orientation.inverse().project(unit) * self.pixels;
        (pixel.x as i32, pixel.y as i32)
    }

    pub fn pixel_height(self) -> i32 {
        self.pixels.y as i32
    }

    pub fn position_of(self, (x, y): (i32, i32)) -> Pos2 {
        let unit = vec2(x as f32, y as f32) / self.pixels;
        self.rect.min + self.orientation.project(unit) * self.rect.size()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn continuous_pages_find_the_visible_range_with_mixed_page_sizes() {
        let pages = [vec2(400.0, 600.0), vec2(600.0, 400.0), vec2(450.0, 450.0)];
        let stack = PageStack::new(
            &pages,
            vec2(640.0, 480.0),
            super::super::zoom::Zoom::Fixed(0.75),
            Orientation::Original,
        );
        assert_eq!(stack.offset(1, 0.0), 612.0);
        assert_eq!(stack.visible(595.0, 680.0), 0..2);
        assert_eq!(stack.visible(602.0, 611.0), 1..1);
        assert_eq!(stack.most_visible(0..2, 595.0, 680.0), Some(1));
        let (page, fraction) = stack.anchor(812.0);
        assert_eq!(page, 1);
        assert!((fraction - 0.5).abs() < 0.001);
        let rotated = PageStack::new(
            &pages,
            vec2(640.0, 480.0),
            super::super::zoom::Zoom::Fixed(0.75),
            Orientation::Right,
        );
        assert!((rotated.offset(page, fraction) - 712.0).abs() < 0.001);
    }

    #[test]
    fn displayed_corners_and_page_coordinates_agree_at_each_orientation() {
        let pixels = vec2(160.0, 96.0);
        let mut orientation = Orientation::Original;
        for expected_corner in [(0, 0), (0, 96), (160, 96), (160, 0)] {
            let frame =
                Rect::from_min_size(pos2(12.0, 20.0), orientation.displayed_size(pixels) * 2.0);
            let page = PageView::new(frame, pixels, orientation);
            assert_eq!(page.pixel_at(frame.min), expected_corner);
            assert_eq!(page.pixel_at(page.position_of((30, 50))), (30, 50));
            orientation = orientation.clockwise();
        }
        assert_eq!(orientation.displayed_size(pixels), pixels);
    }
}
