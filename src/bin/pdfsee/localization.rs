use super::{menu_style, workspace::toolbar_icon};
use eframe::egui;
use std::{
    path::PathBuf,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
};

const STORAGE_KEY: &str = "language";
static CHINESE: AtomicBool = AtomicBool::new(false);

pub fn tr(english: &'static str, chinese: &'static str) -> &'static str {
    if chinese_ui() {
        chinese
    } else {
        english
    }
}

pub(super) fn chinese_ui() -> bool {
    CHINESE.load(Ordering::Relaxed)
}

#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
pub enum Language {
    #[default]
    System,
    English,
    SimplifiedChinese,
}

impl Language {
    pub(super) const OPTIONS: [Self; 3] = [Self::System, Self::English, Self::SimplifiedChinese];

    fn from_storage(value: &str) -> Self {
        match value {
            "en" => Self::English,
            "zh-CN" => Self::SimplifiedChinese,
            _ => Self::System,
        }
    }

    fn storage_value(self) -> &'static str {
        match self {
            Self::System => "system",
            Self::English => "en",
            Self::SimplifiedChinese => "zh-CN",
        }
    }

    pub(super) fn label(self) -> &'static str {
        match self {
            Self::System => tr("System language", "跟随系统"),
            Self::English => "English",
            Self::SimplifiedChinese => "简体中文",
        }
    }

    fn uses_chinese(self, system: bool) -> bool {
        match self {
            Self::System => system,
            Self::English => false,
            Self::SimplifiedChinese => true,
        }
    }
}

#[derive(Default, Clone)]
pub struct Preference {
    language: Language,
    env_override: Option<bool>,
    system_chinese: bool,
}

impl Preference {
    pub fn load(storage: Option<&dyn eframe::Storage>) -> Self {
        let state = Self {
            language: storage
                .and_then(|storage| storage.get_string(STORAGE_KEY))
                .as_deref()
                .map(Language::from_storage)
                .unwrap_or_default(),
            env_override: std::env::var("PDFSEE_LANGUAGE")
                .ok()
                .filter(|value| !value.trim().is_empty())
                .map(|value| is_chinese(&value)),
            system_chinese: system_is_chinese(),
        };
        state.apply();
        state
    }

    pub fn save(&self, storage: &mut dyn eframe::Storage) {
        storage.set_string(STORAGE_KEY, self.language.storage_value().into());
    }

    pub fn current(&self) -> (Language, bool) {
        match self.env_override {
            Some(true) => (Language::SimplifiedChinese, true),
            Some(false) => (Language::English, true),
            None => (self.language, false),
        }
    }
    fn uses_chinese(&self) -> bool {
        self.env_override
            .unwrap_or_else(|| self.language.uses_chinese(self.system_chinese))
    }

    fn apply(&self) {
        CHINESE.store(self.uses_chinese(), Ordering::Relaxed);
    }

    pub fn menu(&self, ui: &mut egui::Ui) -> Option<Language> {
        let mut picked = None;
        menu_style::submenu(
            ui,
            tr("Language", "语言"),
            toolbar_icon!("languages"),
            |ui| {
                ui.set_min_width(158.0);
                if self.env_override.is_some() {
                    ui.label(tr(
                        "Language is set by PDFSEE_LANGUAGE for this session.",
                        "本次启动的语言由 PDFSEE_LANGUAGE 指定。",
                    ));
                    return;
                }
                for language in Language::OPTIONS {
                    if menu_style::choice(ui, language.label(), None, self.language == language)
                        .clicked()
                    {
                        picked = Some(language);
                        ui.close_menu();
                    }
                }
            },
        );
        picked
    }

    pub fn select(&mut self, language: Language) {
        self.language = language;
        self.apply();
    }

    #[cfg(target_os = "macos")]
    pub(super) fn menu_selection(&self) -> Option<Language> {
        self.env_override.is_none().then_some(self.language)
    }
}

pub(super) fn is_chinese(language: &str) -> bool {
    language
        .trim()
        .split(['-', '_', '.', '@'])
        .next()
        .is_some_and(|code| code.eq_ignore_ascii_case("zh"))
}

#[cfg(target_os = "macos")]
fn system_is_chinese() -> bool {
    super::macos_open::prefers_chinese()
}

#[cfg(windows)]
fn system_is_chinese() -> bool {
    // The primary language ID occupies the low 10 bits of a Windows LANGID.
    use windows_sys::Win32::Globalization::GetUserDefaultUILanguage;
    unsafe { GetUserDefaultUILanguage() & 0x03ff == 0x04 }
}

#[cfg(not(any(windows, target_os = "macos")))]
fn system_is_chinese() -> bool {
    ["LC_ALL", "LC_MESSAGES", "LANG"]
        .into_iter()
        .filter_map(|name| std::env::var(name).ok())
        .find(|value| !value.is_empty())
        .is_some_and(|value| is_chinese(&value))
}

// Both macOS STHeiti collections list TC first, then SC.
#[cfg(target_os = "macos")]
fn heiti_sc(bytes: Vec<u8>) -> Option<egui::FontData> {
    super::system_ui_font::validated_face(bytes, 1)
}

pub fn install_fonts(context: &egui::Context) {
    #[cfg(target_os = "macos")]
    let paths = [PathBuf::from("/System/Library/Fonts/STHeiti Medium.ttc")];
    #[cfg(windows)]
    let paths = ["msyh.ttc", "simsun.ttc"].map(|name| {
        std::env::var_os("SystemRoot")
            .map_or_else(|| PathBuf::from(r"C:\Windows"), PathBuf::from)
            .join("Fonts")
            .join(name)
    });
    #[cfg(not(any(windows, target_os = "macos")))]
    let paths = [
        "/usr/share/fonts/opentype/noto/NotoSansCJK-Regular.ttc",
        "/usr/share/fonts/noto-cjk/NotoSansCJK-Regular.ttc",
        "/usr/share/fonts/noto-cjk/NotoSansCJKsc-Regular.otf",
        "/usr/share/fonts/google-noto-cjk/NotoSansCJK-Regular.ttc",
        "/usr/share/fonts/truetype/wqy/wqy-zenhei.ttc",
    ]
    .map(PathBuf::from);

    let font = paths.iter().find_map(|path| {
        #[cfg(target_os = "macos")]
        {
            heiti_sc(std::fs::read(path).ok()?)
        }
        #[cfg(not(target_os = "macos"))]
        {
            // The standard Noto CJK collection puts Simplified Chinese after JP and KR.
            let index = if path
                .file_name()
                .is_some_and(|name| name == "NotoSansCJK-Regular.ttc")
            {
                2
            } else {
                0
            };
            super::system_ui_font::read_face(path, index)
        }
    });
    #[cfg(target_os = "linux")]
    let font = font.or_else(fontconfig_chinese);
    let mut fonts = egui::FontDefinitions::default();
    if let Some(font) = font {
        const NAME: &str = "system-cjk";
        fonts.font_data.insert(NAME.into(), Arc::new(font));
        for fallback in fonts.families.values_mut() {
            fallback.push(NAME.into());
        }
    }
    let mut dialog_body = fonts.families[&egui::FontFamily::Proportional].clone();
    #[cfg(target_os = "macos")]
    if let Some(font) = super::system_ui_font::read_face(
        std::path::Path::new("/System/Library/Fonts/STHeiti Light.ttc"),
        1,
    ) {
        let name = "dialog-cjk-regular";
        fonts.font_data.insert(name.into(), Arc::new(font));
        if let Some(index) = dialog_body.iter().position(|font| font == "system-cjk") {
            dialog_body[index] = name.into();
        }
    }
    fonts.families.insert(
        egui::FontFamily::Name("dialog-body".into()),
        std::mem::take(&mut dialog_body),
    );
    #[cfg(target_os = "macos")]
    let brand = PathBuf::from("/System/Library/Fonts/Supplemental/Georgia Bold.ttf");
    #[cfg(windows)]
    let brand = std::env::var_os("SystemRoot")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(r"C:\Windows"))
        .join("Fonts")
        .join("georgiab.ttf");
    #[cfg(target_os = "linux")]
    let brand = PathBuf::from("/usr/share/fonts/truetype/liberation2/LiberationSerif-Bold.ttf");
    #[cfg(not(any(windows, target_os = "macos", target_os = "linux")))]
    let brand = PathBuf::new();

    let mut family = fonts.families[&egui::FontFamily::Proportional].clone();
    if let Some(font) = super::system_ui_font::read_face(&brand, 0) {
        fonts.font_data.insert("brand".into(), Arc::new(font));
        family.insert(0, "brand".into());
    }
    fonts
        .families
        .insert(egui::FontFamily::Name("brand".into()), family);
    #[cfg(target_os = "macos")]
    let bold = PathBuf::from("/System/Library/Fonts/Supplemental/Arial Bold.ttf");
    #[cfg(windows)]
    let bold = std::env::var_os("SystemRoot")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(r"C:\Windows"))
        .join("Fonts")
        .join("arialbd.ttf");
    #[cfg(target_os = "linux")]
    let bold = PathBuf::from("/usr/share/fonts/truetype/liberation2/LiberationSans-Bold.ttf");
    #[cfg(not(any(windows, target_os = "macos", target_os = "linux")))]
    let bold = PathBuf::new();

    let mut family = fonts.families[&egui::FontFamily::Proportional].clone();
    if let Some(font) = super::system_ui_font::read_face(&bold, 0) {
        fonts.font_data.insert("ui-bold".into(), Arc::new(font));
        family.insert(0, "ui-bold".into());
    }
    #[cfg(windows)]
    if let Some(font) = super::system_ui_font::read_face(&bold.with_file_name("msyhbd.ttc"), 0) {
        const BOLD_CJK: &str = "system-cjk-bold";
        fonts.font_data.insert(BOLD_CJK.into(), Arc::new(font));
        let fallback = family
            .iter()
            .position(|name| name == "system-cjk")
            .unwrap_or(family.len());
        family.insert(fallback, BOLD_CJK.into());
    }
    fonts
        .families
        .insert(egui::FontFamily::Name("ui-bold".into()), family);
    super::system_ui_font::install(&mut fonts);
    for name in ["text-serif", "text-system", "text-arial", "text-sans"] {
        fonts.families.insert(
            egui::FontFamily::Name(name.into()),
            fonts.families[&egui::FontFamily::Name("dialog-body".into())].clone(),
        );
    }
    context.set_fonts(fonts);
    for theme in [egui::Theme::Light, egui::Theme::Dark] {
        context.style_mut_of(theme, |style| {
            for (role, family) in [
                (egui::TextStyle::Button, "dialog-body"),
                (egui::TextStyle::Name("primary-action".into()), "ui-medium"),
            ] {
                style.text_styles.insert(
                    role,
                    egui::FontId::new(13., egui::FontFamily::Name(family.into())),
                );
            }
        });
    }
}

#[cfg(target_os = "linux")]
fn fontconfig_chinese() -> Option<egui::FontData> {
    use std::{os::unix::ffi::OsStrExt, process::Command};

    let output = Command::new("/usr/bin/fc-match")
        .args([
            "--format=%{lang}\n%{index}\n%{file}",
            "sans-serif:lang=zh-cn",
        ])
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let mut fields = output.stdout.splitn(3, |byte| *byte == b'\n');
    if !fields
        .next()?
        .split(|byte| *byte == b'|')
        .any(|lang| lang == b"zh-cn")
    {
        return None;
    }
    let index = std::str::from_utf8(fields.next()?)
        .ok()?
        .parse::<u32>()
        .ok()?;
    let path = PathBuf::from(std::ffi::OsStr::from_bytes(fields.next()?));
    // Fontconfig encodes the named variable-font instance in the upper bits.
    super::system_ui_font::read_face(&path, index & 0xffff)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recognizes_chinese_locale_names() {
        for language in ["zh", "zh-Hans", "zh_CN.UTF-8", "zh-Hant-TW", " ZH_CN "] {
            assert!(is_chinese(language), "{language}");
        }
        for language in ["en_US.UTF-8", "C", "", "zho", "en-zh"] {
            assert!(!is_chinese(language), "{language}");
        }
    }

    #[test]
    fn stored_choice_and_launch_override_resolve_in_order() {
        for choice in Language::OPTIONS {
            assert_eq!(Language::from_storage(choice.storage_value()), choice);
        }
        assert_eq!(Language::from_storage("obsolete"), Language::System);
        let mut preference = Preference {
            language: Language::System,
            system_chinese: true,
            env_override: None,
        };
        assert!(preference.uses_chinese());
        preference.language = Language::English;
        assert!(!preference.uses_chinese());
        preference.env_override = Some(true);
        assert!(preference.uses_chinese());
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn system_fallback_renders_chinese_reader_labels() {
        let context = egui::Context::default();
        install_fonts(&context);
        let _ = context.run(egui::RawInput::default(), |context| {
            for family in [
                egui::FontFamily::Proportional,
                egui::FontFamily::Name("dialog-body".into()),
            ] {
                for mark in ["。", "，"] {
                    let galley = context.fonts(|fonts| {
                        fonts.layout_no_wrap(
                            mark.to_owned(),
                            egui::FontId::new(40., family.clone()),
                            egui::Color32::WHITE,
                        )
                    });
                    let center = galley.rows[0].visuals.mesh_bounds.center();
                    assert!(
                        center.x < galley.size().x * 0.4 && center.y > galley.size().y * 0.6,
                        "{mark} {center:?}"
                    );
                }
            }
            assert!(context.fonts(|fonts| {
                fonts.has_glyphs(&egui::FontId::proportional(14.0), "打开页面书签缩放打印")
            }));
        });
    }
}
