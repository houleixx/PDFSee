#![cfg_attr(
    all(target_os = "windows", not(debug_assertions)),
    windows_subsystem = "windows"
)]

mod appearance;
mod association;
#[path = "platform/available_memory.rs"]
mod available_memory;
mod background;
mod batch_export;
mod compress_pdf;
#[cfg(target_os = "linux")]
#[path = "platform/dde_caption.rs"]
mod dde_caption;
mod editing;
mod highlight;
mod image_convert;
mod instance;
#[cfg(target_os = "linux")]
#[path = "platform/linux_desktop.rs"]
mod linux_desktop;
#[cfg(target_os = "linux")]
#[path = "platform/linux_update.rs"]
mod linux_update;
mod localization;
#[cfg(target_os = "macos")]
#[path = "platform/macos.rs"]
mod macos_open;
#[cfg(target_os = "macos")]
#[path = "platform/macos_update.rs"]
mod macos_update;
mod menu_style;
mod merge_pdf;
mod navigation;
mod ocr;
mod office_convert;
mod page_order;
mod page_view;
mod pdf;
mod pdf_snapshot;
mod printing;
mod reader;
mod reader_render;
mod search;
mod selection;
mod shortcuts;
mod system_ui_font;
mod text_box;
mod update_download;
mod updates;
mod watermark;
#[cfg(any(windows, test))]
#[path = "platform/windows_graphics_plan.rs"]
mod windows_graphics_plan;
#[cfg(windows)]
#[path = "platform/windows_rendering.rs"]
mod windows_rendering;
#[cfg(windows)]
#[path = "platform/windows_startup.rs"]
mod windows_startup;
#[cfg(windows)]
#[path = "platform/windows_update.rs"]
mod windows_update;
mod workspace;
mod zoom;

use eframe::egui;
use reader::Reader;
use std::{path::PathBuf, sync::Arc};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut arguments = std::env::args_os().skip(1).peekable();
    #[cfg(windows)]
    if arguments
        .peek()
        .is_some_and(|arg| arg == windows_rendering::PROBE_ARG)
    {
        return windows_rendering::run_probe();
    }
    if arguments
        .peek()
        .is_some_and(|argument| argument == "--check-runtime")
    {
        arguments.next();
        let engine = pdf::load_engine()?;
        if let Some(path) = arguments.next() {
            let document = pdf::Document::open(&engine, &PathBuf::from(path), None)?;
            if std::env::var_os("PDFSEE_CHECK_BUNDLED_OCR").is_some() {
                ocr::check_bundle(document.render_image(0)?)?;
            }
            let page = document.render(0)?;
            println!(
                "PDFium OK: {} pages, {}×{} pixels",
                document.page_count(),
                page.size[0],
                page.size[1]
            );
        } else {
            // Resolve PDFium symbols and exercise page creation and rendering.
            let mut document = engine.create_new_pdf()?;
            let page = document
                .pages_mut()
                .create_page_at_end(pdfium_render::prelude::PdfPagePaperSize::a4())?;
            page.render_with_config(&pdfium_render::prelude::PdfRenderConfig::new().thumbnail(64))?;
            println!("PDFium OK");
        }
        return Ok(());
    }
    let paths: Vec<_> = arguments.map(PathBuf::from).collect();
    let mut owner = match instance::launch(&paths) {
        Ok(instance::Launch::Forwarded) => return Ok(()),
        Ok(instance::Launch::Window(owner)) => owner,
        Err(error) => {
            eprintln!("Window forwarding unavailable: {error}");
            None
        }
    };
    #[cfg(windows)]
    windows_rendering::install_panic_logger();

    let engine = pdf::load_engine().map(Arc::new);
    let icon = image::load_from_memory(include_bytes!("../../../resources/icons/pdfsee-icon.png"))?
        .into_rgba8();
    let options = eframe::NativeOptions {
        persist_window: true,
        viewport: egui::ViewportBuilder::default()
            .with_app_id("pdfsee")
            .with_inner_size([1080.0, 760.0])
            .with_min_inner_size([680.0, 470.0])
            .with_icon(egui::IconData {
                width: icon.width(),
                height: icon.height(),
                rgba: icon.into_raw(),
            }),
        ..Default::default()
    };

    #[cfg(windows)]
    let mut renderers = windows_graphics_plan::attempts(
        std::env::var("PDFSEE_RENDERER").ok().as_deref(),
        windows_rendering::probe_opengl,
    )
    .peekable();
    #[cfg(not(windows))]
    let mut renderers = [eframe::Renderer::Glow].into_iter().peekable();
    while let Some(attempt) = renderers.next() {
        let mut options = options.clone();
        #[cfg(windows)]
        windows_rendering::configure(&mut options, attempt);
        #[cfg(not(windows))]
        {
            options.renderer = attempt;
        }
        let document_viewport = options.viewport.clone();
        #[cfg(windows)]
        let (options, restore_maximized) = {
            let mut options = options;
            let restore_maximized = std::rc::Rc::new(std::cell::Cell::new(false));
            let saved = restore_maximized.clone();
            options.window_builder = Some(Box::new(move |viewport| {
                saved.set(viewport.maximized.unwrap_or(false));
                viewport.with_maximized(false)
            }));
            (options, restore_maximized)
        };

        #[cfg(target_os = "macos")]
        let open_events = macos_open::Registration::start();

        #[cfg(windows)]
        let mut created = false;
        #[cfg(windows)]
        windows_rendering::log(&format!(
            "Starting PDFSee {} with {attempt:?}",
            env!("CARGO_PKG_VERSION")
        ));
        let result = std::thread::scope(|scope| {
            eframe::run_native(
                "PDFSee",
                options,
                Box::new(|creation| {
                    #[cfg(windows)]
                    {
                        created = true;
                        windows_rendering::log_adapter(creation);
                    }
                    #[cfg(windows)]
                    let startup_window =
                        windows_startup::StartupWindow::prepare(creation, restore_maximized.get());
                    localization::install_fonts(&creation.egui_ctx);
                    workspace::install_styles(&creation.egui_ctx);
                    #[cfg(target_os = "macos")]
                    macos_open::attach(&creation.egui_ctx);
                    let mut reader = Reader::new(
                        engine.as_ref().map_err(String::as_str),
                        paths.clone().into(),
                        creation.storage,
                        &creation.egui_ctx,
                    );
                    reader.inbox = owner
                        .take()
                        .map(|owner| owner.listen(creation.egui_ctx.clone()));
                    reader.enable_background_open(scope);
                    #[cfg(target_os = "macos")]
                    let reader = {
                        let mut reader = reader;
                        reader.install_native_menu(open_events);
                        reader
                    };
                    #[cfg(windows)]
                    let reader = {
                        let mut reader = reader;
                        reader.startup_window = startup_window;
                        reader
                    };
                    Ok(Box::new(reader::Desktop::new(reader, document_viewport)))
                }),
            )
        });
        #[cfg(windows)]
        if let Err(error) = &result {
            windows_rendering::log(&format!("{attempt:?} failed: {error:?}"));
            if !created && renderers.peek().is_some() {
                // eframe caches its native event loop for run_and_return (the
                // default). Retry only if no Reader or inbox was ever started.
                continue;
            }
            windows_rendering::report_failure();
        }
        return result.map_err(Into::into);
    }
    unreachable!("At least one renderer must be configured")
}
