use super::highlight;
use pdfium_render::prelude::*;
use sha2::{Digest, Sha256};
use std::fs::{File, OpenOptions};
use std::io::{self, Read, Seek, Write};
use std::path::{Path, PathBuf};

use zeroize::Zeroizing;

#[derive(Clone, Default, PartialEq, Eq)]
pub struct Password(Zeroizing<String>);

impl From<&str> for Password {
    fn from(value: &str) -> Self {
        Self::from(value.to_owned())
    }
}
impl From<String> for Password {
    fn from(value: String) -> Self {
        Self(Zeroizing::new(value))
    }
}
impl std::ops::Deref for Password {
    type Target = str;
    fn deref(&self) -> &str {
        &self.0
    }
}
impl Password {
    pub fn as_str(&self) -> &str {
        self
    }
    pub fn edit(&mut self) -> &mut String {
        &mut self.0
    }
}

// Moving the Vec into Arc preserves its allocation. Each PDFium handle owns
// a separate Cursor, so neither document borrows the other or the live file.
#[derive(Clone)]
pub struct SharedBytes(std::sync::Arc<Vec<u8>>);
impl From<Vec<u8>> for SharedBytes {
    fn from(bytes: Vec<u8>) -> Self {
        Self(std::sync::Arc::new(bytes))
    }
}
impl AsRef<[u8]> for SharedBytes {
    fn as_ref(&self) -> &[u8] {
        self.0.as_slice()
    }
}

pub(super) const LARGE_INPUT: u64 = 2 * 1024 * 1024 * 1024;

pub(super) fn open_input(path: &Path) -> io::Result<(File, u64)> {
    let validate = |metadata: std::fs::Metadata| {
        if !metadata.is_file() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                super::localization::tr("Select a regular PDF file.", "请选择普通 PDF 文件。"),
            ));
        }
        Ok(metadata.len())
    };
    validate(path.metadata()?)?;
    let mut options = OpenOptions::new();
    options.read(true);
    #[cfg(any(target_os = "macos", target_os = "linux"))]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(rustix::fs::OFlags::NONBLOCK.bits() as i32);
    }
    let file = options.open(path)?;
    let len = validate(file.metadata()?)?;
    Ok((file, len))
}

fn changed_input() -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidData,
        super::localization::tr(
            "File size changed while reading. Reopen the PDF.",
            "读取期间文件大小发生变化，请重新打开 PDF。",
        ),
    )
}

pub(super) fn read_input(path: &Path) -> io::Result<Vec<u8>> {
    read_exact_input(open_input(path)?)
}

// Bound reads by the file handle's initial size, even if a writer keeps appending.
fn read_exact_input((mut file, len): (File, u64)) -> io::Result<Vec<u8>> {
    let mut bytes = Vec::new();
    let size = usize::try_from(len).map_err(io::Error::other)?;
    bytes.try_reserve_exact(size).map_err(|_| {
        io::Error::other(super::localization::tr(
            "Not enough memory to open this PDF.",
            "可用内存不足，无法打开此 PDF。",
        ))
    })?;
    (&mut file).take(len).read_to_end(&mut bytes)?;
    if bytes.len() != size || file.read(&mut [0])? != 0 {
        return Err(changed_input());
    }
    Ok(bytes)
}

pub(super) fn apply_opening_password(
    document: &mut lopdf::Document,
    snapshot: &[u8],
    password: Option<&str>,
) -> Result<(), String> {
    use lopdf::{
        encryption::crypt_filters::{Aes256CryptFilter, CryptFilter},
        EncryptionState, EncryptionVersion, Permissions,
    };
    use std::{collections::BTreeMap, sync::Arc};

    let permissions = document
        .encryption_state
        .as_ref()
        .map_or_else(Permissions::all, EncryptionState::permissions);
    // Permissions may require a security handler even when opening is unrestricted.
    if password.is_some() || permissions != Permissions::all() {
        let mut key = Zeroizing::new([0; 32]);
        getrandom::fill(&mut *key).map_err(message)?;
        let mut owner_secret = Zeroizing::new([0; 32]);
        getrandom::fill(&mut *owner_secret).map_err(message)?;
        let owner_password = Zeroizing::new(format!("{:x}", Sha256::digest(&*owner_secret)));
        if !document.trailer.has(b"ID") {
            let id = lopdf::Object::string_literal(Sha256::digest(snapshot)[..16].to_vec());
            document.trailer.set("ID", vec![id.clone(), id]);
        }
        if document.version.as_str() < "1.7" {
            document.version = "1.7".into();
        }
        let filter: Arc<dyn CryptFilter> = Arc::new(Aes256CryptFilter);
        let encryption = EncryptionState::try_from(EncryptionVersion::V5 {
            encrypt_metadata: true,
            crypt_filters: BTreeMap::from([(b"StdCF".to_vec(), filter)]),
            file_encryption_key: &*key,
            stream_filter: b"StdCF".to_vec(),
            string_filter: b"StdCF".to_vec(),
            owner_password: &owner_password,
            user_password: password.unwrap_or_default(),
            permissions,
        })
        .map_err(message)?;
        document.encrypt(&encryption).map_err(message)?;
    }
    Ok(())
}

pub fn load_engine() -> Result<Pdfium, String> {
    if let Some(path) = std::env::var_os("PDFSEE_PDFIUM_PATH") {
        return Pdfium::bind_to_library(path)
            .map(Pdfium::new)
            .map_err(|error| format!("Cannot load PDFSEE_PDFIUM_PATH: {error}"));
    }

    let executable = std::env::current_exe().map_err(|error| error.to_string())?;
    let directory = executable
        .parent()
        .ok_or("Cannot determine the application's directory.")?;
    #[cfg(target_os = "macos")]
    if directory.ends_with("Contents/MacOS") {
        if let Some(contents) = directory.parent() {
            let library =
                Pdfium::pdfium_platform_library_name_at_path(&contents.join("Frameworks"));
            if library.is_file() {
                return Pdfium::bind_to_library(&library)
                    .map(Pdfium::new)
                    .map_err(|error| format!("Cannot load bundled PDFium: {error}"));
            }
        }
    }
    let library = Pdfium::pdfium_platform_library_name_at_path(directory);
    Pdfium::bind_to_library(&library)
        .or_else(|_| Pdfium::bind_to_system_library())
        .map(Pdfium::new)
        .map_err(|error| {
            format!(
                "Cannot load PDFium. Place {} beside the application or set PDFSEE_PDFIUM_PATH.\n{error}",
                Pdfium::pdfium_platform_library_name().to_string_lossy()
            )
        })
}

pub struct RenderedPage {
    pub size: [usize; 2],
    pub pixels: Vec<u8>,
}

pub type SearchRect = [(i32, i32); 2];

#[derive(Debug, PartialEq, Eq)]
pub enum LinkTarget {
    Page(u16),
    Web(url::Url),
}

impl LinkTarget {
    fn web(uri: &str) -> Option<Self> {
        if uri.chars().any(char::is_control) {
            return None;
        }
        let url = url::Url::parse(uri).ok()?;
        (matches!(url.scheme(), "http" | "https")
            && url.has_host()
            && url.username().is_empty()
            && url.password().is_none())
        .then_some(Self::Web(url))
    }
}

pub struct TextSelection {
    pub text: String,
    pub rectangles: Vec<SearchRect>,
}

pub struct Bookmark {
    pub title: String,
    pub page: Option<u16>,
    pub depth: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SourceVersion([u8; 32]);

impl SourceVersion {
    pub fn read(path: &Path) -> io::Result<Self> {
        let (mut file, len) = open_input(path)?;
        let mut reader = (&mut file).take(len);
        let version = Self::from_reader(&mut reader)?;
        if reader.limit() != 0 || file.read(&mut [0])? != 0 {
            return Err(changed_input());
        }
        Ok(version)
    }

    pub(super) fn from_reader(mut reader: impl Read) -> io::Result<Self> {
        let mut hasher = Sha256::new();
        let mut buffer = [0; 64 * 1024];
        loop {
            let count = reader.read(&mut buffer)?;
            if count == 0 {
                return Ok(Self(hasher.finalize().into()));
            }
            hasher.update(&buffer[..count]);
        }
    }
}

pub struct UndoSnapshot(File);

impl UndoSnapshot {
    // Keep the same temporary snapshot alive beyond the bounded undo queue.
    // restore() rewinds the file before each read.
    pub(super) fn try_clone(&self) -> Result<Self, String> {
        self.0.try_clone().map(Self).map_err(|e| e.to_string())
    }

    pub fn restore<'engine>(
        &mut self,
        engine: &'engine Pdfium,
        password: Option<&str>,
    ) -> Result<Document<'engine>, String> {
        self.0.rewind().map_err(|error| error.to_string())?;
        let mut bytes = Vec::new();
        self.0
            .read_to_end(&mut bytes)
            .map_err(|error| error.to_string())?;
        engine
            .load_pdf_from_byte_vec(bytes, password)
            .map(Document)
            .map_err(message)
    }
}

pub struct Document<'engine>(PdfDocument<'engine>);

impl<'engine> Document<'engine> {
    pub fn open(
        engine: &'engine Pdfium,
        path: &Path,
        password: Option<&str>,
    ) -> Result<Self, PdfiumError> {
        let bytes = read_input(path).map_err(PdfiumError::IoError)?;
        engine.load_pdf_from_byte_vec(bytes, password).map(Self)
    }

    pub(super) fn read_tracked(
        input: (File, u64),
    ) -> Result<(Vec<u8>, SourceVersion), PdfiumError> {
        let bytes = read_exact_input(input).map_err(PdfiumError::IoError)?;
        let version = SourceVersion(Sha256::digest(&bytes).into());
        Ok((bytes, version))
    }

    #[cfg(test)]
    pub fn open_tracked(
        engine: &'engine Pdfium,
        path: &Path,
        password: Option<&str>,
    ) -> Result<(Self, SourceVersion), PdfiumError> {
        let (bytes, version) = Self::read_tracked(open_input(path).map_err(PdfiumError::IoError)?)?;
        let document = engine.load_pdf_from_byte_vec(bytes, password)?;
        Ok((Self(document), version))
    }

    pub(super) fn raw(&self) -> &PdfDocument<'engine> {
        &self.0
    }

    pub fn text_matrix(
        &self,
        index: u16,
        view: crate::page_view::PageView,
        size: eframe::egui::Vec2,
    ) -> Result<[f32; 6], String> {
        let page = self.0.pages().get(index.into()).map_err(message)?;
        let config = reader_render_config();
        let map = |at| {
            let (x, y) = view.pixel_at(at);
            page.pixels_to_points(x, y, &config)
                .map(|(x, y)| eframe::egui::vec2(x.value, y.value))
                .map_err(message)
        };
        let origin = map(view.rect.min)?;
        let x = (map(view.rect.right_top())? - origin) / size.x;
        let y = (origin - map(view.rect.left_bottom())?) / size.y;
        Ok([x.x, x.y, y.x, y.y, origin.x, origin.y])
    }
    pub fn link_target(&self, index: u16, point: (i32, i32)) -> Option<LinkTarget> {
        let page = self.0.pages().get(index.into()).ok()?;
        let (x, y) = page
            .pixels_to_points(point.0, point.1, &reader_render_config())
            .ok()?;
        let links = page.links();
        let link = links.link_at_point(x, y)?;
        match link.action() {
            Some(PdfAction::Uri(action)) => LinkTarget::web(&action.uri().ok()?),
            None | Some(PdfAction::LocalDestination(_)) => {
                let target = u16::try_from(link.destination()?.page_index().ok()?).ok()?;
                (target < self.page_count()).then_some(LinkTarget::Page(target))
            }
            Some(_) => None,
        }
    }

    pub fn page_count(&self) -> u16 {
        self.0.pages().len().clamp(0, i32::from(u16::MAX)) as u16
    }

    pub fn render(&self, index: u16) -> Result<RenderedPage, PdfiumError> {
        Ok(rgba_page(self.render_image(index)?))
    }

    pub(super) fn render_watermark_preview(
        &self,
        index: u16,
    ) -> Result<image::RgbaImage, PdfiumError> {
        let page = self.0.pages().get(index.into())?;
        let config = PdfRenderConfig::new()
            .set_target_width(870)
            .set_maximum_height(1233);
        let bitmap = page.render_with_config(&config)?;
        Ok(bitmap.as_image()?.into_rgba8())
    }

    pub(super) fn render_reader(&self, index: u16) -> Result<RenderedPage, PdfiumError> {
        self.render_reader_page(index, false)
    }

    pub(super) fn render_reader_page(
        &self,
        index: u16,
        compact: bool,
    ) -> Result<RenderedPage, PdfiumError> {
        self.render_reader_with_notes(index, compact)
            .map(|(image, _)| image)
    }

    pub(super) fn render_reader_with_notes(
        &self,
        index: u16,
        compact: bool,
    ) -> Result<(RenderedPage, Vec<NoteHit>), PdfiumError> {
        let page = self.0.pages().get(index.into())?;
        self.render_reader_with_config(&page, reader_page_config(compact))
    }

    pub(super) fn render_screen(
        &self,
        index: u16,
        [width, height]: [i32; 2],
    ) -> Result<RenderedPage, PdfiumError> {
        let screen_config = || PdfRenderConfig::new().set_target_size(width, height);
        let config = screen_config();
        let page = self.0.pages().get(index.into())?;
        let (mut rendered, _) = self.render_reader_with_config(&page, screen_config())?;
        let regions = page.objects().iter().filter_map(|object| {
            let text = object.as_text_object()?;
            let color = text.fill_color().ok()?;
            if !text.is_visible()
                || [color.red(), color.green(), color.blue(), color.alpha()] != [0, 0, 0, 255]
            {
                return None;
            }
            rect_to_pixels(&page, text.bounds().ok()?.to_rect(), &config).ok()
        });
        sharpen_text_edges(&mut rendered, regions);
        Ok(rendered)
    }

    fn render_reader_with_config(
        &self,
        page: &PdfPage<'_>,
        config: PdfRenderConfig,
    ) -> Result<(RenderedPage, Vec<NoteHit>), PdfiumError> {
        let notes = self
            .note_hits_with_config(page, &config)
            .unwrap_or_default();
        let mut rendered = page.render_with_config(&config)?.as_image()?.into_rgba8();
        if notes.is_empty() {
            return Ok((rgba_page(rendered.into()), notes));
        }
        let clean = page
            .render_with_config(&config.render_annotations(false))?
            .as_image()?
            .into_rgba8();
        for note in &notes {
            let [(x1, y1), (x2, y2)] = note.bounds;
            let left = x1.min(x2).max(0) as u32;
            let top = y1.min(y2).max(0) as u32;
            let right = (x1.max(x2).max(0) as u32).min(rendered.width());
            let bottom = (y1.max(y2).max(0) as u32).min(rendered.height());
            if left >= right || top >= bottom {
                continue;
            }
            // PDFium can paint the native note outline just outside its annotation bounds.
            const OUTLINE_PADDING: u32 = 4;
            let clean_left = left.saturating_sub(OUTLINE_PADDING);
            let clean_top = top.saturating_sub(OUTLINE_PADDING);
            let clean_right = (right + OUTLINE_PADDING).min(rendered.width());
            let clean_bottom = (bottom + OUTLINE_PADDING).min(rendered.height());
            let base = image::imageops::crop_imm(
                &clean,
                clean_left,
                clean_top,
                clean_right - clean_left,
                clean_bottom - clean_top,
            )
            .to_image();
            image::imageops::replace(&mut rendered, &base, clean_left.into(), clean_top.into());
        }
        Ok((rgba_page(rendered.into()), notes))
    }

    pub fn thumbnail(&self, index: u16) -> Result<RenderedPage, PdfiumError> {
        let page = self.0.pages().get(index.into())?;
        let config = PdfRenderConfig::new()
            .set_target_width(156)
            .set_maximum_height(144)
            .render_annotations(false);
        let bitmap = page.render_with_config(&config)?;
        Ok(rgba_page(bitmap.as_image()?))
    }

    pub fn signed(&self) -> bool {
        !self.0.signatures().is_empty()
    }

    pub fn bookmarks(&self) -> Vec<Bookmark> {
        let mut depths = std::collections::HashMap::new();
        self.0
            .bookmarks()
            .iter()
            .filter_map(|entry| {
                let depth = entry
                    .parent()
                    .and_then(|item| depths.get(&item).copied())
                    .map_or(0, |parent: usize| parent.saturating_add(1));
                let title = entry.title();
                let page = entry
                    .destination()
                    .and_then(|destination| destination.page_index().ok())
                    .or_else(|| {
                        entry
                            .action()?
                            .as_local_destination_action()?
                            .destination()
                            .ok()?
                            .page_index()
                            .ok()
                    })
                    .and_then(|page| u16::try_from(page).ok())
                    .filter(|&page| page < self.page_count());
                depths.insert(entry, depth);
                Some(Bookmark {
                    title: title?,
                    page,
                    depth,
                })
            })
            .collect()
    }

    pub fn render_image(&self, index: u16) -> Result<image::DynamicImage, PdfiumError> {
        let page = self.0.pages().get(index.into())?;
        let bitmap = page.render_with_config(&reader_render_config())?;
        bitmap.as_image()
    }

    pub fn print_raster(&self, index: u16, dpi: f64) -> Result<image::DynamicImage, PdfiumError> {
        let page = self.0.pages().get(index.into())?;
        let (width, height) = (
            f64::from(page.width().value),
            f64::from(page.height().value),
        );
        if !width.is_finite() || !height.is_finite() || width <= 0.0 || height <= 0.0 {
            return Err(PdfiumError::ImageSizeOutOfBounds);
        }
        let scale = (dpi / 72.0)
            .min(5000.0 / width.max(height))
            .min((16_000_000.0 / (width * height)).sqrt());
        let pixels = (width * scale).floor().max(1.0) as i32;
        let bitmap = page.render_with_config(
            &PdfRenderConfig::new()
                .set_target_width(pixels)
                .set_maximum_height(5000)
                .use_print_quality(true),
        )?;
        bitmap.as_image()
    }

    #[cfg(target_os = "macos")]
    pub(super) fn can_print_native_snapshot(&self) -> bool {
        matches!(
            self.0.permissions().security_handler_revision(),
            Ok(PdfSecurityHandlerRevision::Unprotected)
        )
    }

    pub fn snapshot_for_printing(&self) -> Result<(Vec<u8>, u16), String> {
        let permissions = self.0.permissions();
        let dpi = match permissions.can_print_high_quality() {
            Ok(true) => 300,
            Ok(false) if permissions.can_print_only_low_quality().map_err(message)? => 150,
            Ok(false) => return Err("This PDF does not allow printing.".into()),
            Err(PdfiumError::UnknownPdfSecurityHandlerRevision) => {
                // The binding currently does not expose revision 5 or 6 permissions.
                let snapshot = self.0.save_to_bytes().map_err(message)?;
                let parsed = lopdf::Document::load_mem(&snapshot).map_err(message)?;
                let bits = match parsed.encryption_state {
                    Some(ref state) => state.permissions(),
                    None => {
                        let encryption = parsed.get_encrypted().map_err(message)?;
                        let raw = encryption
                            .get(b"P")
                            .and_then(lopdf::Object::as_i64)
                            .map_err(message)?;
                        lopdf::Permissions::from_bits_truncate(raw as u64)
                    }
                };
                if !bits.contains(lopdf::Permissions::PRINTABLE) {
                    return Err("This PDF does not allow printing.".into());
                }
                let dpi = if bits.contains(lopdf::Permissions::PRINTABLE_IN_HIGH_QUALITY) {
                    300
                } else {
                    150
                };
                return Ok((snapshot, dpi));
            }
            Err(error) => return Err(message(error)),
        };
        Ok((self.0.save_to_bytes().map_err(message)?, dpi))
    }

    pub fn page_size(&self, index: u16) -> Result<(f64, f64), PdfiumError> {
        let page = self.0.pages().get(index.into())?;
        Ok((
            f64::from(page.width().value),
            f64::from(page.height().value),
        ))
    }

    pub(super) fn reader_page_sizes(&self) -> Vec<eframe::egui::Vec2> {
        self.reader_sizes_until(|| false)
    }

    pub(super) fn reader_sizes_until(
        &self,
        cancelled: impl Fn() -> bool,
    ) -> Vec<eframe::egui::Vec2> {
        let pages = self.0.pages();
        // Keep layout indices within the same range as page_count and navigation.
        (0..i32::from(self.page_count()))
            .take_while(|index| index % 64 != 0 || !cancelled())
            .map(|index| {
                pages
                    .page_size(index)
                    .ok()
                    .map(|size| eframe::egui::vec2(size.width().value, size.height().value))
                    .filter(|size| {
                        size.x.is_finite() && size.y.is_finite() && size.x > 0.0 && size.y > 0.0
                    })
                    .unwrap_or_else(|| eframe::egui::vec2(595.0, 842.0))
            })
            .collect()
    }

    #[cfg(any(windows, target_os = "linux"))]
    pub(super) fn render_reader_preview(&self, index: u16) -> Result<RenderedPage, PdfiumError> {
        let page = self.0.pages().get(index.into())?;
        let config = reader_page_config(true);
        let bitmap = page.render_with_config(&config)?;
        Ok(rgba_page(bitmap.as_image()?))
    }

    pub fn page_text(&self, index: u16) -> Result<String, PdfiumError> {
        let page = self.0.pages().get(index.into())?;
        let text = page.text()?.all();
        Ok(text)
    }

    fn needs_ocr(&self, index: u16) -> Result<bool, PdfiumError> {
        let page = self.0.pages().get(index.into())?;
        let text = page.text()?;
        Ok(text.all().trim().is_empty()
            || text.chars().iter().any(|character| {
                // pdfium-render 0.9.7 reverses the documented meaning of this API's 0/1 result.
                character
                    .has_unicode_map_error()
                    .is_ok_and(|has_error| !has_error)
            }))
    }

    pub(super) fn prepare_ocr(
        &self,
        index: u16,
        available: bool,
    ) -> Result<Option<image::DynamicImage>, String> {
        if self.check_extraction().is_err() || !self.needs_ocr(index).map_err(message)? {
            return Ok(None);
        }
        if !available {
            return Err(super::localization::tr(
                "Text recognition is unavailable. You can still read this PDF.",
                "文字识别暂不可用，仍可正常阅读此 PDF。",
            )
            .into());
        }
        self.render_image(index).map(Some).map_err(message)
    }

    pub(super) fn reader_snapshot(&self) -> Result<Vec<u8>, PdfiumError> {
        self.0.save_to_bytes()
    }

    pub(super) fn watermark_snapshot(&self) -> Result<Vec<u8>, String> {
        if !self
            .0
            .permissions()
            .can_modify_document_content()
            .map_err(message)?
        {
            return Err("This PDF does not allow this edit.".into());
        }
        self.0.save_to_bytes().map_err(message)
    }

    pub(super) fn apply_copy_plan(
        &self,
        plan: &super::watermark::CopyPlan,
        pages: &[u16],
        progress: &super::background::Progress,
    ) -> Result<(), String> {
        plan.apply(&self.0, pages, progress)
    }

    pub fn export_snapshot(&self) -> Result<Vec<u8>, String> {
        self.check_extraction()?;
        self.0.save_to_bytes().map_err(message)
    }

    pub fn from_shared(
        engine: &'engine Pdfium,
        bytes: SharedBytes,
        password: Option<&str>,
    ) -> Result<Self, PdfiumError> {
        // PDFium's custom file accessor stores the length in C unsigned long.
        // On Windows use its 64-bit memory loader if the length would truncate.
        #[cfg(windows)]
        if bytes.as_ref().len() > u32::MAX as usize {
            let mut owned = Vec::new();
            owned
                .try_reserve_exact(bytes.as_ref().len())
                .map_err(|e| PdfiumError::IoError(io::Error::other(e)))?;
            owned.extend_from_slice(bytes.as_ref());
            return Self::from_snapshot(engine, owned, password);
        }
        engine
            .load_pdf_from_reader(io::Cursor::new(bytes), password)
            .map(Self)
    }

    pub fn from_snapshot(
        engine: &'engine Pdfium,
        bytes: Vec<u8>,
        password: Option<&str>,
    ) -> Result<Self, PdfiumError> {
        engine.load_pdf_from_byte_vec(bytes, password).map(Self)
    }

    pub fn page_contains(&self, index: u16, query: &str) -> Result<bool, PdfiumError> {
        let page = self.0.pages().get(index.into())?;
        let text = page.text()?;
        let search = text.search(query, &PdfSearchOptions::new())?;
        Ok(search.find_next().is_some())
    }

    pub fn search_hits(
        &self,
        index: u16,
        query: &str,
    ) -> Result<Vec<Vec<SearchRect>>, PdfiumError> {
        let page = self.0.pages().get(index.into())?;
        let text = page.text()?;
        let search = text.search(query, &PdfSearchOptions::new())?;
        let config = reader_render_config();
        let mut matches = Vec::new();
        let mut remaining = 2_000;
        for hit in search.iter(PdfSearchDirection::SearchForward) {
            let rectangles = hit
                .iter()
                .take(remaining)
                .map(|segment| {
                    let bounds = segment.bounds();
                    Ok([
                        page.points_to_pixels(bounds.left(), bounds.top(), &config)?,
                        page.points_to_pixels(bounds.right(), bounds.bottom(), &config)?,
                    ])
                })
                .collect::<Result<Vec<_>, PdfiumError>>()?;
            if !rectangles.is_empty() {
                remaining -= rectangles.len();
                matches.push(rectangles);
                if remaining == 0 {
                    break;
                }
            }
        }
        Ok(matches)
    }

    pub fn select_text(
        &self,
        index: u16,
        [start, end]: SearchRect,
    ) -> Result<Option<TextSelection>, String> {
        self.check_extraction()?;
        let page = self
            .0
            .pages()
            .get(index.into())
            .map_err(|error| error.to_string())?;
        let text = page.text().map_err(|error| error.to_string())?;
        let characters = text.chars();
        let config = reader_render_config();
        let hit = |(x, y)| {
            let (x, y) = page.pixels_to_points(x, y, &config).ok()?;
            characters
                .get_char_near_point(x, PdfPoints::new(4.0), y, PdfPoints::new(4.0))
                .map(|character| character.index())
        };
        let (Some(first), Some(last)) = (hit(start), hit(end)) else {
            return Ok(None);
        };
        let start = first.min(last);
        let end = first.max(last);
        let selected = (start..=end)
            .filter_map(|index| characters.get(index).ok()?.unicode_char())
            .collect();
        let rectangles = text
            .segments_subset(start, end - start + 1)
            .iter()
            .map(|segment| {
                let bounds = segment.bounds();
                Ok([
                    page.points_to_pixels(bounds.left(), bounds.top(), &config)?,
                    page.points_to_pixels(bounds.right(), bounds.bottom(), &config)?,
                ])
            })
            .collect::<Result<Vec<_>, PdfiumError>>()
            .map_err(|error| error.to_string())?;
        Ok(Some(TextSelection {
            text: selected,
            rectangles: highlight::join_line_rectangles(&rectangles),
        }))
    }

    // Avoid serializing a large document on clicks outside page images.
    pub(super) fn has_image_at(&self, index: u16, point: (i32, i32)) -> bool {
        let Ok(page) = self.0.pages().get(index.into()) else {
            return false;
        };
        let Ok((x, y)) = page.pixels_to_points(point.0, point.1, &reader_render_config()) else {
            return false;
        };
        let hit = page.objects().iter().any(|object| {
            object.as_image_object().is_some()
                && object.bounds().is_ok_and(|b| b.to_rect().contains(x, y))
        });
        hit
    }

    pub fn has_text_at(&self, index: u16, point: (i32, i32)) -> Result<bool, String> {
        self.check_extraction()?;
        let page = self
            .0
            .pages()
            .get(index.into())
            .map_err(|error| error.to_string())?;
        let (x, y) = page
            .pixels_to_points(point.0, point.1, &reader_render_config())
            .map_err(|error| error.to_string())?;
        let text = page.text().map_err(|error| error.to_string())?;
        Ok(text
            .chars()
            .get_char_near_point(x, PdfPoints::new(4.0), y, PdfPoints::new(4.0))
            .is_some())
    }

    pub fn export_png(&self, index: u16, path: &Path) -> Result<(), String> {
        self.check_extraction()?;
        let image = self
            .render_image(index)
            .map_err(|error| error.to_string())?;
        write_output(path, |file| {
            image
                .write_to(file, image::ImageFormat::Png)
                .map_err(|error| error.to_string())
        })
    }

    pub fn export_docx(&self, path: &Path) -> Result<(), String> {
        self.check_extraction()?;
        let mut pages = Vec::new();
        let mut total_bytes = 0;
        for page in self.0.pages().iter() {
            let text = page.text().map_err(|error| error.to_string())?.all();
            total_bytes += text.len();
            if total_bytes > 256 * 1024 * 1024 {
                return Err("The document exceeds the Word export text limit.".into());
            }
            pages.push(text);
        }
        let bytes = pdfsee::ooxml::docx(&pages)?;
        write_output(path, |file| {
            file.write_all(&bytes).map_err(|error| error.to_string())
        })
    }

    pub fn copy_pages<'copy>(
        &self,
        engine: &'copy Pdfium,
        pages: &[usize],
    ) -> Result<PdfDocument<'copy>, String> {
        if u16::try_from(pages.len()).is_err() {
            return Err("Too many pages for a single export.".into());
        }
        let range = pages
            .iter()
            .map(|index| (index + 1).to_string())
            .collect::<Vec<_>>()
            .join(",");
        let mut result = engine.create_new_pdf().map_err(|error| error.to_string())?;
        result
            .pages_mut()
            .copy_pages_from_document(&self.0, &range, 0)
            .map_err(|error| error.to_string())?;
        if usize::try_from(result.pages().len()).ok() != Some(pages.len()) {
            return Err("The export did not contain all requested pages.".into());
        }
        Ok(result)
    }

    pub(super) fn check_compression(&self) -> Result<(), String> {
        if !matches!(
            self.0.permissions().security_handler_revision(),
            Ok(PdfSecurityHandlerRevision::Unprotected)
        ) || !self.0.signatures().is_empty()
        {
            return Err(super::localization::tr(
                "Encrypted or signed PDFs cannot be compressed.",
                "暂不支持压缩加密或已签名的 PDF。",
            )
            .into());
        }
        self.check_extraction()
    }

    pub(super) fn check_extraction(&self) -> Result<(), String> {
        if !self
            .0
            .permissions()
            .can_extract_text_and_graphics()
            .map_err(|error| error.to_string())?
        {
            return Err("This PDF does not allow text extraction.".into());
        }
        Ok(())
    }
}

#[derive(Clone, Copy)]
pub enum Edit<'a> {
    TextBox(super::text_box::Change<'a>),
    InsertSeal(&'a super::watermark::InsertSeal),
    AddNote {
        point: (i32, i32),
        text: &'a str,
    },
    UpdateNote {
        index: usize,
        text: &'a str,
    },
    DragNote {
        index: usize,
        from: (i32, i32),
        to: (i32, i32),
    },
    RemoveAnnotation {
        index: usize,
    },
    RecolorHighlight {
        index: usize,
        color: highlight::Color,
    },
    Highlight {
        rectangles: &'a [SearchRect],
        color: highlight::Color,
    },
    Watermark {
        pages: &'a [u16],
        stamp: &'a super::watermark::Stamp,
        seal: Option<&'a super::watermark::SealLayout>,
        angle: i16,
        tiled: bool,
    },
    DeletePage(u16),
    RotatePage,
    MovePage(super::page_order::PageMove),
    RotateAt(u16),
    InsertSized {
        gap: u16,
        paths: &'a [PathBuf],
        paper: super::image_convert::InsertPaper,
    },
    InsertFiles {
        gap: u16,
        paths: &'a [PathBuf],
    },
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum EditScope {
    Annotation,
    PageContent,
    Document,
}

impl Edit<'_> {
    pub(super) fn scope(self) -> EditScope {
        match self {
            Self::InsertSeal(_) => EditScope::PageContent,
            Self::DeletePage(_)
            | Self::RotatePage
            | Self::RotateAt(_)
            | Self::InsertSized { .. }
            | Self::MovePage(_)
            | Self::InsertFiles { .. }
            | Self::TextBox(_)
            | Self::Watermark { .. } => EditScope::Document,
            _ => EditScope::Annotation,
        }
    }

    pub fn visible_page(self, current: u16, previous_count: u16, count: u16) -> u16 {
        match self {
            Self::MovePage(movement) => movement.relocated(current),
            Self::DeletePage(page) if page < current => current - 1,
            Self::InsertFiles { gap, .. } | Self::InsertSized { gap, .. } if gap <= current => {
                current + (count - previous_count)
            }
            _ => current.min(count - 1),
        }
    }
}

#[derive(Default)]
pub struct Annotation {
    pub excerpt: String,
    pub color: Option<[u8; 3]>,
    pub position: Option<f32>,
    pub index: usize,
    pub note: Option<String>,
    pub editable: bool,
}

pub struct NoteHit {
    pub index: usize,
    pub bounds: SearchRect,
    pub draggable: bool,
}

fn new_note_bounds(
    page: &PdfPage<'_>,
    (x, y): (i32, i32),
    config: &PdfRenderConfig,
) -> Result<PdfRect, PdfiumError> {
    let (x, y) = page.pixels_to_points(x, y, config)?;
    let size = PdfPoints::new(20.0);
    Ok(PdfRect::new(y - size, x, y, x + size))
}

fn excerpt_replacements<'a>(
    doc: &lopdf::Document,
    fonts: impl Iterator<Item = &'a lopdf::Dictionary>,
    codes: &std::collections::HashMap<char, Option<String>>,
) -> std::collections::HashMap<char, String> {
    let mut replacements = std::collections::HashMap::new();
    for font in fonts {
        let Ok(name) = font.get(b"BaseFont").and_then(lopdf::Object::as_name) else {
            continue;
        };
        if !matches!(
            font.get(b"Encoding").and_then(lopdf::Object::as_name),
            Ok(b"Identity-H" | b"Identity-V")
        ) {
            continue;
        }
        let candidates = codes
            .iter()
            .filter(|(_, source)| source.as_ref().map(String::as_bytes) == Some(name));
        let mut candidates = candidates.peekable();
        if candidates.peek().is_none() {
            continue;
        }
        let Ok(encoding) = font.get_font_encoding(doc) else {
            continue;
        };
        for (&c, _) in candidates {
            let Ok(cid) = u16::try_from(c as u32) else {
                continue;
            };
            let Ok(value) = lopdf::Document::decode_text(&encoding, &cid.to_be_bytes()) else {
                continue;
            };
            if !value.is_empty() && !value.contains(char::REPLACEMENT_CHARACTER) {
                replacements.insert(c, value);
            }
        }
    }
    replacements
}

fn rect_to_pixels(
    page: &PdfPage<'_>,
    bounds: PdfRect,
    config: &PdfRenderConfig,
) -> Result<SearchRect, PdfiumError> {
    Ok([
        page.points_to_pixels(bounds.left(), bounds.top(), config)?,
        page.points_to_pixels(bounds.right(), bounds.bottom(), config)?,
    ])
}

impl<'engine> Document<'engine> {
    pub(super) fn draft_note_bounds(
        &self,
        index: u16,
        point: (i32, i32),
    ) -> Result<SearchRect, PdfiumError> {
        let page = self.0.pages().get(index.into())?;
        let config = reader_render_config();
        rect_to_pixels(&page, new_note_bounds(&page, point, &config)?, &config)
    }

    pub(super) fn reader_note_hits(
        &self,
        index: u16,
        compact: bool,
    ) -> Result<Vec<NoteHit>, PdfiumError> {
        let page = self.0.pages().get(index.into())?;
        self.note_hits_with_config(&page, &reader_page_config(compact))
    }

    fn note_hits_with_config(
        &self,
        page: &PdfPage<'_>,
        config: &PdfRenderConfig,
    ) -> Result<Vec<NoteHit>, PdfiumError> {
        let editable = self.0.permissions().can_add_or_modify_text_annotations()?;
        Ok(page
            .annotations()
            .iter()
            .enumerate()
            .filter_map(|(index, annotation)| {
                let note = annotation.as_text_annotation()?;
                if note.is_hidden() || note.is_printable_but_not_viewable() {
                    return None;
                }
                Some(NoteHit {
                    index,
                    bounds: rect_to_pixels(page, annotation.bounds().ok()?, config).ok()?,
                    draggable: editable && !note.is_locked() && !note.is_read_only(),
                })
            })
            .collect())
    }

    pub fn highlight_rectangles(
        &self,
        index: u16,
        annotation_index: usize,
    ) -> Result<Vec<SearchRect>, PdfiumError> {
        let page = self.0.pages().get(index.into())?;
        let annotations = page.annotations();
        let annotation = annotations.get(annotation_index)?;
        let config = reader_render_config();
        let quads = annotation.attachment_points();
        if quads.is_empty() {
            return Ok(vec![rect_to_pixels(&page, annotation.bounds()?, &config)?]);
        }
        quads
            .iter()
            .map(|quad| rect_to_pixels(&page, quad.to_rect(), &config))
            .collect()
    }

    pub fn highlight_at(&self, index: u16, point: (i32, i32)) -> Option<usize> {
        if !self
            .0
            .permissions()
            .can_add_or_modify_text_annotations()
            .ok()?
        {
            return None;
        }
        let page = self.0.pages().get(index.into()).ok()?;
        let config = reader_render_config();
        let (x, y) = page.pixels_to_points(point.0, point.1, &config).ok()?;
        page.annotations()
            .iter()
            .enumerate()
            .filter_map(|(index, annotation)| {
                if annotation.annotation_type() != PdfPageAnnotationType::Highlight
                    || annotation.is_hidden()
                    || annotation.is_printable_but_not_viewable()
                    || annotation.is_locked()
                    || annotation.is_read_only()
                {
                    return None;
                }
                let contains = |bounds: PdfRect| {
                    x >= bounds.left()
                        && x <= bounds.right()
                        && y >= bounds.bottom()
                        && y <= bounds.top()
                };
                let quads = annotation.attachment_points();
                let hit = if quads.is_empty() {
                    annotation.bounds().ok().is_some_and(contains)
                } else {
                    quads.iter().any(|quad| contains(quad.to_rect()))
                };
                hit.then_some(index)
            })
            .last()
    }

    // Only the annotations dialog needs text previews. Read the page text at
    // most once per opening, never during repaint or ordinary note hit testing.
    pub fn annotation_list(&self, engine: &Pdfium, index: u16) -> Result<Vec<Annotation>, String> {
        let mut items = self.annotations(index)?;
        if items.iter().all(|a| a.note.is_some()) {
            return Ok(items);
        }
        let page = self.0.pages().get(index.into()).map_err(message)?;
        let text = self.check_extraction().ok().and_then(|_| page.text().ok());
        let annotations = page.annotations();
        for item in items.iter_mut().filter(|a| a.note.is_none()) {
            let Ok(mark) = annotations.get(item.index) else {
                continue;
            };
            // A rendered highlight can have an appearance stream whose path
            // fill supplies the displayed color instead of the annotation stroke.
            item.color = mark
                .objects()
                .iter()
                .find_map(|obj| obj.fill_color().ok())
                .or_else(|| mark.stroke_color().ok())
                .map(|c| [c.red(), c.green(), c.blue()]);
            let bounds = mark
                .attachment_points()
                .first()
                .ok()
                .map(|q| q.to_rect())
                .or_else(|| mark.bounds().ok());
            if let Some(bounds) = bounds {
                item.position = Some(1. - bounds.top().value / page.height().value.max(1.));
                if let Some(text) = &text {
                    item.excerpt = text
                        .inside_rect(bounds)
                        .trim()
                        .chars()
                        .take(160)
                        .map(|ch| if ch.is_whitespace() { ' ' } else { ch })
                        .collect();
                }
            }
        }
        if let Some(text) = text {
            self.repair_excerpts(engine, index, &text, &mut items);
        }
        Ok(items)
    }

    fn repair_excerpts(
        &self,
        engine: &Pdfium,
        index: u16,
        text: &PdfPageText,
        items: &mut [Annotation],
    ) {
        // Only consider codes in the previews. A valid occurrence or a second
        // font using the same code makes a page-wide substitution ambiguous.
        let mut codes = std::collections::HashMap::new();
        for c in items.iter().flat_map(|item| item.excerpt.chars()) {
            codes.insert(c, None::<String>);
        }
        if codes.is_empty() {
            return;
        }
        for ch in text.chars().iter() {
            let Some(c) = ch.unicode_char() else { continue };
            let Some(source) = codes.get_mut(&c) else {
                continue;
            };
            // pdfium-render 0.9.7 reverses FPDFText_HasUnicodeMapError.
            if !matches!(ch.has_unicode_map_error(), Ok(false)) {
                codes.remove(&c);
            } else {
                let name = ch.font_name();
                if source.as_ref().is_some_and(|old| old != &name) {
                    codes.remove(&c);
                } else {
                    *source = Some(name);
                }
            }
        }
        if !codes.values().any(Option::is_some) {
            return;
        }
        // PDFium may skip a whole ToUnicode group if a range crosses a byte
        // boundary. Read the affected page's original map with lopdf instead.
        let Some(bytes) = self
            .copy_pages(engine, &[index.into()])
            .ok()
            .and_then(|page| page.save_to_bytes().ok())
        else {
            return;
        };
        let Ok(doc) = lopdf::Document::load_mem(&bytes) else {
            return;
        };
        let Some(page) = doc.page_iter().next() else {
            return;
        };
        let Ok(fonts) = doc.get_page_fonts(page) else {
            return;
        };
        let replacements = excerpt_replacements(&doc, fonts.into_values(), &codes);
        for item in items {
            let mut result = String::with_capacity(item.excerpt.len());
            for c in item.excerpt.chars() {
                if let Some(value) = replacements.get(&c) {
                    result.push_str(value);
                } else {
                    result.push(c);
                }
            }
            item.excerpt = result;
        }
    }

    pub fn annotations(&self, index: u16) -> Result<Vec<Annotation>, String> {
        let editable = self
            .0
            .permissions()
            .can_add_or_modify_text_annotations()
            .map_err(message)?;
        let page = self.0.pages().get(index.into()).map_err(message)?;
        Ok(page
            .annotations()
            .iter()
            .enumerate()
            .filter_map(|(index, annotation)| {
                let note = match annotation.annotation_type() {
                    PdfPageAnnotationType::Text => Some(annotation.contents().unwrap_or_default()),
                    PdfPageAnnotationType::Highlight => None,
                    _ => return None,
                };
                Some(Annotation {
                    index,
                    note,
                    excerpt: String::new(),
                    color: None,
                    position: None,
                    editable: editable
                        && !annotation.is_read_only()
                        && !annotation.is_locked()
                        && annotation.is_editable(),
                })
            })
            .collect())
    }

    pub fn edited(
        &self,
        engine: &'engine Pdfium,
        password: Option<&str>,
        index: u16,
        edit: Edit<'_>,
    ) -> Result<(Self, UndoSnapshot), String> {
        let permissions = self.0.permissions();
        let allowed = if matches!(
            edit,
            Edit::Watermark { .. } | Edit::TextBox(_) | Edit::InsertSeal(_)
        ) {
            permissions.can_modify_document_content()
        } else if matches!(
            edit,
            Edit::DeletePage(_)
                | Edit::RotatePage
                | Edit::RotateAt(_)
                | Edit::MovePage(_)
                | Edit::InsertFiles { .. }
                | Edit::InsertSized { .. }
        ) {
            permissions.can_assemble_document()
        } else {
            permissions.can_add_or_modify_text_annotations()
        }
        .map_err(message)?;
        if !allowed {
            return Err("This PDF does not allow this edit.".into());
        }
        let snapshot = self.0.save_to_bytes().map_err(message)?;
        let mut undo = tempfile::tempfile().map_err(|error| error.to_string())?;
        undo.write_all(&snapshot)
            .map_err(|error| error.to_string())?;
        let undo = UndoSnapshot(undo);
        if let Edit::InsertSeal(seal) = edit {
            let updated = seal
                .write(self, &snapshot, password, index)
                .map_err(message)?;
            return Ok((
                Self::from_snapshot(engine, updated, password).map_err(message)?,
                undo,
            ));
        }
        if let Edit::TextBox(change) = edit {
            let updated =
                super::text_box::write(&snapshot, password, index, change).map_err(message)?;
            return Ok((
                Self::from_snapshot(engine, updated, password).map_err(message)?,
                undo,
            ));
        }
        if let Edit::MovePage(movement) = edit {
            let moved = super::page_order::reorder(
                engine,
                &snapshot,
                password,
                movement,
                self.page_count(),
            )?;
            return Ok((
                Self::from_snapshot(engine, moved, password).map_err(message)?,
                undo,
            ));
        }
        if let Edit::RecolorHighlight {
            index: annotation,
            color,
        } = edit
        {
            let updated =
                highlight::recolor(engine, &snapshot, password, index, annotation, color)?;
            return Ok((
                Self::from_snapshot(engine, updated, password).map_err(message)?,
                undo,
            ));
        }
        let mut staged = engine
            .load_pdf_from_byte_vec(snapshot, password)
            .map_err(message)?;
        if let Edit::Watermark {
            pages,
            stamp,
            seal,
            angle,
            tiled,
        } = edit
        {
            if let Some(seal) = seal {
                seal.write(&staged, pages, &super::background::Progress::default())?;
            } else {
                stamp.write(&staged, pages, angle, tiled).map_err(message)?;
            }
            return Ok((Self(staged), undo));
        }
        if let Edit::DeletePage(page) = edit {
            if self.page_count() <= 1 {
                return Err("A PDF must contain at least one page.".into());
            }
            staged
                .pages()
                .get(page.into())
                .and_then(|page| page.delete())
                .map_err(message)?;
            return Ok((Self(staged), undo));
        }
        let insertion = match edit {
            Edit::InsertFiles { gap, paths } => {
                Some((gap, paths, super::image_convert::InsertPaper::Original))
            }
            Edit::InsertSized { gap, paths, paper } => Some((gap, paths, paper)),
            _ => None,
        };
        if let Some((mut gap, paths, paper)) = insertion {
            if paths.is_empty() || gap > self.page_count() {
                return Err("Choose at least one file and a valid insertion position.".into());
            }
            for path in paths {
                let inserted = (|| {
                    if super::image_convert::supports(path) {
                        super::image_convert::insert(
                            &mut staged,
                            gap,
                            std::slice::from_ref(path),
                            paper,
                            || Ok(()),
                            || {},
                        )?;
                        return Ok(1);
                    }
                    let source = Document::open(engine, path, None).map_err(message)?;
                    source.check_extraction()?;
                    let count = source.page_count();
                    if count == 0 || staged.pages().len() > i32::from(u16::MAX - count) {
                        return Err("Invalid page count for PDF insertion.".into());
                    }
                    staged
                        .pages_mut()
                        .copy_page_range_from_document(
                            &source.0,
                            0..=i32::from(count) - 1,
                            gap.into(),
                        )
                        .map_err(message)?;
                    Ok(count)
                })()
                .map_err(|error: String| format!("{}: {error}", path.display()))?;
                gap += inserted;
            }
            return Ok((Self(staged), undo));
        }
        {
            let target = if let Edit::RotateAt(page) = edit {
                page
            } else {
                index
            };
            let mut page = staged.pages().get(target.into()).map_err(message)?;
            let config = reader_render_config();
            match edit {
                Edit::AddNote { point, text } => {
                    let bounds = new_note_bounds(&page, point, &config).map_err(message)?;
                    let mut note = page
                        .annotations_mut()
                        .create_text_annotation(text)
                        .map_err(message)?;
                    note.set_bounds(bounds).map_err(message)?;
                }
                Edit::UpdateNote { index, text } => {
                    let mut annotation = page.annotations().get(index).map_err(message)?;
                    let note = annotation
                        .as_text_annotation_mut()
                        .ok_or("The selected annotation is not a note.")?;
                    note.set_contents(text).map_err(message)?;
                }
                Edit::DragNote { index, from, to } => {
                    let (from_x, from_y) = page
                        .pixels_to_points(from.0, from.1, &config)
                        .map_err(message)?;
                    let (to_x, to_y) = page
                        .pixels_to_points(to.0, to.1, &config)
                        .map_err(message)?;
                    let x = to_x - from_x;
                    let y = to_y - from_y;
                    let mut annotation = page.annotations().get(index).map_err(message)?;
                    let note = annotation
                        .as_text_annotation_mut()
                        .ok_or("The selected annotation is not a note.")?;
                    let bounds = note.bounds().map_err(message)?;
                    note.set_bounds(PdfRect::new(
                        bounds.bottom() + y,
                        bounds.left() + x,
                        bounds.top() + y,
                        bounds.right() + x,
                    ))
                    .map_err(message)?;
                }
                Edit::RemoveAnnotation { index } => {
                    let annotations = page.annotations_mut();
                    let annotation = annotations.get(index).map_err(message)?;
                    if !matches!(
                        annotation.annotation_type(),
                        PdfPageAnnotationType::Text | PdfPageAnnotationType::Highlight
                    ) {
                        return Err("This annotation type cannot be removed here.".into());
                    }
                    annotations.delete_annotation(annotation).map_err(message)?;
                }
                Edit::Highlight { rectangles, color } => {
                    let boxes = rectangles
                        .iter()
                        .map(|&[(x1, y1), (x2, y2)]| {
                            let (x1, y1) = page.pixels_to_points(x1, y1, &config)?;
                            let (x2, y2) = page.pixels_to_points(x2, y2, &config)?;
                            Ok(PdfRect::new_from_values(
                                y1.value.min(y2.value),
                                x1.value.min(x2.value),
                                y1.value.max(y2.value),
                                x1.value.max(x2.value),
                            ))
                        })
                        .collect::<Result<Vec<_>, PdfiumError>>()
                        .map_err(message)?;
                    let bounds = boxes
                        .iter()
                        .copied()
                        .reduce(|a, b| {
                            PdfRect::new_from_values(
                                a.bottom().value.min(b.bottom().value),
                                a.left().value.min(b.left().value),
                                a.top().value.max(b.top().value),
                                a.right().value.max(b.right().value),
                            )
                        })
                        .ok_or("Select text to highlight.")?;
                    let mut highlight = page
                        .annotations_mut()
                        .create_highlight_annotation()
                        .map_err(message)?;
                    highlight.set_bounds(bounds).map_err(message)?;
                    let [r, g, b] = color.rgb();
                    highlight
                        .set_stroke_color(PdfColor::new(r, g, b, 255))
                        .map_err(message)?;
                    for rect in boxes {
                        // PDFium generates highlight appearances from the two top
                        // endpoints followed by the two bottom endpoints.
                        let quad = PdfQuadPoints::new(
                            rect.left(),
                            rect.top(),
                            rect.right(),
                            rect.top(),
                            rect.left(),
                            rect.bottom(),
                            rect.right(),
                            rect.bottom(),
                        );
                        highlight
                            .attachment_points_mut()
                            .create_attachment_point_at_end(quad)
                            .map_err(message)?;
                    }
                }
                Edit::RotatePage | Edit::RotateAt(_) => {
                    rotate_page(&mut page, PdfPageRenderRotation::Degrees90)?
                }
                Edit::MovePage(_)
                | Edit::InsertFiles { .. }
                | Edit::InsertSized { .. }
                | Edit::RecolorHighlight { .. } => {
                    unreachable!()
                }
                Edit::DeletePage(_)
                | Edit::Watermark { .. }
                | Edit::TextBox(_)
                | Edit::InsertSeal(_) => unreachable!(),
            }
        }
        Ok((Self(staged), undo))
    }

    pub(super) fn save_with_opening_password(
        &self,
        engine: &'engine Pdfium,
        path: &Path,
        expected: Option<SourceVersion>,
        current_password: Option<&str>,
        password: Option<&str>,
    ) -> Result<(Self, SourceVersion), String> {
        let snapshot = self.reader_snapshot().map_err(message)?;
        let mut document = lopdf::Document::load_mem_with_password(
            &snapshot,
            current_password.unwrap_or_default(),
        )
        .map_err(message)?;
        apply_opening_password(&mut document, &snapshot, password)?;
        let mut bytes = Vec::new();
        document.save_to(&mut bytes).map_err(message)?;
        if password.is_some() && Self::from_snapshot(engine, bytes.clone(), None).is_ok() {
            return Err(super::localization::tr(
                "Choose a non-empty opening password.",
                "请输入有效的非空打开密码。",
            )
            .into());
        }
        let replacement = Self::from_snapshot(engine, bytes.clone(), password).map_err(message)?;
        if replacement.page_count() != self.page_count() {
            return Err(super::localization::tr(
                "The resulting PDF has an unexpected page count.",
                "处理后的 PDF 页数有误，文件未保存。",
            )
            .into());
        }
        let version = Self::write_versioned(path, expected, |file| {
            file.write_all(&bytes).map_err(message)
        })?;
        Ok((replacement, version))
    }

    pub fn save_edited_copy(
        &self,
        source: &Path,
        destination: &Path,
    ) -> Result<SourceVersion, String> {
        if destination
            .canonicalize()
            .is_ok_and(|path| source.canonicalize().is_ok_and(|source| source == path))
        {
            return Err("Choose a destination other than the source PDF.".into());
        }
        self.save_versioned(destination, None)
    }

    pub fn save_in_place(
        &self,
        source: &Path,
        expected: SourceVersion,
    ) -> Result<SourceVersion, String> {
        self.save_versioned(source, Some(expected))
    }

    fn save_versioned(
        &self,
        path: &Path,
        expected: Option<SourceVersion>,
    ) -> Result<SourceVersion, String> {
        Self::write_versioned(path, expected, |file| {
            self.0.save_to_writer(file).map_err(message)
        })
    }

    fn write_versioned(
        path: &Path,
        expected: Option<SourceVersion>,
        write: impl FnOnce(&mut File) -> Result<(), String>,
    ) -> Result<SourceVersion, String> {
        const SOURCE_CHANGED: &str =
            "The PDF on disk changed. Save an edited copy to preserve both versions.";
        let permissions = if let Some(expected) = expected {
            if SourceVersion::read(path).ok() != Some(expected) {
                return Err(SOURCE_CHANGED.into());
            }
            let original = OpenOptions::new()
                .write(true)
                .open(path)
                .map_err(|error| error.to_string())?;
            Some(
                original
                    .metadata()
                    .map_err(|error| error.to_string())?
                    .permissions(),
            )
        } else {
            None
        };

        let mut staged = stage_output(path)?;
        write(staged.as_file_mut())?;
        let mut staged_reader = staged.reopen().map_err(|error| error.to_string())?;
        staged_reader.rewind().map_err(|error| error.to_string())?;
        let version =
            SourceVersion::from_reader(staged_reader).map_err(|error| error.to_string())?;
        if let Some(permissions) = permissions {
            staged
                .as_file()
                .set_permissions(permissions)
                .map_err(|error| error.to_string())?;
        }
        staged
            .as_file()
            .sync_all()
            .map_err(|error| error.to_string())?;
        if let Some(expected) = expected {
            if SourceVersion::read(path).ok() != Some(expected) {
                return Err(SOURCE_CHANGED.into());
            }
        }
        staged.persist(path).map_err(|error| error.to_string())?;
        Ok(version)
    }
}

fn message(error: impl std::fmt::Display) -> String {
    error.to_string()
}

pub const ROTATIONS: [PdfPageRenderRotation; 4] = [
    PdfPageRenderRotation::None,
    PdfPageRenderRotation::Degrees90,
    PdfPageRenderRotation::Degrees180,
    PdfPageRenderRotation::Degrees270,
];

pub fn rotate_page(page: &mut PdfPage<'_>, offset: PdfPageRenderRotation) -> Result<(), String> {
    let degrees = page.rotation().map_err(message)?.as_degrees() + offset.as_degrees();
    page.set_rotation(ROTATIONS[(degrees / 90.0) as usize % ROTATIONS.len()]);
    Ok(())
}

// Apply a mild four-neighbour unsharp mask to antialiased black text only.
// Sample the original intensities so overlapping text bounds never compound.
fn sharpen_text_edges(page: &mut RenderedPage, regions: impl Iterator<Item = SearchRect>) {
    let [width, height] = page.size;
    if width < 3 || height < 3 {
        return;
    }
    let mut regions = regions.peekable();
    if regions.peek().is_none() {
        return;
    }
    let source: Vec<_> = page.pixels.chunks_exact(4).map(|p| p[0]).collect();
    let mut budget = width * height * 2;
    for [(x0, y0), (x1, y1)] in regions {
        let left = x0.min(x1).clamp(1, width as i32 - 1) as usize;
        let right = x0.max(x1).clamp(1, width as i32 - 1) as usize;
        let top = y0.min(y1).clamp(1, height as i32 - 1) as usize;
        let bottom = y0.max(y1).clamp(1, height as i32 - 1) as usize;
        // Bound work on documents containing many overlapping text objects.
        let area = (right - left) * (bottom - top);
        if area > budget {
            break;
        }
        budget -= area;
        for y in top..bottom {
            for i in y * width + left..y * width + right {
                let value = source[i] as i16;
                if value == 0 || value == 255 {
                    continue;
                }
                let pixel = &mut page.pixels[4 * i..4 * i + 4];
                if pixel[0] != pixel[1] || pixel[1] != pixel[2] || pixel[3] != 255 {
                    continue;
                }
                let sum = source[i - 1] as i16
                    + source[i + 1] as i16
                    + source[i - width] as i16
                    + source[i + width] as i16;
                let delta = ((4 * value - sum) / 8).clamp(-40, 40);
                pixel[..3].fill((value + delta).clamp(0, 255) as u8);
            }
        }
    }
}

fn rgba_page(image: image::DynamicImage) -> RenderedPage {
    let image = image.into_rgba8();
    RenderedPage {
        size: [image.width() as usize, image.height() as usize],
        pixels: image.into_raw(),
    }
}

fn reader_page_config(compact: bool) -> PdfRenderConfig {
    if compact {
        PdfRenderConfig::new()
            .set_target_width(480)
            .set_maximum_height(640)
    } else {
        reader_render_config()
    }
}

fn reader_render_config() -> PdfRenderConfig {
    PdfRenderConfig::new()
        .set_target_width(1800)
        .set_maximum_height(2400)
}

pub(super) fn write_output(
    path: &Path,
    write: impl FnOnce(&mut std::fs::File) -> Result<(), String>,
) -> Result<(), String> {
    let mut staged = stage_output(path)?;
    write(staged.as_file_mut())?;
    staged.persist(path).map_err(|error| error.to_string())?;
    Ok(())
}

pub fn stage_output(path: &Path) -> Result<tempfile::NamedTempFile, String> {
    let directory = path
        .parent()
        .filter(|directory| !directory.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    tempfile::NamedTempFile::new_in(directory).map_err(|error| error.to_string())
}

#[cfg(test)]
pub(super) fn test_engine() -> &'static std::sync::Arc<Pdfium> {
    static ENGINE: std::sync::OnceLock<std::sync::Arc<Pdfium>> = std::sync::OnceLock::new();
    ENGINE.get_or_init(|| std::sync::Arc::new(load_engine().unwrap()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Read;

    #[test]
    fn shared_reader_bytes_have_independent_cursors_without_copying() {
        let bytes = vec![1, 2, 3, 4];
        let ptr = bytes.as_ptr();
        let first = SharedBytes::from(bytes);
        let second = first.clone();
        assert_eq!(ptr, second.as_ref().as_ptr());
        let mut a = io::Cursor::new(first);
        let b = io::Cursor::new(second);
        a.read_exact(&mut [0; 2]).unwrap();
        assert_eq!(b.position(), 0);
    }

    #[test]
    fn input_rejects_directories_special_files_and_size_changes() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(
            read_input(dir.path()).unwrap_err().kind(),
            io::ErrorKind::InvalidInput
        );
        #[cfg(unix)]
        {
            let path = dir.path().join("special.pdf");
            std::os::unix::fs::symlink("/dev/null", &path).unwrap();
            assert_eq!(
                read_input(&path).unwrap_err().kind(),
                io::ErrorKind::InvalidInput
            );
        }
        let path = dir.path().join("changing.pdf");
        for (initial, changed) in [("one", "longer"), ("longer", "one")] {
            std::fs::write(&path, initial).unwrap();
            let input = open_input(&path).unwrap();
            std::fs::write(&path, changed).unwrap();
            assert_eq!(
                read_exact_input(input).unwrap_err().kind(),
                io::ErrorKind::InvalidData
            );
        }
    }

    #[test]
    fn excerpt_fallback_decodes_only_flagged_codes_from_the_matching_font() {
        use lopdf::{dictionary, Stream};
        let mut doc = lopdf::Document::new();
        let cmap = b"/CIDInit /ProcSet findresource begin
12 dict begin
begincmap
/CIDSystemInfo << /Registry (Adobe) /Ordering (UCS) /Supplement 0 >> def
/CMapName /Adobe-Identity-UCS def
/CMapType 2 def
1 begincodespacerange
<0000><FFFF>
endcodespacerange
3 beginbfrange
<19ff><1a00><63cf>
<1a4c><1a4c><641c>
<1d3d><1d3d><670d>
endbfrange
endcmap
CMapName currentdict /CMap defineresource pop
end
end";
        let map = doc.add_object(Stream::new(dictionary! {}, cmap.to_vec()));
        let font = dictionary! { "Type"=>"Font", "BaseFont"=>"Subset", "Encoding"=>"Identity-H", "ToUnicode"=>map };
        let codes = std::collections::HashMap::from([
            ('\u{1a4c}', Some("Subset".into())),
            ('\u{1d3d}', Some("Other".into())),
            ('\u{19ff}', None),
        ]);
        let replacements = excerpt_replacements(&doc, std::iter::once(&font), &codes);
        assert_eq!(replacements.len(), 1);
        assert_eq!(replacements[&'\u{1a4c}'], "搜");
    }

    #[test]
    #[ignore = "requires the PDFium 7350 shared library"]
    fn saves_and_changes_pdf_opening_password() {
        let engine = test_engine();
        let directory = tempfile::tempdir().unwrap();
        let source = directory.path().join("source.pdf");
        let protected = directory.path().join("protected.pdf");
        let mut fixture = engine.create_new_pdf().unwrap();
        let font = fixture.fonts_mut().helvetica();
        fixture
            .pages_mut()
            .create_page_at_end(PdfPagePaperSize::a4())
            .unwrap()
            .objects_mut()
            .create_text_object(
                PdfPoints::new(20.0),
                PdfPoints::new(40.0),
                "Password fixture",
                font,
                PdfPoints::new(24.0),
            )
            .unwrap();
        fixture.save_to_file(&source).unwrap();
        let (document, original) = Document::open_tracked(&engine, &source, None).unwrap();
        let (encrypted, version) = document
            .save_with_opening_password(&engine, &protected, None, None, Some("打开密码-123"))
            .unwrap();
        assert_eq!(SourceVersion::read(&source).unwrap(), original);
        assert!(Document::open(&engine, &protected, None).is_err());
        assert!(Document::open(&engine, &protected, Some("wrong")).is_err());
        assert_eq!(
            encrypted.0.pages().first().unwrap().text().unwrap().all(),
            "Password fixture"
        );

        let (updated, version) = encrypted
            .save_with_opening_password(
                &engine,
                &protected,
                Some(version),
                Some("打开密码-123"),
                Some("new-password"),
            )
            .unwrap();
        assert!(Document::open(&engine, &protected, Some("打开密码-123")).is_err());
        assert!(Document::open(&engine, &protected, Some("new-password")).is_ok());
        let saved_version = updated.save_in_place(&protected, version).unwrap();
        assert!(Document::open(&engine, &protected, None).is_err());
        assert!(Document::open(&engine, &protected, Some("new-password")).is_ok());
        assert!(updated
            .save_with_opening_password(
                &engine,
                &protected,
                Some(original),
                Some("new-password"),
                Some("another"),
            )
            .is_err());
        assert_eq!(SourceVersion::read(&protected).unwrap(), saved_version);

        let plain_copy = directory.path().join("without-password.pdf");
        updated
            .save_with_opening_password(&engine, &plain_copy, None, Some("new-password"), None)
            .unwrap();
        assert!(Document::open(&engine, &protected, None).is_err());
        assert_eq!(SourceVersion::read(&protected).unwrap(), saved_version);
        updated
            .save_with_opening_password(
                &engine,
                &protected,
                Some(saved_version),
                Some("new-password"),
                None,
            )
            .unwrap();
        for path in [plain_copy, protected] {
            let plain = Document::open(&engine, &path, None).unwrap();
            assert_eq!(
                plain.0.pages().first().unwrap().text().unwrap().all(),
                "Password fixture"
            );
        }

        let restricted = directory.path().join("restricted.pdf");
        let mut fixture = lopdf::Document::load(&source).unwrap();
        let encryption = lopdf::EncryptionState::try_from(lopdf::EncryptionVersion::V2 {
            document: &fixture,
            owner_password: "owner",
            user_password: "reader",
            key_length: 40,
            permissions: lopdf::Permissions::empty(),
        })
        .unwrap();
        fixture.encrypt(&encryption).unwrap();
        fixture.save(&restricted).unwrap();
        let (locked, version) =
            Document::open_tracked(engine, &restricted, Some("reader")).unwrap();
        locked
            .save_with_opening_password(engine, &restricted, Some(version), Some("reader"), None)
            .unwrap();
        let unlocked = Document::open(engine, &restricted, None).unwrap();
        assert!(unlocked.snapshot_for_printing().is_err());
    }

    fn verify_concurrent_page_reads(engine: &Pdfium, path: &Path) {
        let start = std::sync::Barrier::new(2);
        std::thread::scope(|scope| {
            for _ in 0..2 {
                let start = &start;
                scope.spawn(move || {
                    start.wait();
                    let document = Document::open(engine, path, None).unwrap();
                    for page in (0..document.page_count()).cycle().take(80) {
                        document.thumbnail(page).unwrap();
                    }
                });
            }
        });
    }

    #[test]
    fn reader_sharpens_only_gray_edges_in_text_regions_once() {
        let mut page = RenderedPage {
            size: [7, 3],
            pixels: vec![255; 7 * 3 * 4],
        };
        page.pixels[32..48].copy_from_slice(&[
            130, 130, 130, 255, 32, 80, 100, 255, 140, 140, 140, 128, 120, 120, 120, 255,
        ]);
        let original = page.pixels.clone();
        sharpen_text_edges(&mut page, std::iter::empty());
        assert_eq!(page.pixels, original);
        let region = [(4, 10), (-10, -10)];
        sharpen_text_edges(&mut page, [region, region].into_iter());
        assert_eq!(&page.pixels[..32], &original[..32]);
        assert_eq!(&page.pixels[32..36], &[96, 96, 96, 255]);
        assert_eq!(&page.pixels[36..], &original[36..]);
    }

    #[test]
    #[ignore = "requires the PDFium 7350 shared library"]
    fn reader_small_text_matches_screen_pixels() {
        let engine = test_engine();
        let mut fixture = engine.create_new_pdf().unwrap();
        let font = fixture.fonts_mut().helvetica();
        {
            let mut page = fixture
                .pages_mut()
                .create_page_at_end(PdfPagePaperSize::a4())
                .unwrap();
            page.objects_mut()
                .create_text_object(
                    PdfPoints::new(20.0),
                    PdfPoints::new(740.0),
                    "Small print 123456789",
                    font,
                    PdfPoints::new(10.0),
                )
                .unwrap();
        }
        let document =
            Document::from_snapshot(engine, fixture.save_to_bytes().unwrap(), None).unwrap();
        let displayed = document.render_screen(0, [795, 1125]).unwrap();
        let page = document.0.pages().get(0).unwrap();
        let reference = page
            .render_with_config(&PdfRenderConfig::new().set_target_size(795, 1125))
            .unwrap()
            .as_image()
            .unwrap()
            .into_rgba8();
        assert_eq!(displayed.size, [795, 1125]);
        assert!(reference.pixels().any(|p| p[0] < 128));
        let dark_pixels = |pixels: &[u8]| pixels.chunks_exact(4).filter(|p| p[0] < 64).count();
        assert!(dark_pixels(&displayed.pixels) > dark_pixels(reference.as_raw()));
        for (output, input) in displayed.pixels.chunks_exact(4).zip(reference.pixels()) {
            if input[0] == 255 || input[0] == 0 {
                assert_eq!(output, &input.0);
            }
        }
    }

    #[test]
    #[ignore = "requires the PDFium 7350 shared library"]
    fn opens_renders_exports_and_merges_documents() {
        let engine = std::sync::Arc::clone(test_engine());
        let directory = tempfile::tempdir().unwrap();
        let input = directory.path().join("阅读样本.pdf");
        let output = directory.path().join("文字导出.docx");
        let mut fixture = engine.create_new_pdf().unwrap();
        let font = fixture.fonts_mut().helvetica();
        for text in ["First page", "Second page"] {
            let mut page = fixture
                .pages_mut()
                .create_page_at_end(PdfPagePaperSize::a4())
                .unwrap();
            page.objects_mut()
                .create_text_object(
                    PdfPoints::new(20.0),
                    PdfPoints::new(40.0),
                    text,
                    font,
                    PdfPoints::new(24.0),
                )
                .unwrap();
        }
        fixture.save_to_file(&input).unwrap();
        drop(fixture);

        verify_concurrent_page_reads(&engine, &input);
        let document = Document::open(&engine, &input, None).unwrap();
        crate::batch_export::verify_formats(&engine, &document, directory.path());
        crate::image_convert::verify_conversion(&engine, directory.path(), &document);
        crate::merge_pdf::verify_navigation(&engine, directory.path(), &input);
        crate::printing::verify_layout(&engine, &document, &input, directory.path());
        if std::env::var_os("PDFSEE_OCR_SMOKE").is_some() {
            crate::ocr::verify_scan(&engine, directory.path());
        }

        if let Some(samples) = std::env::var_os("PDFSEE_OFFICE_SAMPLES") {
            crate::office_convert::verify_samples(&engine, Path::new(&samples), directory.path());
        }

        assert!(document.page_contains(0, "first").unwrap());
        assert!(!document.page_contains(1, "first").unwrap());
        let occurrences = document.search_hits(1, "e").unwrap();
        assert_eq!(occurrences.len(), 2);
        assert_eq!(occurrences.iter().map(Vec::len).collect::<Vec<_>>(), [1, 1]);
        assert!(document.bookmarks().is_empty());
        let thumbnail = document.thumbnail(0).unwrap();
        assert!(thumbnail.size[0] <= 156 && thumbnail.size[1] <= 144);
        let first_page = document.render(0).unwrap();
        let boxes = document.search_hits(0, "First").unwrap().remove(0);
        assert!(!boxes.is_empty());
        assert!(boxes.iter().flatten().all(|&(x, y)| {
            (0..first_page.size[0] as i32).contains(&x)
                && (0..first_page.size[1] as i32).contains(&y)
        }));
        let [(left, top), (right, bottom)] = boxes[0];
        let center = (top + bottom) / 2;
        let selection = document
            .select_text(0, [(right - 1, center), (left + 1, center)])
            .unwrap()
            .unwrap();
        assert_eq!(selection.text, "First");
        assert!(!selection.rectangles.is_empty());
        let (highlighted, mut undo_highlight) = document
            .edited(
                &engine,
                None,
                0,
                Edit::Highlight {
                    rectangles: &selection.rectangles,
                    color: highlight::Color::Purple,
                },
            )
            .unwrap();
        {
            let page = highlighted.0.pages().get(0).unwrap();
            let annotation = page.annotations().get(0).unwrap();
            let color = annotation.stroke_color().unwrap();
            assert_eq!(
                [color.red(), color.green(), color.blue(), color.alpha()],
                [213, 184, 255, 255]
            );
        }
        let [(x1, y1), (x2, y2)] = selection.rectangles[0];
        assert_eq!(
            highlighted.highlight_at(0, ((x1 + x2) / 2, (y1 + y2) / 2)),
            Some(0)
        );
        assert_eq!(
            highlighted.highlight_rectangles(0, 0).unwrap(),
            selection.rectangles
        );
        let snapshot = highlighted.0.save_to_bytes().unwrap();
        let rendered = highlighted.render(0).unwrap();
        assert!(rendered.pixels.chunks_exact(4).any(|pixel| {
            i16::from(pixel[2]) - i16::from(pixel[0]) >= 8
                && i16::from(pixel[0]) - i16::from(pixel[1]) >= 8
        }));
        let staged = crate::pdf_snapshot::OpenPdf::load(&engine, &snapshot, None).unwrap();
        let bindings = staged.bindings;
        // SAFETY: The live document owns the page and annotation, which are closed in order.
        let appearance = unsafe {
            let page = bindings.FPDF_LoadPage(staged.handle, 0);
            assert!(!page.is_null());
            let annotation = bindings.FPDFPage_GetAnnot(page, 0);
            assert!(!annotation.is_null());
            let result =
                bindings.FPDFAnnot_SetAP_str(annotation, 0, "q 1 0 1 rg 0 0 200 100 re f Q");
            bindings.FPDFPage_CloseAnnot(annotation);
            bindings.FPDF_ClosePage(page);
            result
        };
        assert!(bindings.is_true(appearance));

        let (recolored, mut undo_recolor) =
            Document::from_snapshot(&engine, staged.save().unwrap(), None)
                .unwrap()
                .edited(
                    &engine,
                    None,
                    0,
                    Edit::RecolorHighlight {
                        index: 0,
                        color: highlight::Color::Green,
                    },
                )
                .unwrap();
        let page = recolored.0.pages().get(0).unwrap();
        let annotation = page.annotations().get(0).unwrap();
        let color = annotation.stroke_color().unwrap();
        assert_eq!(
            [color.red(), color.green(), color.blue(), color.alpha()],
            [145, 255, 160, 255]
        );
        assert_eq!(
            annotation.attachment_points().len(),
            selection.rectangles.len()
        );
        drop(annotation);
        drop(page);
        let restored = undo_recolor
            .restore(&engine, None)
            .unwrap()
            .0
            .save_to_bytes()
            .unwrap();
        let staged = crate::pdf_snapshot::OpenPdf::load(&engine, &restored, None).unwrap();
        let bindings = staged.bindings;
        // SAFETY: The live document owns the page and annotation, which are closed in order.
        let appearance_len = unsafe {
            let page = bindings.FPDF_LoadPage(staged.handle, 0);
            assert!(!page.is_null());
            let annotation = bindings.FPDFPage_GetAnnot(page, 0);
            assert!(!annotation.is_null());
            let result = bindings.FPDFAnnot_GetAP(annotation, 0, std::ptr::null_mut(), 0);
            bindings.FPDFPage_CloseAnnot(annotation);
            bindings.FPDF_ClosePage(page);
            result
        };
        assert!(appearance_len > 2);
        let note_point = (right + 10, center);
        let draft_bounds = highlighted.draft_note_bounds(0, note_point).unwrap();
        let (noted, mut undo_note) = highlighted
            .edited(
                &engine,
                None,
                0,
                Edit::AddNote {
                    point: note_point,
                    text: "初版便签",
                },
            )
            .unwrap();
        let annotation_index = noted
            .annotations(0)
            .unwrap()
            .into_iter()
            .find(|annotation| annotation.note.as_deref() == Some("初版便签"))
            .unwrap()
            .index;
        assert_eq!(
            noted
                .reader_note_hits(0, false)
                .unwrap()
                .into_iter()
                .find(|note| note.index == annotation_index)
                .unwrap()
                .bounds,
            draft_bounds
        );
        let mut locked = engine
            .load_pdf_from_byte_vec(noted.0.save_to_bytes().unwrap(), None)
            .unwrap();
        {
            let mut page = locked.pages_mut().get(0).unwrap();
            let mut annotation = page.annotations_mut().get(annotation_index).unwrap();
            annotation.set_is_read_only(true).unwrap();
        }
        let locked = Document(locked);
        assert!(!locked.reader_note_hits(0, false).unwrap()[0].draggable);
        let read_only = locked
            .annotations(0)
            .unwrap()
            .into_iter()
            .find(|annotation| annotation.index == annotation_index)
            .unwrap();
        assert!(!read_only.editable);
        assert_eq!(read_only.note.as_deref(), Some("初版便签"));
        let updated = noted
            .edited(
                &engine,
                None,
                0,
                Edit::UpdateNote {
                    index: annotation_index,
                    text: "修改后的便签",
                },
            )
            .unwrap()
            .0;
        let from = updated.reader_note_hits(0, false).unwrap()[0].bounds[0];
        let moved = updated
            .edited(
                &engine,
                None,
                0,
                Edit::DragNote {
                    index: annotation_index,
                    from,
                    to: (right + 95, center - 25),
                },
            )
            .unwrap()
            .0;
        let original_bounds = moved.reader_note_hits(0, false).unwrap()[0].bounds;
        let (dragged, mut undo_drag) = moved
            .edited(
                &engine,
                None,
                0,
                Edit::DragNote {
                    index: annotation_index,
                    from: (20, 30),
                    to: (70, 110),
                },
            )
            .unwrap();
        let dragged_bounds = dragged.reader_note_hits(0, false).unwrap()[0].bounds;
        for ((x, y), (original_x, original_y)) in dragged_bounds.into_iter().zip(original_bounds) {
            assert!((x - original_x - 50).abs() <= 1);
            assert!((y - original_y - 80).abs() <= 1);
        }
        assert_eq!(
            undo_drag
                .restore(&engine, None)
                .unwrap()
                .reader_note_hits(0, false)
                .unwrap()[0]
                .bounds,
            original_bounds,
        );
        let edited_path = directory.path().join("edited.pdf");
        let copied_version = moved.save_edited_copy(&input, &edited_path).unwrap();
        assert_eq!(SourceVersion::read(&edited_path).unwrap(), copied_version);
        let reopened = Document::open(&engine, &edited_path, None).unwrap();
        assert_ne!(reopened.render(0).unwrap().pixels, first_page.pixels);
        let annotations = reopened.annotations(0).unwrap();
        assert!(annotations
            .iter()
            .any(|annotation| annotation.note.is_none()));
        assert!(annotations
            .iter()
            .any(|annotation| { annotation.note.as_deref() == Some("修改后的便签") }));
        let page = reopened.0.pages().get(0).unwrap();
        let position = page
            .points_to_pixels(
                page.annotations()
                    .get(annotation_index)
                    .unwrap()
                    .bounds()
                    .unwrap()
                    .left(),
                page.annotations()
                    .get(annotation_index)
                    .unwrap()
                    .bounds()
                    .unwrap()
                    .top(),
                &reader_render_config(),
            )
            .unwrap();
        assert!((position.0 - right - 95).abs() <= 1 && (position.1 - center + 25).abs() <= 1);
        let removed = reopened
            .edited(
                &engine,
                None,
                0,
                Edit::RemoveAnnotation {
                    index: annotation_index,
                },
            )
            .unwrap()
            .0;
        assert_eq!(removed.annotations(0).unwrap().len(), 1);
        let delete_other = Edit::DeletePage(0);
        let (remaining, mut undo_delete) = removed.edited(&engine, None, 1, delete_other).unwrap();
        assert_eq!(delete_other.visible_page(1, 2, remaining.page_count()), 0);
        assert_eq!(text_of_pages(&remaining), ["Second page"]);
        assert_eq!(
            text_of_pages(&undo_delete.restore(&engine, None).unwrap()),
            ["First page", "Second page"],
        );
        let shortened = removed
            .edited(&engine, None, 1, Edit::DeletePage(1))
            .unwrap()
            .0;
        assert_eq!(shortened.page_count(), 1);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&edited_path, std::fs::Permissions::from_mode(0o640)).unwrap();
        }
        let original_version = shortened
            .save_in_place(&edited_path, copied_version)
            .unwrap();
        assert_eq!(SourceVersion::read(&edited_path).unwrap(), original_version);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(
                std::fs::metadata(&edited_path)
                    .unwrap()
                    .permissions()
                    .mode()
                    & 0o777,
                0o640
            );
        }
        assert_eq!(
            Document::open(&engine, &edited_path, None)
                .unwrap()
                .page_count(),
            1
        );
        let mut externally_changed = std::fs::read(&edited_path).unwrap();
        externally_changed[0] ^= 1;
        std::fs::write(&edited_path, &externally_changed).unwrap();
        assert!(updated
            .save_in_place(&edited_path, original_version)
            .is_err());
        assert_eq!(std::fs::read(&edited_path).unwrap(), externally_changed);
        let rotated = shortened
            .edited(&engine, None, 0, Edit::RotatePage)
            .unwrap()
            .0;
        assert_eq!(
            rotated.0.pages().get(0).unwrap().rotation().unwrap(),
            PdfPageRenderRotation::Degrees90
        );
        let inserted = rotated
            .edited(
                &engine,
                None,
                0,
                Edit::InsertFiles {
                    gap: 1,
                    paths: std::slice::from_ref(&input),
                },
            )
            .unwrap()
            .0;
        assert_eq!(
            text_of_pages(&inserted),
            ["First page", "First page", "Second page"]
        );
        assert!(shortened
            .edited(&engine, None, 0, Edit::DeletePage(0))
            .is_err());
        let restored_highlight = undo_note.restore(&engine, None).unwrap();
        assert_eq!(restored_highlight.annotations(0).unwrap().len(), 1);
        let restored = undo_highlight.restore(&engine, None).unwrap();
        assert!(restored.annotations(0).unwrap().is_empty());
        assert_eq!(document.page_count(), 2);
        assert!(document.annotations(0).unwrap().is_empty());
        assert_eq!(document.page_count(), 2);
        for index in 0..2 {
            let page = document.render(index).unwrap();
            assert_eq!(page.pixels.len(), page.size[0] * page.size[1] * 4);
            assert!(page.pixels.chunks_exact(4).any(|pixel| pixel[0] < 128));
        }
        document.export_docx(&output).unwrap();
        let mut archive = zip::ZipArchive::new(std::fs::File::open(output).unwrap()).unwrap();
        let mut xml = String::new();
        archive
            .by_name("word/document.xml")
            .unwrap()
            .read_to_string(&mut xml)
            .unwrap();
        assert!(xml.contains("First page"));
        assert!(xml.contains("Second page"));

        let selected_path = directory.path().join("selected.pdf");
        let request = crate::batch_export::PageExport {
            source: input.clone(),
            destination: selected_path.clone(),
            pages: vec![1, 0, 1],
            rotation: PdfPageRenderRotation::Degrees270,
        };
        let mut job = crate::batch_export::start_page_export(
            std::sync::Arc::clone(&engine),
            document.export_snapshot().unwrap(),
            None,
            request,
            eframe::egui::Context::default(),
        )
        .unwrap();
        job.wait().unwrap();
        assert_eq!(job.completed(), 3);
        let selected = Document::open(&engine, &selected_path, None).unwrap();
        assert_eq!(
            text_of_pages(&selected),
            ["Second page", "First page", "Second page"]
        );
        assert_eq!(
            selected.0.pages().get(0).unwrap().rotation().unwrap(),
            PdfPageRenderRotation::Degrees270
        );
        crate::batch_export::verify_page_export_protection(
            &engine,
            &document,
            &input,
            &selected_path,
        );
        let png_path = directory.path().join("page.png");
        selected.export_png(0, &png_path).unwrap();
        let png = image::open(&png_path).unwrap();
        assert!(png.width() > png.height());
        assert_eq!(
            Document::open(&engine, &input, None).unwrap().page_count(),
            2
        );

        let inputs = [input.clone(), png_path];
        let insert_before = Edit::InsertFiles {
            gap: 0,
            paths: &inputs,
        };
        let (inserted, mut undo_insert) = document.edited(&engine, None, 0, insert_before).unwrap();
        assert_eq!(
            text_of_pages(&inserted),
            ["First page", "Second page", "", "First page", "Second page"]
        );
        assert_eq!(
            insert_before.visible_page(0, document.page_count(), inserted.page_count()),
            3
        );
        assert_eq!(
            text_of_pages(&undo_insert.restore(&engine, None).unwrap()),
            ["First page", "Second page"]
        );

        let merged_path = directory.path().join("merged.pdf");
        merge_test(
            &engine,
            &[selected_path.clone(), input.clone()],
            &merged_path,
        )
        .unwrap();
        let merged = Document::open(&engine, &merged_path, None).unwrap();
        assert_eq!(
            text_of_pages(&merged),
            [
                "Second page",
                "First page",
                "Second page",
                "First page",
                "Second page"
            ]
        );
        let before = std::fs::read(&merged_path).unwrap();
        assert!(merge_test(
            &engine,
            &[selected_path, directory.path().join("missing.pdf")],
            &merged_path
        )
        .is_err());
        assert_eq!(std::fs::read(&merged_path).unwrap(), before);
    }

    fn merge_test(engine: &Pdfium, inputs: &[PathBuf], output: &Path) -> Result<(), String> {
        let inputs = inputs
            .iter()
            .map(|path| crate::merge_pdf::Input {
                path: path.clone(),
                password: None,
            })
            .collect::<Vec<_>>();
        crate::merge_pdf::merge(
            engine,
            &inputs,
            crate::merge_pdf::Options::default(),
            output,
            &crate::background::Progress::default(),
        )
    }

    fn text_of_pages(document: &Document<'_>) -> Vec<String> {
        document
            .0
            .pages()
            .iter()
            .map(|page| page.text().unwrap().all().trim().to_owned())
            .collect()
    }
}
