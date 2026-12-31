use super::pdf::{Document, NoteHit, RenderedPage};
use eframe::egui;
use pdfium_render::prelude::Pdfium;
use std::{
    collections::VecDeque,
    io,
    sync::{mpsc, Arc, Condvar, Mutex, OnceLock},
    time::{Duration, Instant},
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

#[derive(Default, Clone, Copy)]
pub struct Profile {
    quick_pages: u8,
    available: Option<u64>,
}

impl Profile {
    fn observe(&mut self, elapsed: Duration) {
        // Require two cheap full renders before bypassing previews. A single
        // slow page immediately restores previews for mixed documents.
        if elapsed <= Duration::from_millis(24) {
            self.quick_pages = self.quick_pages.saturating_add(1);
        } else if elapsed >= Duration::from_millis(40) || !self.direct() {
            self.quick_pages = 0;
        }
    }

    pub fn direct(self) -> bool {
        self.quick_pages >= 2
    }

    pub fn cache_bytes(self) -> usize {
        const MIB: u64 = 1024 * 1024;
        self.available
            .map_or(64 * MIB, |bytes| (bytes / 64).clamp(32 * MIB, 128 * MIB)) as usize
    }
}

#[derive(Default)]
pub struct Motion {
    velocity: f32,
    pub flinging: bool,
    pub target: Option<usize>,
}

impl Motion {
    // Project only short, same-direction deceleration. Never change the
    // viewport itself or the selected page based on a prediction.
    pub fn projection(&mut self, delta: f32, height: f32, dt: f32) -> Option<f32> {
        let dt = dt.clamp(1.0 / 240.0, 0.1);
        let speed = delta / dt;
        // At very high speeds uploading full pages costs more than drawing
        // them, even for a text-only file.
        self.flinging = speed.abs() > 8.0 * height;
        let previous = std::mem::replace(&mut self.velocity, speed);
        let slowing = previous.abs() - speed.abs();
        if previous * speed <= 0.0 || slowing <= 0.0 {
            return None;
        }
        let time_to_stop = dt * speed.abs() / slowing;
        (time_to_stop <= 0.12).then_some(0.5 * speed * time_to_stop)
    }
}

pub const LOOKAHEAD: usize = 4;

pub fn cache_range(visible: std::ops::Range<usize>) -> std::ops::Range<usize> {
    visible.start.saturating_sub(LOOKAHEAD)..visible.end.saturating_add(LOOKAHEAD)
}

// Use previews only above one viewport per second, independent of refresh rate.
pub fn fast_scroll(delta: f32, height: f32, dt: f32) -> bool {
    delta.abs() > height * dt.clamp(1.0 / 240.0, 0.1)
}

pub fn queue_background(
    requests: &mut Vec<Request>,
    preview: bool,
    missing: impl Iterator<Item = u16>,
    prefetch: impl Iterator<Item = Request>,
) {
    let mut thumbnails = missing.map(|page| Request {
        page,
        size: Size::Thumbnail,
    });
    // During motion, let one visible thumbnail progress before lookahead.
    // The current viewport and predicted landing page are already queued.
    if preview {
        requests.extend(thumbnails.next());
    }
    requests.extend(prefetch);
    requests.extend(thumbnails);
}

pub fn prefetch_pages(
    visible: std::ops::Range<usize>,
    forward: bool,
    count: usize,
    preview: bool,
) -> impl Iterator<Item = usize> {
    let distance = if preview { LOOKAHEAD } else { 1 };
    let ahead = (0..distance).filter_map(move |offset| {
        if forward {
            visible.end.checked_add(offset)
        } else {
            visible.start.checked_sub(offset + 1)
        }
    });
    let behind = if forward {
        visible.start.checked_sub(1)
    } else {
        Some(visible.end)
    };
    ahead.chain(behind).filter(move |&page| page < count)
}

// Keep just the latest pointer and OCR request. Dropping a receiver discards
// late results after a page, document or pointer change.
type OcrInput = Result<Option<image::DynamicImage>, String>;
type HoverQuery = ((u16, (i32, i32)), Arc<OnceLock<bool>>);

#[derive(Default)]
struct Queue {
    profile: Profile,
    ocr: Option<(u16, bool, mpsc::Sender<OcrInput>)>,
    hover: Option<HoverQuery>,
    requests: VecDeque<Request>,
    rendering: Option<Request>,
    ready: Vec<Request>,
    closed: bool,
}

type RenderResult = Result<(egui::ColorImage, Vec<NoteHit>), String>;

pub struct Worker {
    queue: Arc<(Mutex<Queue>, Condvar)>,
    results: mpsc::Receiver<(Request, RenderResult)>,
    ocr: Option<(u16, mpsc::Receiver<OcrInput>)>,
    hover: Option<HoverQuery>,
}

impl Worker {
    pub fn start(
        engine: Arc<Pdfium>,
        snapshot: crate::pdf::SharedBytes,
        password: Option<crate::pdf::Password>,
        context: egui::Context,
    ) -> io::Result<Self> {
        let queue = Arc::new((Mutex::new(Queue::default()), Condvar::new()));
        let (sender, results) = mpsc::sync_channel(2);
        let background = Arc::clone(&queue);
        std::thread::Builder::new()
            .name("pdfsee-reader-render".into())
            .spawn(move || {
                let document = Document::from_shared(&engine, snapshot, password.as_deref());
                drop(password);
                let (lock, wake) = &*background;
                let mut served_hover = false;
                let mut memory_checked: Option<Instant> = None;
                loop {
                    let mut state = wake
                        .wait_while(lock.lock().unwrap(), |queue| {
                            !queue.closed
                                && queue.requests.is_empty()
                                && queue.ocr.is_none()
                                && queue.hover.is_none()
                        })
                        .unwrap();
                    if state.closed {
                        return;
                    }
                    // Prioritize page display over text probes, and probes over thumbnails.
                    if state
                        .requests
                        .front()
                        .is_none_or(|r| r.size == Size::Thumbnail)
                    {
                        if let Some((page, available, reply)) = state.ocr.take() {
                            drop(state);
                            let result = document
                                .as_ref()
                                .map_err(|e| e.to_string())
                                .and_then(|doc| doc.prepare_ocr(page, available));
                            if reply.send(result).is_ok() {
                                context.request_repaint();
                            }
                            continue;
                        }
                        let no_images = state.requests.is_empty();
                        // Even continuous pointer motion must leave time for thumbnails.
                        if let Some(((page, pixel), reply)) =
                            state.hover.take_if(|_| !served_hover || no_images)
                        {
                            served_hover = true;
                            drop(state);
                            let hit = document
                                .as_ref()
                                .is_ok_and(|doc| doc.has_text_at(page, pixel).unwrap_or(false));
                            let _ = reply.set(hit);
                            if Arc::strong_count(&reply) > 1 {
                                context.request_repaint();
                            }
                            continue;
                        }
                    }
                    served_hover = false;
                    let request = state.requests.pop_front().unwrap();
                    state.rendering = Some(request);
                    drop(state);
                    let memory = if matches!(request.size, Size::Full | Size::Compact)
                        && memory_checked.is_none_or(|t| t.elapsed() >= Duration::from_secs(5))
                    {
                        memory_checked = Some(Instant::now());
                        Some(crate::available_memory::bytes())
                    } else {
                        None
                    };
                    let started = Instant::now();
                    let result = match &document {
                        Ok(document) => match request.size {
                            Size::Full | Size::Compact => document.render_reader_with_notes(
                                request.page,
                                request.size == Size::Compact,
                            ),
                            Size::Screen(size) => document
                                .render_screen(request.page, size)
                                .map(|image| (image, Vec::new())),
                            Size::Thumbnail => document
                                .thumbnail(request.page)
                                .map(|image| (image, Vec::new())),
                        }
                        .map(|(image, notes)| (texture_image(image), notes))
                        .map_err(|error| error.to_string()),
                        Err(error) => Err(error.to_string()),
                    };
                    {
                        let mut state = lock.lock().unwrap();
                        if let Some(bytes) = memory {
                            state.profile.available = bytes;
                        }
                        if request.size == Size::Full && result.is_ok() {
                            state.profile.observe(started.elapsed());
                        }
                        state.rendering = None;
                        state.ready.push(request);
                    }
                    if sender.send((request, result)).is_err() {
                        return;
                    }
                    context.request_repaint();
                }
            })?;
        Ok(Self {
            queue,
            results,
            ocr: None,
            hover: None,
        })
    }

    pub fn profile(&self) -> Profile {
        self.queue.0.lock().unwrap().profile
    }

    pub fn cancel_text_queries(&mut self) {
        self.ocr = None;
        self.hover = None;
        let mut queue = self.queue.0.lock().unwrap();
        queue.hover = None;
        queue.ocr = None;
    }

    pub fn prepare_ocr(&mut self, page: u16, available: bool) -> Option<OcrInput> {
        if let Some((pending, receiver)) = &self.ocr {
            if *pending == page {
                let input = receiver.try_recv().ok()?;
                self.ocr = None;
                return Some(input);
            }
        }
        let (send, receive) = mpsc::channel();
        self.ocr = Some((page, receive));
        self.queue.0.lock().unwrap().ocr = Some((page, available, send));
        self.queue.1.notify_one();
        None
    }

    pub fn text_at(&mut self, page: u16, pixel: (i32, i32)) -> bool {
        let key = (page, pixel);
        if let Some((pending, hit)) = &self.hover {
            if *pending == key {
                return hit.get().copied().unwrap_or(false);
            }
        }
        let result = Arc::new(OnceLock::new());
        self.hover = Some((key, Arc::clone(&result)));
        self.queue.0.lock().unwrap().hover = Some((key, result));
        self.queue.1.notify_one();
        false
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

    pub fn poll(&self) -> Option<(Request, RenderResult)> {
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
    #[ignore = "requires PDFium 7350"]
    fn text_queries_follow_the_current_page_and_pointer() {
        use pdfium_render::prelude::{PdfPageObjectsCommon, PdfPagePaperSize, PdfPoints};
        let engine = crate::pdf::test_engine();
        let mut fixture = engine.create_new_pdf().unwrap();
        let font = fixture.fonts_mut().helvetica();
        let paper = || PdfPagePaperSize::from_points(PdfPoints::new(600.), PdfPoints::new(800.));
        {
            let mut page = fixture.pages_mut().create_page_at_end(paper()).unwrap();
            page.objects_mut()
                .create_text_object(
                    PdfPoints::new(100.),
                    PdfPoints::new(700.),
                    "Hello",
                    font,
                    PdfPoints::new(20.),
                )
                .unwrap();
        }
        fixture.pages_mut().create_page_at_end(paper()).unwrap();
        let mut worker = Worker::start(
            Arc::clone(engine),
            fixture.save_to_bytes().unwrap().into(),
            None,
            egui::Context::default(),
        )
        .unwrap();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        let wait = || {
            assert!(std::time::Instant::now() < deadline);
            std::thread::sleep(std::time::Duration::from_millis(2));
        };
        assert!(worker.prepare_ocr(1, true).is_none());
        worker.cancel_text_queries();
        loop {
            if let Some(input) = worker.prepare_ocr(0, true) {
                assert!(input.unwrap().is_none());
                break;
            }
            wait();
        }
        while !worker.text_at(0, (315, 280)) {
            wait();
        }
        assert!(!worker.text_at(0, (0, 0)));
        assert!(!worker.text_at(1, (315, 280)));
        loop {
            if let Some(input) = worker.prepare_ocr(1, true) {
                assert!(input.unwrap().is_some());
                break;
            }
            wait();
        }
    }

    #[test]
    fn rendering_cost_switches_back_on_a_complex_page() {
        let mut profile = Profile::default();
        profile.observe(Duration::from_millis(5));
        assert!(!profile.direct());
        profile.observe(Duration::from_millis(8));
        assert!(profile.direct());
        profile.observe(Duration::from_millis(29));
        assert!(profile.direct());
        profile.observe(Duration::from_millis(75));
        assert!(!profile.direct());
        profile.observe(Duration::from_millis(5));
        assert!(!profile.direct());
    }

    #[test]
    fn cache_allowance_tracks_available_memory_with_limits() {
        let mut profile = Profile::default();
        let mib = 1024 * 1024;
        assert_eq!(profile.cache_bytes(), 64 * mib);
        for (available, budget) in [(256_u64, 32), (3072, 48), (16384, 128)] {
            profile.available = Some(available * mib as u64);
            assert_eq!(profile.cache_bytes(), budget * mib);
        }
    }

    #[test]
    fn predict_only_short_braking_motion_and_reset_on_reversal() {
        let mut motion = Motion::default();
        let mut step = |delta| motion.projection(delta, 800., 0.016);
        assert!(step(60.).is_none());
        assert!(step(80.).is_none());
        assert!(step(79.).is_none());
        assert!(step(40.).unwrap() > 0.);
        assert!(step(-25.).is_none());
        assert!(step(-12.).unwrap() < 0.);
        assert!(step(0.).is_none());
        motion.projection(160., 800., 0.016);
        assert!(motion.flinging);
        motion.projection(32., 800., 0.016);
        assert!(!motion.flinging);
    }

    #[test]
    fn fast_scroll_keeps_visible_thumbnails_ahead_of_speculative_work() {
        let active = Request {
            page: 4,
            size: Size::Compact,
        };
        let ahead = Request {
            page: 5,
            size: Size::Compact,
        };
        let mut requests = vec![active];
        queue_background(&mut requests, true, 6..8, std::iter::once(ahead));
        assert_eq!(
            requests,
            [
                active,
                Request {
                    page: 6,
                    size: Size::Thumbnail
                },
                ahead,
                Request {
                    page: 7,
                    size: Size::Thumbnail
                },
            ]
        );
    }

    #[test]
    fn prefetch_follows_scroll_and_stays_inside_document() {
        let pages =
            |visible, forward| prefetch_pages(visible, forward, 12, true).collect::<Vec<_>>();
        assert!(!fast_scroll(5., 800., 1. / 60.));
        assert!(fast_scroll(-20., 800., 1. / 60.));
        assert_eq!(
            prefetch_pages(5..7, true, 12, false).collect::<Vec<_>>(),
            [7, 4]
        );
        assert_eq!(pages(5..7, true), [7, 8, 9, 10, 4]);
        assert_eq!(pages(5..7, false), [4, 3, 2, 1, 7]);
        assert_eq!(pages(0..2, false), [2]);
        assert_eq!(pages(11..12, true), [10]);
        assert!(pages(0..12, true).is_empty());
    }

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
