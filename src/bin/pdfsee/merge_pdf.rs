use super::{
    background::{Job, Progress},
    localization::tr,
    pdf::{self, Document},
};
use eframe::egui;
use lopdf::{
    content::{Content, Operation},
    dictionary, Document as PdfObjects, Object, ObjectId, Stream,
};
use pdfium_render::prelude::*;
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::Arc,
};

const ROWS: usize = 28;
const PAGE_HEIGHT: f32 = 842.0;
const PAGE_WIDTH: f32 = 595.0;
const MARGIN: f32 = 52.0;
const FIRST_ROW: f32 = PAGE_HEIGHT - 124.0;
const ROW_HEIGHT: f32 = 24.0;

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub enum Bookmarks {
    #[default]
    Keep,
    Discard,
    Files,
    Group,
}

impl Bookmarks {
    pub const ALL: [Self; 4] = [Self::Keep, Self::Discard, Self::Files, Self::Group];

    pub fn label(self) -> &'static str {
        match self {
            Self::Keep => tr("Keep source bookmarks", "保留原书签"),
            Self::Discard => tr("Discard bookmarks", "不保留书签"),
            Self::Files => tr("One bookmark per file", "每份文件创建一个书签"),
            Self::Group => tr("Group source bookmarks by file", "按文件分组并保留原书签"),
        }
    }
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub enum Contents {
    #[default]
    None,
    Filename,
    Title,
}

impl Contents {
    pub const ALL: [Self; 3] = [Self::None, Self::Filename, Self::Title];

    pub fn label(self) -> &'static str {
        match self {
            Self::None => tr("None", "不生成"),
            Self::Filename => tr("Use filenames", "按文件名生成"),
            Self::Title => tr("Use document titles", "按 PDF 标题生成"),
        }
    }
}

#[derive(Clone, Default)]
pub struct Options {
    pub bookmarks: Bookmarks,
    pub contents: Contents,
    pub output_password: Option<crate::pdf::Password>,
}

pub fn password_error(password: &str) -> Option<&'static str> {
    if password.trim().is_empty() {
        Some(tr("Enter an opening password.", "请输入打开密码。"))
    } else if password.len() > 127 || password.contains('\0') {
        Some(tr(
            "Use a password no longer than 127 UTF-8 bytes.",
            "密码不能超过 127 个 UTF-8 字节，且不能含空字符。",
        ))
    } else {
        None
    }
}

pub struct Input {
    pub path: PathBuf,
    pub password: Option<crate::pdf::Password>,
}

pub fn start(
    engine: Arc<Pdfium>,
    inputs: Vec<Input>,
    options: Options,
    destination: PathBuf,
    context: egui::Context,
) -> Result<Job, String> {
    Job::start(
        "Merging PDFs",
        Some(destination.clone()),
        Some(inputs.len()),
        context,
        move |progress| merge(&engine, &inputs, options, &destination, progress),
    )
}

#[derive(Clone, Copy)]
struct Destination {
    page: usize,
    view: PdfDestinationViewSettings,
}

impl Destination {
    fn page_top(page: usize) -> Self {
        Self {
            page,
            view: PdfDestinationViewSettings::FitPageToWindow,
        }
    }

    fn shifted(destination: PdfDestination<'_>, offset: usize, count: usize) -> Option<Self> {
        let index = usize::try_from(destination.page_index().ok()?).ok()?;
        (index < count).then(|| Self {
            page: offset + index,
            view: destination
                .view_settings()
                .unwrap_or(PdfDestinationViewSettings::Unknown),
        })
    }

    fn objects(self, pages: &[ObjectId]) -> Vec<Object> {
        use PdfDestinationViewSettings::*;
        let number = |value: Option<f32>| {
            value
                .filter(|value| value.is_finite())
                .map_or(Object::Null, Object::Real)
        };
        let (kind, args): (&str, Vec<Object>) = match self.view {
            SpecificCoordinatesAndZoom(x, y, zoom) => (
                "XYZ",
                vec![
                    number(x.map(|p| p.value)),
                    number(y.map(|p| p.value)),
                    number(zoom),
                ],
            ),
            FitPageHorizontallyToWindow(y) => ("FitH", vec![number(y.map(|p| p.value))]),
            FitPageVerticallyToWindow(x) => ("FitV", vec![number(x.map(|p| p.value))]),
            FitPageToRectangle(r) => (
                "FitR",
                [r.left(), r.bottom(), r.right(), r.top()]
                    .map(|p| number(Some(p.value)))
                    .to_vec(),
            ),
            FitBoundsToWindow => ("FitB", Vec::new()),
            FitBoundsHorizontallyToWindow(y) => ("FitBH", vec![number(y.map(|p| p.value))]),
            FitBoundsVerticallyToWindow(x) => ("FitBV", vec![number(x.map(|p| p.value))]),
            Unknown | FitPageToWindow => ("Fit", Vec::new()),
        };
        let mut objects = vec![
            pages[self.page].into(),
            Object::Name(kind.as_bytes().to_vec()),
        ];
        objects.extend(args);
        objects
    }
}

struct Outline {
    label: String,
    parent: Option<usize>,
    target: Option<Destination>,
}

struct InternalLink {
    page: usize,
    rect: [f32; 4],
    target: Destination,
}

struct ContentsEntry {
    label: String,
    target: Destination,
}

pub fn merge(
    engine: &Pdfium,
    inputs: &[Input],
    options: Options,
    output: &Path,
    progress: &Progress,
) -> Result<(), String> {
    if inputs.is_empty() {
        return Err(tr("Select a PDF first.", "请至少选择一份 PDF。").into());
    }
    let password = options.output_password.as_deref();
    if let Some(error) = password.and_then(password_error) {
        return Err(error.into());
    }
    let canonical_output = output.canonicalize().ok();
    if canonical_output.as_ref().is_some_and(|output| {
        inputs
            .iter()
            .any(|input| input.path.canonicalize().is_ok_and(|path| &path == output))
    }) {
        return Err("Choose a destination other than an input PDF.".into());
    }

    let mut merged = engine.create_new_pdf().map_err(message)?;
    let toc_count = if options.contents == Contents::None {
        0
    } else {
        inputs.len().div_ceil(ROWS)
    };
    let page_limit = u16::MAX as usize;
    if toc_count >= page_limit {
        return Err("Too many table-of-contents pages.".into());
    }
    for _ in 0..toc_count {
        progress.check()?;
        merged
            .pages_mut()
            .create_page_at_end(PdfPagePaperSize::a4())
            .map_err(message)?;
    }

    let mut outlines = Vec::new();
    let mut links = Vec::new();
    let mut contents = Vec::new();
    for input in inputs {
        progress.check()?;
        let source = Document::open(engine, &input.path, input.password.as_deref())
            .map_err(|error| format!("{}: {error}", input.path.display()))?;
        source
            .check_extraction()
            .map_err(|error| format!("{}: {error}", input.path.display()))?;
        let page_count = usize::from(source.page_count());
        let offset = usize::try_from(merged.pages().len()).map_err(message)?;
        if page_count == 0 || offset + page_count > page_limit {
            return Err(format!(
                "{}: invalid page count for merge.",
                input.path.display()
            ));
        }
        let name = input
            .path
            .file_name()
            .unwrap_or(input.path.as_os_str())
            .to_string_lossy();
        if toc_count != 0 {
            let label = (options.contents == Contents::Title)
                .then(|| {
                    source
                        .raw()
                        .metadata()
                        .get(PdfDocumentMetadataTagType::Title)
                })
                .flatten()
                .map(|tag| tag.value().trim().to_owned())
                .filter(|title| !title.is_empty())
                .unwrap_or_else(|| name.to_string());
            contents.push(ContentsEntry {
                label,
                target: Destination::page_top(offset),
            });
        }
        let parent = if matches!(options.bookmarks, Bookmarks::Files | Bookmarks::Group) {
            let index = outlines.len();
            outlines.push(Outline {
                label: name.to_string(),
                parent: None,
                target: Some(Destination::page_top(offset)),
            });
            Some(index)
        } else {
            None
        };
        if matches!(options.bookmarks, Bookmarks::Keep | Bookmarks::Group) {
            collect_bookmarks(source.raw(), offset, page_count, parent, &mut outlines);
        }
        for (index, page) in source.raw().pages().iter().enumerate() {
            progress.check()?;
            for link in page.links().iter() {
                if let (Some(destination), Ok(rect)) = (link.destination(), link.rect()) {
                    if let Some(target) = Destination::shifted(destination, offset, page_count) {
                        let rect = [
                            rect.left().value,
                            rect.bottom().value,
                            rect.right().value,
                            rect.top().value,
                        ];
                        if rect.iter().all(|value| value.is_finite()) {
                            links.push(InternalLink {
                                page: offset + index,
                                rect,
                                target,
                            });
                        }
                    }
                }
            }
        }
        merged.pages_mut().append(source.raw()).map_err(message)?;
        progress.advance();
    }
    progress.check()?;
    let mut staged = pdf::stage_output(output)?;
    if password.is_none() && outlines.is_empty() && links.is_empty() && contents.is_empty() {
        merged
            .save_to_writer(staged.as_file_mut())
            .map_err(message)?;
    } else {
        let expected_pages = usize::try_from(merged.pages().len()).map_err(message)?;
        let bytes = merged.save_to_bytes().map_err(message)?;
        drop(merged);
        let mut document = PdfObjects::load_mem(&bytes).map_err(message)?;
        let pages = document.get_pages().into_values().collect::<Vec<_>>();
        if pages.len() != expected_pages {
            return Err("Cannot resolve the merged PDF's page tree.".into());
        }
        for link in links {
            progress.check()?;
            update_link(
                &mut document,
                &pages,
                link.page,
                link.rect,
                link.target,
                true,
            )?;
        }
        write_outlines(&mut document, &pages, &outlines)?;
        if !contents.is_empty() {
            write_contents(&mut document, &pages, &contents, progress)?;
        }
        progress.check()?;
        if password.is_some() {
            pdf::apply_opening_password(&mut document, &bytes, password)?;
        }
        document.save_to(staged.as_file_mut()).map_err(message)?;
        if let Some(password) = password {
            progress.check()?;
            drop(document);
            drop(bytes);
            if !matches!(
                Document::open(engine, staged.path(), None),
                Err(PdfiumError::PdfiumLibraryInternalError(
                    PdfiumInternalError::PasswordError
                ))
            ) || Document::open(engine, staged.path(), Some(password))
                .map_err(message)?
                .page_count() as usize
                != expected_pages
            {
                return Err(tr(
                    "Could not verify the protected PDF.",
                    "无法验证加密后的 PDF，文件未保存。",
                )
                .into());
            }
        }
    }
    progress.start_commit()?;
    staged.persist(output).map_err(message)?;
    Ok(())
}

fn collect_bookmarks(
    source: &PdfDocument<'_>,
    offset: usize,
    page_count: usize,
    root: Option<usize>,
    result: &mut Vec<Outline>,
) {
    let mut positions = HashMap::new();
    let bookmarks = source.bookmarks();
    for bookmark in bookmarks.iter() {
        let parent = bookmark
            .parent()
            .and_then(|parent| positions.get(&parent).copied())
            .or(root);
        let target = bookmark
            .destination()
            .and_then(|destination| Destination::shifted(destination, offset, page_count));
        let label = bookmark.title().unwrap_or_default();
        positions.insert(bookmark, result.len());
        result.push(Outline {
            label,
            parent,
            target,
        });
    }
}

fn write_outlines(
    document: &mut PdfObjects,
    pages: &[ObjectId],
    outlines: &[Outline],
) -> Result<(), String> {
    if outlines.is_empty() {
        return Ok(());
    }
    let root = document.new_object_id();
    let ids = (0..outlines.len())
        .map(|_| document.new_object_id())
        .collect::<Vec<_>>();
    let mut children = vec![Vec::new(); outlines.len() + 1];
    let mut descendants = vec![0_i64; outlines.len() + 1];
    let root_index = outlines.len();
    for (index, item) in outlines.iter().enumerate().rev() {
        let parent = item.parent.unwrap_or(root_index);
        children[parent].push(index);
        descendants[parent] += descendants[index] + 1;
    }
    for siblings in &mut children {
        siblings.reverse();
    }
    for (parent, siblings) in children.iter().enumerate() {
        let parent_id = ids.get(parent).copied().unwrap_or(root);
        for (index, &child) in siblings.iter().enumerate() {
            let mut entry = dictionary! {
                "Title" => unicode_title(&outlines[child].label),
                "Parent" => parent_id,
            };
            if let Some(target) = outlines[child].target {
                entry.set("Dest", target.objects(pages));
            }
            if index > 0 {
                entry.set("Prev", ids[siblings[index - 1]]);
            }
            if let Some(&next) = siblings.get(index + 1) {
                entry.set("Next", ids[next]);
            }
            if let (Some(&first), Some(&last)) = (children[child].first(), children[child].last()) {
                entry.set("First", ids[first]);
                entry.set("Last", ids[last]);
                entry.set("Count", descendants[child]);
            }
            document.objects.insert(ids[child], entry.into());
        }
    }
    let roots = &children[root_index];
    document.objects.insert(
        root,
        dictionary! {
            "Type" => "Outlines",
            "First" => ids[roots[0]],
            "Last" => ids[roots[roots.len() - 1]],
            "Count" => descendants[root_index],
        }
        .into(),
    );
    document
        .catalog_mut()
        .map_err(message)?
        .set("Outlines", root);
    Ok(())
}

fn unicode_title(label: &str) -> Object {
    let mut bytes = vec![0xfe, 0xff];
    bytes.extend(label.encode_utf16().flat_map(u16::to_be_bytes));
    Object::string_literal(bytes)
}

fn update_link(
    document: &mut PdfObjects,
    pages: &[ObjectId],
    index: usize,
    rect: [f32; 4],
    target: Destination,
    replace: bool,
) -> Result<(), String> {
    let id = pages[index];
    let page = document.get_dictionary(id).map_err(message)?;
    let mut annotations = match page.get(b"Annots") {
        Ok(object) => document
            .dereference(object)
            .map_err(message)?
            .1
            .as_array()
            .map_err(message)?
            .clone(),
        Err(_) => Vec::new(),
    };
    if replace {
        for object in &mut annotations {
            let mut entry = match document
                .dereference(object)
                .and_then(|(_, object)| object.as_dict())
            {
                Ok(entry) if matches_local_link(document, entry, rect) => entry.clone(),
                _ => continue,
            };
            entry.remove(b"A");
            entry.set("Dest", target.objects(pages));
            if let Ok(id) = object.as_reference() {
                document.objects.insert(id, entry.into());
            } else {
                *object = entry.into();
            }
            document
                .get_dictionary_mut(id)
                .map_err(message)?
                .set("Annots", annotations);
            return Ok(());
        }
    }
    let annotation = document.add_object(dictionary! {
        "Type" => "Annot",
        "Subtype" => "Link",
        "Rect" => rect.into_iter().map(Object::Real).collect::<Vec<_>>(),
        "Border" => vec![0.into(), 0.into(), 0.into()],
        "Dest" => target.objects(pages),
    });
    annotations.push(annotation.into());
    document
        .get_dictionary_mut(id)
        .map_err(message)?
        .set("Annots", annotations);
    Ok(())
}

fn matches_local_link(document: &PdfObjects, entry: &lopdf::Dictionary, rect: [f32; 4]) -> bool {
    if !entry
        .get(b"Subtype")
        .and_then(Object::as_name)
        .is_ok_and(|kind| kind == b"Link")
    {
        return false;
    }
    if let Ok(action) = entry.get(b"A") {
        let local = document
            .dereference(action)
            .and_then(|(_, action)| action.as_dict())
            .and_then(|action| action.get(b"S"))
            .and_then(Object::as_name)
            .is_ok_and(|kind| kind == b"GoTo");
        if !local {
            return false;
        }
    }
    entry
        .get(b"Rect")
        .and_then(Object::as_array)
        .is_ok_and(|existing| {
            existing.len() == 4
                && existing.iter().zip(rect).all(|(value, target)| {
                    value
                        .as_float()
                        .is_ok_and(|value| (value - target).abs() < 0.2)
                })
        })
}

fn write_contents(
    document: &mut PdfObjects,
    pages: &[ObjectId],
    entries: &[ContentsEntry],
    progress: &Progress,
) -> Result<(), String> {
    let latin = document.add_object(
        dictionary! { "Type" => "Font", "Subtype" => "Type1", "BaseFont" => "Helvetica" },
    );
    let descendant = document.add_object(dictionary! {
        "Type" => "Font",
        "Subtype" => "CIDFontType0",
        "BaseFont" => "STSong-Light",
        "CIDSystemInfo" => dictionary! {
            "Registry" => Object::string_literal("Adobe"),
            "Ordering" => Object::string_literal("GB1"),
            "Supplement" => 4,
        },
        "DW" => 1000,
    });
    let cjk = document.add_object(dictionary! {
        "Type" => "Font",
        "Subtype" => "Type0",
        "BaseFont" => "STSong-Light",
        "Encoding" => "UniGB-UCS2-H",
        "DescendantFonts" => vec![Object::Reference(descendant)],
    });
    for (index, entries) in entries.chunks(ROWS).enumerate() {
        progress.check()?;
        let mut operations = Vec::new();
        add_line(&mut operations, "Contents", MARGIN, PAGE_HEIGHT - 72.0, 24);
        for (row, entry) in entries.iter().enumerate() {
            let y = FIRST_ROW - row as f32 * ROW_HEIGHT;
            let mut label = entry.label.replace(char::is_control, " ");
            if label.chars().count() > 38 {
                label = label.chars().take(35).chain("...".chars()).collect();
            }
            add_line(&mut operations, &label, MARGIN, y, 11);
            add_line(
                &mut operations,
                &(entry.target.page + 1).to_string(),
                PAGE_WIDTH - MARGIN - 31.0,
                y,
                11,
            );
            update_link(
                document,
                pages,
                index,
                [MARGIN, y - 6.0, PAGE_WIDTH - MARGIN, y + 17.0],
                entry.target,
                false,
            )?;
        }
        let stream = Content { operations }.encode().map_err(message)?;
        let stream_id = document.add_object(Stream::new(lopdf::Dictionary::new(), stream));
        let page = document.get_dictionary_mut(pages[index]).map_err(message)?;
        page.set(
            "Resources",
            dictionary! { "Font" => dictionary! { "F1" => latin, "F2" => cjk } },
        );
        page.set("Contents", stream_id);
    }
    Ok(())
}

fn add_line(operations: &mut Vec<Operation>, text: &str, x: f32, y: f32, size: i32) {
    let (font, string) = if text.is_ascii() {
        ("F1", Object::string_literal(text))
    } else {
        let unicode = text
            .chars()
            .map(|character| u16::try_from(character as u32).unwrap_or(b'?' as u16));
        (
            "F2",
            Object::String(
                unicode.flat_map(u16::to_be_bytes).collect(),
                lopdf::StringFormat::Hexadecimal,
            ),
        )
    };
    operations.extend([
        Operation::new("BT", vec![]),
        Operation::new(
            "Tf",
            vec![Object::Name(font.as_bytes().to_vec()), size.into()],
        ),
        Operation::new("Td", vec![x.into(), y.into()]),
        Operation::new("Tj", vec![string]),
        Operation::new("ET", vec![]),
    ]);
}

fn message(error: impl std::fmt::Display) -> String {
    error.to_string()
}

#[cfg(test)]
pub fn verify_navigation(engine: &Arc<Pdfium>, folder: &Path, source: &Path) {
    let single = folder.join("single-contents.pdf");
    let single_input = vec![Input {
        path: source.to_owned(),
        password: None,
    }];
    let options = Options {
        contents: Contents::Filename,
        ..Options::default()
    };
    let mut single_job = start(
        Arc::clone(engine),
        single_input,
        options,
        single.clone(),
        egui::Context::default(),
    )
    .unwrap();
    single_job.wait().unwrap();
    let with_contents = Document::open(engine, &single, None).unwrap();
    assert_eq!(
        with_contents.page_count(),
        Document::open(engine, source, None).unwrap().page_count() + 1
    );

    let original = std::fs::read(source).unwrap();
    let mut fixture = PdfObjects::load_mem(&original).unwrap();
    let source_pages = fixture.get_pages().into_values().collect::<Vec<_>>();
    let info = fixture.add_object(dictionary! { "Title" => unicode_title("合并目录") });
    fixture.trailer.set("Info", info);
    let target = Destination {
        page: 1,
        view: PdfDestinationViewSettings::SpecificCoordinatesAndZoom(
            Some(PdfPoints::new(30.0)),
            Some(PdfPoints::new(40.0)),
            None,
        ),
    };
    let outlines = [
        Outline {
            label: "父级书签".into(),
            parent: None,
            target: None,
        },
        Outline {
            label: "子级书签".into(),
            parent: Some(0),
            target: Some(target),
        },
    ];
    write_outlines(&mut fixture, &source_pages, &outlines).unwrap();
    update_link(
        &mut fixture,
        &source_pages,
        0,
        [20.0, 30.0, 100.0, 60.0],
        target,
        false,
    )
    .unwrap();
    // Use a local action in the input instead of a direct destination.
    let action_link = fixture
        .get_dictionary(source_pages[0])
        .unwrap()
        .get(b"Annots")
        .unwrap()
        .as_array()
        .unwrap()[0]
        .as_reference()
        .unwrap();
    let annotation = fixture.get_dictionary_mut(action_link).unwrap();
    annotation.remove(b"Dest");
    annotation.set(
        "A",
        dictionary! { "S" => "GoTo", "D" => target.objects(&source_pages) },
    );
    let mut annotations = vec![Object::Reference(action_link)];
    for (top, uri) in [
        (95.0, "https://example.com/document?q=pdf"),
        (130.0, "file:///tmp/other.pdf"),
        (165.0, "https://someone@example.com/"),
        (200.0, "javascript:app.alert('test')"),
    ] {
        let link = fixture.add_object(dictionary! {
            "Type" => "Annot",
            "Subtype" => "Link",
            "Rect" => vec![20.0f32.into(), (top - 20.0f32).into(), 100.0f32.into(), top.into()],
            "A" => dictionary! { "S" => "URI", "URI" => Object::string_literal(uri) },
        });
        annotations.push(link.into());
    }
    fixture
        .get_dictionary_mut(source_pages[0])
        .unwrap()
        .set("Annots", annotations);
    let protected = folder.join("保护文件.pdf");
    fixture.trailer.set(
        "ID",
        vec![
            Object::string_literal("pdfsee-merge-test"),
            Object::string_literal("pdfsee-merge-test"),
        ],
    );
    let encryption = lopdf::EncryptionState::try_from(lopdf::EncryptionVersion::V2 {
        document: &fixture,
        owner_password: "owner",
        user_password: "reader",
        key_length: 40,
        permissions: lopdf::Permissions::all(),
    })
    .unwrap();
    fixture.encrypt(&encryption).unwrap();
    fixture.save(&protected).unwrap();

    let output = folder.join("merged-navigation.pdf");
    let inputs = vec![
        Input {
            path: protected.clone(),
            password: Some("reader".into()),
        },
        Input {
            path: source.to_path_buf(),
            password: None,
        },
    ];
    let options = Options {
        bookmarks: Bookmarks::Group,
        contents: Contents::Title,
        ..Default::default()
    };
    let mut wrong_password = [
        Input {
            path: protected.clone(),
            password: Some("incorrect".into()),
        },
        Input {
            path: source.to_path_buf(),
            password: None,
        },
    ];
    std::fs::write(&output, b"previous output").unwrap();
    assert!(merge(
        engine,
        &wrong_password,
        options.clone(),
        &output,
        &Progress::default()
    )
    .is_err());
    assert_eq!(std::fs::read(&output).unwrap(), b"previous output");
    wrong_password[0].password = Some("reader".into());

    let encrypted = folder.join("protected-merged.pdf");
    for mut settings in [Options::default(), options.clone()] {
        let toc = settings.contents != Contents::None;
        settings.output_password = Some("merged-open".into());
        merge(engine, &inputs, settings, &encrypted, &Progress::default()).unwrap();
        assert!(Document::open(engine, &encrypted, None).is_err());
        assert!(Document::open(engine, &encrypted, Some("reader")).is_err());
        let result = Document::open(engine, &encrypted, Some("merged-open")).unwrap();
        assert_eq!(result.page_count(), if toc { 5 } else { 4 });
        if toc {
            assert!(result.page_text(0).unwrap().contains("Contents"));
        }
    }
    let mut job = start(
        Arc::clone(engine),
        inputs,
        options,
        output.clone(),
        egui::Context::default(),
    )
    .unwrap();
    job.wait().unwrap();
    crate::reader::verify_open_queue(engine, source, &protected, &output);
    let merged = Document::open(engine, &output, None).unwrap();
    assert_eq!(merged.page_count(), 5);
    let toc_text = merged.page_text(0).unwrap();
    assert!(toc_text.contains("Contents"));
    assert!(toc_text.contains("合并目录"), "{toc_text:?}");
    let toc_image = merged.render_image(0).unwrap().into_rgb8();
    let (width, height) = merged.page_size(0).unwrap();
    let x = |points: f32| (points / width as f32 * toc_image.width() as f32) as u32;
    let y = |points: f32| ((1.0 - points / height as f32) * toc_image.height() as f32) as u32;
    assert!((y(FIRST_ROW + 12.0)..y(FIRST_ROW - 4.0))
        .any(|row| (x(MARGIN)..x(MARGIN + 48.0))
            .any(|column| toc_image.get_pixel(column, row)[0] < 100)));
    assert_eq!(
        merged
            .bookmarks()
            .iter()
            .map(|item| item.depth)
            .collect::<Vec<_>>(),
        [0, 1, 2, 0]
    );
    let bookmarks = merged.raw().bookmarks().iter().collect::<Vec<_>>();
    assert_eq!(bookmarks.len(), 4);
    assert_eq!(bookmarks[0].title().as_deref(), Some("保护文件.pdf"));
    assert_eq!(bookmarks[1].title().as_deref(), Some("父级书签"));
    assert!(bookmarks[1].destination().is_none());
    assert!(bookmarks[2].parent().as_ref() == Some(&bookmarks[1]));
    let child_target = bookmarks[2].destination().unwrap();
    assert_eq!(child_target.page_index().unwrap(), 2);
    assert!(
        matches!(child_target.view_settings().unwrap(), PdfDestinationViewSettings::SpecificCoordinatesAndZoom(Some(x), Some(y), _) if x.value == 30.0 && y.value == 40.0)
    );

    let hit = |page, x: f32, y: f32| {
        let raster = merged.render(page).unwrap();
        let (width, height) = merged.page_size(page).unwrap();
        let pixel = (
            (x * raster.size[0] as f32 / width as f32).round() as i32,
            ((height as f32 - y) * raster.size[1] as f32 / height as f32).round() as i32,
        );
        merged.link_target(page, pixel)
    };
    use crate::pdf::LinkTarget;
    assert_eq!(hit(0, 75.0, FIRST_ROW), Some(LinkTarget::Page(1)));
    assert_eq!(
        hit(0, 75.0, FIRST_ROW - ROW_HEIGHT),
        Some(LinkTarget::Page(3))
    );
    assert_eq!(hit(1, 60.0, 45.0), Some(LinkTarget::Page(2)));
    assert_eq!(
        hit(1, 60.0, 85.0),
        Some(LinkTarget::Web(
            "https://example.com/document?q=pdf".parse().unwrap()
        )),
    );
    for y in [120.0, 155.0, 190.0] {
        assert_eq!(hit(1, 60.0, y), None);
    }
    let (reordered, mut undo) = merged
        .edited(
            engine,
            None,
            2,
            crate::pdf::Edit::MovePage(crate::page_order::PageMove { from: 2, to: 1 }),
        )
        .unwrap();
    assert_eq!(reordered.bookmarks()[2].page, Some(1));
    for (page, target) in [(0, 2), (2, 1)] {
        let page = reordered.raw().pages().get(page).unwrap();
        let target_after_move = page.links().get(0).unwrap().destination().unwrap();
        assert_eq!(target_after_move.page_index().unwrap(), target);
    }
    let restored = undo.restore(engine, None).unwrap();
    assert_eq!(restored.bookmarks()[2].page, Some(2));

    assert_eq!(std::fs::read(source).unwrap(), original);

    let multiple = (0..29)
        .map(|_| Input {
            path: source.to_path_buf(),
            password: None,
        })
        .collect::<Vec<_>>();
    let multipage = folder.join("multipage-toc.pdf");
    merge(
        engine,
        &multiple,
        Options {
            bookmarks: Bookmarks::Discard,
            contents: Contents::Filename,
            ..Default::default()
        },
        &multipage,
        &Progress::default(),
    )
    .unwrap();
    let result = Document::open(engine, &multipage, None).unwrap();
    assert_eq!(result.page_count(), 60);
    assert!(result.bookmarks().is_empty());
    let first_link_page_two = result.raw().pages().get(1).unwrap();
    let links = first_link_page_two.links();
    assert_eq!(
        links
            .get(0)
            .unwrap()
            .destination()
            .unwrap()
            .page_index()
            .unwrap(),
        58
    );
}
