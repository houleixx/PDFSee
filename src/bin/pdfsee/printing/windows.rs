use super::{compose, Document, Progress, Rect, Request, Size};
use image::RgbaImage;
use std::{mem, ptr};
use windows_sys::Win32::{
    Foundation::GlobalFree,
    Graphics::Gdi::{
        DeleteDC, GetDeviceCaps, StretchDIBits, BITMAPINFO, BITMAPINFOHEADER, BI_RGB,
        DIB_RGB_COLORS, HDC, HORZRES, LOGPIXELSX, LOGPIXELSY, PHYSICALHEIGHT, PHYSICALOFFSETX,
        PHYSICALOFFSETY, PHYSICALWIDTH, SRCCOPY, VERTRES,
    },
    Storage::Xps::{AbortDoc, EndDoc, EndPage, StartDocW, StartPage, DOCINFOW},
    UI::Controls::Dialogs::{
        CommDlgExtendedError, PrintDlgW, PD_DISABLEPRINTTOFILE, PD_HIDEPRINTTOFILE, PD_NOPAGENUMS,
        PD_NOSELECTION, PD_RETURNDC, PD_USEDEVMODECOPIESANDCOLLATE, PRINTDLGW,
    },
};

pub(super) fn submit(
    source: &Document<'_>,
    dpi: u16,
    request: &Request,
    title: &str,
    progress: &Progress,
) -> Result<(), String> {
    progress.check()?;
    let dc = Printer::choose()?;
    let geometry = dc.geometry()?;
    let title = title
        .encode_utf16()
        .filter(|&unit| unit != 0)
        .chain([0])
        .collect::<Vec<_>>();
    let info = DOCINFOW {
        cbSize: mem::size_of::<DOCINFOW>() as i32,
        lpszDocName: title.as_ptr(),
        lpszOutput: ptr::null(),
        lpszDatatype: ptr::null(),
        fwType: 0,
    };
    progress.check()?;
    if unsafe { StartDocW(dc.0, &info) } <= 0 {
        return Err("The Windows printer could not start the job.".into());
    }
    let mut spool = Spool {
        printer: &dc,
        open: true,
    };
    for &index in &request.pages {
        progress.check()?;
        let raster = compose(
            source,
            index,
            geometry.sheet,
            geometry.area,
            dpi,
            request.options,
        )?;
        progress.check()?;
        spool.page(&geometry, raster)?;
        progress.advance();
    }
    progress.start_commit()?;
    spool.finish()
}

struct Geometry {
    sheet: Size,
    area: Rect,
    pixels: (i32, i32),
    offset: (i32, i32),
}

struct Printer(HDC);

impl Printer {
    fn choose() -> Result<Self, String> {
        let mut dialog: PRINTDLGW = unsafe { mem::zeroed() };
        dialog.lStructSize = mem::size_of::<PRINTDLGW>() as u32;
        dialog.Flags = PD_RETURNDC
            | PD_NOPAGENUMS
            | PD_NOSELECTION
            | PD_HIDEPRINTTOFILE
            | PD_DISABLEPRINTTOFILE
            | PD_USEDEVMODECOPIESANDCOLLATE;
        dialog.nMinPage = 1;
        dialog.nMaxPage = u16::MAX;
        dialog.nCopies = 1;
        let success = unsafe { PrintDlgW(&mut dialog) };
        let error = (success == 0).then(|| unsafe { CommDlgExtendedError() });
        for handle in [dialog.hDevMode, dialog.hDevNames] {
            if !handle.is_null() {
                unsafe { GlobalFree(handle) };
            }
        }
        if let Some(error) = error {
            if !dialog.hDC.is_null() {
                unsafe { DeleteDC(dialog.hDC) };
            }
            return Err(if error == 0 {
                crate::background::CANCELED_MESSAGE.into()
            } else {
                format!("Windows could not open printer settings (0x{error:04x}).")
            });
        }
        if dialog.hDC.is_null() {
            Err("Windows did not return a printer device.".into())
        } else {
            Ok(Self(dialog.hDC))
        }
    }

    fn geometry(&self) -> Result<Geometry, String> {
        let caps = |index| unsafe { GetDeviceCaps(self.0, index as i32) };
        let (dpi_x, dpi_y) = (caps(LOGPIXELSX), caps(LOGPIXELSY));
        let (width, height) = (caps(PHYSICALWIDTH), caps(PHYSICALHEIGHT));
        let (print_width, print_height) = (caps(HORZRES), caps(VERTRES));
        let (left, top) = (caps(PHYSICALOFFSETX), caps(PHYSICALOFFSETY));
        if [dpi_x, dpi_y, width, height, print_width, print_height]
            .into_iter()
            .any(|value| value <= 0)
            || left < 0
            || top < 0
            || left.saturating_add(print_width) > width
            || top.saturating_add(print_height) > height
        {
            return Err("Windows reported an invalid printable area.".into());
        }
        let x = |pixel: i32| f64::from(pixel) * 72.0 / f64::from(dpi_x);
        let y = |pixel: i32| f64::from(pixel) * 72.0 / f64::from(dpi_y);
        Ok(Geometry {
            sheet: Size {
                width: x(width),
                height: y(height),
            },
            area: Rect {
                x: x(left),
                y: y(height - top - print_height),
                size: Size {
                    width: x(print_width),
                    height: y(print_height),
                },
            },
            pixels: (width, height),
            offset: (left, top),
        })
    }
}

impl Drop for Printer {
    fn drop(&mut self) {
        unsafe { DeleteDC(self.0) };
    }
}

struct Spool<'a> {
    printer: &'a Printer,
    open: bool,
}

impl Spool<'_> {
    fn page(&self, geometry: &Geometry, raster: RgbaImage) -> Result<(), String> {
        let dc = self.printer.0;
        let width = raster.width() as i32;
        let height = raster.height() as i32;
        let mut pixels = raster.into_raw();
        for pixel in pixels.chunks_exact_mut(4) {
            pixel.swap(0, 2);
        }
        let mut bitmap: BITMAPINFO = unsafe { mem::zeroed() };
        bitmap.bmiHeader.biSize = mem::size_of::<BITMAPINFOHEADER>() as u32;
        bitmap.bmiHeader.biWidth = width;
        bitmap.bmiHeader.biHeight = -height;
        bitmap.bmiHeader.biPlanes = 1;
        bitmap.bmiHeader.biBitCount = 32;
        bitmap.bmiHeader.biCompression = BI_RGB;
        if unsafe { StartPage(dc) } <= 0 {
            return Err("The Windows printer could not start a page.".into());
        }
        let lines = unsafe {
            StretchDIBits(
                dc,
                -geometry.offset.0,
                -geometry.offset.1,
                geometry.pixels.0,
                geometry.pixels.1,
                0,
                0,
                width,
                height,
                pixels.as_ptr().cast(),
                &bitmap,
                DIB_RGB_COLORS,
                SRCCOPY,
            )
        };
        if lines <= 0 || unsafe { EndPage(dc) } <= 0 {
            return Err("The Windows printer could not render a page.".into());
        }
        Ok(())
    }

    fn finish(&mut self) -> Result<(), String> {
        if unsafe { EndDoc(self.printer.0) } <= 0 {
            return Err("The Windows printer could not finish the job.".into());
        }
        self.open = false;
        Ok(())
    }
}

impl Drop for Spool<'_> {
    fn drop(&mut self) {
        if self.open {
            unsafe { AbortDoc(self.printer.0) };
        }
    }
}
