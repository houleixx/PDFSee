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
    device: Option<Device>,
    progress: &Progress,
) -> Result<(), String> {
    progress.check()?;
    let dc = match device {
        Some(d) => d.create(request.paper, request.landscape, request.output)?,
        None => Printer::choose()?,
    };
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
    for face in request.output.sequence(request.pages.len()) {
        progress.check()?;
        let raster = compose(
            source,
            request.output.face(&request.pages, face),
            geometry.sheet,
            geometry.area,
            dpi,
            request.options,
            request.output,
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

use super::Paper;
use crate::localization::tr;
use pdfsee::print_layout::{Output, Sides};
use windows_sys::Win32::{
    Foundation::HANDLE,
    Graphics::{
        Gdi::*,
        Printing::{
            ClosePrinter, DocumentPropertiesW, EnumPrintersW, GetDefaultPrinterW, OpenPrinterW,
            PRINTER_ENUM_CONNECTIONS, PRINTER_ENUM_LOCAL, PRINTER_INFO_4W,
        },
    },
    Storage::Xps::{DeviceCapabilitiesW, DC_COLORDEVICE, DC_DUPLEX, DC_PAPERS},
};

struct Queue(HANDLE);
impl Drop for Queue {
    fn drop(&mut self) {
        unsafe {
            ClosePrinter(self.0);
        }
    }
}
fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}
fn error() -> String {
    std::io::Error::last_os_error().to_string()
}

pub fn printers() -> Result<Vec<String>, String> {
    let mut bytes = 0;
    let mut count = 0;
    let flags = PRINTER_ENUM_LOCAL | PRINTER_ENUM_CONNECTIONS;
    unsafe {
        EnumPrintersW(
            flags,
            ptr::null(),
            4,
            ptr::null_mut(),
            0,
            &mut bytes,
            &mut count,
        );
        if bytes == 0 {
            return Ok(vec![]);
        }
        let mut buf = vec![0usize; (bytes as usize).div_ceil(mem::size_of::<usize>())];
        if EnumPrintersW(
            flags,
            ptr::null(),
            4,
            buf.as_mut_ptr().cast(),
            bytes,
            &mut bytes,
            &mut count,
        ) == 0
        {
            return Err(error());
        }
        let mut names = Vec::new();
        for p in std::slice::from_raw_parts(buf.as_ptr().cast::<PRINTER_INFO_4W>(), count as usize)
        {
            if p.pPrinterName.is_null() {
                continue;
            }
            let mut len = 0;
            while *p.pPrinterName.add(len) != 0 {
                len += 1;
            }
            names.push(String::from_utf16_lossy(std::slice::from_raw_parts(
                p.pPrinterName,
                len,
            )));
        }
        let mut n = 0;
        GetDefaultPrinterW(ptr::null_mut(), &mut n);
        let mut default = vec![0u16; n as usize];
        if n > 0 && GetDefaultPrinterW(default.as_mut_ptr(), &mut n) != 0 {
            let name = String::from_utf16_lossy(&default[..n as usize - 1]);
            names.sort_by_key(|s| s != &name);
        }
        Ok(names)
    }
}

impl Paper {
    fn code(self) -> i16 {
        (match self {
            Self::A4 => DMPAPER_A4,
            Self::Letter => DMPAPER_LETTER,
            Self::A3 => DMPAPER_A3,
            Self::A5 => DMPAPER_A5,
            Self::B5 => DMPAPER_B5,
        }) as i16
    }
}

// Keep the driver's variable length private data after the public DEVMODEW.
#[derive(Clone)]
pub struct Device {
    pub name: String,
    pub duplex: bool,
    pub color: bool,
    pub papers: Vec<Paper>,
    mode: Vec<u64>,
}
impl Device {
    fn queue(name: &[u16]) -> Result<Queue, String> {
        let mut h = ptr::null_mut();
        if unsafe { OpenPrinterW(name.as_ptr(), &mut h, ptr::null()) } == 0 {
            return Err(error());
        }
        Ok(Queue(h))
    }
    pub fn load(name: String) -> Result<Self, String> {
        let w = wide(&name);
        let h = Self::queue(&w)?;
        let mut mode = Self::buffer(&w, &h)?;
        unsafe {
            if DocumentPropertiesW(
                ptr::null_mut(),
                h.0,
                w.as_ptr(),
                mode.as_mut_ptr().cast(),
                ptr::null(),
                DM_OUT_BUFFER,
            ) != 1
            {
                return Err(error());
            }
            let cap = |id| {
                DeviceCapabilitiesW(
                    w.as_ptr(),
                    ptr::null(),
                    id,
                    ptr::null_mut(),
                    mode.as_ptr().cast(),
                )
            };
            let n = cap(DC_PAPERS);
            let mut papers = vec![];
            if n > 0 {
                let mut ids = vec![0u16; n as usize];
                if DeviceCapabilitiesW(
                    w.as_ptr(),
                    ptr::null(),
                    DC_PAPERS,
                    ids.as_mut_ptr(),
                    mode.as_ptr().cast(),
                ) == n
                {
                    papers = Paper::ALL
                        .into_iter()
                        .filter(|p| ids.contains(&(p.code() as u16)))
                        .collect();
                }
            } else {
                papers = Paper::ALL.to_vec()
            }
            Ok(Self {
                name,
                duplex: cap(DC_DUPLEX) == 1,
                color: cap(DC_COLORDEVICE) != 0,
                papers,
                mode,
            })
        }
    }
    fn buffer(name: &[u16], h: &Queue) -> Result<Vec<u64>, String> {
        let bytes = unsafe {
            DocumentPropertiesW(
                ptr::null_mut(),
                h.0,
                name.as_ptr(),
                ptr::null_mut(),
                ptr::null(),
                0,
            )
        };
        if bytes < mem::size_of::<DEVMODEW>() as i32 {
            return Err(tr("Invalid printer settings", "无法读取打印机设置").into());
        }
        Ok(vec![0; (bytes as usize).div_ceil(8)])
    }
    fn configure(
        &self,
        paper: Paper,
        landscape: bool,
        out: Output,
        prompt: bool,
    ) -> Result<Option<Vec<u64>>, String> {
        let name = wide(&self.name);
        let h = Self::queue(&name)?;
        let mut result = Self::buffer(&name, &h)?;
        if result.len() != self.mode.len() {
            return Err(tr("Refresh printer list", "驱动已变化，请刷新打印机列表").into());
        }
        let mut input = self.mode.clone();
        unsafe {
            let d = &mut *input.as_mut_ptr().cast::<DEVMODEW>();
            d.dmFields &= !(DM_PAPERWIDTH | DM_PAPERLENGTH | DM_FORMNAME);
            d.dmFields |= DM_PAPERSIZE | DM_ORIENTATION | DM_COPIES;
            let spec = &mut d.Anonymous1.Anonymous1;
            spec.dmPaperSize = paper.code();
            spec.dmOrientation = if landscape { 2 } else { 1 };
            spec.dmCopies = 1;
            if self.duplex {
                d.dmFields |= DM_DUPLEX;
                d.dmDuplex = match out.sides {
                    Sides::Long => DMDUP_VERTICAL,
                    Sides::Short => DMDUP_HORIZONTAL,
                    _ => DMDUP_SIMPLEX,
                };
            }
            if self.color {
                d.dmFields |= DM_COLOR;
                d.dmColor = if out.gray {
                    DMCOLOR_MONOCHROME
                } else {
                    DMCOLOR_COLOR
                };
            }
            let flags = DM_IN_BUFFER | DM_OUT_BUFFER | if prompt { DM_IN_PROMPT } else { 0 };
            match DocumentPropertiesW(
                ptr::null_mut(),
                h.0,
                name.as_ptr(),
                result.as_mut_ptr().cast(),
                d,
                flags,
            ) {
                1 => {
                    let accepted = &*result.as_ptr().cast::<DEVMODEW>();
                    if !prompt && self.duplex && accepted.dmDuplex != d.dmDuplex {
                        return Err(tr(
                            "Duplex setting rejected by driver",
                            "驱动未接受所选双面方式，请检查打印机属性",
                        )
                        .into());
                    }
                    Ok(Some(result))
                }
                2 if prompt => Ok(None),
                _ => Err(error()),
            }
        }
    }
    pub fn properties(
        &mut self,
        paper: &mut Paper,
        landscape: &mut bool,
        out: &mut Output,
    ) -> Result<(), String> {
        if let Some(mode) = self.configure(*paper, *landscape, *out, true)? {
            unsafe {
                let d = &*mode.as_ptr().cast::<DEVMODEW>();
                if let Some(p) = self
                    .papers
                    .iter()
                    .find(|p| p.code() == d.Anonymous1.Anonymous1.dmPaperSize)
                {
                    *paper = *p;
                }
                *landscape = d.Anonymous1.Anonymous1.dmOrientation == 2;
                out.gray = !self.color || d.dmColor == DMCOLOR_MONOCHROME;
                if self.duplex {
                    out.sides = match d.dmDuplex {
                        DMDUP_VERTICAL => Sides::Long,
                        DMDUP_HORIZONTAL => Sides::Short,
                        _ => Sides::Single,
                    };
                }
            }
            self.mode = mode;
        }
        Ok(())
    }
    fn create(&self, paper: Paper, landscape: bool, out: Output) -> Result<Printer, String> {
        let mode = self
            .configure(paper, landscape, out, false)?
            .ok_or_else(error)?;
        let dc = unsafe {
            CreateDCW(
                wide("WINSPOOL").as_ptr(),
                wide(&self.name).as_ptr(),
                ptr::null(),
                mode.as_ptr().cast(),
            )
        };
        if dc.is_null() {
            return Err(error());
        }
        let printer = Printer(dc);
        let actual = printer.geometry()?.sheet;
        let expected = paper.size(landscape);
        if (actual.width - expected.width).abs() > 5.
            || (actual.height - expected.height).abs() > 5.
        {
            return Err(tr(
                "Paper size or orientation rejected by driver",
                "打印机不支持当前纸张或方向，请更改设置或使用系统打印",
            )
            .into());
        }
        Ok(printer)
    }
    pub fn printable(&self, paper: Paper, landscape: bool, out: Output) -> Result<Rect, String> {
        Ok(self.create(paper, landscape, out)?.geometry()?.area)
    }
}
