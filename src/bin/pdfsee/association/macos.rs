#![allow(unexpected_cfgs)] // objc 0.2 uses a legacy cargo-clippy cfg.

use super::{tr, Completion, Outcome};
use objc::runtime::{Object, BOOL, YES};
use objc::{class, msg_send, sel, sel_impl};
use std::{
    ffi::{c_char, c_void, CStr, OsStr},
    os::unix::ffi::OsStrExt,
    path::PathBuf,
    sync::Mutex,
};

type Id = *mut Object;

#[link(name = "UniformTypeIdentifiers", kind = "framework")]
extern "C" {
    static UTTypePDF: Id;
}

extern "C" {
    static _NSConcreteGlobalBlock: c_void;
}

// NSWorkspace copies or retains the completion block until the system
// responds. This capture-free global block has process lifetime.
#[repr(C)]
struct CompletionBlock {
    isa: *const c_void,
    flags: i32,
    reserved: i32,
    invoke: extern "C" fn(*const CompletionBlock, Id),
    descriptor: &'static BlockDescriptor,
}

#[repr(C)]
struct BlockDescriptor {
    reserved: usize,
    size: usize,
}

// The block and its descriptor are immutable, and the callback queues all
// application work on the main thread.
unsafe impl Sync for CompletionBlock {}

static COMPLETION: CompletionBlock = CompletionBlock {
    isa: std::ptr::addr_of!(_NSConcreteGlobalBlock),
    flags: 1 << 28, // BLOCK_IS_GLOBAL
    reserved: 0,
    invoke: completed,
    descriptor: &BlockDescriptor {
        reserved: 0,
        size: std::mem::size_of::<CompletionBlock>(),
    },
};

static PENDING: Mutex<Option<Completion>> = Mutex::new(None);

pub fn should_prompt() -> bool {
    is_default() == Some(false)
}

fn is_default() -> Option<bool> {
    unsafe fn path(url: Id) -> Option<PathBuf> {
        if url.is_null() {
            return None;
        }
        let value: *const c_char = msg_send![url, fileSystemRepresentation];
        (!value.is_null())
            .then(|| PathBuf::from(OsStr::from_bytes(CStr::from_ptr(value).to_bytes())))
    }

    // The reader calls this on the AppKit thread.
    unsafe {
        let workspace: Id = msg_send![class!(NSWorkspace), sharedWorkspace];
        let supported: BOOL =
            msg_send![workspace, respondsToSelector:sel!(URLForApplicationToOpenContentType:)];
        if supported != YES {
            return None;
        }
        let bundle: Id = msg_send![class!(NSBundle), mainBundle];
        let id: Id = msg_send![bundle, bundleIdentifier];
        if id.is_null() {
            return None;
        }
        let identifier: *const c_char = msg_send![id, UTF8String];
        if identifier.is_null() || CStr::from_ptr(identifier).to_bytes() != b"com.pdfsee.desktop" {
            return None;
        }
        let Some(current) =
            path(msg_send![bundle, bundleURL]).and_then(|path| path.canonicalize().ok())
        else {
            return None;
        };
        if current.extension().is_none_or(|ext| ext != "app")
            || current
                .components()
                .any(|part| part.as_os_str() == "AppTranslocation")
        {
            return None;
        }
        let handler: Id = msg_send![workspace, URLForApplicationToOpenContentType:UTTypePDF];
        if handler.is_null() {
            return Some(false);
        }
        path(handler)
            .and_then(|path| path.canonicalize().ok())
            .map(|handler| handler == current)
    }
}

fn instructions() -> &'static str {
    tr(
        "Install PDFSee in Applications. In Finder, select a PDF, choose Get Info, set Open with to PDFSee, and click Change All.",
        "请将 PDFSee 安装到「应用程序」。在 Finder 中选中 PDF 并打开「显示简介」，在「打开方式」中选择 PDFSee，再点「全部更改」。",
    )
}

pub fn request(completion: Completion) -> Outcome {
    if is_default() == Some(true) {
        completion.finish(Ok(super::Status::Confirmed));
        return Ok(());
    }
    // The reader invokes this from the main thread.
    unsafe {
        let workspace: Id = msg_send![class!(NSWorkspace), sharedWorkspace];
        let own_bundle: Id = msg_send![class!(NSBundle), mainBundle];
        let supported: BOOL = msg_send![workspace, respondsToSelector: sel!(setDefaultApplicationAtURL:toOpenContentType:completionHandler:)];
        let identifier: Id = msg_send![own_bundle, bundleIdentifier];
        if supported != YES || identifier.is_null() {
            return Err(instructions().into());
        }
        {
            let mut pending = PENDING.lock().unwrap();
            if pending.is_some() {
                return Err(tr(
                    "A request is already pending.",
                    "已有文件关联请求正在处理。",
                )
                .into());
            }
            *pending = Some(completion);
        }
        let url: Id = msg_send![own_bundle, bundleURL];
        let _: () = msg_send![workspace, setDefaultApplicationAtURL: url
            toOpenContentType: UTTypePDF completionHandler: &COMPLETION as *const CompletionBlock];
    }
    Ok(())
}

extern "C" fn completed(_: *const CompletionBlock, error: Id) {
    let pending = PENDING.lock().unwrap().take();
    if let Some(completion) = pending {
        completion.finish(if error.is_null() {
            Ok(super::Status::Confirmed)
        } else {
            Err(instructions().into())
        });
    }
}
