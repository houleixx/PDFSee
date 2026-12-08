use pdfium_render::prelude::{
    Pdfium, PdfiumLibraryBindings, PdfiumLibraryBindingsAccessor, FPDF_DOCUMENT, FPDF_FILEWRITE,
};
use std::{
    ffi::{c_int, c_ulong, c_void},
    slice,
};

pub struct OpenPdf<'engine> {
    pub bindings: &'engine dyn PdfiumLibraryBindings,
    pub handle: FPDF_DOCUMENT,
    // PDFium borrows the backing buffer until the document is closed.
    _source: &'engine [u8],
}

impl Drop for OpenPdf<'_> {
    fn drop(&mut self) {
        // SAFETY: OpenPdf owns this live document handle.
        unsafe { self.bindings.FPDF_CloseDocument(self.handle) };
    }
}

#[repr(C)]
struct Output {
    writer: FPDF_FILEWRITE,
    bytes: Vec<u8>,
}

unsafe extern "C" fn write_block(
    writer: *mut FPDF_FILEWRITE,
    data: *const c_void,
    size: c_ulong,
) -> c_int {
    let Ok(size) = usize::try_from(size) else {
        return 0;
    };
    if size == 0 {
        return 1;
    }
    if writer.is_null() || data.is_null() {
        return 0;
    }
    // The caller passes Output's leading writer field; the PDFium input buffer is
    // valid for the duration of this callback and never aliases the output Vec.
    let output = unsafe { &mut *writer.cast::<Output>() };
    if output.bytes.try_reserve(size).is_err() {
        return 0;
    }
    output
        .bytes
        .extend_from_slice(unsafe { slice::from_raw_parts(data.cast::<u8>(), size) });
    1
}

impl<'engine> OpenPdf<'engine> {
    pub fn load(
        engine: &'engine Pdfium,
        snapshot: &'engine [u8],
        password: Option<&str>,
    ) -> Result<Self, String> {
        let bindings = engine.bindings();
        // SAFETY: OpenPdf keeps the borrowed snapshot alive until after closing its handle.
        let handle = unsafe { bindings.FPDF_LoadMemDocument64(snapshot, password) };
        if handle.is_null() {
            return Err("Could not open the PDF snapshot for editing.".into());
        }
        Ok(Self {
            bindings,
            handle,
            _source: snapshot,
        })
    }

    pub fn save(&self) -> Result<Vec<u8>, String> {
        let mut output = Output {
            writer: FPDF_FILEWRITE {
                version: 1,
                WriteBlock: Some(write_block),
            },
            bytes: Vec::new(),
        };
        // SAFETY: The live document, writer, and its backing Output outlive the synchronous call.
        let saved = unsafe {
            self.bindings
                .FPDF_SaveAsCopy(self.handle, &mut output.writer, 0)
        };
        if !self.bindings.is_true(saved) || output.bytes.is_empty() {
            return Err("Could not serialize the edited PDF.".into());
        }
        Ok(output.bytes)
    }
}
