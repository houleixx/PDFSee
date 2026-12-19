use super::background::{Job, Progress};
use super::localization::tr;
use eframe::egui;
use pdfsee::child_process::Process;
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{
    fs::File,
    io::{Read, Seek},
    path::Path,
    process::{Command, Stdio},
    time::Duration,
};

pub struct Download {
    pub job: Job,
    pub directory: tempfile::TempDir,
    pub version: String,
    #[cfg(windows)]
    pub sha256: String,
    #[cfg(target_os = "macos")]
    pub installer: std::sync::mpsc::Receiver<crate::macos_update::Prepared>,
}

const MAX_PACKAGE: u64 = 256 * 1024 * 1024;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Package {
    name: String,
    version: String,
    url: String,
    size: u64,
    sha256: String,
}

impl Package {
    pub fn for_current_platform(release: &Value, repository: &str, tag: &str) -> Option<Self> {
        let arch = match std::env::consts::ARCH {
            "aarch64" => "arm64",
            "x86_64" => "x64",
            _ => return None,
        };
        let os = std::env::consts::OS;
        let formats: &[&'static str] = match os {
            "macos" => &["dmg"],
            "windows" => &["exe"],
            #[cfg(target_os = "linux")]
            "linux" => crate::linux_update::formats(),
            _ => return None,
        };
        Self::select(release, repository, tag, os, arch, formats).or_else(|| {
            if os == "macos" {
                Self::select(release, repository, tag, os, "universal", formats)
            } else {
                None
            }
        })
    }

    fn select(
        release: &Value,
        repository: &str,
        tag: &str,
        os: &str,
        arch: &str,
        formats: &[&'static str],
    ) -> Option<Self> {
        let assets = release.get("assets")?.as_array()?;
        let version = tag.strip_prefix('v')?;
        formats
            .iter()
            .flat_map(|&format| {
                let stem = format!("PDFSee-{os}-{version}");
                let name = match (os, arch, format) {
                    ("macos", "universal", _) | ("windows", "x64", "exe") => {
                        format!("{stem}.{format}")
                    }
                    ("linux", "x64", "deb") => format!("{stem}-amd64.deb"),
                    ("linux", "x64", "tar.gz") => format!("{stem}-x86_64.tar.gz"),
                    ("linux", "x64", "AppImage" | "rpm") => format!("{stem}-x86_64.{format}"),
                    ("linux", "arm64", "rpm") => format!("{stem}-aarch64.rpm"),
                    _ => format!("{stem}-{arch}.{format}"),
                };
                let universal_windows =
                    (os == "windows" && matches!(arch, "x64" | "arm64") && format == "exe")
                        .then(|| format!("{stem}-arm64-x64.exe"));
                universal_windows.into_iter().chain([
                    name,
                    format!("PDFSee-{version}-{os}-{arch}.{format}"),
                    format!("PDFSee-Desktop-{version}-{os}-{arch}.{format}"),
                ])
            })
            .find_map(|name| {
                let asset = assets.iter().find(|asset| {
                    asset.get("name").and_then(Value::as_str) == Some(name.as_str())
                        && asset.get("state").and_then(Value::as_str) == Some("uploaded")
                })?;
                let size = asset.get("size")?.as_u64()?;
                let digest = asset.get("digest")?.as_str()?.strip_prefix("sha256:")?;
                if !(1..=MAX_PACKAGE).contains(&size)
                    || digest.len() != 64
                    || !digest.bytes().all(|byte| byte.is_ascii_hexdigit())
                {
                    return None;
                }
                Some(Self {
                    url: format!("https://github.com/{repository}/releases/download/{tag}/{name}"),
                    name,
                    version: version.into(),
                    size,
                    sha256: digest.to_ascii_lowercase(),
                })
            })
    }

    pub fn start(self, context: &egui::Context) -> Result<Download, String> {
        let directory = tempfile::Builder::new()
            .prefix("pdfsee-update-")
            .tempdir()
            .map_err(message)?;
        let destination = directory.path().join(&self.name);
        #[cfg(target_os = "macos")]
        let (prepared, installer) = std::sync::mpsc::sync_channel(1);
        let version = self.version.clone();
        #[cfg(windows)]
        let sha256 = self.sha256.clone();
        let job = Job::start(
            tr("Downloading and verifying update", "正在下载并校验更新"),
            Some(destination.clone()),
            Some(self.size as usize),
            context.clone(),
            move |progress| {
                self.download(&destination, progress)?;
                #[cfg(target_os = "macos")]
                {
                    if let Some(installer) =
                        crate::macos_update::prepare(&destination, &self.version, progress)?
                    {
                        let _ = prepared.send(installer);
                    }
                }
                progress.start_commit()
            },
        )?;
        Ok(Download {
            job,
            directory,
            version,
            #[cfg(windows)]
            sha256,
            #[cfg(target_os = "macos")]
            installer,
        })
    }

    fn download(&self, destination: &Path, progress: &Progress) -> Result<(), String> {
        let file = File::options()
            .read(true)
            .write(true)
            .create_new(true)
            .open(destination)
            .map_err(message)?;
        self.download_with(file, progress, |url, file, proxy| {
            let status = self.fetch_to(url, file, progress, false, proxy)?;
            let status = if !proxy
                && cfg!(target_os = "linux")
                && status.code() == Some(28)
                && file.metadata().map_err(message)?.len() == 0
            {
                // Keep the direct IPv4 retry for Linux networks without working IPv6.
                self.fetch_to(url, file, progress, true, false)?
            } else {
                status
            };
            Self::check_status(status)
        })
    }

    fn download_with(
        &self,
        mut file: File,
        progress: &Progress,
        mut fetch: impl FnMut(&str, &File, bool) -> Result<(), String>,
    ) -> Result<(), String> {
        progress.check()?;
        if self
            .url
            .starts_with("https://github.com/houleixx/PDFSee/releases/download/")
        {
            let proxy = format!("https://pdfsee.pages.dev/download/{}", self.name);
            if fetch(&proxy, &file, true)
                .and_then(|_| self.verify(&mut file, progress))
                .is_ok()
            {
                return Ok(());
            }
            // Never append to an incomplete or untrusted response, or retry a cancellation.
            progress.check()?;
            file.set_len(0).map_err(message)?;
            file.rewind().map_err(message)?;
            progress.set_completed(0);
        }
        fetch(&self.url, &file, false)?;
        self.verify(&mut file, progress)
    }

    fn check_status(status: std::process::ExitStatus) -> Result<(), String> {
        if !status.success() {
            if status.code() == Some(28) {
                return Err(tr(
                    "The update download timed out. Check your connection and try again.",
                    "下载更新超时，请检查网络后重试。",
                )
                .into());
            }
            return Err(format!(
                "{} ({status})",
                tr("Update download failed", "更新下载失败")
            ));
        }
        Ok(())
    }

    fn fetch_to(
        &self,
        url: &str,
        file: &File,
        progress: &Progress,
        ipv4: bool,
        proxy: bool,
    ) -> Result<std::process::ExitStatus, String> {
        let size = self.size.to_string();
        let mut command = curl();
        if proxy {
            // A stalled edge connection should not consume the full ten-minute timeout.
            command.args([
                "--connect-timeout",
                "8",
                "--speed-limit",
                "1024",
                "--speed-time",
                "15",
            ]);
        }
        if ipv4 {
            command.arg("--ipv4");
        }
        command
            .args([
                "--location",
                "--max-redirs",
                "5",
                "--proto-redir",
                "=https",
                "--max-time",
                "600",
                "--max-filesize",
                &size,
            ])
            .arg(url)
            .stdout(Stdio::from(file.try_clone().map_err(message)?))
            .stderr(Stdio::null());
        progress.check()?;
        let mut curl = Process::start(&mut command).map_err(message)?;
        loop {
            progress.check()?;
            let received = file.metadata().map_err(message)?.len();
            if received > self.size {
                return Err(tr(
                    "The download exceeded the published size.",
                    "下载大小超过发布记录。",
                )
                .into());
            }
            progress.set_completed(received as usize);
            if let Some(status) = curl.try_wait().map_err(message)? {
                return Ok(status);
            }
            std::thread::sleep(Duration::from_millis(80));
        }
    }

    fn verify(&self, file: &mut File, progress: &Progress) -> Result<(), String> {
        if file.metadata().map_err(message)?.len() != self.size {
            return Err(tr(
                "The download size did not match the release.",
                "下载大小与发布记录不符。",
            )
            .into());
        }
        progress.set_completed(self.size as usize);
        file.rewind().map_err(message)?;
        let mut hash = Sha256::new();
        let mut buffer = [0; 64 * 1024];
        loop {
            progress.check()?;
            let count = file.read(&mut buffer).map_err(message)?;
            if count == 0 {
                break;
            }
            hash.update(&buffer[..count]);
        }
        if format!("{:x}", hash.finalize()) != self.sha256 {
            return Err(tr(
                "The download failed SHA-256 verification.",
                "更新包未通过 SHA-256 校验。",
            )
            .into());
        }
        Ok(())
    }
}

pub fn curl() -> Command {
    #[cfg(target_os = "macos")]
    let executable = "/usr/bin/curl";
    #[cfg(windows)]
    let executable = "curl.exe";
    #[cfg(not(any(windows, target_os = "macos")))]
    let executable = "curl";

    let mut command = Command::new(executable);
    command.args([
        "-q",
        "--fail",
        "--silent",
        "--show-error",
        "--connect-timeout",
        "15",
        "--proto",
        "=https",
        "--user-agent",
        concat!("PDFSee/", env!("CARGO_PKG_VERSION")),
    ]);
    command.stdin(Stdio::null());
    command
}

fn message(error: impl std::fmt::Display) -> String {
    error.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn fallback_verifies_both_sources_and_respects_cancellation() {
        let package = Package {
            url:
                "https://github.com/houleixx/PDFSee/releases/download/v1.2.3/PDFSee-macos-1.2.3.dmg"
                    .into(),
            name: "PDFSee-macos-1.2.3.dmg".into(),
            version: "1.2.3".into(),
            size: 4,
            sha256: format!("{:x}", Sha256::digest(b"good")),
        };
        for mode in [
            "success",
            "timeout",
            "partial",
            "corrupt",
            "both corrupt",
            "cancel",
        ] {
            let staged = tempfile::NamedTempFile::new().unwrap();
            let progress = Progress::default();
            let mut requests = Vec::new();
            let result = package.download_with(
                staged.reopen().unwrap(),
                &progress,
                |url, mut file, proxy| {
                    requests.push(url.to_string());
                    if proxy {
                        assert_eq!(
                            url,
                            "https://pdfsee.pages.dev/download/PDFSee-macos-1.2.3.dmg"
                        );
                        match mode {
                            "timeout" => return Err("timeout".into()),
                            "cancel" => {
                                progress.cancel();
                                return progress.check();
                            }
                            "partial" => file.write_all(b"go"),
                            "success" => file.write_all(b"good"),
                            _ => file.write_all(b"evil"),
                        }
                        .unwrap();
                    } else {
                        assert_eq!(url, package.url);
                        assert_eq!(file.metadata().unwrap().len(), 0);
                        file.write_all(if mode == "both corrupt" {
                            b"evil"
                        } else {
                            b"good"
                        })
                        .unwrap();
                    }
                    Ok(())
                },
            );
            assert_eq!(
                requests.len(),
                if matches!(mode, "success" | "cancel") {
                    1
                } else {
                    2
                }
            );
            assert_eq!(result.is_ok(), !matches!(mode, "both corrupt" | "cancel"));
            if result.is_ok() {
                assert_eq!(std::fs::read(staged.path()).unwrap(), b"good");
            }
        }
    }

    #[test]
    fn selects_verified_package_for_architecture_and_checks_the_bytes() {
        let repo = "test/pdfsee";
        let content = b"known package";
        let digest = format!("sha256:{:x}", Sha256::digest(content));
        let asset = |name: &str, digest: &str| {
            serde_json::json!({
                "name": name, "size": content.len(), "digest": digest, "state": "uploaded",
                "browser_download_url": "https://different.example/payload.zip",
            })
        };
        let release = serde_json::json!({"assets": [
            asset("PDFSee-Desktop-1.2.3-windows-x64.zip", &digest),
            asset("PDFSee-Desktop-1.2.3-linux-arm64.deb", ""),
            asset("PDFSee-Desktop-1.2.3-linux-arm64.tar.gz", &digest),
            asset("PDFSee-1.2.3-linux-arm64.tar.gz", &digest),
        ]});
        let package = Package::select(
            &release,
            repo,
            "v1.2.3",
            "linux",
            "arm64",
            &["deb", "tar.gz"],
        )
        .unwrap();
        assert_eq!(package.name, "PDFSee-1.2.3-linux-arm64.tar.gz");
        assert_eq!(package.url, "https://github.com/test/pdfsee/releases/download/v1.2.3/PDFSee-1.2.3-linux-arm64.tar.gz");
        assert!(Package::select(&release, repo, "v1.2.3", "windows", "arm64", &["zip"]).is_none());

        for (os, arch, format, name) in [
            ("macos", "universal", "dmg", "PDFSee-macos-1.2.3.dmg"),
            ("windows", "x64", "exe", "PDFSee-windows-1.2.3.exe"),
            ("windows", "arm64", "exe", "PDFSee-windows-1.2.3-arm64.exe"),
            (
                "windows",
                "x64",
                "exe",
                "PDFSee-windows-1.2.3-arm64-x64.exe",
            ),
            (
                "windows",
                "arm64",
                "exe",
                "PDFSee-windows-1.2.3-arm64-x64.exe",
            ),
            ("linux", "x64", "deb", "PDFSee-linux-1.2.3-amd64.deb"),
        ] {
            let release = serde_json::json!({"assets": [asset(name, &digest)]});
            let package = Package::select(&release, repo, "v1.2.3", os, arch, &[format]).unwrap();
            assert_eq!(package.name, name);
        }

        let mut staged = tempfile::NamedTempFile::new().unwrap();
        staged.write_all(content).unwrap();
        package
            .verify(staged.as_file_mut(), &Progress::default())
            .unwrap();
        let canceled = Progress::default();
        canceled.cancel();
        assert!(package.verify(staged.as_file_mut(), &canceled).is_err());
        staged.as_file().set_len(0).unwrap();
        assert!(package
            .verify(staged.as_file_mut(), &Progress::default())
            .is_err());
        std::fs::write(staged.path(), vec![0; content.len()]).unwrap();
        assert!(package
            .verify(staged.as_file_mut(), &Progress::default())
            .is_err());
    }
}
