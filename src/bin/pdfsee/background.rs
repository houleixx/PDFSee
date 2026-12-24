use eframe::egui;
use std::{
    path::PathBuf,
    sync::{
        atomic::{AtomicU8, AtomicUsize, Ordering},
        Arc,
    },
    thread::{self, JoinHandle},
};

const RUNNING: u8 = 0;
const CANCELED: u8 = 1;
const COMMITTING: u8 = 2;
pub const CANCELED_MESSAGE: &str = "Operation canceled.";

#[derive(Default)]
pub struct Progress {
    state: AtomicU8,
    done: AtomicUsize,
    pub success_message: std::sync::OnceLock<String>,
}

impl Progress {
    pub fn is_canceled(&self) -> bool {
        self.state.load(Ordering::Acquire) == CANCELED
    }

    pub fn advance(&self) {
        self.advance_by(1);
    }

    pub fn advance_by(&self, count: usize) {
        self.done.fetch_add(count, Ordering::Relaxed);
    }

    pub fn set_completed(&self, count: usize) {
        self.done.store(count, Ordering::Relaxed);
    }

    pub fn cancel(&self) {
        let _ = self
            .state
            .compare_exchange(RUNNING, CANCELED, Ordering::AcqRel, Ordering::Acquire);
    }

    pub fn check(&self) -> Result<(), String> {
        if self.is_canceled() {
            return Err(CANCELED_MESSAGE.into());
        }
        Ok(())
    }

    pub fn start_commit(&self) -> Result<(), String> {
        self.state
            .compare_exchange(RUNNING, COMMITTING, Ordering::AcqRel, Ordering::Acquire)
            .map(|_| ())
            .map_err(|_| CANCELED_MESSAGE.into())
    }
}

pub struct Job {
    pub destination: Option<PathBuf>,
    pub title: &'static str,
    pub total: Option<usize>,
    pub toast_since: Option<std::time::Instant>,
    progress: Arc<Progress>,
    thread: Option<JoinHandle<Result<(), String>>>,
}

impl Job {
    pub fn start(
        title: &'static str,
        destination: Option<PathBuf>,
        total: Option<usize>,
        context: egui::Context,
        work: impl FnOnce(&Progress) -> Result<(), String> + Send + 'static,
    ) -> Result<Self, String> {
        let progress = Arc::new(Progress::default());
        let worker_progress = Arc::clone(&progress);
        let thread = thread::Builder::new()
            .name("pdfsee-worker".into())
            .spawn(move || {
                let result = worker_progress
                    .check()
                    .and_then(|()| work(&worker_progress));
                context.request_repaint();
                result
            })
            .map_err(|error| error.to_string())?;
        Ok(Self {
            title,
            destination,
            total,
            toast_since: None,
            progress,
            thread: Some(thread),
        })
    }

    #[cfg(test)]
    pub fn wait(&mut self) -> Result<(), String> {
        self.thread.take().unwrap().join().unwrap()
    }

    pub fn success_message(&self) -> Option<String> {
        self.progress.success_message.get().cloned()
    }

    pub fn completed(&self) -> usize {
        self.progress.done.load(Ordering::Relaxed)
    }

    pub fn cancel(&self) {
        self.progress.cancel();
    }

    pub fn can_cancel(&self) -> bool {
        self.progress.state.load(Ordering::Acquire) == RUNNING
    }

    pub fn poll(&mut self) -> Option<Result<(), String>> {
        if !self.thread.as_ref()?.is_finished() {
            return None;
        }
        let thread = self.thread.take()?;
        Some(
            thread
                .join()
                .unwrap_or_else(|_| Err("The background operation stopped unexpectedly.".into())),
        )
    }
}

impl Drop for Job {
    fn drop(&mut self) {
        self.cancel();
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}
