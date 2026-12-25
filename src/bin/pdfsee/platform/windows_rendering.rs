//! Windows graphics startup and diagnostics. The UI is still egui; only its
//! renderer changes. D3D12 can use the Microsoft software adapter on systems
//! whose OpenGL driver only exposes OpenGL 1.1.
use super::windows_graphics_plan::{software_gl, Attempt};
use eframe::{egui_wgpu::WgpuSetup, wgpu, NativeOptions, Renderer};
use std::{
    io::Write,
    path::PathBuf,
    process::Command,
    sync::Arc,
    time::{Duration, Instant},
};

pub(super) const PROBE_ARG: &str = "--pdfsee-probe-opengl";

// The helper runs before instance forwarding and never receives a document.
// eframe creates its GL context and compiles the real painter shaders before
// invoking the app creator. Stop there, before a window is shown or saved.
pub(super) fn run_probe() -> Result<(), Box<dyn std::error::Error>> {
    use eframe::glow::{self, HasContext};
    install_panic_logger();
    let options = NativeOptions {
        renderer: Renderer::Glow,
        persist_window: false,
        viewport: eframe::egui::ViewportBuilder::default()
            .with_visible(false)
            .with_taskbar(false),
        ..Default::default()
    };
    let mut supported = false;
    let result = eframe::run_native(
        "PDFSee GL Probe",
        options,
        Box::new(|cc| {
            let gl = cc.gl.as_ref().ok_or("Missing OpenGL context")?;
            // SAFETY: eframe has made the context current on this UI thread.
            let (version, renderer) = unsafe {
                (
                    gl.get_parameter_string(glow::VERSION),
                    gl.get_parameter_string(glow::RENDERER),
                )
            };
            log(&format!("OpenGL probe: {version}, {renderer}"));
            supported = !renderer.trim().is_empty() && !software_gl(&renderer);
            Err("OpenGL probe finished".into())
        }),
    );
    if supported {
        Ok(())
    } else {
        log(&format!("No usable hardware OpenGL: {result:?}"));
        Err("OpenGL probe unavailable".into())
    }
}

pub(super) fn probe_opengl() -> bool {
    let result = std::env::current_exe().and_then(|exe| {
        let mut child = Command::new(exe).arg(PROBE_ARG).spawn()?;
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            match child.try_wait() {
                Ok(Some(status)) => return Ok(status.success()),
                Ok(None) if Instant::now() < deadline => {
                    std::thread::sleep(Duration::from_millis(25))
                }
                status => {
                    if child.kill().is_ok() {
                        let _ = child.wait();
                    }
                    status?;
                    return Err(std::io::ErrorKind::TimedOut.into());
                }
            }
        }
    });
    log(&format!("OpenGL hardware probe: {result:?}"));
    result.unwrap_or(false)
}

pub(super) fn configure(options: &mut NativeOptions, attempt: Attempt) {
    if matches!(attempt, Attempt::OpenGl | Attempt::ForcedOpenGl) {
        options.renderer = Renderer::Glow;
        return;
    }
    options.renderer = Renderer::Wgpu;
    if let WgpuSetup::CreateNew(setup) = &mut options.wgpu_options.wgpu_setup {
        setup.instance_descriptor.backends = wgpu::Backends::DX12;
        setup
            .instance_descriptor
            .backend_options
            .dx12
            .shader_compiler = wgpu::Dx12Compiler::Fxc;
        if attempt == Attempt::AnyDx12 {
            return;
        }
        let software = attempt == Attempt::SoftwareDx12;
        setup.native_adapter_selector = Some(Arc::new(move |adapters, surface| {
            adapters
                .iter()
                .filter(|adapter| {
                    (adapter.get_info().device_type == wgpu::DeviceType::Cpu) == software
                })
                .filter(|adapter| surface.is_none_or(|s| adapter.is_surface_supported(s)))
                .min_by_key(|adapter| match adapter.get_info().device_type {
                    wgpu::DeviceType::DiscreteGpu => 0,
                    wgpu::DeviceType::IntegratedGpu => 1,
                    _ => 2,
                })
                .cloned()
                .ok_or_else(|| format!("No compatible {attempt:?} adapter"))
        }));
    }
}

fn log_path() -> PathBuf {
    std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir)
        .join("PDFSee")
        .join("startup.log")
}

pub(super) fn log(message: &str) {
    eprintln!("{message}");
    let path = log_path();
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    if let Ok(mut file) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
    {
        let time = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|elapsed| elapsed.as_secs())
            .unwrap_or_default();
        let _ = writeln!(file, "[{time}] [PID {}] {message}", std::process::id());
    }
}

pub(super) fn install_panic_logger() {
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        log(&format!("Panic: {info}"));
        previous(info);
    }));
}

pub(super) fn report_failure() {
    // Automated launch tests must be able to observe the exit status without
    // dismissing a modal dialog.
    if std::env::var_os("PDFSEE_STARTUP_NO_DIALOG").is_some() {
        return;
    }
    let title: Vec<u16> = "PDFSee".encode_utf16().chain(Some(0)).collect();
    let message: Vec<u16> = format!(
        "PDFSee could not start. Please update your display driver or send the startup log to the developer.\n\nPDFSee 无法启动。请更新显卡驱动，或将启动日志发送给开发者。\n\n{}",
        log_path().display()
    )
    .encode_utf16()
    .chain(Some(0))
    .collect();
    // SAFETY: both strings are NUL-terminated and remain alive during the call.
    unsafe {
        use windows_sys::Win32::UI::WindowsAndMessaging::{MessageBoxW, MB_ICONERROR, MB_OK};
        MessageBoxW(
            std::ptr::null_mut(),
            message.as_ptr(),
            title.as_ptr(),
            MB_OK | MB_ICONERROR,
        );
    }
}

pub(super) fn log_adapter(creation: &eframe::CreationContext<'_>) {
    if let Some(state) = creation.wgpu_render_state.as_ref() {
        let info = state.adapter.get_info();
        log(&format!(
            "Graphics adapter: {} ({:?}, {:?})",
            info.name, info.backend, info.device_type
        ));
    } else {
        log("Graphics adapter: OpenGL");
    }
}
