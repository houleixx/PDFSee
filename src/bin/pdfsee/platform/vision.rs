#![allow(unexpected_cfgs)] // objc 0.2 uses a legacy cargo-clippy cfg.

use super::{message, Recognition, TextPage, Word};
use image::{DynamicImage, ImageFormat};
use objc::{
    class, msg_send,
    runtime::{Class, Object, BOOL, YES},
    sel, sel_impl,
};
use std::{
    ffi::{c_char, CStr},
    io::Cursor,
    ptr::null_mut,
    sync::atomic::{AtomicBool, Ordering},
};

#[link(name = "Vision", kind = "framework")]
extern "C" {}
#[link(name = "Foundation", kind = "framework")]
extern "C" {}

type Id = *mut Object;

#[repr(C)]
#[derive(Clone, Copy)]
struct Rect {
    x: f64,
    y: f64,
    width: f64,
    height: f64,
}

#[repr(C)]
struct Range {
    location: usize,
    length: usize,
}

pub fn available() -> bool {
    Class::get("VNRecognizeTextRequest").is_some()
}

fn canceled(state: &AtomicBool) -> Result<(), String> {
    if state.load(Ordering::Acquire) {
        Err("OCR canceled.".into())
    } else {
        Ok(())
    }
}

pub fn recognize(image: DynamicImage, cancel: &AtomicBool) -> Recognition {
    canceled(cancel)?;
    let mut png = Cursor::new(Vec::new());
    image
        .write_to(&mut png, ImageFormat::Png)
        .map_err(message)?;
    canceled(cancel)?;

    // Each recognition task owns all its Objective-C objects on this worker.
    unsafe {
        let pool: Id = msg_send![class!(NSAutoreleasePool), new];
        let request: Id = msg_send![class!(VNRecognizeTextRequest), new];
        configure_languages(request);
        let png = png.into_inner();
        let data: Id = msg_send![class!(NSData), dataWithBytes: png.as_ptr() length: png.len()];
        let settings: Id = msg_send![class!(NSDictionary), dictionary];
        let handler: Id = msg_send![class!(VNImageRequestHandler), alloc];
        let handler: Id = msg_send![handler, initWithData: data options: settings];
        let requests: Id = msg_send![class!(NSArray), arrayWithObject: request];
        let mut error: Id = null_mut();
        let ok: BOOL = msg_send![handler, performRequests: requests error: &mut error as *mut Id];
        let result = if ok == YES {
            let results: Id = msg_send![request, results];
            collect(results, image.width(), image.height(), cancel).map(|words| TextPage { words })
        } else {
            let detail = if error.is_null() {
                String::new()
            } else {
                let description: Id = msg_send![error, localizedDescription];
                read_string(description)
            };
            Err(if detail.is_empty() {
                "The macOS text recognition request failed.".into()
            } else {
                detail
            })
        };
        let _: () = msg_send![handler, release];
        let _: () = msg_send![request, release];
        let _: () = msg_send![pool, drain];
        result
    }
}

unsafe fn configure_languages(request: Id) {
    let _: () = msg_send![request, setRecognitionLevel: 0isize];
    let supported: BOOL =
        msg_send![request, respondsToSelector: sel!(supportedRecognitionLanguagesAndReturnError:)];
    if supported != YES {
        return;
    }
    let available: Id =
        msg_send![request, supportedRecognitionLanguagesAndReturnError: null_mut::<Id>()];
    let languages: Id = msg_send![class!(NSMutableArray), array];
    for language in [c"zh-Hans", c"zh-Hant", c"en-US"] {
        let value: Id = msg_send![class!(NSString), stringWithUTF8String: language.as_ptr()];
        let present: BOOL = msg_send![available, containsObject: value];
        if present == YES {
            let _: () = msg_send![languages, addObject: value];
        }
    }
    let count: usize = msg_send![languages, count];
    if count > 0 {
        let _: () = msg_send![request, setRecognitionLanguages: languages];
    }
}

unsafe fn read_string(value: Id) -> String {
    if value.is_null() {
        return String::new();
    }
    let pointer: *const c_char = msg_send![value, UTF8String];
    if pointer.is_null() {
        String::new()
    } else {
        CStr::from_ptr(pointer).to_string_lossy().into_owned()
    }
}

unsafe fn collect(
    observations: Id,
    width: u32,
    height: u32,
    cancel: &AtomicBool,
) -> Result<Vec<Word>, String> {
    let count: usize = msg_send![observations, count];
    let mut words = Vec::new();
    for line in 0..count {
        canceled(cancel)?;
        let item: Id = msg_send![observations, objectAtIndex: line];
        let candidates: Id = msg_send![item, topCandidates: 1usize];
        let candidate: Id = msg_send![candidates, firstObject];
        let text: Id = msg_send![candidate, string];
        let text = read_string(text);
        let mut remainder = text.as_str();
        let mut location = 0;
        for word in text.split_whitespace() {
            let bytes = remainder.find(word).unwrap_or_default();
            location += remainder[..bytes].encode_utf16().count();
            let length = word.encode_utf16().count();
            let span = Range { location, length };
            location += length;
            remainder = &remainder[bytes + word.len()..];
            let region: Id =
                msg_send![candidate, boundingBoxForRange: span error: null_mut::<Id>()];
            let bounds: Rect = if region.is_null() {
                msg_send![item, boundingBox]
            } else {
                msg_send![region, boundingBox]
            };
            let x0 = (bounds.x.clamp(0.0, 1.0) * f64::from(width)).floor() as i32;
            let x1 = ((bounds.x + bounds.width).clamp(0.0, 1.0) * f64::from(width)).ceil() as i32;
            let y0 = ((1.0 - bounds.y - bounds.height).clamp(0.0, 1.0) * f64::from(height)).floor()
                as i32;
            let y1 = ((1.0 - bounds.y).clamp(0.0, 1.0) * f64::from(height)).ceil() as i32;
            if x1 > x0 && y1 > y0 {
                words.push(Word {
                    text: word.into(),
                    rect: [(x0, y0), (x1, y1)],
                    line: [0, 0, line as i32],
                });
            }
        }
    }
    Ok(words)
}
