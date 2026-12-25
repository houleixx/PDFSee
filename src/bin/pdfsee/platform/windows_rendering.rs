//! Windows graphics startup and diagnostics. The UI is still egui; only its
//! renderer changes. D3D12 can use the Microsoft software adapter on systems
//! whose OpenGL driver only exposes OpenGL 1.1.
use eframe::{egui_wgpu::WgpuSetup, wgpu, NativeOptions, Renderer};
use std::{io::Write, path::PathBuf};

pub(super) fn renderers() -> Vec<Renderer> {
    match std::env::var("PDFSEE_RENDERER").as_deref() {
        Ok("glow") => vec![Renderer::Glow],
        Ok("dx12") => vec![Renderer::Wgpu],
        Ok("glow-first") => vec![Renderer::Glow, Renderer::Wgpu],
        _ => vec![Renderer::Wgpu, Renderer::Glow],
    }
}

pub(super) fn configure(options: &mut NativeOptions) {
    if let WgpuSetup::CreateNew(setup) = &mut options.wgpu_options.wgpu_setup {
        // Do not depend on a Vulkan ICD, a supported OpenGL driver, or DXC DLLs.
        setup.instance_descriptor.backends = wgpu::Backends::DX12;
        setup
            .instance_descriptor
            .backend_options
            .dx12
            .shader_compiler = wgpu::Dx12Compiler::Fxc;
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
