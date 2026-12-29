"""Prepare a private Tesseract CLI and language data for portable packages."""
from __future__ import annotations

import hashlib
import io
import os
from pathlib import Path
import re
import shutil
import subprocess
import sys
import tempfile
import urllib.request
import zipfile

MODELS = {
    "eng.traineddata": "7d4322bd2a7749724879683fc3912cb542f19906c83bcc1a52132556427170b2",
    "chi_sim.traineddata": "a5fcb6f0db1e1d6d8522f39db4e848f05984669172e584e8d76b6b3141e1f730",
    "LICENSE": "cfc7749b96f63bd31c3c42b5c471bf756814053e847c10f3eb003417bc523d30",
}


SOURCES = [
    ("madler/zlib", "v1.3.1", "50b24b47bf19e1f35d2a21ff36d2a366638cdf958219a66f30ce0861201760e6"),
    ("pnggroup/libpng", "v1.6.47", "d7efc089968972fb79a4ab71bd9311f56c58a51b858a17bab85d806ec48cc77a"),
    ("DanBloomberg/leptonica", "1.85.0", "59d37884ed57988309f8c000519d4024df51949ea332f7a6ff53a6c29b4e1db8"),
    ("tesseract-ocr/tesseract", "5.5.1", "291f4808d347410641d2b0d895ae424a45011e37c295067ee749648a2f58fef6"),
]


def verified(url: str, name: str, digest: str) -> bytes:
    cache = os.environ.get("PDFSEE_OCR_ARCHIVES")
    if cache:
        data = (Path(cache) / name).read_bytes()
    else:
        with urllib.request.urlopen(url, timeout=120) as response:
            data = response.read()
    if hashlib.sha256(data).hexdigest() != digest:
        raise ValueError(f"Checksum mismatch for {name}")
    return data


def windows(root: Path, arch: str, work: Path) -> None:
    if os.environ.get("VSCMD_ARG_TGT_ARCH", "").lower() != arch:
        raise ValueError(f"Run in a Visual Studio developer prompt targeting {arch}")
    prefix = work / "install"
    zlib = "ZLIB_LIBRARY=" + (prefix / "lib/zlibstatic.lib").as_posix()
    png = "PNG_LIBRARY=" + (prefix / "lib/libpng16_static.lib").as_posix()
    options = {
        "zlib": ["ZLIB_BUILD_EXAMPLES=OFF"],
        "libpng": [zlib, "PNG_SHARED=OFF", "PNG_TESTS=OFF", "PNG_TOOLS=OFF"],
        "leptonica": [zlib, png, "SW_BUILD=OFF", "ENABLE_JPEG=OFF", "ENABLE_WEBP=OFF",
                      "ENABLE_GIF=OFF", "ENABLE_OPENJPEG=OFF", "ENABLE_TIFF=OFF"],
        "tesseract": ["SW_BUILD=OFF", "BUILD_TRAINING_TOOLS=OFF", "DISABLE_TIFF=ON",
                      "DISABLE_CURL=ON", "DISABLE_ARCHIVE=ON", "GRAPHICS_DISABLED=ON",
                      "WIN32_MT_BUILD=ON", "ENABLE_NATIVE=OFF"],
    }
    for repo, tag, digest in SOURCES:
        name = repo.split("/")[1]
        url = f"https://codeload.github.com/{repo}/zip/refs/tags/{tag}"
        with zipfile.ZipFile(io.BytesIO(verified(url, tag + ".zip", digest))) as archive:
            archive.extractall(work)
        source = work / (name + "-" + tag.lstrip("v"))
        notice = "leptonica-license.txt" if name == "leptonica" else "LICENSE"
        shutil.copyfile(source / notice, root / "licenses" / (name + ".txt"))
        build = work / ("build-" + name)
        subprocess.run(["cmake", "-G", "Ninja", "-S", source, "-B", build,
                        "-DCMAKE_BUILD_TYPE=Release", "-DBUILD_SHARED_LIBS=OFF",
                        "-DCMAKE_POLICY_VERSION_MINIMUM=3.5", "-DCMAKE_POLICY_DEFAULT_CMP0091=NEW",
                        "-DCMAKE_MSVC_RUNTIME_LIBRARY=MultiThreaded",
                        "-DCMAKE_INSTALL_PREFIX=" + prefix.as_posix(), "-DCMAKE_PREFIX_PATH=" + prefix.as_posix(),
                        *["-D" + flag for flag in options[name]]], check=True)
        subprocess.run(["cmake", "--build", build, "--target", "install", "--parallel", "4"], check=True)
    shutil.copy2(prefix / "bin/tesseract.exe", root)
    for name, digest in MODELS.items():
        url = f"https://raw.githubusercontent.com/tesseract-ocr/tessdata_fast/4.1.0/{name}"
        (root / "tessdata" / name).write_bytes(verified(url, name, digest))


def linux(root: Path) -> None:
    # Stage from the same Debian container as PDFSee to preserve the glibc baseline.
    binary = Path("/usr/bin/tesseract")
    shutil.copy2(binary, root)
    libraries = root / "lib"
    libraries.mkdir()
    packages = {"tesseract-ocr", "tesseract-ocr-eng", "tesseract-ocr-chi-sim"}
    listing = subprocess.check_output(["ldd", binary], universal_newlines=True)
    if "not found" in listing:
        raise ValueError(listing)
    for name, path in re.findall(r"^\s*(\S+) => (/\S+)", listing, re.MULTILINE):
        owner = subprocess.check_output(["dpkg-query", "-S", path], universal_newlines=True)
        package = owner.split(":")[0]
        if package == "libc6":
            continue
        packages.add(package)
        shutil.copy2(path, libraries / name)
    for package in packages:
        shutil.copyfile(Path("/usr/share/doc") / package / "copyright",
                        root / "licenses" / (package + ".txt"))
    for lang in ("eng", "chi_sim"):
        files = subprocess.check_output(["dpkg-query", "-L", "tesseract-ocr-" + lang.replace("_", "-")],
                                        universal_newlines=True)
        model, = [Path(p) for p in files.splitlines() if p.endswith(f"/{lang}.traineddata")]
        shutil.copyfile(model, root / "tessdata" / model.name)


def main(root: Path, arch: str) -> None:
    (root / "licenses").mkdir(parents=True)
    configs = root / "tessdata/configs"
    configs.mkdir(parents=True)
    (configs / "tsv").write_bytes(b"tessedit_create_tsv 1\n")
    if sys.platform == "win32":
        with tempfile.TemporaryDirectory() as work:
            windows(root, arch, Path(work))
    elif sys.platform == "linux":
        linux(root)
    else:
        raise ValueError("Use the native Windows or Linux build host")


if __name__ == "__main__":
    main(Path(sys.argv[1]), sys.argv[2])
