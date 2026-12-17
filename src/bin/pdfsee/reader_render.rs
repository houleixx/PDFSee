use super::pdf::{Document, RenderedPage};
use eframe::egui;
use pdfium_render::prelude::Pdfium;
use std::{
    collections::VecDeque,
    io,
    sync::{mpsc, Arc, Condvar, Mutex},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Size {
    Full,
    Screen([i32; 2]),
    Compact,
    Thumbnail,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Request {
    pub page: u16,
    pub size: Size,
}

// Keep the interaction bitmap in stable PDF coordinates. Only the display
// texture follows the viewport and monitor scale.
pub struct ScreenPage {
    size: [i32; 2],
    ready: bool,
    pub texture: Option<egui::TextureHandle>,
}

impl ScreenPage {
    pub fn new(size: [i32; 2]) -> Self {
        Self {
            size,
            ready: false,
            texture: None,
        }
    }

    pub fn request(&mut self, page: u16, size: [i32; 2]) -> Option<Request> {
        if self.size != size {
            *self = Self::new(size);
        }
        (!self.ready).then_some(Request {
            page,
            size: Size::Screen(size),
        })
    }

    pub fn complete(
        &mut self,
        context: &egui::Context,
        size: [i32; 2],
        image: Option<egui::ColorImage>,
    ) {
        if self.size == size {
            self.ready = true;
            self.texture = image.map(|image| {
                context.load_texture("pdf-screen", image, egui::TextureOptions::NEAREST)
            });
        }
    }
}

pub fn screen_size(points: egui::Vec2, scale: f32) -> Option<[i32; 2]> {
    let pixels = (points * scale).round();
    // Bound the extra texture for large zoom levels and oversized pages.
    (pixels.min_elem() >= 1.0 && pixels.max_elem() <= 4096.0 && pixels.x * pixels.y <= 8_388_608.0)
        .then_some([pixels.x as i32, pixels.y as i32])
}

pub fn align_page(rect: egui::Rect, scale: f32) -> egui::Rect {
    let origin = (rect.min.to_vec2() * scale).round() / scale;
    egui::Rect::from_min_size(origin.to_pos2(), (rect.size() * scale).round() / scale)
}

#[derive(Default)]
struct Queue {
    requests: VecDeque<Request>,
    rendering: Option<Request>,
    ready: Vec<Request>,
    closed: bool,
}

pub struct Worker {
    queue: Arc<(Mutex<Queue>, Condvar)>,
    results: mpsc::Receiver<(Request, Result<egui::ColorImage, String>)>,
}

impl Worker {
    pub fn start(
        engine: Arc<Pdfium>,
        snapshot: Vec<u8>,
        password: Option<String>,
        context: egui::Context,
    ) -> io::Result<Self> {
        let queue = Arc::new((Mutex::new(Queue::default()), Condvar::new()));
        let (sender, results) = mpsc::sync_channel(2);
        let background = Arc::clone(&queue);
        std::thread::Builder::new()
            .name("pdfsee-reader-render".into())
            .spawn(move || {
                let document = Document::from_snapshot(&engine, snapshot, password.as_deref());
                let (lock, wake) = &*background;
                loop {
                    let mut state = wake
                        .wait_while(lock.lock().unwrap(), |queue| {
                            !queue.closed && queue.requests.is_empty()
                        })
                        .unwrap();
                    if state.closed {
                        return;
                    }
                    let request = state.requests.pop_front().unwrap();
                    state.rendering = Some(request);
                    drop(state);
                    let result = match &document {
                        Ok(document) => match request.size {
                            Size::Full => document.render_reader(request.page),
                            Size::Screen(size) => document.render_screen(request.page, size),
                            Size::Compact => document.render_reader_page(request.page, true),
                            Size::Thumbnail => document.thumbnail(request.page),
                        }
                        .map(texture_image)
                        .map_err(|error| error.to_string()),
                        Err(error) => Err(error.to_string()),
                    };
                    {
                        let mut state = lock.lock().unwrap();
                        state.rendering = None;
                        state.ready.push(request);
                    }
                    if sender.send((request, result)).is_err() {
                        return;
                    }
                    context.request_repaint();
                }
            })?;
        Ok(Self { queue, results })
    }

    // Replace pending work with the latest viewport, keeping only the in-flight page.
    pub fn request(&self, requests: Vec<Request>) {
        let (lock, wake) = &*self.queue;
        let mut queue = lock.lock().unwrap();
        let rendering = queue.rendering;
        queue.requests = requests
            .into_iter()
            .filter(|request| Some(*request) != rendering && !queue.ready.contains(request))
            .collect();
        wake.notify_one();
    }

    pub fn poll(&self) -> Option<(Request, Result<egui::ColorImage, String>)> {
        let result = self.results.try_recv().ok()?;
        self.queue
            .0
            .lock()
            .unwrap()
            .ready
            .retain(|request| *request != result.0);
        Some(result)
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        let (lock, wake) = &*self.queue;
        lock.lock().unwrap().closed = true;
        wake.notify_one();
    }
}

pub fn texture_image(page: RenderedPage) -> egui::ColorImage {
    // Reader bitmaps are rendered onto opaque white. Their RGBA buffer is
    // already in the format egui uploads, so it can be reused as-is.
    match bytemuck::allocation::try_cast_vec(page.pixels) {
        Ok(pixels) => egui::ColorImage {
            size: page.size,
            pixels,
        },
        Err((_, bytes)) => egui::ColorImage::from_rgba_premultiplied(page.size, &bytes),
    }
}

pub fn selection_image(
    source: &egui::ColorImage,
    rectangles: &[super::pdf::SearchRect],
) -> egui::ColorImage {
    selection_patch(source, [0, 0, source.size[0], source.size[1]], rectangles)
}

pub fn selection_bounds(
    size: [usize; 2],
    rectangles: &[super::pdf::SearchRect],
) -> Option<[usize; 4]> {
    let [width, height] = size;
    rectangles
        .iter()
        .fold(None, |bounds, &[(x1, y1), (x2, y2)]| {
            let left = x1.min(x2).clamp(0, width as i32) as usize;
            let right = x1.max(x2).clamp(0, width as i32) as usize;
            let top = y1.min(y2).clamp(0, height as i32) as usize;
            let bottom = y1.max(y2).clamp(0, height as i32) as usize;
            if left >= right || top >= bottom {
                return bounds;
            }
            Some(
                bounds.map_or([left, top, right, bottom], |[x0, y0, x1, y1]| {
                    [x0.min(left), y0.min(top), x1.max(right), y1.max(bottom)]
                }),
            )
        })
}

pub fn selection_patch(
    source: &egui::ColorImage,
    bounds: [usize; 4],
    rectangles: &[super::pdf::SearchRect],
) -> egui::ColorImage {
    let [left, top, right, bottom] = bounds;
    let width = source.size[0];
    let patch_width = right.saturating_sub(left);
    let patch_height = bottom.saturating_sub(top);
    let mut image = egui::ColorImage {
        size: [patch_width, patch_height],
        pixels: Vec::with_capacity(patch_width * patch_height),
    };
    for y in top..bottom {
        image
            .pixels
            .extend_from_slice(&source.pixels[y * width + left..y * width + right]);
    }
    let selection = [178_u16, 215, 255];
    for &[(x1, y1), (x2, y2)] in rectangles {
        let rect_left = x1.min(x2).clamp(left as i32, right as i32) as usize;
        let rect_right = x1.max(x2).clamp(left as i32, right as i32) as usize;
        let rect_top = y1.min(y2).clamp(top as i32, bottom as i32) as usize;
        let rect_bottom = y1.max(y2).clamp(top as i32, bottom as i32) as usize;
        for y in rect_top..rect_bottom {
            for x in rect_left..rect_right {
                let pixel = &mut image.pixels[(y - top) * patch_width + (x - left)];
                let [red, green, blue, alpha] = pixel.to_array();
                let lightness = red.min(green).min(blue);
                if lightness <= 220 {
                    continue;
                }
                let coverage = u16::from(lightness.saturating_sub(220)) * 255 / 35;
                let channel = |original: u8, target: u16| {
                    ((u16::from(original) * (255 - coverage) + target * coverage) / 255) as u8
                };
                *pixel = egui::Color32::from_rgba_unmultiplied(
                    channel(red, selection[0]),
                    channel(green, selection[1]),
                    channel(blue, selection[2]),
                    alpha,
                );
            }
        }
    }
    image
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn screen_pixels_follow_scale_and_rotation() {
        let rect = egui::Rect::from_min_size(egui::pos2(13.3, -20.5), egui::vec2(795.2, 1125.1));
        for scale in [1.0, 1.25, 1.5, 2.0] {
            let aligned = align_page(rect, scale);
            for corner in [aligned.min, aligned.max] {
                let pixels = corner.to_vec2() * scale;
                assert!((pixels - pixels.round()).length() < 0.001);
            }
            let rotated = crate::page_view::Orientation::Right.displayed_size(rect.size());
            let [w, h] = screen_size(rotated, scale).unwrap();
            assert_eq!([h, w], screen_size(aligned.size(), scale).unwrap());
        }
        assert_eq!(screen_size(rect.size(), 1.0), Some([795, 1125]));
        assert_eq!(screen_size(rect.size(), 5.0), None);
    }

    #[test]
    fn late_render_cannot_replace_new_zoom() {
        let mut screen = ScreenPage::new([795, 1125]);
        let next = [1590, 2250];
        assert!(screen.request(1, next).is_some());
        let context = egui::Context::default();
        screen.complete(&context, [795, 1125], None);
        assert!(screen.request(1, next).is_some());
        screen.complete(&context, next, None);
        assert!(screen.request(1, next).is_none());
    }

    #[test]
    fn selection_tints_page_background_without_recoloring_dark_text() {
        let source = egui::ColorImage {
            size: [3, 1],
            pixels: vec![
                egui::Color32::WHITE,
                egui::Color32::BLACK,
                egui::Color32::from_rgb(230, 230, 230),
            ],
        };
        let selected = selection_image(&source, &[[(0, 0), (3, 1)]]);

        assert_eq!(selected.pixels[0], egui::Color32::from_rgb(178, 215, 255));
        assert_eq!(selected.pixels[1], egui::Color32::BLACK);
        assert_ne!(selected.pixels[2], source.pixels[2]);
    }
}
