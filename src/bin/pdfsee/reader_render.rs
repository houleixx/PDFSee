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
    Compact,
    Thumbnail,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Request {
    pub page: u16,
    pub size: Size,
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
