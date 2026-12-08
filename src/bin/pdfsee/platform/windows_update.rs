use crate::localization::tr;
use std::{
    io,
    os::windows::process::CommandExt,
    path::{Path, PathBuf},
    process::{Command, Stdio},
};
use windows_sys::Win32::System::Threading::CREATE_NO_WINDOW;

// The installer needs to replace the running executable. Keep the waiter in
// PowerShell so the PDFSee binary is unlocked after the application exits.
const INSTALL: &str = r#"
$ErrorActionPreference = 'Stop'
try {
    $parent = Get-Process -Id ([int]$env:PDFSEE_UPDATE_PID) -ErrorAction SilentlyContinue
    if ($null -ne $parent) { $parent.WaitForExit() }
    $path = $env:PDFSEE_UPDATE_PATH
    if ((Get-FileHash -Algorithm SHA256 -LiteralPath $path).Hash -ne $env:PDFSEE_UPDATE_SHA256) {
        throw $env:PDFSEE_UPDATE_INTEGRITY_ERROR
    }
    Start-Process -FilePath $path
} catch {
    Add-Type -AssemblyName System.Windows.Forms
    [void][Windows.Forms.MessageBox]::Show($_.Exception.Message, $env:PDFSEE_UPDATE_ERROR_TITLE)
}
"#;

pub(super) struct Prepared {
    pub path: PathBuf,
    pub sha256: String,
}

impl Prepared {
    pub fn launch(self) -> Result<(), String> {
        launch(&self.path, &self.sha256).map_err(|error| error.to_string())
    }
}

fn launch(path: &Path, sha256: &str) -> io::Result<()> {
    let windows = std::env::var_os("SystemRoot")
        .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "SystemRoot"))?;
    let powershell = PathBuf::from(windows).join(r"System32\WindowsPowerShell\v1.0\powershell.exe");
    Command::new(powershell)
        .args(["-NoProfile", "-NonInteractive", "-Command", INSTALL])
        .env("PDFSEE_UPDATE_PID", std::process::id().to_string())
        .env("PDFSEE_UPDATE_PATH", path)
        .env("PDFSEE_UPDATE_SHA256", sha256)
        .env(
            "PDFSEE_UPDATE_INTEGRITY_ERROR",
            tr(
                "The update package has changed. Download it again.",
                "更新包已变更，请重新下载。",
            ),
        )
        .env(
            "PDFSEE_UPDATE_ERROR_TITLE",
            tr(
                "Could not start the update installer",
                "无法启动更新安装程序",
            ),
        )
        .creation_flags(CREATE_NO_WINDOW)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()?;
    Ok(())
}
