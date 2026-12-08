use std::io;
use std::path::Path;

pub fn show(path: &Path) -> io::Result<()> {
    let absolute = std::path::absolute(path)?;
    let is_directory = absolute.metadata()?.is_dir();
    show_on_desktop(&absolute, is_directory)
}

#[cfg(target_os = "macos")]
fn show_on_desktop(path: &Path, is_directory: bool) -> io::Result<()> {
    let mut command = std::process::Command::new("/usr/bin/open");
    if !is_directory {
        command.arg("-R");
    }
    let status = command.arg(path).status()?;
    if status.success() {
        Ok(())
    } else {
        Err(io::Error::other(format!("Finder returned {status}")))
    }
}

#[cfg(windows)]
fn show_on_desktop(path: &Path, is_directory: bool) -> io::Result<()> {
    use std::{
        os::windows::ffi::OsStrExt,
        ptr::{null, null_mut},
    };
    use windows_sys::Win32::{
        System::Com::{CoInitializeEx, CoTaskMemFree, CoUninitialize, COINIT_APARTMENTTHREADED},
        UI::{
            Shell::{SHOpenFolderAndSelectItems, SHParseDisplayName, ShellExecuteW},
            WindowsAndMessaging::SW_SHOWNORMAL,
        },
    };

    let mut wide = path.as_os_str().encode_wide().collect::<Vec<_>>();
    if wide.contains(&0) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "Path contains a NUL character",
        ));
    }
    wide.push(0);

    // This runs on a background worker, so Explorer has its own COM apartment.
    struct Apartment;
    impl Drop for Apartment {
        fn drop(&mut self) {
            unsafe { CoUninitialize() };
        }
    }

    let initialized = unsafe { CoInitializeEx(null(), COINIT_APARTMENTTHREADED as u32) };
    if initialized < 0 {
        return Err(io::Error::from_raw_os_error(initialized));
    }
    let _apartment = Apartment;

    if is_directory {
        let result = unsafe {
            ShellExecuteW(
                null_mut(),
                null(),
                wide.as_ptr(),
                null(),
                null(),
                SW_SHOWNORMAL,
            )
        };
        if result as isize <= 32 {
            return Err(io::Error::other(format!(
                "Explorer returned error {}",
                result as isize
            )));
        }
        return Ok(());
    }

    let mut item = null_mut();
    let parsed = unsafe { SHParseDisplayName(wide.as_ptr(), null_mut(), &mut item, 0, null_mut()) };
    if parsed < 0 {
        return Err(io::Error::from_raw_os_error(parsed));
    }
    let result = unsafe {
        let result = SHOpenFolderAndSelectItems(item, 0, null(), 0);
        CoTaskMemFree(item.cast());
        result
    };
    if result < 0 {
        Err(io::Error::from_raw_os_error(result))
    } else {
        Ok(())
    }
}

#[cfg(not(any(target_os = "macos", windows)))]
fn show_on_desktop(path: &Path, is_directory: bool) -> io::Result<()> {
    use std::process::{Command, Stdio};
    if !is_directory {
        if let Ok(url) = url::Url::from_file_path(path) {
            // gdbus expects an array written in GVariant syntax, not shell syntax.
            let uri = url.as_str().replace('\\', "\\\\").replace('\'', "\\'");
            let items = format!("['{uri}']");
            let selected = Command::new("gdbus")
                .args([
                    "call",
                    "--session",
                    "--timeout",
                    "3",
                    "--dest",
                    "org.freedesktop.FileManager1",
                    "--object-path",
                    "/org/freedesktop/FileManager1",
                    "--method",
                    "org.freedesktop.FileManager1.ShowItems",
                    &items,
                    "",
                ])
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status()
                .is_ok_and(|status| status.success());
            if selected {
                return Ok(());
            }
        }
    }

    let directory = if is_directory {
        path
    } else {
        path.parent().ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::NotFound,
                "The containing folder was not found",
            )
        })?
    };
    let mut child = Command::new("xdg-open")
        .arg(directory)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()?;
    // Some desktop launchers stay running until the folder window closes.
    std::thread::sleep(std::time::Duration::from_millis(100));
    match child.try_wait()? {
        Some(status) if !status.success() => Err(io::Error::other(format!(
            "The desktop launcher returned {status}"
        ))),
        Some(_) => Ok(()),
        None => {
            std::thread::spawn(move || {
                let _ = child.wait();
            });
            Ok(())
        }
    }
}
