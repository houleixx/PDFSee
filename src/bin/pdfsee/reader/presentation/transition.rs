use super::super::{egui, Orientation};
use egui::{vec2, Rect, TextureHandle, Ui};

const ENTER: f64 = 0.16;
const EXIT: f64 = 0.10;

#[derive(Clone, Copy)]
pub(super) enum Direction {
    Forward,
    Backward,
}

struct Transition {
    started: f64,
    offset: f32,
    outgoing: TextureHandle,
}

#[derive(Default)]
pub(super) struct Slides {
    current: Option<(u16, TextureHandle)>,
    transition: Option<Transition>,
    pending: Option<Direction>,
}

impl Slides {
    // Only the latest turn matters. Keep drawing the current slide until its replacement is ready.
    pub fn turn(&mut self, direction: Direction) {
        self.pending = Some(direction);
    }

    pub fn display(&mut self, page: u16, texture: TextureHandle, now: f64) {
        let direction = self.pending.take();
        if self
            .current
            .as_ref()
            .is_some_and(|(index, _)| *index == page)
        {
            return;
        }
        let previous = self.current.replace((page, texture));
        if let (Some((_, outgoing)), Some(direction)) = (previous, direction) {
            let offset = match direction {
                Direction::Forward => 24.,
                Direction::Backward => -24.,
            };
            self.transition = Some(Transition {
                started: now,
                offset,
                outgoing,
            });
        }
    }

    // Return true once the page has settled so autoplay gives it a full interval.
    pub fn paint(&mut self, ui: &Ui, bounds: Rect, orientation: Orientation, now: f64) -> bool {
        let Some((_, current)) = self.current.as_ref() else {
            return false;
        };
        let draw = |texture: &TextureHandle, dx: f32, opacity: f32| {
            let size = orientation.displayed_size(texture.size_vec2());
            let scale = (bounds.width() / size.x).min(bounds.height() / size.y);
            let rect = Rect::from_center_size(bounds.center() + vec2(dx, 0.), size * scale);
            let mut painter = ui.painter().clone();
            painter.multiply_opacity(opacity);
            orientation.paint(&painter, rect, texture.id());
        };
        if let Some(t) = &self.transition {
            let elapsed = now - t.started;
            if elapsed < ENTER {
                if elapsed < EXIT {
                    let out = ease_out(elapsed / EXIT);
                    draw(&t.outgoing, -t.offset * out, 1. - out);
                }
                let remaining = 1. - ease_out(elapsed / ENTER);
                draw(current, t.offset * remaining, 1. - 0.06 * remaining);
                ui.ctx().request_repaint();
                return false;
            }
            self.transition = None;
        }
        draw(current, 0., 1.);
        true
    }
}

// Match PicSee's Core Animation easeOut (0, 0, 0.58, 1). Invert x to find y.
fn ease_out(progress: f64) -> f32 {
    let (mut lo, mut hi) = (0., 1.);
    for _ in 0..14 {
        let t = (lo + hi) / 2.;
        if t * t * (1.74 - 0.74 * t) < progress {
            lo = t;
        } else {
            hi = t;
        }
    }
    (lo * lo * (3. - 2. * lo)) as f32
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::{Color32, Context};

    fn texture(ctx: &Context) -> TextureHandle {
        ctx.load_texture(
            "slide",
            egui::ColorImage::new([16, 9], Color32::WHITE),
            Default::default(),
        )
    }

    // Inspect the actual positions and alpha sent to egui, without wall-clock sleeps.
    fn frame(ctx: &Context, slides: &mut Slides, now: f64) -> Vec<(f32, u8)> {
        let bounds = Rect::from_min_size(egui::Pos2::ZERO, vec2(960., 540.));
        let output = ctx.run(
            egui::RawInput {
                screen_rect: Some(bounds),
                ..Default::default()
            },
            |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    slides.paint(ui, bounds, Orientation::Original, now);
                });
            },
        );
        output
            .shapes
            .iter()
            .filter_map(|shape| match &shape.shape {
                egui::Shape::Mesh(mesh) => {
                    Some((mesh.vertices[0].pos.x, mesh.vertices[0].color.a()))
                }
                _ => None,
            })
            .collect()
    }

    #[test]
    fn starts_when_ready_and_moves_pages_in_opposite_directions() {
        let ctx = Context::default();
        let mut slides = Slides::default();
        slides.display(0, texture(&ctx), 0.);
        slides.turn(Direction::Forward);
        assert_eq!(frame(&ctx, &mut slides, 1.5), [(0., 255)]);
        slides.display(1, texture(&ctx), 2.);
        let start = frame(&ctx, &mut slides, 2.);
        assert_eq!(start[0], (0., 255));
        assert_eq!(start[1].0, 24.);
        let mid = frame(&ctx, &mut slides, 2.05);
        assert!(mid[0].0 < 0. && mid[0].1 < 255);
        assert!((0.0..24.).contains(&mid[1].0) && mid[1].1 > start[1].1);
        assert_eq!(frame(&ctx, &mut slides, 2.11).len(), 1);
        assert_eq!(frame(&ctx, &mut slides, 2.17), [(0., 255)]);
        assert!(slides.transition.is_none());
        slides.turn(Direction::Backward);
        slides.display(0, texture(&ctx), 3.);
        assert_eq!(frame(&ctx, &mut slides, 3.)[1].0, -24.);
    }

    #[test]
    fn rapid_reversals_animate_the_latest_page_without_queuing() {
        let ctx = Context::default();
        let mut slides = Slides::default();
        slides.display(0, texture(&ctx), 0.);
        slides.turn(Direction::Forward);
        slides.display(1, texture(&ctx), 1.);
        slides.turn(Direction::Backward);
        slides.display(0, texture(&ctx), 1.05);
        let layers = frame(&ctx, &mut slides, 1.05);
        assert_eq!(layers.len(), 2);
        assert_eq!(layers[1].0, -24.);
        slides.turn(Direction::Forward);
        slides.display(1, texture(&ctx), 1.10);
        assert_eq!(frame(&ctx, &mut slides, 1.10)[1].0, 24.);
        assert!(frame(&ctx, &mut slides, 1.25)[0].0 > 0.);
        assert_eq!(frame(&ctx, &mut slides, 1.261), [(0., 255)]);
        assert!(slides.transition.is_none());
    }
}
