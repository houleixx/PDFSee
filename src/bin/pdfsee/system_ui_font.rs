use eframe::egui;
use std::{path::Path, sync::Arc};

const REGULAR: &str = "system-ui";
const EMPHASIS: &str = "system-ui-emphasis";

pub(super) fn install(fonts: &mut egui::FontDefinitions) {
    let (regular, emphasis) = system_faces();
    if let Some(regular) = regular {
        fonts.font_data.insert(REGULAR.into(), Arc::new(regular));
        for family in [
            egui::FontFamily::Proportional,
            egui::FontFamily::Name("dialog-body".into()),
        ] {
            if let Some(fallback) = fonts.families.get_mut(&family) {
                fallback.insert(0, REGULAR.into());
            }
        }
    }
    if let Some(emphasis) = emphasis {
        fonts.font_data.insert(EMPHASIS.into(), Arc::new(emphasis));
        if let Some(fallback) = fonts
            .families
            .get_mut(&egui::FontFamily::Name("ui-bold".into()))
        {
            fallback.insert(0, EMPHASIS.into());
        }
    }
}

fn read_face(path: &Path, index: u32) -> Option<egui::FontData> {
    let mut face = egui::FontData::from_owned(std::fs::read(path).ok()?);
    face.index = index;
    Some(face)
}

#[cfg(target_os = "macos")]
fn system_faces() -> (Option<egui::FontData>, Option<egui::FontData>) {
    // San Francisco is a variable face. egui loads its default weight.
    let regular = read_face(Path::new("/System/Library/Fonts/SFNS.ttf"), 0);
    (regular, None)
}

#[cfg(windows)]
fn system_faces() -> (Option<egui::FontData>, Option<egui::FontData>) {
    let root = std::env::var_os("SystemRoot").unwrap_or_else(|| r"C:\Windows".into());
    let fonts = Path::new(&root).join("Fonts");
    (
        read_face(&fonts.join("segoeui.ttf"), 0),
        read_face(&fonts.join("seguisb.ttf"), 0),
    )
}

#[cfg(target_os = "linux")]
fn system_faces() -> (Option<egui::FontData>, Option<egui::FontData>) {
    let configured = std::env::var("XDG_CURRENT_DESKTOP")
        .ok()
        .and_then(|desktop| {
            if desktop
                .split(':')
                .any(|name| name.eq_ignore_ascii_case("Deepin") || name.eq_ignore_ascii_case("DDE"))
            {
                desktop_font_setting("com.deepin.dde.appearance", "font-standard")
            } else if desktop
                .split(':')
                .any(|name| name.eq_ignore_ascii_case("GNOME"))
            {
                let name = desktop_font_setting("org.gnome.desktop.interface", "font-name")?;
                // GNOME stores a point size after the font family.
                Some(match name.rsplit_once(' ') {
                    Some((family, size)) if size.parse::<f32>().is_ok() => family.to_owned(),
                    _ => name,
                })
            } else {
                None
            }
        });
    let Some(regular) = font_match(configured.as_deref().unwrap_or("system-ui"), "regular") else {
        return (None, None);
    };
    let emphasis = font_match(&regular.family, "demibold")
        .filter(|face| {
            face.family == regular.family
                && (face.file != regular.file || face.index != regular.index)
        })
        .and_then(|face| read_face(&face.file, face.index));
    (read_face(&regular.file, regular.index), emphasis)
}

#[cfg(target_os = "linux")]
fn desktop_font_setting(schema: &str, key: &str) -> Option<String> {
    let output = std::process::Command::new("/usr/bin/gsettings")
        .args(["get", schema, key])
        .output()
        .ok()
        .filter(|output| output.status.success())?;
    let value = std::str::from_utf8(&output.stdout)
        .ok()?
        .trim()
        .trim_matches('\'');
    (!value.is_empty()).then(|| value.to_owned())
}

#[cfg(target_os = "linux")]
struct FontMatch {
    family: String,
    file: std::path::PathBuf,
    index: u32,
}

#[cfg(target_os = "linux")]
fn font_match(family: &str, weight: &str) -> Option<FontMatch> {
    use std::os::unix::ffi::OsStrExt;

    let output = std::process::Command::new("/usr/bin/fc-match")
        .args([
            "--format=%{family[0]}\n%{index}\n%{file}",
            &format!("{family}:lang=en:weight={weight}"),
        ])
        .output()
        .ok()
        .filter(|output| output.status.success())?;
    let mut fields = output.stdout.splitn(3, |byte| *byte == b'\n');
    let family = std::str::from_utf8(fields.next()?).ok()?.to_owned();
    // The upper bits describe a variable-font instance, which egui cannot select.
    let index = std::str::from_utf8(fields.next()?)
        .ok()?
        .parse::<u32>()
        .ok()?
        & 0xffff;
    let file = std::path::PathBuf::from(std::ffi::OsStr::from_bytes(fields.next()?));
    Some(FontMatch {
        family,
        file,
        index,
    })
}

#[cfg(not(any(target_os = "macos", windows, target_os = "linux")))]
fn system_faces() -> (Option<egui::FontData>, Option<egui::FontData>) {
    (None, None)
}
