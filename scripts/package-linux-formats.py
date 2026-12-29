#!/usr/bin/env python3
"""Build an AppImage and RPM from the Linux DEB."""

from __future__ import annotations

import argparse
import hashlib
import os
from pathlib import Path
import platform
import re
import shutil
import subprocess
import tempfile
import urllib.request


DEB_ARCHES = {
    "amd64": ("x86_64", "x86_64"),
    "arm64": ("aarch64", "arm64"),
}
APPIMAGE_TOOLS = {
    "aarch64": (
        "f0837e7448a0c1e4e650a93bb3e85802546e60654ef287576f46c71c126a9158",
        "00cbdfcf917cc6c0ff6d3347d59e0ca1f7f45a6df1a428a0d6d8a78664d87444",
    ),
    "x86_64": (
        "ed4ce84f0d9caff66f50bcca6ff6f35aae54ce8135408b3fa33abfc3cb384eb0",
        "2fca8b443c92510f1483a883f60061ad09b46b978b2631c807cd873a47ec260d",
    ),
}
APP_RUN = """#!/bin/sh
set -eu
appdir=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)
exec "$appdir/opt/pdfsee/pdfsee" "$@"
"""
RPM_SPEC = """%global _build_id_links none
%global __os_install_post %{nil}
Name: pdfsee
Version: %{pdfsee_version}
Release: 1
Summary: Cross-platform PDF reader and editor
License: MIT
Requires: glibc >= %{glibc_version}
Recommends: tesseract
Recommends: tesseract-langpack-eng
Recommends: tesseract-langpack-chi_sim

%description
PDFSee is a desktop PDF reader, editor and converter.

%install
mkdir -p "%{buildroot}"
cp -a "%{pdfsee_payload}"/. "%{buildroot}"/

%files
/opt/pdfsee
/usr/bin/pdfsee
/usr/share/applications/pdfsee.desktop
/usr/share/applications/pdfsee-desktop.desktop
/usr/share/icons/hicolor/256x256/apps/pdfsee.png
%license /usr/share/doc/pdfsee/copyright
"""


def download(url: str, path: Path, expected: str) -> None:
    with urllib.request.urlopen(url, timeout=60) as response, path.open("xb") as output:
        shutil.copyfileobj(response, output)
    if hashlib.sha256(path.read_bytes()).hexdigest() != expected:
        raise ValueError(f"Checksum mismatch for {path.name}")


def app_image(work: Path, payload: Path, target: Path, arch: str, version: str, sample: Path | None) -> None:
    appdir = work / "PDFSee.AppDir"
    appdir.mkdir()
    shutil.copytree(payload / "opt", appdir / "opt")
    shutil.copyfile(payload / "usr/share/applications/pdfsee.desktop", appdir / "pdfsee.desktop")
    shutil.copyfile(payload / "usr/share/icons/hicolor/256x256/apps/pdfsee.png", appdir / "pdfsee.png")
    (appdir / ".DirIcon").symlink_to("pdfsee.png")
    launcher = appdir / "AppRun"
    launcher.write_text(APP_RUN, encoding="utf-8")
    launcher.chmod(0o755)

    tool = work / f"appimagetool-{arch}.AppImage"
    runtime = work / f"runtime-{arch}"
    tool_sha, runtime_sha = APPIMAGE_TOOLS[arch]
    download(f"https://github.com/AppImage/appimagetool/releases/download/1.9.1/{tool.name}", tool, tool_sha)
    download(f"https://github.com/AppImage/type2-runtime/releases/download/20251108/{runtime.name}", runtime, runtime_sha)
    tool.chmod(0o755)
    env = {**os.environ, "APPIMAGE_EXTRACT_AND_RUN": "1", "ARCH": arch, "VERSION": version}
    subprocess.run([tool, "--no-appstream", "--runtime-file", runtime, appdir, target], check=True, env=env)
    args = [sample] if sample else []
    env.pop("PDFSEE_PDFIUM_PATH", None)
    env["PDFSEE_CHECK_BUNDLED_OCR"] = "1"
    subprocess.run([target, "--check-runtime", *args], check=True, env=env)


def rpm(work: Path, payload: Path, target: Path, arch: str, version: str, glibc: str) -> None:
    top = work / "rpm"
    top.mkdir()
    spec = top / "pdfsee.spec"
    spec.write_text(RPM_SPEC, encoding="utf-8")
    subprocess.run(
        ["rpmbuild", "--target", arch, "--define", f"_topdir {top}",
         "--define", f"pdfsee_payload {payload}", "--define", f"pdfsee_version {version}",
         "--define", f"glibc_version {glibc}", "-bb", spec],
        check=True,
    )
    built = top / "RPMS" / arch / f"pdfsee-{version}-1.{arch}.rpm"
    fields = subprocess.check_output(["rpm", "-qp", "--qf", "%{NAME} %{VERSION} %{ARCH}", built], text=True)
    if fields != f"pdfsee {version} {arch}":
        raise ValueError(f"Unexpected RPM metadata: {fields}")
    built.replace(target)


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("deb", type=Path)
    parser.add_argument("--smoke-pdf", type=Path)
    args = parser.parse_args()
    deb = args.deb.resolve()

    def field(name: str) -> str:
        return subprocess.check_output(["dpkg-deb", "-f", deb, name], text=True).strip()

    version = field("Version")
    arch, appimage_suffix = DEB_ARCHES[field("Architecture")]
    glibc = re.search(r"libc6 \(>= ([\d.]+)\)", field("Depends"))
    if field("Package") != "pdfsee" or not re.fullmatch(r"\d+\.\d+\.\d+", version) or glibc is None:
        raise ValueError("Expected a PDFSee release DEB with a recorded glibc version.")
    if platform.system() != "Linux" or platform.machine() != arch:
        raise ValueError(f"Use a native Linux {arch} host to validate the AppImage.")

    with tempfile.TemporaryDirectory(prefix=".pdfsee-linux-formats-", dir=deb.parent) as directory:
        work = Path(directory)
        payload = work / "payload"
        subprocess.run(["dpkg-deb", "-x", deb, payload], check=True)
        appimage = work / f"PDFSee-linux-{version}-{appimage_suffix}.AppImage"
        package = work / f"PDFSee-linux-{version}-{arch}.rpm"
        app_image(work, payload, appimage, arch, version, args.smoke_pdf)
        # RPM uses distribution packages. Keep Debian's private libraries out of RPM dependency scans.
        (payload / "opt/pdfsee/ocr").rename(work / "ocr")
        rpm(work, payload, package, arch, version, glibc.group(1))
        for asset in (appimage, package):
            checksum = asset.with_name(asset.name + ".sha256")
            checksum.write_bytes(f"{hashlib.sha256(asset.read_bytes()).hexdigest()}  {asset.name}\n".encode("utf-8"))
            asset.replace(deb.parent / asset.name)
            checksum.replace(deb.parent / checksum.name)


if __name__ == "__main__":
    main()
