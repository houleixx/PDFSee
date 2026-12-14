use std::{env, path::PathBuf, process::Command};

fn main() {
    if env::var_os("CARGO_FEATURE_DESKTOP").is_none() {
        return;
    }

    #[cfg(windows)]
    if env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        build_windows_version_info();
    }

    let source = "src/bin/pdfsee/printing/macos-print.swift";
    let info = "src/bin/pdfsee/printing/macos-print-info.plist";
    println!("cargo:rerun-if-changed={source}");
    println!("cargo:rerun-if-changed={info}");
    println!("cargo:rerun-if-env-changed=MACOSX_DEPLOYMENT_TARGET");
    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("macos") {
        return;
    }

    let (architecture, minimum) = match env::var("CARGO_CFG_TARGET_ARCH").as_deref() {
        Ok("aarch64") => ("arm64", "11.0"),
        Ok("x86_64") => ("x86_64", "10.15"),
        _ => panic!("Unsupported macOS architecture"),
    };
    let deployment = env::var("MACOSX_DEPLOYMENT_TARGET").unwrap_or_else(|_| minimum.into());
    let target = format!("{architecture}-apple-macos{deployment}");
    let output = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    let status = Command::new("xcrun")
        .args(["swiftc", "-O", "-target", &target, "-module-cache-path"])
        .arg(output.join("swift-module-cache"))
        .args([
            "-Xlinker",
            "-sectcreate",
            "-Xlinker",
            "__TEXT",
            "-Xlinker",
            "__info_plist",
            "-Xlinker",
            info,
        ])
        .args([source, "-o"])
        .arg(output.join("pdfsee-print"))
        .status()
        .expect("Could not start the macOS Swift compiler");
    assert!(status.success(), "Could not build the macOS print helper");
}

#[cfg(windows)]
fn build_windows_version_info() {
    let source = "resources/windows-version.rc";
    println!("cargo:rerun-if-changed=resources/icons/PDFSee.ico");
    println!("cargo:rerun-if-changed={source}");

    let output = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    let [major, minor, patch] = [
        "CARGO_PKG_VERSION_MAJOR",
        "CARGO_PKG_VERSION_MINOR",
        "CARGO_PKG_VERSION_PATCH",
    ]
    .map(|name| env::var(name).unwrap().parse::<u16>().unwrap());
    let version = env::var("CARGO_PKG_VERSION").unwrap();
    std::fs::write(
        output.join("pdfsee-version.h"),
        format!(
            "#define PDFSEE_VERSION_COMPONENTS {major},{minor},{patch},0\n#define PDFSEE_VERSION_STRING \"{version}\\0\"\n"
        ),
    )
    .expect("Could not write PDFSee's Windows version header");

    let compiler = find_msvc_tools::find_windows_sdk(env::consts::ARCH)
        .and_then(|sdk| {
            sdk.path()
                .map(|path| path.join("rc.exe"))
                .find(|path| path.is_file())
        })
        .unwrap_or_else(|| PathBuf::from("rc.exe"));
    let resource = output.join("pdfsee-version.res");
    let status = Command::new(compiler)
        .args(["/nologo", "/I"])
        .arg(&output)
        .args(["/I", "resources/icons"])
        .arg("/fo")
        .arg(&resource)
        .arg(source)
        .status()
        .expect("Could not start the Windows SDK resource compiler (rc.exe)");
    assert!(
        status.success(),
        "Could not compile PDFSee's Windows version resource"
    );
    println!("cargo:rustc-link-arg-bin=pdfsee={}", resource.display());
}
