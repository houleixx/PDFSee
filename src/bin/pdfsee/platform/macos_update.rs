use crate::{background::Progress, localization::tr};
use std::{
    fs,
    path::{Path, PathBuf},
    process::{Command, Stdio},
};
use tempfile::TempDir;

const BUNDLE_ID: &str = "com.pdfsee.desktop";
const BUNDLE_NAME: &str = "PDFSee.app";
const OLD_BUNDLE_NAME: &str = "PDFSee Desktop.app";
const INSTALL: &[u8] = include_bytes!("../../../../scripts/install-macos-update.sh");

pub enum Install {
    Managed(Prepared),
    DiskImage(PathBuf),
}

impl Install {
    pub fn launch(self) -> Result<(), String> {
        match self {
            Self::Managed(update) => update.launch(),
            Self::DiskImage(path) => run(
                Command::new("/usr/bin/open").arg(path),
                tr(
                    "Could not open the update disk image.",
                    "无法打开更新镜像。",
                ),
            ),
        }
    }
}

pub struct Prepared {
    stage: TempDir,
    target: PathBuf,
    version: String,
    team: String,
}

impl Prepared {
    pub fn launch(self) -> Result<(), String> {
        // Recheck the app and staged payload before handing them to the helper.
        verify_signature(&self.target, &self.team)?;
        verify_bundle(
            &self.stage.path().join(BUNDLE_NAME),
            &self.version,
            &self.team,
        )?;

        let script = self.stage.path().join("install.sh");
        fs::write(&script, INSTALL).map_err(message)?;
        Command::new("/bin/bash")
            .arg(script)
            .arg(self.stage.path())
            .arg(self.target)
            .arg(std::process::id().to_string())
            .arg(BUNDLE_NAME)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .map_err(message)?;
        let _ = self.stage.keep();
        Ok(())
    }
}

pub fn prepare(
    image: &Path,
    version: &str,
    progress: &Progress,
) -> Result<Option<Prepared>, String> {
    progress.check()?;
    run(
        Command::new("/usr/bin/hdiutil")
            .args(["verify", "-quiet"])
            .arg(image),
        tr(
            "Could not verify the update disk image.",
            "无法校验更新镜像。",
        ),
    )?;
    let executable = std::env::current_exe().map_err(message)?;
    let Some(target) = executable.ancestors().nth(3).filter(|path| {
        path.extension().is_some_and(|suffix| suffix == "app")
            && !path.starts_with("/Volumes")
            && !path
                .components()
                .any(|part| part.as_os_str() == "AppTranslocation")
    }) else {
        return Ok(None);
    };
    let signature = Command::new("/usr/bin/codesign")
        .args(["-dv", "--verbose=4"])
        .arg(target)
        .output()
        .map_err(message)?;
    let diagnostic = String::from_utf8_lossy(&signature.stderr);
    let Some(team) = signature
        .status
        .success()
        .then(|| signing_team(&diagnostic))
        .flatten()
    else {
        return Ok(None);
    };
    if verify_signature(target, team).is_err() {
        return Ok(None);
    }
    let Some(stage) = target.parent().and_then(|parent| {
        tempfile::Builder::new()
            .prefix(".pdfsee-update-")
            .tempdir_in(parent)
            .ok()
    }) else {
        return Ok(None);
    };

    progress.check()?;
    let mount = tempfile::tempdir().map_err(message)?;
    run(
        Command::new("/usr/bin/hdiutil")
            .args(["attach", "-readonly", "-nobrowse", "-quiet", "-mountpoint"])
            .arg(mount.path())
            .arg(image),
        tr(
            "Could not mount the update disk image.",
            "无法挂载更新镜像。",
        ),
    )?;

    let result = (|| {
        progress.check()?;
        let source = [BUNDLE_NAME, OLD_BUNDLE_NAME]
            .into_iter()
            .map(|name| mount.path().join(name))
            .find(|bundle| bundle.is_dir())
            .unwrap_or_else(|| mount.path().join(BUNDLE_NAME));
        verify_bundle(&source, version, team)?;
        let staged = stage.path().join(BUNDLE_NAME);
        run(
            Command::new("/usr/bin/ditto").arg(&source).arg(&staged),
            tr(
                "Could not stage the update application.",
                "无法暂存更新应用。",
            ),
        )?;
        verify_bundle(&staged, version, team)?;
        run(
            &mut Command::new(if staged.join("Contents/MacOS/pdfsee").is_file() {
                staged.join("Contents/MacOS/pdfsee")
            } else {
                staged.join("Contents/MacOS/pdfsee-desktop")
            })
            .env_remove("PDFSEE_PDFIUM_PATH")
            .arg("--check-runtime"),
            tr(
                "The new version could not load its PDF engine.",
                "新版无法加载 PDF 引擎。",
            ),
        )?;
        progress.check()?;
        Ok(Some(Prepared {
            stage,
            target: target.to_owned(),
            version: version.into(),
            team: team.into(),
        }))
    })();
    if let Err(error) = run(
        Command::new("/usr/bin/hdiutil")
            .args(["detach", "-quiet"])
            .arg(mount.path()),
        tr(
            "Could not detach the update disk image.",
            "无法卸载更新镜像。",
        ),
    ) {
        // Do not clean a mount directory while the image is still attached.
        let _ = mount.keep();
        return Err(error);
    }
    result
}

fn signing_team(diagnostic: &str) -> Option<&str> {
    diagnostic
        .lines()
        .find_map(|line| line.strip_prefix("TeamIdentifier="))
        .filter(|team| {
            team.len() == 10
                && team
                    .bytes()
                    .all(|byte| byte.is_ascii_uppercase() || byte.is_ascii_digit())
        })
}

fn verify_signature(app: &Path, team: &str) -> Result<(), String> {
    if !fs::symlink_metadata(app).is_ok_and(|metadata| metadata.is_dir()) {
        return Err(tr(
            "The update application bundle is missing.",
            "缺少更新应用包。",
        )
        .into());
    }
    let requirement = format!(
        "=anchor apple generic and identifier \"{BUNDLE_ID}\" and certificate leaf[subject.OU] = \"{team}\" and certificate leaf[field.1.2.840.113635.100.6.1.13] exists"
    );
    run(
        Command::new("/usr/bin/codesign")
            .args([
                "--verify",
                "--deep",
                "--strict",
                "--test-requirement",
                &requirement,
            ])
            .arg(app),
        tr(
            "The signing identity of the application did not match.",
            "应用的开发者签名不匹配。",
        ),
    )
}

fn verify_bundle(app: &Path, version: &str, team: &str) -> Result<(), String> {
    verify_signature(app, team)?;
    let output = Command::new("/usr/libexec/PlistBuddy")
        .args(["-c", "Print :CFBundleShortVersionString"])
        .arg(app.join("Contents/Info.plist"))
        .output()
        .map_err(message)?;
    if !output.status.success() || String::from_utf8_lossy(&output.stdout).trim() != version {
        return Err(tr(
            "The application version did not match the release.",
            "应用版本与发布记录不符。",
        )
        .into());
    }
    run(
        Command::new("/usr/sbin/spctl")
            .args(["--assess", "--type", "execute"])
            .arg(app),
        tr(
            "The update did not pass macOS Gatekeeper verification.",
            "更新未通过 macOS 安全评估。",
        ),
    )
}

fn run(command: &mut Command, error: &str) -> Result<(), String> {
    command
        .output()
        .map_err(message)?
        .status
        .success()
        .then_some(())
        .ok_or_else(|| error.into())
}

fn message(error: impl std::fmt::Display) -> String {
    error.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn installation_helper_replaces_and_opens_the_new_bundle() {
        let root = tempfile::tempdir().unwrap();
        let script = root.path().join("install.sh");
        fs::write(&script, INSTALL).unwrap();
        let target = root.path().join("Installed PDFSee.app");
        fs::create_dir(&target).unwrap();
        fs::write(target.join("version"), "previous").unwrap();
        let stage = root.path().join("stage");
        let new = stage.join(BUNDLE_NAME);
        fs::create_dir_all(&new).unwrap();
        fs::write(new.join("version"), "next").unwrap();
        let run = Command::new("/bin/bash")
            .args([
                "-c",
                r#"open() { [[ $(cat "$2/version") == next ]]; }; source "$1" "$2" "$3" "$4" "$5""#,
                "--",
            ])
            .arg(script)
            .arg(&stage)
            .arg(&target)
            .arg("2147483647")
            .arg(BUNDLE_NAME)
            .status()
            .unwrap();
        assert!(run.success());
        assert_eq!(fs::read_to_string(target.join("version")).unwrap(), "next");
        assert!(!stage.exists());
    }

    #[test]
    fn installation_helper_restores_old_bundle_when_reopening_fails() {
        let root = tempfile::tempdir().unwrap();
        let script = root.path().join("install.sh");
        fs::write(&script, INSTALL).unwrap();
        let target = root.path().join("Installed PDFSee.app");
        let stage = root.path().join("stage");
        fs::create_dir(&target).unwrap();
        fs::write(target.join("version"), "previous").unwrap();
        let new = stage.join(BUNDLE_NAME);
        fs::create_dir_all(&new).unwrap();
        fs::write(new.join("version"), "next").unwrap();
        let run = Command::new("/bin/bash")
            .args([
                "-c",
                r#"open() { return 1; }; source "$1" "$2" "$3" "$4" "$5""#,
                "--",
            ])
            .arg(script)
            .arg(&stage)
            .arg(&target)
            .arg("2147483647")
            .arg(BUNDLE_NAME)
            .status()
            .unwrap();
        assert!(!run.success());
        assert_eq!(
            fs::read_to_string(target.join("version")).unwrap(),
            "previous"
        );
        assert!(!stage.exists());
    }
}
