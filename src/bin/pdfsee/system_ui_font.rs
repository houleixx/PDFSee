use eframe::egui;
use std::{path::Path, sync::Arc};

const REGULAR: &str = "system-ui";
const EMPHASIS: &str = "system-ui-emphasis";

pub(super) fn install(fonts: &mut egui::FontDefinitions) {
    let (regular, emphasis) = system_faces();
    install_faces(fonts, regular, emphasis);
}

fn install_faces(
    fonts: &mut egui::FontDefinitions,
    regular: Option<egui::FontData>,
    emphasis: Option<egui::FontData>,
) {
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
    let mut medium = fonts.families[&egui::FontFamily::Proportional].clone();
    if let Some(emphasis) = emphasis {
        medium.insert(0, EMPHASIS.into());
        fonts.font_data.insert(EMPHASIS.into(), Arc::new(emphasis));
        if let Some(fallback) = fonts
            .families
            .get_mut(&egui::FontFamily::Name("ui-bold".into()))
        {
            fallback.insert(0, EMPHASIS.into());
        }
    }
    #[cfg(target_os = "macos")]
    if let Some(face) = mac_medium() {
        fonts
            .font_data
            .insert("action-medium".into(), Arc::new(face));
        medium.insert(0, "action-medium".into());
    }
    fonts
        .families
        .insert(egui::FontFamily::Name("ui-medium".into()), medium);
}

// egui cannot select the medium instance of the variable SF font. Look up
// a static medium face by name, since TTC ordering varies across releases.
#[cfg(target_os = "macos")]
fn mac_medium() -> Option<egui::FontData> {
    let bytes = std::fs::read("/System/Library/Fonts/HelveticaNeue.ttc").ok()?;
    let index = (0..ttf_parser::fonts_in_collection(&bytes)?).find(|&i| {
        ttf_parser::Face::parse(&bytes, i).is_ok_and(|face| {
            face.names().into_iter().any(|name| {
                name.name_id == ttf_parser::name_id::POST_SCRIPT_NAME
                    && (name.name == b"HelveticaNeue-Medium"
                        || name.to_string().as_deref() == Some("HelveticaNeue-Medium"))
            })
        })
    })?;
    validated_face(bytes, index)
}

// egui's font rasterizer uses the same ttf-parser version. Fontconfig can
// return formats it supports but egui does not (e.g. WOFF2), or a bad face
// index. Validate before inserting anything into FontDefinitions: egui
// panics when it later attempts to initialize an invalid face.
pub(super) fn validated_face(bytes: Vec<u8>, index: u32) -> Option<egui::FontData> {
    ttf_parser::Face::parse(&bytes, index).ok()?;
    let mut face = egui::FontData::from_owned(bytes);
    face.index = index;
    Some(face)
}

pub(super) fn read_face(path: &Path, index: u32) -> Option<egui::FontData> {
    validated_face(std::fs::read(path).ok()?, index)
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
            if crate::linux_desktop::is_deepin(&desktop) {
                crate::linux_desktop::setting("com.deepin.dde.appearance", "font-standard")
            } else if desktop
                .split(':')
                .any(|name| name.eq_ignore_ascii_case("GNOME"))
            {
                let name =
                    crate::linux_desktop::setting("org.gnome.desktop.interface", "font-name")?;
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
    let Some(regular_face) = read_face(&regular.file, regular.index) else {
        return (None, None);
    };
    let emphasis = font_match(&regular.family, "demibold")
        .filter(|face| {
            face.family == regular.family
                && (face.file != regular.file || face.index != regular.index)
        })
        .and_then(|face| read_face(&face.file, face.index));
    (Some(regular_face), emphasis)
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn invalid_external_faces_leave_builtin_fonts_renderable() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("unsupported.woff2");
        // Fontconfig can select WOFF2; a WOFF2 signature is not a TrueType face.
        let mut woff2 = vec![0; 48];
        woff2[..4].copy_from_slice(b"wOF2");
        std::fs::write(&path, woff2).unwrap();
        assert!(read_face(&path, 0).is_none());
        assert!(validated_face(b"not a font".to_vec(), 0).is_none());
        assert!(read_face(&dir.path().join("missing.ttf"), 0).is_none());

        let mut fonts = egui::FontDefinitions::default();
        let default = fonts.families[&egui::FontFamily::Proportional].clone();
        for family in ["dialog-body", "ui-bold"] {
            fonts
                .families
                .insert(egui::FontFamily::Name(family.into()), default.clone());
        }
        let valid_bytes = fonts.font_data[&default[0]].font.to_vec();
        assert!(validated_face(valid_bytes.clone(), 0).is_some());
        assert!(validated_face(valid_bytes, u32::MAX).is_none());
        install_faces(&mut fonts, read_face(&path, 0), read_face(&path, 0));
        assert!(!fonts.font_data.contains_key(REGULAR));
        assert!(!fonts.font_data.contains_key(EMPHASIS));
        assert_eq!(fonts.families[&egui::FontFamily::Proportional], default);

        let ctx = egui::Context::default();
        ctx.set_fonts(fonts);
        let _ = ctx.run(egui::RawInput::default(), |ctx| {
            ctx.fonts(|fonts| {
                for family in [
                    egui::FontFamily::Proportional,
                    egui::FontFamily::Name("dialog-body".into()),
                    egui::FontFamily::Name("ui-medium".into()),
                ] {
                    let galley = fonts.layout_no_wrap(
                        "PDFSee".into(),
                        egui::FontId::new(14., family),
                        egui::Color32::WHITE,
                    );
                    assert!(galley.size().x > 0.);
                }
            });
        });
    }
}
