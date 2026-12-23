use std::{
    ffi::{OsStr, OsString},
    io,
    os::windows::ffi::{OsStrExt, OsStringExt},
    path::{Path, PathBuf},
    ptr::{null, null_mut},
};
use windows_sys::Win32::{
    System::{
        Com::{CoInitializeEx, CoUninitialize, COINIT_APARTMENTTHREADED},
        Registry::{RegGetValueW, RegSetKeyValueW, HKEY_CURRENT_USER, REG_SZ, RRF_RT_REG_SZ},
    },
    UI::{
        Shell::{
            AssocQueryStringW, SHChangeNotify, ShellExecuteW, ASSOCSTR_EXECUTABLE,
            SHCNE_ASSOCCHANGED, SHCNF_IDLIST,
        },
        WindowsAndMessaging::SW_SHOWNORMAL,
    },
};

const CAPABILITIES: &str = r"Software\PDFSee Desktop\Capabilities";
const PROG_ID: &str = "PDFSeeDesktop.PDF";
const NAME: &str = "PDFSee";

fn wide(value: impl AsRef<OsStr>) -> Vec<u16> {
    value.as_ref().encode_wide().chain([0]).collect()
}

fn same_path(left: &Path, right: &Path) -> bool {
    let left = left.canonicalize().unwrap_or_else(|_| left.to_owned());
    let right = right.canonicalize().unwrap_or_else(|_| right.to_owned());
    left.to_string_lossy()
        .eq_ignore_ascii_case(&right.to_string_lossy())
}

pub fn should_prompt() -> bool {
    let Ok(executable) = std::env::current_exe() else {
        return false;
    };
    let mut buffer = vec![0u16; 32768];
    let mut length = (buffer.len() * size_of::<u16>()) as u32;
    let installed = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            wide(r"Software\Microsoft\Windows\CurrentVersion\Uninstall\PDFSee").as_ptr(),
            wide("InstallLocation").as_ptr(),
            RRF_RT_REG_SZ,
            null_mut(),
            buffer.as_mut_ptr().cast(),
            &mut length,
        )
    };
    let Some(end) = buffer
        .iter()
        .position(|&unit| unit == 0)
        .filter(|&end| end != 0)
    else {
        return false;
    };
    let installed_executable =
        PathBuf::from(OsString::from_wide(&buffer[..end])).join("pdfsee.exe");
    if installed != 0 || !same_path(&installed_executable, &executable) {
        return false;
    }

    matches!(is_default(&executable), Ok(false))
}

fn is_default(executable: &Path) -> io::Result<bool> {
    let mut buffer = vec![0u16; 32768];
    let mut length = buffer.len() as u32;
    let result = unsafe {
        AssocQueryStringW(
            0,
            ASSOCSTR_EXECUTABLE,
            wide(".pdf").as_ptr(),
            wide("open").as_ptr(),
            buffer.as_mut_ptr(),
            &mut length,
        )
    };
    let end = buffer
        .iter()
        .position(|&unit| unit == 0)
        .unwrap_or(buffer.len());
    // HRESULT_FROM_WIN32(ERROR_NO_ASSOCIATION) means .pdf has no default.
    if result as u32 == 0x80070483 {
        return Ok(false);
    }
    if result != 0 || end == 0 {
        return Err(io::Error::other(format!(
            "AssocQueryStringW (.pdf): {result:#x}"
        )));
    }
    Ok(same_path(
        Path::new(&OsString::from_wide(&buffer[..end])),
        executable,
    ))
}

fn set_value(key: &str, name: Option<&str>, data: &[u16]) -> io::Result<()> {
    let key = wide(key);
    let name = name.map(wide);
    let bytes = u32::try_from(std::mem::size_of_val(data)).map_err(io::Error::other)?;
    let status = unsafe {
        RegSetKeyValueW(
            HKEY_CURRENT_USER,
            key.as_ptr(),
            name.as_ref().map_or(null(), |name| name.as_ptr()),
            REG_SZ,
            data.as_ptr().cast(),
            bytes,
        )
    };
    if status == 0 {
        Ok(())
    } else {
        Err(io::Error::from_raw_os_error(status as i32))
    }
}

pub(super) fn request(action: super::Action) -> io::Result<super::Status> {
    let path = std::env::current_exe()?;
    super::resolve_windows(action, is_default(&path), || {
        open_settings(register(&path).is_ok())
    })
}

fn register(path: &Path) -> io::Result<()> {
    let mut command = vec![u16::from(b'"')];
    command.extend(path.as_os_str().encode_wide());
    command.extend(wide("\" \"%1\""));
    let class = format!(r"Software\Classes\{PROG_ID}");
    let mut icon = path.as_os_str().to_owned();
    icon.push(",0");
    let icon = wide(icon);
    set_value(&class, None, &wide("PDF document"))?;
    set_value(&format!(r"{class}\DefaultIcon"), None, &icon)?;
    set_value(
        &format!(r"{class}\Application"),
        Some("ApplicationIcon"),
        &icon,
    )?;
    set_value(CAPABILITIES, Some("ApplicationIcon"), &icon)?;
    set_value(&format!(r"{class}\shell\open\command"), None, &command)?;
    set_value(CAPABILITIES, Some("ApplicationName"), &wide(NAME))?;
    set_value(
        CAPABILITIES,
        Some("ApplicationDescription"),
        &wide("PDF reader and editor"),
    )?;
    set_value(
        &format!(r"{CAPABILITIES}\FileAssociations"),
        Some(".pdf"),
        &wide(PROG_ID),
    )?;
    set_value(
        r"Software\RegisteredApplications",
        Some(NAME),
        &wide(CAPABILITIES),
    )?;
    unsafe { SHChangeNotify(SHCNE_ASSOCCHANGED as i32, SHCNF_IDLIST, null(), null()) };

    Ok(())
}

fn open_settings(registered: bool) -> io::Result<()> {
    struct Apartment;
    impl Drop for Apartment {
        fn drop(&mut self) {
            unsafe { CoUninitialize() };
        }
    }

    let initialized = unsafe { CoInitializeEx(null(), COINIT_APARTMENTTHREADED as u32) };
    if initialized < 0 {
        return Err(io::Error::other(format!(
            "Could not initialize Windows Shell ({initialized:#x})."
        )));
    }
    let _apartment = Apartment;
    let open_settings = |uri| unsafe {
        ShellExecuteW(
            std::ptr::null_mut(),
            null(),
            wide(uri).as_ptr(),
            null(),
            null(),
            SW_SHOWNORMAL,
        ) as isize
    };
    if registered && open_settings("ms-settings:defaultapps?registeredAppUser=PDFSee") > 32 {
        return Ok(());
    }
    let fallback = open_settings("ms-settings:defaultapps");
    if fallback > 32 {
        Ok(())
    } else {
        Err(io::Error::other(format!(
            "Could not open Windows Default Apps settings ({fallback})."
        )))
    }
}
