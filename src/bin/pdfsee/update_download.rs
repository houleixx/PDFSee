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
    time::{Duration, Instant},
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
        self.download_with(destination, progress, Instant::now, |url, file, proxy| {
            let mut command = curl()?;
            command.args([
                "--location",
                "--max-redirs",
                "5",
                "--proto-redir",
                "=https",
                "--max-time",
                "600",
                "--max-filesize",
                &self.size.to_string(),
                "--speed-limit",
                "1024",
                "--speed-time",
                "15",
            ]);
            if proxy {
                command.args(["--connect-timeout", "8"]);
            }
            command
                .arg(url)
                .stdout(Stdio::from(file.try_clone().map_err(message)?))
                .stderr(Stdio::null());
            let mut child = Process::start(&mut command).map_err(message)?;
            let mut retry_ipv4 = cfg!(target_os = "linux") && !proxy;
            Ok(move |received| {
                let Some(status) = child.try_wait().map_err(message)? else {
                    return Ok(false);
                };
                if retry_ipv4 && status.code() == Some(28) && received == 0 {
                    retry_ipv4 = false;
                    child = Process::start(command.arg("--ipv4")).map_err(message)?;
                    return Ok(false);
                }
                Self::check_status(status)?;
                Ok(true)
            })
        })
    }

    fn download_with<P: FnMut(u64) -> Result<bool, String>>(
        &self,
        destination: &Path,
        progress: &Progress,
        mut now: impl FnMut() -> Instant,
        mut start: impl FnMut(&str, &File, bool) -> Result<P, String>,
    ) -> Result<(), String> {
        let proxy = format!("https://pdfsee.pages.dev/download/{}", self.name);
        let official = self
            .url
            .starts_with("https://github.com/houleixx/PDFSee/releases/download/");
        let urls = [self.url.as_str(), proxy.as_str()];
        // Only a deliberately stopped transfer may be restarted. HTTP errors
        // (including 403/429), invalid payloads and timeouts retire that route.
        let mut pending = [true, official];
        let mut active: [Option<(P, tempfile::NamedTempFile)>; 2] = [None, None];
        let mut standby = None;
        let mut sample = (now(), 0);
        let mut racing = official;
        let mut last_error = String::new();
        loop {
            progress.check()?;
            let mut sizes = [0; 2];
            for i in 0..2 {
                if std::mem::take(&mut pending[i]) {
                    let temp = tempfile::NamedTempFile::new_in(destination.parent().unwrap())
                        .map_err(message)?;
                    match start(urls[i], temp.as_file(), i == 1) {
                        Ok(poll) => active[i] = Some((poll, temp)),
                        Err(err) => last_error = err,
                    }
                }
                let Some((poll, temp)) = &mut active[i] else {
                    continue;
                };
                let size = temp.as_file().metadata().map_err(message)?.len();
                sizes[i] = size;
                let result = if size > self.size {
                    Err(tr(
                        "The download exceeded the published size.",
                        "下载大小超过发布记录。",
                    )
                    .into())
                } else {
                    poll(size)
                };
                match result {
                    Ok(false) => continue,
                    Ok(true) => match self.verify(temp.as_file_mut(), progress) {
                        Ok(()) => {
                            progress.check()?;
                            #[cfg(test)]
                            eprintln!("Verified package from {}", urls[i]);
                            let (poll, file) = active[i].take().unwrap();
                            drop(poll);
                            file.persist_noclobber(destination).map_err(message)?;
                            return Ok(());
                        }
                        Err(err) => last_error = err,
                    },
                    Err(err) => last_error = err,
                }
                active[i] = None;
                sizes[i] = 0;
                progress.check()?;
            }
            let leader = usize::from(sizes[1] > sizes[0]);
            let best = sizes[leader];
            progress.set_completed(best.min(self.size) as usize);
            if racing && best >= 512 * 1024 && active.iter().all(Option::is_some) {
                // Drop kills and reaps the trailing curl, then deletes its scratch file.
                racing = false;
                active[1 - leader] = None;
                standby = Some(1 - leader);
                sample = (now(), best);
            }
            if let Some(index) = standby {
                let elapsed = now().duration_since(sample.0);
                if active[1 - index].is_none() || elapsed >= Duration::from_secs(8) {
                    if active[1 - index].is_none()
                        || best.saturating_sub(sample.1) < elapsed.as_secs() * 128 * 1024
                    {
                        // Keep the original transfer alive. First verified file wins.
                        pending[index] = true;
                        standby = None;
                    }
                    sample = (now(), best);
                }
            }
            if active.iter().all(Option::is_none) && !pending.contains(&true) {
                return Err(last_error);
            }
            std::thread::sleep(Duration::from_millis(80));
        }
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

pub fn curl() -> Result<Command, String> {
    #[cfg(windows)]
    let executable = {
        use std::os::windows::ffi::OsStringExt;
        let mut directory = [0u16; 32768];
        // SAFETY: the writable UTF-16 buffer has exactly the supplied capacity.
        let len = unsafe {
            windows_sys::Win32::System::SystemInformation::GetSystemDirectoryW(
                directory.as_mut_ptr(),
                directory.len() as u32,
            )
        } as usize;
        if len == 0 || len >= directory.len() {
            return Err(tr(
                "Cannot locate Windows system directory.",
                "无法定位 Windows 系统目录。",
            )
            .into());
        }
        std::path::PathBuf::from(std::ffi::OsString::from_wide(&directory[..len])).join("curl.exe")
    };
    #[cfg(not(windows))]
    let executable = if Path::new("/usr/bin/curl").is_file() {
        "/usr/bin/curl"
    } else {
        "/bin/curl"
    };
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
    Ok(command)
}

fn message(error: impl std::fmt::Display) -> String {
    error.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn update_client_uses_an_absolute_system_path() {
        let command = curl().unwrap();
        assert!(Path::new(command.get_program()).is_absolute());
    }

    #[test]
    #[ignore = "downloads a published package without installing it"]
    fn download_published_package() {
        let release: Value =
            serde_json::from_slice(include_bytes!("../../../website/updates/latest.json")).unwrap();
        let package = Package::for_current_platform(
            &release,
            "houleixx/PDFSee",
            release["tag_name"].as_str().unwrap(),
        )
        .unwrap();
        let directory = tempfile::tempdir().unwrap();
        let destination = directory.path().join(&package.name);
        package
            .download(&destination, &Progress::default())
            .unwrap();
        assert_eq!(std::fs::metadata(destination).unwrap().len(), package.size);
        assert_eq!(directory.path().read_dir().unwrap().count(), 1);
    }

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
            "github",
            "proxy",
            "403",
            "corrupt",
            "both corrupt",
            "cancel",
        ] {
            let dir = tempfile::tempdir().unwrap();
            let path = dir.path().join("test");
            let progress = Progress::default();
            let mut requests = Vec::new();
            let result =
                package.download_with(&path, &progress, Instant::now, |url, file, proxy| {
                    requests.push(url.to_owned());
                    let mut output = file.try_clone().unwrap();
                    let state = &progress;
                    Ok(move |_| {
                        if mode == "cancel" {
                            state.cancel();
                            return Err("cancelled".into());
                        }
                        if mode == "403" && !proxy {
                            return Err("403".into());
                        }
                        if mode == "proxy" && !proxy {
                            return Ok(false);
                        }
                        let corrupt = mode == "both corrupt" || mode == "corrupt" && !proxy;
                        output
                            .write_all(if corrupt { b"evil" } else { b"good" })
                            .unwrap();
                        Ok(true)
                    })
                });
            assert_eq!(result.is_ok(), !matches!(mode, "cancel" | "both corrupt"));
            assert_eq!(requests[0], package.url);
            if !matches!(mode, "github" | "cancel") {
                assert_eq!(
                    requests[1],
                    "https://pdfsee.pages.dev/download/PDFSee-macos-1.2.3.dmg"
                );
            }
            assert_eq!(
                dir.path().read_dir().unwrap().count(),
                usize::from(result.is_ok())
            );
            if result.is_ok() {
                assert_eq!(std::fs::read(path).unwrap(), b"good");
            }
        }
    }

    #[test]
    fn slow_winner_keeps_its_bytes_and_only_standby_can_restart() {
        let payload = vec![7; 1024 * 1024];
        let package = Package {
            url: "https://github.com/houleixx/PDFSee/releases/download/v1.2.3/test".into(),
            name: "test".into(),
            version: "1.2.3".into(),
            size: payload.len() as u64,
            sha256: format!("{:x}", Sha256::digest(&payload)),
        };
        for limited in [true, false] {
            let dir = tempfile::tempdir().unwrap();
            let mut calls = [0, 0];
            let mut time = Instant::now();
            let result = package.download_with(
                &dir.path().join("dmg"),
                &Progress::default(),
                || {
                    time += Duration::from_secs(9);
                    time
                },
                |_, file, proxy| {
                    calls[proxy as usize] += 1;
                    let attempt = calls[proxy as usize];
                    let mut output = file.try_clone().unwrap();
                    let mut ticks = 0;
                    let bytes = &payload;
                    Ok(move |size| {
                        ticks += 1;
                        if !proxy && limited {
                            return Err("429".into());
                        }
                        if !proxy && attempt == 2 {
                            output.write_all(bytes).unwrap();
                            return Ok(true);
                        }
                        if proxy && ticks == 1 {
                            output.write_all(&bytes[..524288]).unwrap();
                        }
                        if ticks >= 5 {
                            assert_eq!(size, 524288);
                            output.write_all(&bytes[524288..]).unwrap();
                            return Ok(true);
                        }
                        Ok(false)
                    })
                },
            );
            result.unwrap();
            assert_eq!(calls, if limited { [1, 1] } else { [2, 1] });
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
