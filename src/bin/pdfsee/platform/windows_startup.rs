use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use std::time::{Duration, Instant};
use windows_sys::Win32::{
    Foundation::{HWND, RECT},
    Graphics::Dwm::{DwmSetWindowAttribute, DWMWA_CLOAK},
    UI::WindowsAndMessaging::{GetClientRect, IsZoomed},
};

pub(super) struct StartupWindow {
    handle: HWND,
    maximized: bool,
    requested_at: Option<Instant>,
    previous_size: Option<(i32, i32)>,
}

impl StartupWindow {
    pub(super) fn prepare(creation: &eframe::CreationContext<'_>, maximized: bool) -> Option<Self> {
        let RawWindowHandle::Win32(handle) = creation.window_handle().ok()?.as_raw() else {
            return None;
        };
        let window = Self {
            handle: handle.hwnd.get() as HWND,
            maximized,
            requested_at: None,
            previous_size: None,
        };
        if window.set_cloaked(true) {
            Some(window)
        } else {
            if maximized {
                creation
                    .egui_ctx
                    .send_viewport_cmd(eframe::egui::ViewportCommand::Maximized(true));
            }
            None
        }
    }

    pub(super) fn show_when_ready(
        pending: &mut Option<Self>,
        context: &eframe::egui::Context,
        frame: &eframe::Frame,
    ) {
        let Some(window) = pending else { return };
        if window.requested_at.is_none() && window.maximized {
            // Let winit restore the saved state after initializing the window hidden.
            context.send_viewport_cmd(eframe::egui::ViewportCommand::Maximized(true));
        }
        let started = *window.requested_at.get_or_insert_with(Instant::now);
        let size = window.ready_size();
        // Frame timing is available after a swap. Require the window size to match
        // the preceding update so we have painted a frame at that size.
        let ready =
            frame.info().cpu_usage.is_some() && size.is_some() && size == window.previous_size;
        window.previous_size = size;
        if (ready || started.elapsed() >= Duration::from_millis(750)) && window.set_cloaked(false) {
            *pending = None;
        } else {
            context.request_repaint();
        }
    }

    fn ready_size(&self) -> Option<(i32, i32)> {
        let mut rect = RECT {
            left: 0,
            top: 0,
            right: 0,
            bottom: 0,
        };
        // SAFETY: the live root window belongs to this UI thread, and rect is writable.
        let ready = unsafe {
            (!self.maximized || IsZoomed(self.handle) != 0)
                && GetClientRect(self.handle, &mut rect) != 0
        };
        ready.then_some((rect.right - rect.left, rect.bottom - rect.top))
    }

    fn set_cloaked(&self, cloak: bool) -> bool {
        let value = i32::from(cloak);
        // SAFETY: HWND belongs to the live root viewport and DWM reads a BOOL
        // whose address remains valid throughout this call.
        unsafe {
            DwmSetWindowAttribute(
                self.handle,
                DWMWA_CLOAK as u32,
                std::ptr::from_ref(&value).cast(),
                size_of::<i32>() as u32,
            ) >= 0
        }
    }
}
