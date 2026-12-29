#!/usr/bin/env python3
"""Build and package the shared PDFSee desktop binary on the current platform."""

from __future__ import annotations

import argparse
import hashlib
import json
import os
import plistlib
import re
import shutil
import struct
import subprocess
import sys
import tarfile
import tempfile
import urllib.request
import zipfile
from dataclasses import dataclass
from pathlib import Path, PureWindowsPath


ROOT = Path(__file__).resolve().parent.parent
ICON = ROOT / "resources" / "icons"
PDFIUM_TAG = "chromium/7350"
PDFIUM_URL = "https://github.com/bblanchon/pdfium-binaries/releases/download"
BIN = "pdfsee"
MAC_ARCHES = {"aarch64-apple-darwin": "arm64", "x86_64-apple-darwin": "x86_64"}


@dataclass(frozen=True)
class Runtime:
    asset: str
    digest: str
    member: str
    os: str
    arch: str
    deb_arch: str | None = None


RUNTIMES = {
    "aarch64-apple-darwin": Runtime("mac-arm64", "279d69972954968a61ffab26ac60dc1b80066133e8f5e82cb3ee47d1df5cd28e", "lib/libpdfium.dylib", "macos", "arm64"),
    "x86_64-apple-darwin": Runtime("mac-x64", "bb438ecbf93b4a906b412f19a53ece371c03eb020e0a89a2686142a4c382349b", "lib/libpdfium.dylib", "macos", "x64"),
    "aarch64-unknown-linux-gnu": Runtime("linux-arm64", "6a2cca4814a1ad6c926e6739c80d850bbad516533d7b345493f02fc2e382cf28", "lib/libpdfium.so", "linux", "arm64", "arm64"),
    "x86_64-unknown-linux-gnu": Runtime("linux-x64", "5a53c802a970d7d1414c0d2fdd8a0900e239b3e7e4eff7a5ddcbd433322606f2", "lib/libpdfium.so", "linux", "x64", "amd64"),
    "aarch64-pc-windows-msvc": Runtime("win-arm64", "8c5a2578b7edb51bd66983478f4faa412bb2aa6c70567b75b8ec00eeb387cca4", "bin/pdfium.dll", "windows", "arm64"),
    "x86_64-pc-windows-msvc": Runtime("win-x64", "0289ee5f6beaa001c1fa0fc96dfdbc2f0238cd4b1cfc72a75ac473fa191dfbe6", "bin/pdfium.dll", "windows", "x64"),
}

FORMATS = {"macos": ("zip", "dmg"), "linux": ("tar.gz", "deb"), "windows": ("zip", "exe")}


def package_name(runtime: Runtime, version: str, format_: str, debug: bool, universal: bool) -> str:
    version = f"{version}-debug" if debug else version
    stem = f"PDFSee-{runtime.os}-{version}"
    if runtime.os == "macos" and universal:
        return stem
    if runtime.os == "windows" and format_ == "exe" and runtime.arch == "x64":
        return stem
    architecture = runtime.arch
    if runtime.os == "linux":
        if format_ == "deb":
            architecture = runtime.deb_arch
        elif architecture == "x64":
            architecture = "x86_64"
    return f"{stem}-{architecture}"


def run(*args: str | Path, capture: bool = False, env: dict[str, str] | None = None) -> str:
    return subprocess.run(
        args, cwd=ROOT, check=True, stdout=subprocess.PIPE if capture else None,
        text=True, env=env,
    ).stdout or ""


def build(debug: bool, target: str | None) -> tuple[Path, str, Path | None]:
    cargo = os.environ.get("CARGO", "cargo")
    metadata = json.loads(run(cargo, "metadata", "--locked", "--no-deps", "--format-version", "1", capture=True))
    manifest = ROOT / "Cargo.toml"
    package = next(item for item in metadata["packages"] if Path(item["manifest_path"]).resolve() == manifest)
    command = [
        cargo, "build", "--locked", "--no-default-features", "--features", "desktop",
        "--bin", BIN, "--message-format", "json-render-diagnostics",
    ]
    if target is not None:
        command.extend(("--target", target))
        if target.endswith("-windows-msvc"):
            # An explicit target keeps CRT flags off host-side proc macros and build scripts.
            command.extend(("--config", f'target.{target}.rustflags=["-Ctarget-feature=+crt-static"]'))
    if not debug:
        command.append("--release")
    process = subprocess.run(command, cwd=ROOT, stdout=subprocess.PIPE, text=True)
    executable = None
    build_directory = None
    for line in process.stdout.splitlines():
        try:
            message = json.loads(line)
        except json.JSONDecodeError:
            print(line, file=sys.stderr)
            continue
        if message["reason"] == "compiler-message":
            diagnostic = message["message"].get("rendered")
            if diagnostic:
                print(diagnostic, file=sys.stderr, end="")
        if message["reason"] == "build-script-executed" and message["package_id"] == package["id"]:
            build_directory = Path(message["out_dir"])
        if (
            message["reason"] == "compiler-artifact"
            and message["package_id"] == package["id"]
            and message["target"]["name"] == BIN
            and message["executable"]
        ):
            executable = Path(message["executable"])
    process.check_returncode()
    if executable is None or not executable.is_file():
        raise ValueError("Cargo did not produce the shared desktop executable")
    return executable, package["version"], build_directory


def sha256(path: Path) -> str:
    digest = hashlib.sha256()
    with path.open("rb") as source:
        for block in iter(lambda: source.read(1024 * 1024), b""):
            digest.update(block)
    return digest.hexdigest()


def host_target() -> str:
    compiler = os.environ.get("RUSTC", "rustc")
    host = re.search(r"^host: (\S+)$", run(compiler, "-vV", capture=True), re.MULTILINE)
    return host.group(1) if host else "unknown"


def download_pdfium(runtime: Runtime, directory: Path) -> Path:
    archive = directory / f"pdfium-{runtime.asset}.tgz"
    url = f"{PDFIUM_URL}/{PDFIUM_TAG}/{archive.name}"
    with urllib.request.urlopen(url, timeout=60) as response, archive.open("xb") as file:
        shutil.copyfileobj(response, file)
    return archive


def package_runtime(runtime: Runtime, local_archive: Path | None, work: Path, libdir: Path, licenses: Path) -> Path:
    archive = local_archive or download_pdfium(runtime, work)
    if sha256(archive) != runtime.digest:
        raise ValueError(f"PDFium archive checksum mismatch for {runtime.asset}: {archive}")

    libdir.mkdir(parents=True, exist_ok=True)
    licenses.mkdir(parents=True, exist_ok=True)
    library = libdir / Path(runtime.member).name

    def extract(source: tarfile.TarFile, member: tarfile.TarInfo, destination: Path) -> None:
        if not member.isfile():
            raise ValueError(f"Unexpected PDFium archive member: {member.name}")
        with source.extractfile(member) as reader, destination.open("xb") as writer:
            shutil.copyfileobj(reader, writer)

    with tarfile.open(archive, "r:gz") as source:
        extract(source, source.getmember(runtime.member), library)
        extract(source, source.getmember("LICENSE"), licenses / "LICENSE")
        for member in source.getmembers():
            parts = member.name.split("/")
            if len(parts) == 2 and parts[0] == "licenses" and member.isfile():
                name = parts[1]
                if name in {"", ".", ".."} or "\\" in name or ":" in name:
                    raise ValueError(f"Invalid PDFium license filename: {name!r}")
                extract(source, member, licenses / name)
    return library


def copy_binary(source: Path, destination: Path) -> Path:
    destination.parent.mkdir(parents=True, exist_ok=True)
    shutil.copy2(source, destination)
    destination.chmod(0o755)
    return destination


def mac_bundle(root: Path, executable: Path, version: str) -> tuple[Path, Path]:
    contents = root / "Contents"
    binary = copy_binary(executable, contents / "MacOS" / BIN)
    resources = contents / "Resources"
    resources.mkdir()
    shutil.copyfile(ICON / "PDFSee.icns", resources / "PDFSee.icns")
    with (contents / "Info.plist").open("wb") as file:
        plistlib.dump({
            "CFBundleExecutable": BIN,
            "CFBundleDocumentTypes": [{
                "CFBundleTypeIconFile": "PDFSee.icns",
                "CFBundleTypeName": "PDF document",
                "CFBundleTypeRole": "Viewer",
                "LSHandlerRank": "Alternate",
                "LSItemContentTypes": ["com.adobe.pdf"],
            }],
            "CFBundleIdentifier": "com.pdfsee.desktop",
            "CFBundleIconFile": "PDFSee.icns",
            "CFBundleName": "PDFSee",
            "CFBundlePackageType": "APPL",
            "CFBundleShortVersionString": version,
            "CFBundleVersion": version,
            "NSHighResolutionCapable": True,
        }, file)
    return binary, contents / "Frameworks"


def sign_macos(bundle: Path, library: Path, helper: Path) -> None:
    identity = os.environ.get("PDFSEE_CODESIGN_IDENTITY") or "-"
    flags = ["--timestamp", "--options", "runtime"] if identity != "-" else []
    for path in [library, helper, bundle]:
        run("codesign", "--force", "--sign", identity, *flags, path)
    run("codesign", "--verify", "--deep", "--strict", bundle)


def notarization_credentials() -> list[str]:
    profile = os.environ.get("PDFSEE_NOTARY_PROFILE")
    if profile:
        return ["--keychain-profile", profile]
    values = [os.environ.get(name, "") for name in ("APPLE_ID", "APPLE_TEAM_ID", "APPLE_APP_PASSWORD")]
    if not all(values):
        raise ValueError("Set PDFSEE_NOTARY_PROFILE or APPLE_ID, APPLE_TEAM_ID and APPLE_APP_PASSWORD.")
    return [argument for option, value in zip(("--apple-id", "--team-id", "--password"), values)
            for argument in (option, value)]


def notarize_dmg(artifact: Path, credentials: list[str]) -> None:
    identity = os.environ["PDFSEE_CODESIGN_IDENTITY"]
    artifact.chmod(0o644)
    run("codesign", "--force", "--sign", identity, "--timestamp", artifact)

    def notarytool(*args: str | Path) -> subprocess.CompletedProcess:
        # Keep the credentials out of exception messages and CI output.
        return subprocess.run(
            ["xcrun", "notarytool", *args, *credentials],
            cwd=ROOT, capture_output=True, text=True,
        )

    submission = notarytool("submit", artifact, "--wait", "--timeout", "30m", "--output-format", "json")
    try:
        result = json.loads(submission.stdout)
    except json.JSONDecodeError:
        result = {}
    if submission.returncode or result.get("status") != "Accepted":
        receipt = result.get("id", "")
        if re.fullmatch(r"[0-9a-fA-F-]{36}", receipt):
            # Log output can contain paths and diagnostics, but the authentication arguments
            # stay inside the child process.
            report = notarytool("log", receipt)
            if report.returncode == 0:
                print(report.stdout, file=sys.stderr)
        raise ValueError(f"Apple notarization did not accept the DMG (exit {submission.returncode}).")
    run("xcrun", "stapler", "staple", artifact)
    run("xcrun", "stapler", "validate", artifact)
    run("spctl", "--assess", "--type", "open", "--context", "context:primary-signature", artifact)


def linux_deb(root: Path, version: str, runtime: Runtime, app: Path, lib: Path, artifact: Path) -> None:
    metadata = root / "DEBIAN"
    metadata.mkdir()
    for path in [app, lib]:
        if path.read_bytes()[:4] != b"\x7fELF":
            raise ValueError(f"Expected a Linux ELF binary: {path}")
    glibc_versions = {
        tuple(int(component) for component in value.split("."))
        for binary in [app, lib]
        for value in re.findall(r"GLIBC_(\d+(?:\.\d+)+)", run("readelf", "--version-info", binary, capture=True))
    }
    if not glibc_versions:
        raise ValueError("Could not determine the minimum glibc version")
    libc_version = ".".join(map(str, max(glibc_versions)))
    (metadata / "control").write_text(
        f"Package: {BIN}\nVersion: {version}\nArchitecture: {runtime.deb_arch}\n"
        "Conflicts: pdfsee-desktop\nReplaces: pdfsee-desktop\n"
        f"Maintainer: PDFSee contributors\nSection: graphics\nPriority: optional\n"
        f"Depends: libc6 (>= {libc_version}), libgcc-s1 | libgcc1, libgl1, libegl1, "
        "libx11-6, libx11-xcb1, libxcursor1, libxi6, libxkbcommon0, libxkbcommon-x11-0, "
        "libwayland-client0, libwayland-cursor0, libwayland-egl1, xdg-desktop-portal | zenity, xdg-utils\n"
        "Recommends: fontconfig, fonts-noto-cjk, zenity, cups-client\n"
        "Description: PDFSee cross-platform PDF reader and editor\n",
        encoding="utf-8",
    )
    programs = root / "usr" / "bin"
    programs.mkdir(parents=True)
    (programs / BIN).symlink_to(f"../../opt/{BIN}/{BIN}")
    share = root / "usr" / "share"
    applications = share / "applications"
    applications.mkdir(parents=True)
    (applications / f"{BIN}.desktop").write_text(
        "[Desktop Entry]\nType=Application\nName=PDFSee\n"
        f"Exec={BIN} %F\nIcon={BIN}\nTerminal=false\n"
        "Categories=Office;Viewer;\nMimeType=application/pdf;\n",
        encoding="utf-8",
    )
    # Keep existing MIME defaults working after the Rust package is renamed.
    (applications / "pdfsee-desktop.desktop").write_text(
        (applications / f"{BIN}.desktop").read_text(encoding="utf-8") + "NoDisplay=true\n",
        encoding="utf-8",
    )
    icons = share / "icons" / "hicolor" / "256x256" / "apps"
    icons.mkdir(parents=True)
    shutil.copyfile(ICON / "pdfsee-icon.png", icons / f"{BIN}.png")
    copyright = share / "doc" / BIN
    copyright.mkdir(parents=True)
    shutil.copyfile(ROOT / "LICENSE", copyright / "copyright")
    # Package contents are installed for every user, regardless of the build account's umask.
    root.chmod(0o755)
    for path in root.rglob("*"):
        if path.is_symlink():
            continue
        path.chmod(0o755 if path.is_dir() or path in (app, app.parent / "ocr/tesseract") else 0o644)
    run("dpkg-deb", "--root-owner-group", "--build", root, artifact)


def smoke_check(binary: Path, pdf: Path | None, arch: str | None = None) -> None:
    env = os.environ.copy()
    env.pop("PDFSEE_PDFIUM_PATH", None)
    if (binary.parent / "ocr").is_dir():
        env["PDFSEE_CHECK_BUNDLED_OCR"] = "1"
    args = (pdf,) if pdf is not None else ()
    prefix = ("/usr/bin/arch", f"-{arch}") if arch else ()
    run(*prefix, binary, "--check-runtime", *args, env=env)


def combine_macos(first: Path, second: Path, output: Path) -> None:
    run("/usr/bin/lipo", "-create", first, second, "-output", output)
    run("/usr/bin/lipo", output, "-verify_arch", *MAC_ARCHES.values())


def windows_setup(version: str, destination: Path, payloads: dict[str, Path]) -> None:
    compiler = os.environ.get("PDFSEE_MAKENSIS") or shutil.which("makensis")
    if not compiler:
        for variable in ("ProgramFiles(x86)", "ProgramFiles", "LOCALAPPDATA"):
            directory = os.environ.get(variable)
            if directory:
                root = Path(directory)
                candidate = root / "NSIS" / "makensis.exe"
                if candidate.is_file():
                    compiler = str(candidate)
                    break
    if not compiler:
        raise ValueError("Install NSIS or set PDFSEE_MAKENSIS to the path to makensis.")

    files = {path.relative_to(payload) for payload in payloads.values()
             for path in payload.rglob("*") if path.is_file()}
    directories = {parent for path in files for parent in path.parents if parent != Path(".")}
    uninstaller = destination.with_suffix(".nsh")
    # Remove only files the installer owns, even in a custom install directory.
    lines = [f'Delete "$INSTDIR\\{PureWindowsPath(path)}"' for path in sorted(files)]
    for path in sorted(directories, key=lambda path: (-len(path.parts), path)):
        lines.append(f'RMDir "$INSTDIR\\{PureWindowsPath(path)}"')
    uninstaller.write_text("\n".join(lines) + "\n", encoding="utf-8")

    defines = {
        "AppVersion": version, "OutputFile": destination, "AppIcon": ICON / "PDFSee.ico",
        "UninstallFiles": uninstaller,
    }
    if len(payloads) == 1:
        arch, payload = next(iter(payloads.items()))
        defines.update(AppArch=arch, PayloadDir=payload)
    else:
        defines.update(Arm64PayloadDir=payloads["arm64"], X64PayloadDir=payloads["x64"])
    prefix = "/" if os.name == "nt" else "-"
    run(compiler, f"{prefix}INPUTCHARSET", "UTF8",
        *(f"{prefix}D{key}={value}" for key, value in defines.items()),
        ROOT / "scripts" / "windows-installer.nsi")


def windows_imports(path: Path, machine: int) -> set[str]:
    """Read PE32+ import names without loading code or relying on the build host's DLLs."""
    data = path.read_bytes()
    pe, = struct.unpack_from("<I", data, 60)
    arch, count, optional_size = struct.unpack_from("<HH12xH", data, pe + 4)
    optional = pe + 24
    if (data[:2] != b"MZ" or data[pe:pe + 4] != b"PE\0\0" or arch != machine
            or optional_size < 112 or struct.unpack_from("<H", data, optional)[0] != 0x20B):
        raise ValueError(f"Unexpected Windows architecture or format: {path}")
    sections = optional + optional_size

    def offset(rva: int) -> int:
        for i in range(count):
            base, size, raw = struct.unpack_from("<III", data, sections + 40 * i + 12)
            if base <= rva < base + size:
                return raw + rva - base
        raise ValueError(f"Invalid PE address in {path}")

    names = set()
    directories, = struct.unpack_from("<I", data, optional + 108)
    if directories > (optional_size - 112) // 8:
        raise ValueError(f"Invalid PE data directories in {path}")
    # Directory number, descriptor size, offset of DLL name RVA (ordinary and delay imports).
    for index, stride, field in ((1, 20, 12), (13, 32, 4)):
        if index >= directories:
            continue
        rva, size = struct.unpack_from("<II", data, optional + 112 + 8 * index)
        if not rva:
            continue
        start = offset(rva)
        for entry in range(start, start + size, stride):
            name_rva, = struct.unpack_from("<I", data, entry + field)
            if not name_rva:
                break
            name = offset(name_rva)
            names.add(data[name:data.index(b"\0", name)].decode("ascii").lower())
    return names


def check_windows_payload(directory: Path, arch: str) -> None:
    machine = {"arm64": 0xAA64, "x64": 0x8664}[arch]
    for filename in ("pdfsee.exe", "pdfium.dll", "ocr/tesseract.exe"):
        path = directory / filename
        for dll in windows_imports(path, machine):
            if dll.startswith(("vcruntime", "msvcp14", "concrt14", "vcomp14", "vccorlib14")):
                raise ValueError(f"{path} requires {dll}. Build with +crt-static before packaging.")


def package_windows_universal(archives: Path, output: Path) -> Path:
    import tomllib

    version = tomllib.loads((ROOT / "Cargo.toml").read_text(encoding="utf-8"))["package"]["version"]
    destination = output / f"PDFSee-windows-{version}-arm64-x64.exe"
    output.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(prefix=".pdfsee-package-", dir=output) as directory:
        work = Path(directory)
        payloads = {}
        for arch in ("arm64", "x64"):
            name = f"PDFSee-windows-{version}-{arch}"
            archive = archives / f"{name}.zip"
            checksum = archive.with_suffix(".zip.sha256").read_text(encoding="utf-8")
            if checksum.split() != [sha256(archive), archive.name]:
                raise ValueError(f"Checksum mismatch: {archive}")
            with zipfile.ZipFile(archive) as package_zip:
                if any(not entry.startswith(f"{name}/") for entry in package_zip.namelist()):
                    raise ValueError(f"Unexpected payload directory: {archive}")
                package_zip.extractall(work)
            payload = work / name
            check_windows_payload(payload, arch)
            payloads[arch] = payload

        artifact = work / destination.name
        windows_setup(version, artifact, payloads)
        publish_package(artifact, destination)
    return destination


def publish_package(artifact: Path, destination: Path) -> None:
    artifact.chmod(0o644)
    checksum = artifact.with_name(f"{artifact.name}.sha256")
    checksum.write_bytes(f"{sha256(artifact)}  {artifact.name}\n".encode("utf-8"))
    checksum.chmod(0o644)
    artifact.replace(destination)
    checksum.replace(destination.with_name(checksum.name))


def package(args: argparse.Namespace) -> Path:
    host_triple = host_target()
    host_runtime = RUNTIMES.get(host_triple)
    if host_runtime is None:
        raise ValueError(f"No packaged PDFium runtime for this Rust host: {host_triple}")
    if args.universal and (host_runtime.os != "macos" or args.target is not None):
        raise ValueError("A universal build requires a macOS host and cannot be combined with --target")
    if args.pdfium_other_archive is not None and not args.universal:
        raise ValueError("--pdfium-other-archive requires --universal")
    runtime = host_runtime
    if args.target is not None:
        runtime = RUNTIMES[args.target]
        if host_runtime.os != "windows":
            raise ValueError("An explicit Windows target requires a Windows build host for the runtime smoke test.")
    available = FORMATS[runtime.os]
    format_ = args.format or available[0]
    if format_ not in available:
        raise ValueError(f"Package formats for {runtime.os}: {', '.join(available)}")

    credentials = None
    if args.notarize:
        if runtime.os != "macos" or format_ != "dmg" or args.debug:
            raise ValueError("--notarize requires a macOS release DMG.")
        if os.environ.get("PDFSEE_CODESIGN_IDENTITY", "-") in {"", "-"}:
            raise ValueError("--notarize requires a Developer ID in PDFSEE_CODESIGN_IDENTITY.")
        credentials = notarization_credentials()

    build_target = (args.target or host_triple) if runtime.os == "windows" else args.target
    executable, version, build_directory = build(args.debug, build_target)
    if args.universal:
        other_triple = next(triple for triple in MAC_ARCHES if triple != host_triple)
        other_executable, other_version, other_build_directory = build(args.debug, other_triple)
        if other_version != version:
            raise ValueError("The two macOS builds reported different package versions")
    name = package_name(runtime, version, format_, args.debug, args.universal)
    destination = args.output / f"{name}.{format_}"
    args.output.mkdir(parents=True, exist_ok=True)

    with tempfile.TemporaryDirectory(prefix=".pdfsee-package-", dir=args.output) as directory:
        work = Path(directory)
        if runtime.os == "macos":
            root = work / "PDFSee.app"
            binary, libdir = mac_bundle(root, executable, version)
            notices = root / "Contents" / "Resources" / "Licenses"
            if build_directory is None:
                raise ValueError("Cargo did not report the macOS print helper build directory.")
            helper = copy_binary(build_directory / "pdfsee-print", root / "Contents" / "Helpers" / "pdfsee-print")
        else:
            root = work / name
            app = root / "opt" / BIN if format_ == "deb" else root
            binary = copy_binary(executable, app / (BIN + (".exe" if runtime.os == "windows" else "")))
            libdir = app
            notices = app / "Licenses"

        if args.universal:
            alternate = RUNTIMES[other_triple]
            native_library = package_runtime(
                runtime, args.pdfium_archive, work, work / runtime.arch, notices / "PDFium" / runtime.arch,
            )
            other_library = package_runtime(
                alternate, args.pdfium_other_archive, work, work / alternate.arch, notices / "PDFium" / alternate.arch,
            )
            combine_macos(executable, other_executable, binary)
            binary.chmod(0o755)
            if other_build_directory is None:
                raise ValueError("Cargo did not report the second macOS print helper build directory.")
            combine_macos(build_directory / "pdfsee-print", other_build_directory / "pdfsee-print", helper)
            helper.chmod(0o755)
            libdir.mkdir(parents=True, exist_ok=True)
            library = libdir / native_library.name
            combine_macos(native_library, other_library, library)
        else:
            library = package_runtime(runtime, args.pdfium_archive, work, libdir, notices / "PDFium")
        if runtime.os in ("windows", "linux"):
            run(sys.executable, ROOT / "scripts" / "bundle-ocr.py", app / "ocr", runtime.arch)
        if runtime.os == "windows":
            check_windows_payload(app, runtime.arch)
        shutil.copyfile(ROOT / "LICENSE", notices / "PDFSee.txt")
        shutil.copyfile(ROOT / "resources" / "ooxml" / "PptxGenJS-LICENSE.txt", notices / "PptxGenJS.txt")
        shutil.copyfile(ICON / "sidebar" / "LUCIDE-LICENSE.txt", notices / "Lucide.txt")
        shutil.copyfile(ICON / "pdfsee-note.LICENSE.txt", notices / "NoteMarker.txt")
        if runtime.os == "macos":
            sign_macos(root, library, helper)
        if args.universal:
            smoke_check(binary, args.smoke_pdf, MAC_ARCHES[host_triple])
            smoke_check(helper, None, MAC_ARCHES[host_triple])
            other_arch = MAC_ARCHES[other_triple]
            can_run_other = subprocess.run(
                ["/usr/bin/arch", f"-{other_arch}", "/usr/bin/true"],
                stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL,
            ).returncode == 0
            if can_run_other:
                smoke_check(binary, args.smoke_pdf, other_arch)
                smoke_check(helper, None, other_arch)
            else:
                print(f"Runtime smoke test skipped for {other_arch}, which cannot run on this host.", file=sys.stderr)
        else:
            smoke_check(binary, args.smoke_pdf)
            if runtime.os == "macos":
                smoke_check(helper, None)

        artifact = work / destination.name
        if format_ == "deb":
            linux_deb(root, version, runtime, binary, library, artifact)
        elif format_ == "exe":
            windows_setup(version, artifact, {runtime.arch: root})
        elif format_ == "dmg":
            run("/bin/bash", ROOT / "scripts" / "create-dmg.sh", root, artifact)
            if credentials is not None:
                notarize_dmg(artifact, credentials)
            run("hdiutil", "verify", "-quiet", artifact)
        elif runtime.os == "macos":
            run("ditto", "-c", "-k", "--sequesterRsrc", "--keepParent", root, artifact)
        elif format_ == "zip":
            with zipfile.ZipFile(artifact, "w", compression=zipfile.ZIP_DEFLATED) as archive:
                for path in sorted(root.rglob("*")):
                    if path.is_file():
                        archive.write(path, path.relative_to(work))
        else:
            with tarfile.open(artifact, "w:gz") as archive:
                archive.add(root, arcname=root.name)

        publish_package(artifact, destination)
    return destination


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--format", choices=("zip", "tar.gz", "deb", "dmg", "exe"))
    parser.add_argument("--notarize", action="store_true", help="Sign, notarize and staple a release DMG")
    parser.add_argument("--target", choices=("aarch64-pc-windows-msvc", "x86_64-pc-windows-msvc"),
                        help="Windows build target. The executable must also run on this build host.")
    parser.add_argument("--universal", action="store_true", help="Combine Apple Silicon and Intel macOS builds")
    parser.add_argument("--windows-universal", type=Path, metavar="ZIP_DIR",
                        help="Combine prebuilt ARM64 and x64 Windows ZIPs and their SHA-256 files (Python 3.11+)")
    parser.add_argument("--output", type=Path, default=ROOT / "dist")
    parser.add_argument("--pdfium-archive", type=Path, help="Use the pinned release archive from disk")
    parser.add_argument("--pdfium-other-archive", type=Path, help="For a universal Mac build, use this pinned archive for the non-host architecture")
    parser.add_argument("--smoke-pdf", type=Path, help="Also render the first page of this PDF")
    parser.add_argument("--debug", action="store_true", help="Package a debug build for local testing")
    args = parser.parse_args()
    args.output = args.output.resolve()
    if args.pdfium_archive is not None:
        args.pdfium_archive = args.pdfium_archive.resolve()
    if args.smoke_pdf is not None:
        args.smoke_pdf = args.smoke_pdf.resolve()
    if args.pdfium_other_archive is not None:
        args.pdfium_other_archive = args.pdfium_other_archive.resolve()
    try:
        if args.windows_universal is not None:
            print(package_windows_universal(args.windows_universal.resolve(), args.output))
        else:
            print(package(args))
    except (ValueError, OSError, struct.error, subprocess.CalledProcessError, tarfile.TarError, zipfile.BadZipFile) as error:
        print(f"PDFSee packaging failed: {error}", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
