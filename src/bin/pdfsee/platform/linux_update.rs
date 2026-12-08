use crate::localization::tr;
use std::{
    env, fs,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

const INSTALL_PACKAGE: &str = r#"
/usr/bin/pkexec "$@"
status=$?
if [ "$status" -ne 0 ]; then
    printf '\n%s (%s)\n' "$PDFSEE_UPDATE_ERROR" "$status"
    printf '%s' "$PDFSEE_UPDATE_CLOSE"
    read -r ignored
fi
exit "$status"
"#;

const REPLACE_IMAGE: &str = r#"
stage=$1
target=$2
parent=$3
for attempt in {1..100}; do
    kill -0 "$parent" 2>/dev/null || break
    sleep 0.1
done
if kill -0 "$parent" 2>/dev/null; then
    rm -rf -- "$stage"
    exit 1
fi
backup="$stage/previous"
if mv -fT -- "$stage/incoming" "$target"; then
    "$target" &
    viewer=$!
    sleep 1
    if ! kill -0 "$viewer" 2>/dev/null && ! wait "$viewer"; then
        mv -fT -- "$backup" "$target" || exit 1
        "$target" &
    fi
else
    "$target" &
fi
rm -rf -- "$stage"
"#;

pub(super) struct Prepared(pub PathBuf);

pub(super) fn formats() -> &'static [&'static str] {
    if running_image().is_some() {
        &["AppImage"]
    } else if Path::new("/etc/debian_version").is_file() {
        &["deb"]
    } else if ["/usr/bin/dnf", "/usr/bin/zypper"]
        .iter()
        .any(|path| Path::new(path).is_file())
    {
        &["rpm"]
    } else {
        &[]
    }
}

impl Prepared {
    pub fn launch(self) -> Result<(), String> {
        let package = self.0.canonicalize().map_err(message)?;
        match package.extension().and_then(|suffix| suffix.to_str()) {
            Some(suffix) if suffix.eq_ignore_ascii_case("appimage") => replace_image(&package),
            Some("deb") => {
                if let Some(installer) = ["/usr/bin/deepin-deb-installer", "/usr/bin/gdebi-gtk"]
                    .into_iter()
                    .find(|path| Path::new(path).is_file())
                {
                    return start(Command::new(installer).arg(package));
                }
                package_terminal(&["/usr/bin/apt-get", "install", "-y", "--"], &package)
            }
            Some("rpm") if Path::new("/usr/bin/dnf").is_file() => {
                package_terminal(&["/usr/bin/dnf", "install", "-y", "--"], &package)
            }
            Some("rpm") => package_terminal(
                &["/usr/bin/zypper", "--non-interactive", "install", "--"],
                &package,
            ),
            _ => Err(tr("Unsupported installer format.", "不支持此安装包格式。").into()),
        }
    }
}

fn package_terminal(arguments: &[&str], package: &Path) -> Result<(), String> {
    let (terminal, separator) = [
        ("/usr/bin/x-terminal-emulator", "-e"),
        ("/usr/bin/gnome-terminal", "--"),
        ("/usr/bin/konsole", "-e"),
    ]
    .into_iter()
    .find(|(terminal, _)| Path::new(terminal).is_file())
    .filter(|_| Path::new("/usr/bin/pkexec").is_file())
    .ok_or_else(|| {
        tr(
            "No compatible system package installer is available.",
            "当前系统没有可用的安装程序。",
        )
        .to_owned()
    })?;
    start(
        Command::new(terminal)
            .args([separator, "/bin/sh", "-c", INSTALL_PACKAGE, "pdfsee-update"])
            .args(arguments)
            .arg(package)
            .env(
                "PDFSEE_UPDATE_ERROR",
                tr("Installation did not complete", "安装未完成"),
            )
            .env(
                "PDFSEE_UPDATE_CLOSE",
                tr("Press Enter to close.", "按回车关闭。"),
            ),
    )
}

fn running_image() -> Option<PathBuf> {
    let path = PathBuf::from(env::var_os("APPIMAGE")?);
    (path.is_absolute() && path.is_file()).then_some(path)
}

fn replace_image(package: &Path) -> Result<(), String> {
    let target = running_image()
        .ok_or_else(|| {
            tr(
                "The running AppImage could not be found.",
                "找不到正在运行的 AppImage。",
            )
            .to_owned()
        })?
        .canonicalize()
        .map_err(message)?;
    let parent = target
        .parent()
        .ok_or_else(|| message("Missing AppImage directory"))?;
    let stage = tempfile::Builder::new()
        .prefix(".pdfsee-update-")
        .tempdir_in(parent)
        .map_err(message)?;
    let incoming = stage.path().join("incoming");
    fs::copy(package, &incoming).map_err(message)?;
    let mode = fs::metadata(&target).map_err(message)?.permissions().mode() & 0o777;
    fs::set_permissions(&incoming, fs::Permissions::from_mode(mode | 0o100)).map_err(message)?;
    let backup = stage.path().join("previous");
    fs::hard_link(&target, &backup)
        .or_else(|_| fs::copy(&target, &backup).map(|_| ()))
        .map_err(message)?;
    start(
        Command::new("/bin/bash")
            .args(["-c", REPLACE_IMAGE, "pdfsee-update"])
            .arg(stage.path())
            .arg(target)
            .arg(std::process::id().to_string())
            .env_remove("APPIMAGE")
            .env_remove("APPDIR")
            .env_remove("ARGV0")
            .env_remove("OWD"),
    )?;
    let _ = stage.keep();
    Ok(())
}

fn start(command: &mut Command) -> Result<(), String> {
    command
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map(|_| ())
        .map_err(message)
}

fn message(error: impl ToString) -> String {
    error.to_string()
}
