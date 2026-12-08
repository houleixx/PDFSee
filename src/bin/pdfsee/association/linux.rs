use super::tr;
use std::{
    env, fs,
    io::Write,
    path::{Path, PathBuf},
    process::Command,
};

const DESKTOP_FILE: &str = "pdfsee.desktop";
const LEGACY_DESKTOP_FILE: &str = "pdfsee-desktop.desktop";
const APPIMAGE_DESKTOP_FILE: &str = "pdfsee-appimage.desktop";
const MIME_TYPE: &str = "application/pdf";

fn data_home() -> Option<PathBuf> {
    env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
        .or_else(|| env::var_os("HOME").map(|home| PathBuf::from(home).join(".local/share")))
}

fn launcher_path(id: &str) -> Option<PathBuf> {
    let data_dirs = env::var_os("XDG_DATA_DIRS")
        .filter(|value| !value.is_empty())
        .unwrap_or_else(|| "/usr/local/share:/usr/share".into());
    data_home()
        .into_iter()
        .chain(env::split_paths(&data_dirs))
        .filter(|path| path.is_absolute())
        .map(|path| path.join("applications").join(id))
        .find(|path| path.is_file())
}

fn installed_launcher() -> bool {
    launcher_path(DESKTOP_FILE).is_some()
}

fn appimage_entry() -> Option<(PathBuf, String)> {
    let image = env::var("APPIMAGE").ok()?;
    if !Path::new(&image).is_absolute()
        || !Path::new(&image).is_file()
        || image.contains(['\n', '\r'])
    {
        return None;
    }
    let path = data_home()?
        .join("applications")
        .join(APPIMAGE_DESKTOP_FILE);
    Some((path, appimage_desktop_contents(&image)))
}

fn appimage_desktop_contents(image: &str) -> String {
    let mut command = String::new();
    // Desktop entry string escaping is separate from Exec field escaping.
    for character in image.chars() {
        match character {
            '%' => command.push_str("%%"),
            '\\' => command.push_str("\\\\\\\\"),
            '"' | '$' | '`' => {
                command.push_str("\\\\");
                command.push(character);
            }
            _ => command.push(character),
        }
    }
    format!("[Desktop Entry]\nType=Application\nName=PDFSee (AppImage)\nExec=\"{command}\" %f\nIcon=application-pdf\nTerminal=false\nMimeType=application/pdf;\nCategories=Office;\n")
}

pub fn should_prompt() -> bool {
    if env::var_os("APPIMAGE").is_some() {
        let Some((entry, expected)) = appimage_entry() else {
            return false;
        };
        return match xdg_mime(&["query", "default", MIME_TYPE]) {
            Ok(handler) if handler != APPIMAGE_DESKTOP_FILE => true,
            Ok(_) => match fs::read_to_string(entry) {
                Ok(actual) => actual != expected,
                Err(error) => error.kind() == std::io::ErrorKind::NotFound,
            },
            Err(_) => false,
        };
    }
    let packaged = env::current_exe()
        .ok()
        .and_then(|path| path.canonicalize().ok())
        .is_some_and(|path| path == Path::new("/opt/pdfsee/pdfsee"));
    packaged
        && installed_launcher()
        && xdg_mime(&["query", "default", MIME_TYPE]).is_ok_and(|handler| {
            if !matches!(handler.as_str(), DESKTOP_FILE | LEGACY_DESKTOP_FILE) {
                return true;
            }
            launcher_path(&handler)
                .and_then(|path| fs::read_to_string(path).ok())
                .is_some_and(|contents| {
                    !contents
                        .lines()
                        .any(|line| matches!(line, "Exec=pdfsee %F" | "Exec=/opt/pdfsee/pdfsee %F"))
                })
        })
}

pub fn set_default() -> Result<(), String> {
    let desktop_file = if let Some((entry, contents)) = appimage_entry() {
        let directory = entry.parent().unwrap();
        fs::create_dir_all(directory).map_err(|error| error.to_string())?;
        let mut staged =
            tempfile::NamedTempFile::new_in(directory).map_err(|error| error.to_string())?;
        staged
            .write_all(contents.as_bytes())
            .map_err(|error| error.to_string())?;
        staged.persist(&entry).map_err(|error| error.to_string())?;
        // Some desktops discover launchers without this optional cache tool.
        let _ = Command::new("update-desktop-database")
            .arg(directory)
            .output();
        APPIMAGE_DESKTOP_FILE
    } else if env::var_os("APPIMAGE").is_none() && installed_launcher() {
        DESKTOP_FILE
    } else {
        return Err(tr(
            "Install a system package or run PDFSee from an AppImage to register it.",
            "请安装系统软件包或使用 AppImage 运行 PDFSee，再设置文件关联。",
        )
        .into());
    };

    xdg_mime(&["default", desktop_file, MIME_TYPE])?;
    if xdg_mime(&["query", "default", MIME_TYPE])? != desktop_file {
        return Err(tr(
            "The desktop did not select PDFSee. Use your file manager’s Open With settings.",
            "桌面环境未将 PDFSee 设为默认，请在文件管理器的「打开方式」中设置。",
        )
        .into());
    }
    Ok(())
}

fn xdg_mime(args: &[&str]) -> Result<String, String> {
    let output = Command::new("xdg-mime")
        .args(args)
        .output()
        .map_err(|error| {
            format!(
                "{}: {error}",
                tr("Could not run xdg-mime", "无法运行 xdg-mime")
            )
        })?;
    if !output.status.success() {
        return Err(format!(
            "xdg-mime: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }
    Ok(String::from_utf8_lossy(&output.stdout).trim().to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn appimage_launcher_preserves_exec_and_desktop_entry_escaping() {
        let contents = appimage_desktop_contents(r#"/tmp/PDF 100% "$file"`x`\v.AppImage"#);
        assert!(contents.contains(r#"Exec="/tmp/PDF 100%% \\"\\$file\\"\\`x\\`\\\\v.AppImage" %f"#));
    }
}
