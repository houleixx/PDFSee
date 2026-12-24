//! Finder open-document events for the shared reader.
#![allow(unexpected_cfgs)] // objc 0.2 expands macros with a legacy cargo-clippy cfg.

use super::{
    localization::{tr, Language, Preference},
    shortcuts::Action,
};
use eframe::egui;
use objc::declare::ClassDecl;
use objc::runtime::{Object, Sel, NO, YES};
use objc::{class, msg_send, sel, sel_impl};
use std::{
    cell::Cell,
    ffi::{c_char, CStr, CString, OsStr},
    os::unix::ffi::OsStrExt,
    path::PathBuf,
    sync::Mutex,
};

#[link(name = "AppKit", kind = "framework")]
extern "C" {}

type Id = *mut Object;
const CORE: u32 = u32::from_be_bytes(*b"aevt");
const OPEN_DOCUMENTS: u32 = u32::from_be_bytes(*b"odoc");
const DIRECT_OBJECT: u32 = u32::from_be_bytes(*b"----");

#[derive(Default)]
struct OpenEvents {
    paths: Vec<PathBuf>,
    commands: Vec<MenuCommand>,
    context: Option<egui::Context>,
}

static EVENTS: Mutex<OpenEvents> = Mutex::new(OpenEvents {
    paths: Vec::new(),
    commands: Vec::new(),
    context: None,
});

pub(super) fn attach(context: &egui::Context) {
    EVENTS.lock().unwrap().context = Some(context.clone());
}

pub(super) fn take_paths(empty: bool) -> Vec<PathBuf> {
    let paths = std::mem::take(&mut EVENTS.lock().unwrap().paths);
    // Finder delivers open-document events to an existing application even
    // when the user has opted out of combining external opens.
    if !paths.is_empty() && !empty && !crate::instance::enabled() {
        if let Ok(mut child) = std::env::current_exe()
            .and_then(|exe| std::process::Command::new(exe).args(&paths).spawn())
        {
            std::thread::spawn(move || {
                let _ = child.wait();
            });
            return Vec::new();
        }
    }
    paths
}

#[derive(Clone, Copy)]
pub(super) enum MenuCommand {
    Reader(Action),
    About,
    Association,
    SavePrintLayout,
    Appearance(egui::ThemePreference),
    CheckForUpdates,
    Language(Language),
    AddWatermark,
    Feedback,
    ToggleSidebar,
    Settings,
}

const MENU_COMMANDS: &[MenuCommand] = &[
    MenuCommand::Reader(Action::Open),
    MenuCommand::Reader(Action::Save),
    MenuCommand::Reader(Action::SaveCopy),
    MenuCommand::Reader(Action::Print),
    MenuCommand::Reader(Action::CloseTab),
    MenuCommand::Reader(Action::CloseWindow),
    MenuCommand::Reader(Action::Find),
    MenuCommand::About,
    MenuCommand::Association,
    MenuCommand::Appearance(egui::ThemePreference::System),
    MenuCommand::Appearance(egui::ThemePreference::Light),
    MenuCommand::Appearance(egui::ThemePreference::Dark),
    MenuCommand::SavePrintLayout,
    MenuCommand::CheckForUpdates,
    MenuCommand::Language(Language::System),
    MenuCommand::Language(Language::English),
    MenuCommand::Language(Language::SimplifiedChinese),
    MenuCommand::Reader(Action::SetPassword),
    MenuCommand::Reader(Action::RemovePassword),
    MenuCommand::AddWatermark,
    MenuCommand::Feedback,
    MenuCommand::ToggleSidebar,
    MenuCommand::Settings,
];

pub(super) fn take_commands() -> Vec<MenuCommand> {
    std::mem::take(&mut EVENTS.lock().unwrap().commands)
}

extern "C" fn menu_command(_: &Object, _: Sel, item: Id) {
    let tag: usize = unsafe { msg_send![item, tag] };
    let Some(&command) = MENU_COMMANDS.get(tag) else {
        return;
    };
    let context = {
        let mut events = EVENTS.lock().unwrap();
        events.commands.push(command);
        events.context.clone()
    };
    if let Some(context) = context {
        context.request_repaint();
    }
}

unsafe fn ns_string(text: &str) -> Id {
    let text = CString::new(text).expect("menu text has no embedded NUL");
    msg_send![class!(NSString), stringWithUTF8String:text.as_ptr()]
}

unsafe fn menu_item(title: &str, key: &str, selector: Sel) -> Id {
    let item: Id = msg_send![class!(NSMenuItem), alloc];
    let item: Id = msg_send![item, initWithTitle:ns_string(title) action:selector keyEquivalent:ns_string(key)];
    msg_send![item, autorelease]
}

unsafe fn submenu(parent: Id, title: &str) -> Id {
    // AppKit validates submenu headers with an action as commands.
    let item: Id = msg_send![class!(NSMenuItem), new];
    let _: () = msg_send![item, setTitle:ns_string(title)];
    let menu: Id = msg_send![class!(NSMenu), alloc];
    let menu: Id = msg_send![menu, initWithTitle:ns_string(title)];
    let _: () = msg_send![item, setSubmenu:menu];
    let _: () = msg_send![parent, addItem:item];
    let _: () = msg_send![item, release];
    let _: () = msg_send![menu, release];
    menu
}

pub(super) struct Registration {
    observer: Id,
    menu_installed: Cell<bool>,
    password_item: Cell<Id>,
    remove_password_item: Cell<Id>,
    sidebar_item: Cell<Id>,
}

impl Registration {
    // Called on the main thread before eframe starts AppKit's event loop.
    pub(super) fn start() -> Self {
        unsafe {
            let mut declaration = ClassDecl::new("PDFSeeOpenDocuments", class!(NSObject)).unwrap();
            declaration.add_method(
                sel!(willFinishLaunching:),
                will_finish_launching as extern "C" fn(&Object, Sel, Id),
            );
            declaration.add_method(
                sel!(openDocuments:reply:),
                open_documents as extern "C" fn(&Object, Sel, Id, Id),
            );
            declaration.add_method(
                sel!(pdfseeMenuCommand:),
                menu_command as extern "C" fn(&Object, Sel, Id),
            );
            let pool: Id = msg_send![class!(NSAutoreleasePool), new];
            let observer: Id = msg_send![declaration.register(), new];
            let center: Id = msg_send![class!(NSNotificationCenter), defaultCenter];
            let name: Id = msg_send![class!(NSString), stringWithUTF8String:c"NSApplicationWillFinishLaunchingNotification".as_ptr()];
            let nil: Id = std::ptr::null_mut();
            let _: () = msg_send![center, addObserver:observer selector:sel!(willFinishLaunching:) name:name object:nil];
            let _: () = msg_send![pool, drain];
            Self {
                observer,
                menu_installed: Cell::new(false),
                password_item: Cell::new(std::ptr::null_mut()),
                remove_password_item: Cell::new(std::ptr::null_mut()),
                sidebar_item: Cell::new(std::ptr::null_mut()),
            }
        }
    }

    pub(super) fn update_password_menu(&self, title: &str, can_remove: bool) {
        unsafe {
            let item = self.password_item.get();
            let remove = self.remove_password_item.get();
            let _: () = msg_send![item, setTitle:ns_string(title)];
            let hidden = if can_remove { NO } else { YES };
            let _: () = msg_send![remove, setHidden:hidden];
        }
    }

    pub(super) fn update_sidebar_menu(&self, visible: bool) {
        let item = self.sidebar_item.get();
        if !item.is_null() {
            // The View menu owns the item until the next menu rebuild.
            unsafe {
                let _: () = msg_send![item, setState:isize::from(visible)];
            }
        }
    }

    pub(super) fn install_menu(&self, language: &Preference, sidebar_visible: bool) {
        unsafe {
            let app: Id = msg_send![class!(NSApplication), sharedApplication];
            let main: Id = msg_send![app, mainMenu];
            // winit creates the standard application menu before the reader is initialized.
            if main.is_null() {
                return;
            }
            let refreshing = self.menu_installed.replace(true);
            if refreshing {
                let count: isize = msg_send![main, numberOfItems];
                for index in (1..count).rev() {
                    let _: () = msg_send![main, removeItemAtIndex:index];
                }
            }
            let command = |title: &str, key: &str, tag: usize| {
                let item = menu_item(title, key, sel!(pdfseeMenuCommand:));
                let _: () = msg_send![item, setTarget:self.observer];
                let _: () = msg_send![item, setTag:tag];
                item
            };
            let add = |menu: Id, title: &str, key: &str, tag: usize| {
                let item = command(title, key, tag);
                let _: () = msg_send![menu, addItem:item];
                item
            };
            let app_item: Id = msg_send![main, itemAtIndex:0isize];
            if !app_item.is_null() {
                let menu: Id = msg_send![app_item, submenu];
                if !menu.is_null() {
                    let about: Id = msg_send![menu, itemAtIndex:0isize];
                    let _: () =
                        msg_send![about, setTitle:ns_string(tr("About PDFSee", "关于 PDFSee"))];
                    let _: () = msg_send![about, setTarget:self.observer];
                    let _: () = msg_send![about, setAction:sel!(pdfseeMenuCommand:)];
                    let _: () = msg_send![about, setTag:7usize];
                    for (index, title, tag) in [
                        (1isize, tr("Check for Updates…", "检查更新…"), 13),
                        (
                            2isize,
                            tr("Set Default PDF Reader", "设为默认 PDF 阅读器"),
                            8,
                        ),
                        (3isize, tr("Settings…", "设置…"), 22),
                    ] {
                        if refreshing {
                            let item: Id = msg_send![menu, itemAtIndex:index];
                            let _: () = msg_send![item, setTitle:ns_string(title)];
                        } else {
                            let item = command(title, if tag == 22 { "," } else { "" }, tag);
                            let _: () = msg_send![menu, insertItem:item atIndex:index];
                        }
                    }
                    let count: isize = msg_send![menu, numberOfItems];
                    let quit: Id = msg_send![menu, itemAtIndex:count - 1];
                    let _: () = msg_send![quit, setTarget:self.observer];
                    let _: () = msg_send![quit, setAction:sel!(pdfseeMenuCommand:)];
                    let _: () = msg_send![quit, setTag:5usize];
                }
            }

            let file = submenu(main, tr("File", "文件"));
            for (title, key, tag) in [
                (tr("Open PDF…", "打开 PDF…"), "o", 0),
                (tr("Save", "保存"), "s", 1),
                (tr("Save As…", "另存为…"), "S", 2),
                (tr("Set Opening Password…", "设置打开密码…"), "", 17),
                (tr("Remove Opening Password…", "移除打开密码…"), "", 18),
                (tr("Print…", "打印…"), "p", 3),
                (tr("Save Print Layout…", "保存打印版 PDF…"), "", 12),
                (tr("Close Document", "关闭文档"), "W", 4),
                (tr("Close Window", "关闭窗口"), "w", 5),
            ] {
                let item = add(file, title, key, tag);
                if tag == 17 {
                    self.password_item.set(item);
                } else if tag == 18 {
                    self.remove_password_item.set(item);
                }
            }
            let edit = submenu(main, tr("Edit", "编辑"));
            for (title, key, selector) in [
                (tr("Copy", "复制"), "c", sel!(copy:)),
                (tr("Select All", "全选"), "a", sel!(selectAll:)),
            ] {
                let item = menu_item(title, key, selector);
                let _: () = msg_send![edit, addItem:item];
            }
            add(edit, tr("Find in PDF…", "在 PDF 中查找…"), "f", 6);
            add(edit, tr("Add Watermark…", "添加水印…"), "", 19);
            let view = submenu(main, tr("View", "视图"));
            let appearance = submenu(view, tr("Appearance", "外观"));
            add(appearance, tr("Follow System", "跟随系统"), "", 9);
            add(appearance, tr("Light", "浅色"), "", 10);
            add(appearance, tr("Dark", "深色"), "", 11);
            let languages = submenu(view, tr("Language", "语言"));
            let selection = language.menu_selection();
            let _: () = msg_send![languages, setAutoenablesItems:NO];
            for (index, language) in Language::OPTIONS.into_iter().enumerate() {
                let item = add(languages, language.label(), "", 14 + index);
                let enabled = if selection.is_some() { YES } else { NO };
                let _: () = msg_send![item, setEnabled:enabled];
                let state = isize::from(selection == Some(language));
                let _: () = msg_send![item, setState:state];
            }
            let separator: Id = msg_send![class!(NSMenuItem), separatorItem];
            let _: () = msg_send![view, addItem:separator];
            self.sidebar_item
                .set(add(view, tr("Show Sidebar", "显示侧边栏"), "", 21));
            self.update_sidebar_menu(sidebar_visible);

            let window = submenu(main, tr("Window", "窗口"));
            let minimize = menu_item(tr("Minimize", "最小化"), "m", sel!(performMiniaturize:));
            let _: () = msg_send![window, addItem:minimize];
            let fullscreen = menu_item(
                tr("Toggle Full Screen", "切换全屏"),
                "f",
                sel!(toggleFullScreen:),
            );
            let _: () =
                msg_send![fullscreen, setKeyEquivalentModifierMask:(1usize << 18) | (1usize << 20)];
            let _: () = msg_send![window, addItem:fullscreen];
            let _: () = msg_send![app, setWindowsMenu:window];

            let help = submenu(main, tr("Help", "帮助"));
            add(help, tr("Feedback", "反馈"), "", 20);
            let _: () = msg_send![app, setHelpMenu:help];
        }
    }
}

impl Drop for Registration {
    fn drop(&mut self) {
        unsafe {
            let center: Id = msg_send![class!(NSNotificationCenter), defaultCenter];
            let manager: Id = msg_send![class!(NSAppleEventManager), sharedAppleEventManager];
            let _: () = msg_send![center, removeObserver:self.observer];
            let _: () =
                msg_send![manager, removeEventHandlerForEventClass:CORE andEventID:OPEN_DOCUMENTS];
            let _: () = msg_send![self.observer, release];
        }
        *EVENTS.lock().unwrap() = OpenEvents::default();
    }
}

extern "C" fn will_finish_launching(observer: &Object, _: Sel, _: Id) {
    unsafe {
        let manager: Id = msg_send![class!(NSAppleEventManager), sharedAppleEventManager];
        let _: () = msg_send![manager, setEventHandler:observer andSelector:sel!(openDocuments:reply:) forEventClass:CORE andEventID:OPEN_DOCUMENTS];
    }
}

extern "C" fn open_documents(_: &Object, _: Sel, event: Id, _: Id) {
    let paths = unsafe { document_paths(event) };
    if paths.is_empty() {
        return;
    }
    let context = {
        let mut events = EVENTS.lock().unwrap();
        events.paths.extend(paths);
        events.context.clone()
    };
    if let Some(context) = context {
        context.request_repaint();
    }
}

unsafe fn document_paths(event: Id) -> Vec<PathBuf> {
    let list: Id = msg_send![event, paramDescriptorForKeyword:DIRECT_OBJECT];
    let count: isize = msg_send![list, numberOfItems];
    (1..=count)
        .filter_map(|index| {
            let descriptor: Id = msg_send![list, descriptorAtIndex:index];
            let url: Id = msg_send![descriptor, fileURLValue];
            let path: *const c_char = msg_send![url, fileSystemRepresentation];
            if path.is_null() {
                return None;
            }
            Some(PathBuf::from(OsStr::from_bytes(
                CStr::from_ptr(path).to_bytes(),
            )))
        })
        .collect()
}

pub(super) fn prefers_chinese() -> bool {
    unsafe {
        let pool: Id = msg_send![class!(NSAutoreleasePool), new];
        let languages: Id = msg_send![class!(NSLocale), preferredLanguages];
        let first: Id = msg_send![languages, firstObject];
        let bytes: *const c_char = msg_send![first, UTF8String];
        let chinese = !bytes.is_null()
            && CStr::from_ptr(bytes)
                .to_str()
                .is_ok_and(super::localization::is_chinese);
        let _: () = msg_send![pool, drain];
        chinese
    }
}

// Font assets can move between macOS releases. Ask AppKit for the active collection.
pub(super) fn pingfang_path() -> Option<PathBuf> {
    #[link(name = "CoreText", kind = "framework")]
    extern "C" {
        static kCTFontURLAttribute: Id;
    }
    unsafe {
        let font: Id =
            msg_send![class!(NSFont),fontWithName:ns_string("PingFangSC-Regular") size:14.0f64];
        let descriptor: Id = msg_send![font, fontDescriptor];
        let url: Id = msg_send![descriptor,objectForKey:kCTFontURLAttribute];
        let path: *const c_char = msg_send![url, fileSystemRepresentation];
        (!path.is_null()).then(|| PathBuf::from(OsStr::from_bytes(CStr::from_ptr(path).to_bytes())))
    }
}
