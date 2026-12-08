use crate::child_process::Process;
use std::{
    ffi::OsString,
    fs, io,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    time::{Duration, Instant},
};

pub const EXTENSIONS: &[&str] = &[
    "docx", "xlsx", "pptx", "doc", "xls", "ppt", "odt", "ods", "odp", "rtf", "txt",
];

const TIMEOUT: Duration = Duration::from_secs(180);

#[derive(Debug)]
pub enum Failure {
    Missing,
    Unsupported,
    Canceled,
    TimedOut,
    Conversion,
    Io(io::Error),
}

impl std::fmt::Display for Failure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Missing => f.write_str("未找到 LibreOffice。请安装后重试。"),
            Self::Unsupported => f.write_str("不支持该文档格式。"),
            Self::Canceled => f.write_str("转换已取消。"),
            Self::TimedOut => f.write_str("文档转换超时，请检查文件或尝试转换较小的文档。"),
            Self::Conversion => f.write_str(
                "LibreOffice 无法转换该文档。请确认文件完整且可以在 LibreOffice 中打开。",
            ),
            Self::Io(error) => write!(f, "无法读取或写入转换文件。{error}"),
        }
    }
}

impl From<io::Error> for Failure {
    fn from(value: io::Error) -> Self {
        Self::Io(value)
    }
}

pub fn supports(path: &Path) -> bool {
    supported_extension(path).is_some()
}

fn supported_extension(path: &Path) -> Option<String> {
    let extension = path.extension()?.to_str()?.to_ascii_lowercase();
    EXTENSIONS
        .contains(&extension.as_str())
        .then_some(extension)
}

pub fn find() -> Option<PathBuf> {
    let mut candidates: Vec<PathBuf> = std::env::var_os("PDFSEE_SOFFICE")
        .map(PathBuf::from)
        .into_iter()
        .collect();
    #[cfg(target_os = "macos")]
    {
        let suffix = "LibreOffice.app/Contents/MacOS/soffice";
        candidates.push(Path::new("/Applications").join(suffix));
        if let Some(home) = std::env::var_os("HOME") {
            candidates.push(Path::new(&home).join("Applications").join(suffix));
        }
    }
    #[cfg(windows)]
    for key in [
        "ProgramFiles",
        "ProgramW6432",
        "ProgramFiles(x86)",
        "LOCALAPPDATA",
    ] {
        if let Some(root) = std::env::var_os(key) {
            let root = Path::new(&root);
            candidates.push(root.join("LibreOffice/program/soffice.com"));
            candidates.push(root.join("LibreOffice/program/soffice.exe"));
        }
    }
    let paths = std::env::var_os("PATH").unwrap_or_else(|| {
        OsString::from(if cfg!(windows) {
            ""
        } else {
            "/usr/local/bin:/opt/homebrew/bin:/usr/bin:/bin"
        })
    });
    for dir in std::env::split_paths(&paths).filter(|dir| !dir.as_os_str().is_empty()) {
        if cfg!(windows) {
            candidates.push(dir.join("soffice.com"));
            candidates.push(dir.join("soffice.exe"));
        } else {
            candidates.push(dir.join("soffice"));
            candidates.push(dir.join("libreoffice"));
        }
    }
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
    })
}

fn file_url(path: &Path) -> io::Result<String> {
    url::Url::from_file_path(std::path::absolute(path)?)
        .map(String::from)
        .map_err(|()| {
            io::Error::new(
                io::ErrorKind::InvalidInput,
                "无法构造 LibreOffice 配置目录地址。",
            )
        })
}

pub fn convert_controlled(
    executable: &Path,
    input: &Path,
    canceled: impl Fn() -> bool,
) -> Result<Vec<u8>, Failure> {
    convert_with_timeout(executable, input, canceled, TIMEOUT)
}

fn convert_with_timeout(
    executable: &Path,
    input: &Path,
    canceled: impl Fn() -> bool,
    timeout: Duration,
) -> Result<Vec<u8>, Failure> {
    let extension = supported_extension(input).ok_or(Failure::Unsupported)?;
    if canceled() {
        return Err(Failure::Canceled);
    }
    let job = tempfile::Builder::new()
        .prefix("pdfsee-office-")
        .tempdir()?;
    let source = job.path().join(format!("source.{extension}"));
    fs::copy(input, &source)?;
    let profile = format!(
        "-env:UserInstallation={}",
        file_url(&job.path().join("profile"))?
    );
    let mut command = Command::new(executable);
    command
        .arg(profile)
        .args(["--headless", "--convert-to", "pdf", "--outdir"])
        .arg(job.path())
        .arg(source)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    let mut child = Process::start(&mut command).map_err(|error| {
        if error.kind() == io::ErrorKind::NotFound {
            Failure::Missing
        } else {
            Failure::Io(error)
        }
    })?;
    let begin = Instant::now();
    loop {
        let stopped = if canceled() {
            Some(Failure::Canceled)
        } else if begin.elapsed() >= timeout {
            Some(Failure::TimedOut)
        } else {
            None
        };
        if let Some(error) = stopped {
            return Err(error);
        }
        match child.try_wait() {
            Err(error) => {
                return Err(error.into());
            }
            Ok(Some(status)) if !status.success() => return Err(Failure::Conversion),
            Ok(Some(_)) => break,
            Ok(None) => std::thread::sleep(Duration::from_millis(40)),
        }
    }
    if canceled() {
        return Err(Failure::Canceled);
    }
    let pdf = fs::read(job.path().join("source.pdf")).map_err(|_| Failure::Conversion)?;
    if !pdf.starts_with(b"%PDF-") {
        return Err(Failure::Conversion);
    }
    Ok(pdf)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recognizes_supported_office_extensions() {
        assert!(supports(Path::new("文档.DOCX")));
        assert!(supports(Path::new("notes.txt")));
        assert!(!supports(Path::new("document.pdf")));
        assert!(!supports(Path::new("no-extension")));
    }

    #[test]
    #[cfg(windows)]
    fn runs_the_windows_launcher_inside_a_job() {
        let command = std::env::var_os("ComSpec").expect("Windows command interpreter");
        let mut process =
            Process::start(Command::new(command).args(["/D", "/C", "exit 7"])).unwrap();
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            if let Some(status) = process.try_wait().unwrap() {
                assert_eq!(status.code(), Some(7));
                break;
            }
            assert!(Instant::now() < deadline);
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    #[test]
    #[cfg(unix)]
    fn escaped_profile_urls_cover_spaces_and_unicode() {
        assert_eq!(
            file_url(Path::new("/tmp/文档 #1")).unwrap(),
            "file:///tmp/%E6%96%87%E6%A1%A3%20%231"
        );
    }

    #[test]
    #[cfg(unix)]
    fn times_out_and_cancels_a_launched_process() {
        use std::{os::unix::fs::PermissionsExt, sync::atomic::Ordering};
        let job = tempfile::tempdir().unwrap();
        let script = job.path().join("office-stub");
        fs::write(&script, "#!/bin/sh\nsleep 10\n").unwrap();
        fs::set_permissions(&script, fs::Permissions::from_mode(0o700)).unwrap();
        let source = job.path().join("文档.TXT");
        fs::write(&source, "temporary sample").unwrap();
        let flag = std::sync::atomic::AtomicBool::new(false);
        let started = Instant::now();
        assert!(matches!(
            convert_with_timeout(
                &script,
                &source,
                || flag.load(Ordering::Relaxed),
                Duration::from_millis(100)
            ),
            Err(Failure::TimedOut)
        ));
        assert!(started.elapsed() < Duration::from_secs(5));
        std::thread::scope(|scope| {
            scope.spawn(|| {
                std::thread::sleep(Duration::from_millis(120));
                flag.store(true, Ordering::Relaxed);
            });
            assert!(matches!(
                convert_controlled(&script, &source, || flag.load(Ordering::Relaxed)),
                Err(Failure::Canceled)
            ));
        });
        assert_eq!(fs::read_to_string(source).unwrap(), "temporary sample");
    }
}
