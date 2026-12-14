use eframe::egui::{self, pos2, vec2, Color32, Pos2, Rect, Vec2};

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Orientation {
    #[default]
    Original,
    Right,
    UpsideDown,
    Left,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(super) enum PageLayout {
    #[default]
    Single,
    Two,
    Cover,
}

impl PageLayout {
    fn row(self, page: usize, count: usize) -> std::ops::Range<usize> {
        let first = match self {
            Self::Single => return page..page + 1,
            Self::Cover if page == 0 => return 0..1,
            Self::Cover => page - (page - 1) % 2,
            Self::Two => page - page % 2,
        };
        first..(first + 2).min(count)
    }

    // Reserve a matching blank page for an isolated cover or final page.
    pub fn zoom_bounds(
        self,
        pages: &[Vec2],
        page: usize,
        orientation: Orientation,
        mut viewport: Vec2,
    ) -> (Vec2, Vec2) {
        let row = self.row(page, pages.len());
        let left = orientation.displayed_size(pages[row.start]);
        if self == Self::Single {
            return (viewport, left);
        }
        let right = orientation.displayed_size(pages[row.end - 1]);
        viewport.x -= PageStack::GAP;
        (viewport, vec2(left.x + right.x, left.y.max(right.y)))
    }
}

struct PageRow {
    pages: std::ops::Range<usize>,
    top: f32,
    height: f32,
}

pub(super) struct PageStack {
    layout: PageLayout,
    rows: Vec<PageRow>,
    // Horizontal coordinates are relative to the center of the canvas.
    rects: Vec<Rect>,
    pub size: Vec2,
}

impl PageStack {
    const GAP: f32 = 12.0;

    pub fn new(
        pages: &[Vec2],
        viewport: Vec2,
        zoom: super::zoom::Zoom,
        orientation: Orientation,
        layout: PageLayout,
    ) -> Self {
        let mut rows = Vec::new();
        let mut rects = Vec::with_capacity(pages.len());
        let mut size = Vec2::ZERO;
        while rects.len() < pages.len() {
            let first = rects.len();
            let range = layout.row(first, pages.len());
            let (available, bounds) = layout.zoom_bounds(pages, first, orientation, viewport);
            let spread = zoom.size(available, bounds);
            let scale = spread.x / bounds.x;
            let width = spread.x
                + if layout == PageLayout::Single {
                    0.0
                } else {
                    Self::GAP
                };
            let mut x = if first == 0 && layout == PageLayout::Cover {
                Self::GAP / 2.0
            } else {
                -width / 2.0
            };
            for &page in &pages[range.clone()] {
                let displayed = orientation.displayed_size(page) * scale;
                rects.push(Rect::from_min_size(pos2(x, size.y), displayed));
                x += displayed.x + Self::GAP;
            }
            rows.push(PageRow {
                pages: range,
                top: size.y,
                height: spread.y,
            });
            size.x = size.x.max(width);
            size.y += spread.y + Self::GAP;
        }
        size.y = (size.y - Self::GAP).max(0.0);
        Self {
            layout,
            rows,
            rects,
            size,
        }
    }

    pub fn rect(&self, page: usize, width: f32) -> Rect {
        self.rects[page].translate(vec2(width / 2.0, 0.0))
    }

    pub fn visible(&self, top: f32, bottom: f32) -> std::ops::Range<usize> {
        let start = self.rows.partition_point(|row| row.top + row.height < top);
        let end = self.rows.partition_point(|row| row.top <= bottom);
        let boundary = |i: usize| {
            self.rows
                .get(i)
                .map_or(self.rects.len(), |row| row.pages.start)
        };
        boundary(start)..boundary(end)
    }

    pub fn anchor(&self, offset: f32, active: usize) -> (usize, f32) {
        let index = self
            .rows
            .partition_point(|row| row.top <= offset)
            .saturating_sub(1);
        let row = &self.rows[index];
        let page = if row.pages.contains(&active) {
            active
        } else {
            row.pages.start
        };
        (page, ((offset - row.top) / row.height).clamp(0.0, 1.0))
    }

    pub fn most_visible(
        &self,
        visible: std::ops::Range<usize>,
        viewport: Rect,
        active: usize,
    ) -> Option<usize> {
        let width = self.size.x.max(viewport.width());
        let score = |page| {
            let rect = self.rect(page, width);
            let overlap = rect.intersect(viewport);
            if self.layout == PageLayout::Single {
                overlap.height()
            } else {
                overlap.width().max(0.0) * overlap.height().max(0.0)
            }
        };
        let best =
            visible.max_by(|&a, &b| score(a).total_cmp(&score(b)).then_with(|| b.cmp(&a)))?;
        if score(best) <= 0.0 {
            return None;
        }
        // Keep a selected right-hand page active while its spread is in view.
        if self.layout.row(best, self.rects.len()).contains(&active) && score(active) > 0.0 {
            Some(active)
        } else {
            Some(best)
        }
    }

    pub fn offset(&self, page: usize, fraction: f32) -> f32 {
        let range = self.layout.row(page, self.rects.len());
        let height = self.rects[range]
            .iter()
            .map(Rect::height)
            .fold(0.0, f32::max);
        self.rects[page].top() + height * fraction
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
            PageLayout::Single,
        );
        assert_eq!(stack.offset(1, 0.0), 612.0);
        assert_eq!(stack.visible(595.0, 680.0), 0..2);
        assert_eq!(stack.visible(602.0, 611.0), 1..1);
        assert_eq!(
            stack.most_visible(
                0..2,
                Rect::from_min_max(pos2(0., 595.), pos2(640., 680.)),
                0
            ),
            Some(1)
        );
        let (page, fraction) = stack.anchor(812.0, 1);
        assert_eq!(page, 1);
        assert!((fraction - 0.5).abs() < 0.001);
        let rotated = PageStack::new(
            &pages,
            vec2(640.0, 480.0),
            super::super::zoom::Zoom::Fixed(0.75),
            Orientation::Right,
            PageLayout::Single,
        );
        assert!((rotated.offset(page, fraction) - 712.0).abs() < 0.001);
    }

    #[test]
    fn spreads_fit_both_pages_and_keep_the_selected_side() {
        use super::super::zoom::Zoom;
        let viewport = vec2(852., 650.);
        let stack = PageStack::new(
            &[vec2(400., 600.); 5],
            viewport,
            Zoom::FitWidth,
            Orientation::Original,
            PageLayout::Two,
        );
        assert!((stack.size - vec2(812., 1824.)).length() < 0.001);
        assert_eq!(stack.visible(0., 599.), 0..2);
        assert_eq!(stack.visible(601., 611.), 2..2);
        assert_eq!(stack.visible(612., 1300.), 2..5);
        assert_eq!(
            stack.rect(0, 852.).right() + 12.,
            stack.rect(1, 852.).left()
        );
        assert!((stack.rect(4, 852.).width() - 400.).abs() < 0.001);
        let (page, fraction) = stack.anchor(912., 3);
        assert_eq!(page, 3);
        assert!((fraction - 0.5).abs() < 0.001);
        assert!((stack.offset(3, 0.5) - 912.).abs() < 0.001);
        let view = Rect::from_min_size(pos2(0., 612.), viewport);
        assert_eq!(stack.most_visible(2..5, view, 1), Some(2));
        assert_eq!(stack.most_visible(2..5, view, 3), Some(3));
        let right = Rect::from_min_size(pos2(412., 612.), vec2(400., 600.));
        assert_eq!(stack.most_visible(2..4, right, 2), Some(3));
    }

    #[test]
    fn cover_is_on_right_and_rotated_mixed_sizes_share_a_scale() {
        use super::super::zoom::Zoom;
        let pages = [
            vec2(600., 400.),
            vec2(400., 400.),
            vec2(600., 400.),
            vec2(600., 400.),
        ];
        let stack = PageStack::new(
            &pages,
            vec2(852., 605.),
            Zoom::FitPage,
            Orientation::Right,
            PageLayout::Cover,
        );
        assert_eq!(stack.visible(0., 600.), 0..1);
        assert_eq!(stack.visible(1100., 1150.), 1..3);
        assert_eq!(stack.rect(0, 852.).left(), stack.rect(2, 852.).left());
        assert_eq!(stack.rect(1, 852.).left(), stack.rect(3, 852.).left());
        assert!((stack.rect(1, 852.).height() - 400.).abs() < 0.001);
        assert!((stack.rect(2, 852.).height() - 600.).abs() < 0.001);
        assert!((stack.offset(3, 0.) - 1224.).abs() < 0.001);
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
