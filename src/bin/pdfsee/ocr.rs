use super::pdf::{SearchRect, TextSelection};
use eframe::egui;
use image::{DynamicImage, ImageFormat};
use pdfsee::child_process::Process;
use std::{
    collections::VecDeque,
    fs::{self, File},
    io::Read,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, OnceLock,
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

#[cfg(target_os = "macos")]
#[path = "platform/vision.rs"]
mod vision;

type Recognition = Result<TextPage, String>;

const TIMEOUT: Duration = Duration::from_secs(45);
const MAX_TSV_BYTES: u64 = 8 * 1024 * 1024;

pub struct Engine(Backend);

enum Backend {
    Tesseract(Tesseract),
    #[cfg(target_os = "macos")]
    Vision,
    #[cfg(target_os = "macos")]
    VisionWithTesseractFallback(Tesseract),
}

impl Engine {
    pub fn find() -> Option<Arc<Self>> {
        #[cfg(target_os = "macos")]
        if std::env::var_os("PDFSEE_TESSERACT").is_none()
            && std::env::var_os("PDFSEE_OCR_LANGS").is_none()
            && vision::available()
        {
            let backend = Tesseract::find()
                .map(Backend::VisionWithTesseractFallback)
                .unwrap_or(Backend::Vision);
            return Some(Arc::new(Self(backend)));
        }

        Tesseract::find().map(|engine| Arc::new(Self(Backend::Tesseract(engine))))
    }

    fn recognize(&self, image: DynamicImage, canceled: &AtomicBool) -> Recognition {
        match &self.0 {
            Backend::Tesseract(engine) => engine.recognize(image, canceled),
            #[cfg(target_os = "macos")]
            Backend::Vision => vision::recognize(image, canceled),
            #[cfg(target_os = "macos")]
            Backend::VisionWithTesseractFallback(engine) => {
                vision::recognize(image.clone(), canceled)
                    .or_else(|_| engine.recognize(image, canceled))
            }
        }
    }
}

struct Tesseract {
    executable: PathBuf,
    bundled: bool,
    languages: OnceLock<String>,
}

impl Tesseract {
    #[cfg(any(test, windows, target_os = "linux"))]
    fn bundled(root: &Path) -> Option<Self> {
        let executable = root.join("ocr").join(if cfg!(windows) {
            "tesseract.exe"
        } else {
            "tesseract"
        });
        executable.is_file().then(|| Self {
            executable,
            bundled: true,
            languages: OnceLock::new(),
        })
    }

    fn command(&self) -> Command {
        let mut command = Command::new(&self.executable);
        if self.bundled {
            let root = self.executable.parent().unwrap();
            command.env("TESSDATA_PREFIX", root.join("tessdata"));
            #[cfg(target_os = "linux")]
            command.env("LD_LIBRARY_PATH", root.join("lib"));
        }
        command
    }

    fn find() -> Option<Self> {
        #[cfg(any(windows, target_os = "linux"))]
        if let Some(engine) = std::env::current_exe()
            .ok()
            .and_then(|exe| Self::bundled(exe.parent()?))
        {
            return Some(engine);
        }
        let executable = if let Some(path) = std::env::var_os("PDFSEE_TESSERACT") {
            PathBuf::from(path)
        } else {
            let name = if cfg!(windows) {
                "tesseract.exe"
            } else {
                "tesseract"
            };
            let paths = std::env::var_os("PATH").unwrap_or_default();
            let mut candidates = std::env::split_paths(&paths)
                .filter(|dir| !dir.as_os_str().is_empty())
                .map(|dir| dir.join(name))
                .collect::<Vec<_>>();
            #[cfg(windows)]
            for directory in [
                "ProgramFiles",
                "ProgramW6432",
                "ProgramFiles(x86)",
                "LOCALAPPDATA",
            ] {
                if let Some(root) = std::env::var_os(directory) {
                    candidates.push(PathBuf::from(root).join("Tesseract-OCR").join(name));
                }
            }
            #[cfg(not(windows))]
            candidates.extend(
                ["/opt/homebrew/bin", "/usr/local/bin", "/usr/bin"]
                    .into_iter()
                    .map(|directory| Path::new(directory).join(name)),
            );
            candidates.into_iter().find(|path| {
                fs::metadata(path).is_ok_and(|metadata| {
                    #[cfg(unix)]
                    {
                        use std::os::unix::fs::PermissionsExt;
                        metadata.is_file() && metadata.permissions().mode() & 0o111 != 0
                    }
                    #[cfg(not(unix))]
                    metadata.is_file()
                })
            })?
        };
        Some(Self {
            executable,
            bundled: false,
            languages: OnceLock::new(),
        })
    }

    fn languages(&self, directory: &Path, canceled: &AtomicBool) -> Result<&str, String> {
        if let Some(languages) = self.languages.get() {
            return Ok(languages);
        }
        let config = (!self.bundled)
            .then(|| std::env::var("PDFSEE_OCR_LANGS").ok())
            .flatten();
        let languages = if let Some(config) = config {
            if config.is_empty() {
                return Err("PDFSEE_OCR_LANGS is empty.".into());
            }
            config
        } else {
            let listing = directory.join("languages.txt");
            let stdout = File::create(&listing).map_err(message)?;
            let mut command = self.command();
            command.arg("--list-langs").stdout(stdout);
            run(&mut command, canceled)?;
            let installed = read_limited(&listing, 64 * 1024)?;
            let defaults = ["chi_sim", "eng"]
                .into_iter()
                .filter(|lang| installed.lines().any(|line| line.trim() == *lang))
                .collect::<Vec<_>>();
            if defaults.is_empty() {
                return Err("Install Tesseract English or Simplified Chinese language data, or configure PDFSEE_OCR_LANGS.".into());
            }
            defaults.join("+")
        };
        Ok(self.languages.get_or_init(|| languages))
    }

    fn recognize(&self, image: DynamicImage, canceled: &AtomicBool) -> Recognition {
        if canceled.load(Ordering::Acquire) {
            return Err("OCR canceled.".into());
        }
        let job = tempfile::Builder::new()
            .prefix("pdfsee-ocr-")
            .tempdir()
            .map_err(message)?;
        let languages = self.languages(job.path(), canceled)?;
        let input = job.path().join("page.png");
        let output = job.path().join("recognized");
        image
            .save_with_format(&input, ImageFormat::Png)
            .map_err(message)?;
        let mut command = self.command();
        command
            .arg(input)
            .arg(&output)
            .arg("-l")
            .arg(languages)
            .arg("--psm")
            .arg("6")
            .arg("tsv")
            .stdout(Stdio::null());
        run(&mut command, canceled)?;
        let tsv = read_limited(&output.with_extension("tsv"), MAX_TSV_BYTES)?;
        TextPage::parse(&tsv, image.width(), image.height())
    }
}

pub fn check_bundle(image: DynamicImage) -> Result<(), String> {
    let engine = Tesseract::find()
        .filter(|engine| engine.bundled)
        .ok_or("Bundled Tesseract missing")?;
    let canceled = AtomicBool::new(false);
    let temp = tempfile::tempdir().map_err(message)?;
    if engine.languages(temp.path(), &canceled)? != "chi_sim+eng" {
        return Err("Missing bundled Chinese or English OCR model".into());
    }
    engine.recognize(image, &canceled)?;
    Ok(())
}

fn run(command: &mut Command, canceled: &AtomicBool) -> Result<(), String> {
    if canceled.load(Ordering::Acquire) {
        return Err("OCR canceled.".into());
    }
    let mut process =
        Process::start(command.stdin(Stdio::null()).stderr(Stdio::null())).map_err(message)?;
    let deadline = Instant::now() + TIMEOUT;
    loop {
        if canceled.load(Ordering::Acquire) {
            return Err("OCR canceled.".into());
        }
        if Instant::now() >= deadline {
            return Err("Tesseract timed out on this page.".into());
        }
        if let Some(status) = process.try_wait().map_err(message)? {
            return if status.success() {
                Ok(())
            } else {
                Err(format!("Tesseract exited with {status}. Check the executable and installed OCR languages."))
            };
        }
        thread::sleep(Duration::from_millis(25));
    }
}

fn read_limited(path: &Path, limit: u64) -> Result<String, String> {
    let mut data = String::new();
    File::open(path)
        .map_err(message)?
        .take(limit + 1)
        .read_to_string(&mut data)
        .map_err(message)?;
    if data.len() as u64 > limit {
        return Err("Tesseract returned too much data for this page.".into());
    }
    Ok(data)
}

fn message(error: impl std::fmt::Display) -> String {
    error.to_string()
}

#[derive(Clone, PartialEq, Eq)]
pub struct PageKey {
    pub path: PathBuf,
    pub revision: u64,
    pub page: u16,
}

pub struct Worker {
    pub key: PageKey,
    cancel: Arc<AtomicBool>,
    thread: Option<JoinHandle<Recognition>>,
}

impl Worker {
    pub fn start(
        key: PageKey,
        engine: Arc<Engine>,
        image: DynamicImage,
        context: egui::Context,
    ) -> Result<Self, String> {
        let cancel = Arc::new(AtomicBool::new(false));
        let canceled = Arc::clone(&cancel);
        let thread = thread::Builder::new()
            .name("pdfsee-ocr".into())
            .spawn(move || {
                let result = engine.recognize(image, &canceled);
                context.request_repaint();
                result
            })
            .map_err(message)?;
        Ok(Self {
            key,
            cancel,
            thread: Some(thread),
        })
    }

    pub fn cancel(&self) {
        self.cancel.store(true, Ordering::Release);
    }

    pub fn canceled(&self) -> bool {
        self.cancel.load(Ordering::Acquire)
    }

    pub fn poll(&mut self) -> Option<Recognition> {
        if !self.thread.as_ref()?.is_finished() {
            return None;
        }
        Some(
            self.thread
                .take()?
                .join()
                .unwrap_or_else(|_| Err("OCR worker stopped unexpectedly.".into())),
        )
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        self.cancel();
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

pub enum Page {
    Native,
    Recognizing,
    Text(TextPage),
    Error(String),
}

#[derive(Default)]
pub struct Cache(VecDeque<(u16, Page)>);

impl Cache {
    pub fn get(&self, index: u16) -> Option<&Page> {
        self.0
            .iter()
            .find_map(|(page, entry)| (*page == index).then_some(entry))
    }

    pub fn text(&self, index: u16) -> Option<&TextPage> {
        match self.get(index)? {
            Page::Text(text) => Some(text),
            _ => None,
        }
    }

    pub fn insert(&mut self, index: u16, entry: Page) {
        self.remove(index);
        if self.0.len() >= 48 {
            self.0.pop_front();
        }
        self.0.push_back((index, entry));
    }

    pub fn remove(&mut self, index: u16) {
        self.0.retain(|(stored, _)| *stored != index);
    }
}

struct Word {
    text: String,
    rect: SearchRect,
    line: [i32; 3],
}

fn cjk(character: char) -> bool {
    matches!(character, '\u{3400}'..='\u{9FFF}' | '\u{F900}'..='\u{FAFF}')
}

impl Word {
    fn advance(ch: char) -> i64 {
        if ch.is_ascii() {
            1
        } else {
            2
        }
    }

    // OCR can return a single box for an entire line. Use byte offsets
    // in the same case-folded string that match_indices searched.
    fn match_rect(&self, text: &str, start: usize, end: usize) -> SearchRect {
        if start == 0 && end == text.len() {
            return self.rect;
        }
        let [(left, top), (right, bottom)] = self.rect;
        let width = |s: &str| s.chars().map(Self::advance).sum::<i64>();
        let total = width(text);
        let edge =
            |offset: i64| left + ((offset * i64::from(right - left) + total / 2) / total) as i32;
        let before = width(&text[..start]);
        let x = edge(before).min(right - 1);
        [
            (x, top),
            (edge(before + width(&text[start..end])).max(x + 1), bottom),
        ]
    }

    // A single OCR box can cover an unspaced Chinese line. Estimate the
    // endpoint glyphs using half-width Latin and full-width CJK advances.
    fn selected_part(&self, start: Option<i32>, end: Option<i32>) -> (&str, SearchRect) {
        let [(left, top), (right, bottom)] = self.rect;
        if (start.is_none() && end.is_none()) || !self.text.chars().any(cjk) {
            return (&self.text, self.rect);
        }
        let advance = Self::advance;
        let total: i64 = self.text.chars().map(advance).sum();
        let edge =
            |offset: i64| left + ((offset * i64::from(right - left) + total / 2) / total) as i32;
        let mut offset = 0;
        let mut first = (0, left);
        let mut last = (self.text.len(), right);
        for (index, ch) in self.text.char_indices() {
            let x = edge(offset);
            offset += advance(ch);
            if start.is_some_and(|from| from >= x) {
                first = (index, x);
            }
            if end.is_some_and(|to| to < edge(offset)) {
                last = (index + ch.len_utf8(), edge(offset));
                break;
            }
        }
        (
            &self.text[first.0..last.0],
            [(first.1, top), (last.1, bottom)],
        )
    }
}

pub struct TextPage {
    words: Vec<Word>,
}

impl TextPage {
    fn parse(tsv: &str, width: u32, height: u32) -> Recognition {
        if !tsv.starts_with("level\tpage_num\t") {
            return Err("Unexpected Tesseract output format.".into());
        }
        let mut words = Vec::new();
        let (width, height) = (width as i32, height as i32);
        for row in tsv.lines().skip(1) {
            let fields = row.splitn(12, '\t').collect::<Vec<_>>();
            if fields.len() != 12 || fields[0] != "5" || fields[11].trim().is_empty() {
                continue;
            }
            let number = |index: usize| fields[index].parse::<i32>().ok();
            let (Some(block), Some(paragraph), Some(line), Some(x), Some(y), Some(w), Some(h)) = (
                number(2),
                number(3),
                number(4),
                number(6),
                number(7),
                number(8),
                number(9),
            ) else {
                continue;
            };
            let x2 = x.saturating_add(w).min(width);
            let y2 = y.saturating_add(h).min(height);
            let (x, y) = (x.max(0), y.max(0));
            if x2 <= x || y2 <= y {
                continue;
            }
            words.push(Word {
                text: fields[11].trim().to_owned(),
                rect: [(x, y), (x2, y2)],
                line: [block, paragraph, line],
            });
        }
        Ok(Self { words })
    }

    pub fn select(&self, [start, end]: SearchRect) -> Option<TextSelection> {
        let hit = |(x, y): (i32, i32)| {
            self.words
                .iter()
                .enumerate()
                .filter_map(|(index, word)| {
                    let [(x1, y1), (x2, y2)] = word.rect;
                    let (dx, dy) = ((x1 - x).max(x - x2).max(0), (y1 - y).max(y - y2).max(0));
                    let tolerance = ((y2 - y1) / 3).clamp(4, 22);
                    (dx <= tolerance && dy <= tolerance).then_some((dx + dy, index))
                })
                .min()
                .map(|(_, index)| index)
        };
        let first = hit(start)?;
        let last = hit(end)?;
        let (from, to) = if (first, start.0) <= (last, end.0) {
            (start.0, end.0)
        } else {
            (end.0, start.0)
        };
        let words = &self.words[first.min(last)..=first.max(last)];
        let mut text = String::new();
        let mut rectangles = Vec::with_capacity(words.len());
        for (index, word) in words.iter().enumerate() {
            if index != 0 {
                text.push_str(separator(&words[index - 1], word));
            }
            let (part, rect) = word.selected_part(
                (index == 0).then_some(from),
                (index + 1 == words.len()).then_some(to),
            );
            text.push_str(part);
            rectangles.push(rect);
        }
        Some(TextSelection { text, rectangles })
    }

    pub fn find(&self, query: &str) -> Vec<Vec<SearchRect>> {
        let query = query.to_lowercase();
        if query.is_empty() {
            return Vec::new();
        }
        let mut highlights = Vec::new();
        let mut remaining = 2_000;
        for words in self.words.chunk_by(|a, b| a.line == b.line) {
            let mut text = String::new();
            let mut positions = Vec::with_capacity(words.len());
            for (index, word) in words.iter().enumerate() {
                if index != 0 {
                    text.push_str(separator(&words[index - 1], word));
                }
                let start = text.len();
                text.push_str(&word.text.to_lowercase());
                positions.push(start..text.len());
            }
            for (start, _) in text.match_indices(&query) {
                let end = start + query.len();
                let rectangles: Vec<_> = words
                    .iter()
                    .zip(&positions)
                    .filter(|(_, word)| word.start < end && start < word.end)
                    .take(remaining)
                    .map(|(word, span)| {
                        word.match_rect(
                            &text[span.clone()],
                            start.saturating_sub(span.start),
                            end.min(span.end) - span.start,
                        )
                    })
                    .collect();
                if !rectangles.is_empty() {
                    remaining -= rectangles.len();
                    highlights.push(rectangles);
                    if remaining == 0 {
                        return highlights;
                    }
                }
            }
        }
        highlights
    }
}

fn separator(left: &Word, right: &Word) -> &'static str {
    if left.line != right.line {
        "\n"
    } else if left.text.chars().last().is_some_and(cjk)
        && right.text.chars().next().is_some_and(cjk)
    {
        ""
    } else {
        " "
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn search_marks_only_the_matching_characters_in_a_line_box() {
        let page = TextPage {
            words: vec![Word {
                text: "百姓网搜索通服务协议".into(),
                rect: [(10, 10), (210, 30)],
                line: [0; 3],
            }],
        };
        assert_eq!(page.find("百姓网"), vec![vec![[(10, 10), (70, 30)]]]);
        assert_eq!(page.find("搜索通"), vec![vec![[(70, 10), (130, 30)]]]);
        assert_eq!(page.find("协议"), vec![vec![[(170, 10), (210, 30)]]]);
        let mixed = TextPage {
            words: vec![Word {
                text: "PDF百姓网PDF百姓网".into(),
                rect: [(0, 0), (180, 20)],
                line: [0; 3],
            }],
        };
        assert_eq!(
            mixed.find("百姓网"),
            vec![vec![[(30, 0), (90, 20)]], vec![[(120, 0), (180, 20)]]]
        );
        assert_eq!(
            mixed.find("pdf百"),
            vec![vec![[(0, 0), (50, 20)]], vec![[(90, 0), (140, 20)]]]
        );
    }

    #[test]
    fn chinese_line_box_can_be_selected_in_either_direction() {
        let page = TextPage {
            words: vec![Word {
                text: "中文高亮选择".into(),
                rect: [(10, 10), (130, 30)],
                line: [0; 3],
            }],
        };
        for ends in [[(55, 20), (86, 20)], [(86, 20), (55, 20)]] {
            let selection = page.select(ends).unwrap();
            assert_eq!(selection.text, "高亮");
            assert_eq!(selection.rectangles, [[(50, 10), (90, 30)]]);
        }
    }

    #[test]
    fn word_boxes_support_reverse_selection_and_chinese_search() {
        let tsv = "level\tpage_num\tblock_num\tpar_num\tline_num\tword_num\tleft\ttop\twidth\theight\tconf\ttext\n\
                   5\t1\t1\t1\t1\t1\t12\t20\t31\t16\t95\t跨平台\n\
                   5\t1\t1\t1\t1\t2\t44\t20\t33\t16\t95\t识别\n\
                   5\t1\t1\t1\t2\t1\t12\t40\t55\t16\t95\tPDFSee\n";
        let page = TextPage::parse(tsv, 200, 120).unwrap();
        let selected = page.select([(50, 49), (16, 23)]).unwrap();
        assert_eq!(selected.text, "跨平台识别\nPDFSee");
        assert_eq!(selected.rectangles.len(), 3);
        assert_eq!(
            page.find("平台识"),
            vec![vec![[(22, 20), (43, 36)], [(44, 20), (61, 36)]]]
        );
        assert_eq!(page.find("pdfsee"), vec![vec![[(12, 40), (67, 56)]]]);
        assert!(page.select([(199, 118), (16, 23)]).is_none());
    }
}

#[test]
fn bundled_ocr_uses_private_data_directory() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("PDFSee 测试");
    assert!(Tesseract::bundled(&root).is_none());
    let dir = root.join("ocr");
    fs::create_dir_all(&dir).unwrap();
    let binary = dir.join(if cfg!(windows) {
        "tesseract.exe"
    } else {
        "tesseract"
    });
    File::create(&binary).unwrap();
    let command = Tesseract::bundled(&root).unwrap().command();
    assert_eq!(command.get_program(), binary.as_os_str());
    assert!(command
        .get_envs()
        .any(|(key, value)| key == "TESSDATA_PREFIX"
            && value == Some(dir.join("tessdata").as_os_str())));
}

#[cfg(test)]
pub fn verify_scan(engine: &pdfium_render::prelude::Pdfium, directory: &Path) {
    use pdfium_render::prelude::*;

    let mut text_pdf = engine.create_new_pdf().unwrap();
    let font = text_pdf.fonts_mut().helvetica();
    let mut page = text_pdf
        .pages_mut()
        .create_page_at_end(PdfPagePaperSize::a4())
        .unwrap();
    for (row, text) in [
        "PDFSee scanned page",
        "Cross platform document recognition",
        "Selectable English text",
    ]
    .iter()
    .enumerate()
    {
        page.objects_mut()
            .create_text_object(
                PdfPoints::new(56.0),
                PdfPoints::new(630.0 - row as f32 * 58.0),
                *text,
                font,
                PdfPoints::new(24.0),
            )
            .unwrap();
    }
    let config = PdfRenderConfig::new().set_target_width(1500);
    let bitmap = page
        .render_with_config(&config)
        .unwrap()
        .as_image()
        .unwrap();
    let mut scan = engine.create_new_pdf().unwrap();
    let mut page = scan
        .pages_mut()
        .create_page_at_end(PdfPagePaperSize::a4())
        .unwrap();
    let (width, height) = (page.width(), page.height());
    page.objects_mut()
        .create_image_object(
            PdfPoints::ZERO,
            PdfPoints::ZERO,
            &bitmap,
            Some(width),
            Some(height),
        )
        .unwrap();
    drop(page);
    let document =
        super::pdf::Document::from_snapshot(engine, scan.save_to_bytes().unwrap(), None).unwrap();
    assert!(document.page_text(0).unwrap().trim().is_empty());

    let ocr = Engine::find().expect("available OCR engine");
    #[cfg(target_os = "macos")]
    if std::env::var_os("PDFSEE_TESSERACT").is_none()
        && std::env::var_os("PDFSEE_OCR_LANGS").is_none()
    {
        assert!(matches!(
            &ocr.0,
            Backend::Vision | Backend::VisionWithTesseractFallback(_)
        ));
    }

    let mut worker = Worker::start(
        PageKey {
            path: PathBuf::from("scan.pdf"),
            revision: 0,
            page: 0,
        },
        ocr,
        document.render_image(0).unwrap(),
        egui::Context::default(),
    )
    .unwrap();
    let deadline = Instant::now() + Duration::from_secs(60);
    let recognized = loop {
        if let Some(result) = worker.poll() {
            break result.unwrap();
        }
        assert!(Instant::now() < deadline, "OCR worker timed out");
        thread::sleep(Duration::from_millis(25));
    };
    let matches = recognized.find("document recognition");
    assert_eq!(matches.len(), 1);
    assert_eq!(matches[0].len(), 2);
    let [(x1, y1), (x2, y2)] = matches[0][0];
    let [(x3, y3), (x4, y4)] = matches[0][1];
    let selected = recognized
        .select([
            ((x3 + x4) / 2, (y3 + y4) / 2),
            ((x1 + x2) / 2, (y1 + y2) / 2),
        ])
        .unwrap();
    assert_eq!(selected.text.to_lowercase(), "document recognition");
    assert!(document.page_text(0).unwrap().trim().is_empty());

    if std::env::var_os("PDFSEE_OCR_CHINESE_SMOKE").is_some() {
        let toc =
            super::pdf::Document::open(engine, &directory.join("merged-navigation.pdf"), None)
                .unwrap();
        let ocr = Engine::find().unwrap();
        match &ocr.0 {
            Backend::Tesseract(engine) => engine.languages.set("chi_sim+eng".into()).unwrap(),
            #[cfg(target_os = "macos")]
            Backend::Vision | Backend::VisionWithTesseractFallback(_) => {}
        }
        let chinese = ocr
            .recognize(toc.render_image(0).unwrap(), &AtomicBool::new(false))
            .unwrap();
        assert!(!chinese.find("合并目录").is_empty());
    }
}
