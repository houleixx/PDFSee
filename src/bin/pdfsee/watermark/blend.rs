// egui composites with source-over. Multiply the seal RGB by the paper under
// each texel first, retaining the original alpha for the final GPU blend.
use super::*;
use egui::{vec2, Pos2, TextureHandle, TextureId};

#[derive(Clone, Copy, PartialEq)]
pub(super) struct Quad {
    pub origin: Pos2,
    pub right: Vec2,
    pub down: Vec2,
}

impl Quad {
    pub fn at(self, u: f32, v: f32) -> Pos2 {
        self.origin + self.right * u + self.down * v
    }
    pub fn rect(rect: Rect) -> Self {
        Self {
            origin: rect.min,
            right: vec2(rect.width(), 0.),
            down: vec2(0., rect.height()),
        }
    }
    fn uv(self, p: Pos2) -> Vec2 {
        let d = p - self.origin;
        vec2(
            d.x * self.down.y - d.y * self.down.x,
            d.y * self.right.x - d.x * self.right.y,
        ) / (self.right.x * self.down.y - self.right.y * self.down.x)
    }
}

#[derive(Clone, Copy, PartialEq)]
struct Key {
    id: TextureId,
    quad: Quad,
    clip: Rect,
    opacity: u8,
}

pub(super) struct Surface<'a> {
    key: Key,
    pixels: &'a RgbaImage,
}

impl<'a> Surface<'a> {
    pub fn paper(texture: &TextureHandle, pixels: &'a RgbaImage, rect: Rect) -> Self {
        Self {
            key: Key {
                id: texture.id(),
                quad: Quad::rect(rect),
                clip: rect,
                opacity: 100,
            },
            pixels,
        }
    }
    fn sample(&self, point: Pos2) -> Option<([u8; 3], u32)> {
        if !self.key.clip.contains(point) {
            return None;
        }
        let uv = self.key.quad.uv(point);
        if uv.min_elem() < 0. || uv.max_elem() >= 1. {
            return None;
        }
        let [r, g, b, a] = self
            .pixels
            .get_pixel_checked(
                (uv.x * self.pixels.width() as f32) as u32,
                (uv.y * self.pixels.height() as f32) as u32,
            )?
            .0;
        Some(([r, g, b], u32::from(a) * u32::from(self.key.opacity) / 100))
    }
}

fn paper_at(layers: &[Surface<'_>], p: Pos2) -> [u8; 3] {
    let mut rgb = [0u32; 3];
    let mut remaining = 255;
    for layer in layers.iter().rev() {
        if let Some((color, alpha)) = layer.sample(p) {
            let coverage = (remaining * alpha + 127) / 255;
            for (sum, c) in rgb.iter_mut().zip(color) {
                *sum += coverage * u32::from(c);
            }
            remaining -= coverage;
            if remaining == 0 {
                break;
            }
        }
    }
    rgb.map(|c| ((c + remaining * 255 + 127) / 255) as u8)
}

#[derive(Clone)]
pub(super) struct Blend {
    quad: Quad,
    clear: bool,
    draft: bool,
    under: Vec<Key>,
    pixels: std::sync::Arc<RgbaImage>,
    pub texture: TextureHandle,
}

impl Blend {
    pub fn surface(&self, clip: Rect, opacity: u8) -> Surface<'_> {
        Surface {
            key: Key {
                id: self.texture.id(),
                quad: self.quad,
                clip,
                opacity,
            },
            pixels: &self.pixels,
        }
    }

    pub fn update<'a>(
        cache: &'a mut Option<Self>,
        ctx: &Context,
        source: &RgbaImage,
        quad: Quad,
        clear: bool,
        under: &[Surface<'_>],
        compact: bool,
    ) -> &'a Self {
        // Bound stacked previews and pointer updates. Single pages refine on release.
        let draft = source.width().max(source.height()) > 192
            && (compact || ctx.input(|i| i.pointer.primary_down()));
        if !cache.as_ref().is_some_and(|b| {
            (!b.draft || draft)
                && b.quad == quad
                && b.clear == clear
                && b.under.iter().copied().eq(under.iter().map(|s| s.key))
        }) {
            let mut pixels = if draft {
                let scale = 192. / source.width().max(source.height()) as f32;
                let w = (source.width() as f32 * scale).round().max(1.) as u32;
                let h = (source.height() as f32 * scale).round().max(1.) as u32;
                RgbaImage::from_fn(w, h, |x, y| {
                    *source.get_pixel(
                        (2 * x + 1) * source.width() / (2 * w),
                        (2 * y + 1) * source.height() / (2 * h),
                    )
                })
            } else {
                source.clone()
            };
            if clear {
                Seal::default().remove_white(&mut pixels);
            }
            let step = quad.right / pixels.width() as f32;
            let line = quad.down / pixels.height() as f32;
            for (y, row) in pixels.rows_mut().enumerate() {
                let start = quad.origin + line * (y as f32 + 0.5) + step * 0.5;
                for (x, pixel) in row.enumerate() {
                    if pixel[3] == 0 {
                        continue;
                    }
                    let paper = paper_at(under, start + step * x as f32);
                    for (c, bg) in pixel.0[..3].iter_mut().zip(paper) {
                        *c = multiply(*c, bg);
                    }
                }
            }
            *cache = Some(Self {
                quad,
                clear,
                draft,
                under: under.iter().map(|s| s.key).collect(),
                texture: preview_texture(ctx, &pixels),
                pixels: pixels.into(),
            });
        }
        cache.as_ref().unwrap()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preview_multiplies_black_colored_and_overlapping_ink() {
        let ctx = Context::default();
        let rect = Rect::from_min_size(Pos2::ZERO, vec2(3., 1.));
        let paper = RgbaImage::from_fn(3, 1, |x, _| match x {
            0 => Rgba([0, 0, 0, 255]),
            1 => Rgba([128, 64, 192, 255]),
            _ => Rgba([255; 4]),
        });
        let texture = preview_texture(&ctx, &paper);
        let source = RgbaImage::from_pixel(3, 1, Rgba([200, 40, 20, 255]));
        let mut layers = vec![Surface::paper(&texture, &paper, rect)];
        let mut cache = None;
        let first = Blend::update(
            &mut cache,
            &ctx,
            &source,
            Quad::rect(rect),
            true,
            &layers,
            false,
        );
        assert_eq!(first.pixels.get_pixel(0, 0).0, [0, 0, 0, 255]);
        assert_eq!(first.pixels.get_pixel(1, 0).0, [100, 10, 15, 255]);
        assert_eq!(first.pixels.get_pixel(2, 0).0, [200, 40, 20, 255]);
        layers.push(first.surface(rect, 100));
        let mut second = None;
        let top = Blend::update(
            &mut second,
            &ctx,
            &source,
            Quad::rect(rect),
            false,
            &layers,
            false,
        );
        assert_eq!(top.pixels.get_pixel(2, 0).0, [157, 6, 2, 255]);
    }
}
