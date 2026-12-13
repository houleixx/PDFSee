//! Editable page text. Coordinates are in PDF points in the displayed page's
//! top-left coordinate system. The page matrix maps them to PDF user space.
mod editor;
mod font;
mod storage;
use crate::localization::tr;
pub use editor::{tool_button, Editor, Outcome};
use eframe::egui::{self, Color32, FontFamily, FontId, Vec2};
use serde::{Deserialize, Serialize};
pub use storage::{find, write, Change};

#[derive(Clone, Copy, PartialEq, Debug, Serialize, Deserialize)]
enum Face {
    System,
    Arial,
    Sans,
    Serif,
    Mono,
}
impl Face {
    // Read large CJK collections only when the user first selects that face.
    fn prepare(self, ctx: &egui::Context) {
        use egui::epaint::text::{FontInsert, FontPriority, InsertFontFamily};
        let id = egui::Id::new(("pdf-font", self.family()));
        if ctx.data_mut(|d| d.get_temp::<bool>(id).unwrap_or_default()) {
            return;
        }
        ctx.data_mut(|d| d.insert_temp(id, true));
        #[cfg(target_os = "macos")]
        let path = match self {
            Self::System => crate::macos_open::pingfang_path(),
            Self::Serif => Some("/System/Library/Fonts/Supplemental/Songti.ttc".into()),
            Self::Arial => Some("/System/Library/Fonts/Supplemental/Arial.ttf".into()),
            _ => None,
        };
        #[cfg(windows)]
        let path = {
            let root = std::env::var_os("SystemRoot").unwrap_or_else(|| r"C:\Windows".into());
            let dir = std::path::Path::new(&root).join("Fonts");
            match self {
                Self::Serif => Some(dir.join("simsun.ttc")),
                Self::Arial => Some(dir.join("arial.ttf")),
                Self::Sans => Some(dir.join("simhei.ttf")),
                _ => None,
            }
        };
        #[cfg(not(any(windows, target_os = "macos")))]
        let path: Option<std::path::PathBuf> = match self {
            Self::Serif => Some("/usr/share/fonts/opentype/noto/NotoSerifCJK-Regular.ttc".into()),
            Self::Arial => {
                Some("/usr/share/fonts/truetype/liberation2/LiberationSans-Regular.ttf".into())
            }
            _ => None,
        };
        let Some(bytes) = path.and_then(|p| std::fs::read(p).ok()) else {
            return;
        };
        let mut data = egui::FontData::from_owned(bytes);
        data.index = if self == Self::System {
            (0..ttf_parser::fonts_in_collection(&data.font).unwrap_or(1))
                .find(|&index| {
                    ttf_parser::Face::parse(&data.font, index).is_ok_and(|f| {
                        f.names().into_iter().any(|n| {
                            n.name_id == ttf_parser::name_id::POST_SCRIPT_NAME
                                && n.to_string().as_deref() == Some("PingFangSC-Regular")
                        })
                    })
                })
                .unwrap_or(0)
        } else if cfg!(target_os = "linux") && self == Self::Serif {
            2
        } else {
            0
        };
        if ttf_parser::Face::parse(&data.font, data.index).is_ok() {
            ctx.add_font(FontInsert::new(
                &format!("pdf-{self:?}"),
                data,
                vec![InsertFontFamily {
                    family: self.family(),
                    priority: FontPriority::Highest,
                }],
            ));
            ctx.request_repaint();
        }
    }
    fn family(self) -> FontFamily {
        match self {
            Self::System => FontFamily::Name("text-system".into()),
            Self::Arial => FontFamily::Name("text-arial".into()),
            Self::Sans => FontFamily::Name("text-sans".into()),
            Self::Serif => FontFamily::Name("text-serif".into()),
            Self::Mono => FontFamily::Monospace,
        }
    }
    fn label(self) -> &'static str {
        match self {
            Self::System => {
                if cfg!(target_os = "macos") {
                    tr("PingFang", "苹方")
                } else if cfg!(windows) {
                    tr("YaHei", "雅黑")
                } else {
                    tr("System", "系统")
                }
            }
            Self::Arial => "Arial",
            Self::Sans => tr("Sans", "黑体"),
            Self::Serif => tr("Serif", "宋体"),
            Self::Mono => tr("Mono", "等宽"),
        }
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Style {
    face: Face,
    size: u8,
    bold: bool,
    italic: bool,
    color: [u8; 3],
    align: egui::Align,
}
impl Default for Style {
    fn default() -> Self {
        Self {
            face: Face::System,
            size: 14,
            bold: false,
            italic: false,
            color: [25, 26, 29],
            align: egui::Align::Min,
        }
    }
}
impl Style {
    fn ink(self) -> Color32 {
        let [r, g, b] = self.color;
        Color32::from_rgb(r, g, b)
    }
    fn layout(
        self,
        ui: &egui::Context,
        text: &str,
        scale: f32,
        width: f32,
    ) -> std::sync::Arc<egui::Galley> {
        let size = self.size as f32 * scale;
        let mut job = egui::text::LayoutJob::default();
        job.wrap.max_width = width;
        job.halign = self.align;
        job.append(
            text,
            0.,
            egui::TextFormat {
                font_id: FontId::new(size, self.face.family()),
                color: self.ink(),
                italics: self.italic,
                line_height: Some(size * 1.4),
                ..Default::default()
            },
        );
        ui.fonts(|f| f.layout_job(job))
    }
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TextBox {
    text: String,
    pub style: Style,
    origin: [f32; 2],
    width: f32,
    height: f32,
    matrix: [f32; 6],
}
impl TextBox {
    fn pos(&self) -> Vec2 {
        Vec2::from(self.origin)
    }
    fn valid(&self) -> bool {
        (6..=96).contains(&self.style.size)
            && self.text.chars().count() <= 4096
            && self
                .origin
                .iter()
                .chain(&self.matrix)
                .all(|n| n.is_finite() && n.abs() < 1e7)
            && (1.0..=100000.).contains(&self.width)
            && (1.0..=100000.).contains(&self.height)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pdf::{self, Document, Edit};
    use pdfium_render::prelude::PdfPagePaperSize;
    #[test]
    #[ignore = "requires PDFium 7350"]
    fn searchable_editable_text_roundtrip() {
        let engine = pdf::test_engine();
        let ctx = egui::Context::default();
        crate::localization::install_fonts(&ctx);
        Face::System.prepare(&ctx);
        Face::Serif.prepare(&ctx);
        let _ = ctx.run(
            egui::RawInput {
                max_texture_side: Some(4096),
                ..Default::default()
            },
            |_| {},
        );
        let mut sample = engine.create_new_pdf().unwrap();
        sample
            .pages_mut()
            .create_page_at_end(PdfPagePaperSize::a4())
            .unwrap();
        let bytes = sample.save_to_bytes().unwrap();
        let doc = Document::from_snapshot(engine, bytes, None).unwrap();
        // A minimal Windows installation may omit the optional Chinese fonts.
        // Exercise the same save, search and edit path there with Latin text.
        let (name, update) = if cfg!(windows)
            && !ctx.fonts(|fonts| {
                fonts.has_glyphs(&FontId::new(14., Face::System.family()), "林予安更新文字")
            }) {
            ("Lin", "Updated")
        } else {
            ("林予安", "更新文字")
        };
        let mut text = TextBox {
            text: format!("{name} PDFSee"),
            style: Style::default(),
            origin: [50., 100.],
            width: 180.,
            height: 24.,
            matrix: [1., 0., 0., 1., 50., 742.],
        };
        let edit = |doc: &Document<'static>, key: Option<&str>, item: Option<&TextBox>| {
            doc.edited(
                engine,
                None,
                0,
                Edit::TextBox(Change {
                    ctx: &ctx,
                    original: key,
                    replacement: item,
                }),
            )
            .unwrap()
        };
        let (first, _) = edit(&doc, None, Some(&text));

        let directory = tempfile::tempdir().unwrap();
        let original = directory.path().join("source.pdf");
        let copy = directory.path().join("copy.pdf");
        sample.save_to_file(&original).unwrap();
        first.save_edited_copy(&original, &copy).unwrap();
        assert!(Document::open(engine, &original, None)
            .unwrap()
            .page_text(0)
            .unwrap()
            .is_empty());
        let reopened = Document::open(engine, &copy, None).unwrap();
        let bytes = reopened.reader_snapshot().unwrap();
        let extracted = reopened.page_text(0).unwrap();
        assert!(
            extracted.contains(name) && extracted.contains("PDFSee"),
            "{extracted:?}"
        );
        assert!(reopened.page_contains(0, name).unwrap());
        assert!(
            reopened
                .render(0)
                .unwrap()
                .pixels
                .chunks_exact(4)
                .filter(|p| p[0] < 120)
                .count()
                > 100
        );
        let (key, read) = find(
            &bytes,
            None,
            0,
            egui::vec2(54., 110.),
            [1., 0., 0., 1., 0., 842.],
        )
        .unwrap()
        .unwrap();
        assert_eq!(read, text);
        text.text = format!("{update}\nSecond line");
        text.style.bold = true;
        text.style.italic = true;
        text.style.face = Face::Serif;
        text.style.align = egui::Align::Center;
        text.style.color = [153, 30, 20];
        text.height = 48.;
        let (second, mut undo) = edit(&reopened, Some(&key), Some(&text));
        assert!(second.page_contains(0, update).unwrap());
        assert!(!second.page_contains(0, name).unwrap());
        assert!(undo
            .restore(engine, None)
            .unwrap()
            .page_contains(0, name)
            .unwrap());
        let (key, _) = find(
            &second.reader_snapshot().unwrap(),
            None,
            0,
            egui::vec2(54., 110.),
            [1., 0., 0., 1., 0., 842.],
        )
        .unwrap()
        .unwrap();
        let (removed, _) = edit(&second, Some(&key), None);
        assert!(removed.page_text(0).unwrap().is_empty());
    }
}
