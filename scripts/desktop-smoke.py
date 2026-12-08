#!/usr/bin/env python3
"""Run desktop tests using the same verified PDFium archive as the installer."""

from __future__ import annotations

import argparse
import json
import os
from pathlib import Path
import runpy
import shutil
import tempfile


ROOT = Path(__file__).resolve().parent.parent
PACKAGING = runpy.run_path(str(ROOT / "scripts" / "package-desktop.py"))


def write_sample(path: Path) -> None:
    content = b"BT /F1 24 Tf 36 760 Td (PDFSee installer smoke test) Tj ET"
    objects = [
        b"<< /Type /Catalog /Pages 2 0 R >>",
        b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
        b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 595 842] "
        b"/Resources << /Font << /F1 4 0 R >> >> /Contents 5 0 R >>",
        b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>",
        b"<< /Length %d >>\nstream\n" % len(content) + content + b"\nendstream",
    ]
    data = bytearray(b"%PDF-1.4\n")
    offsets = []
    for index, obj in enumerate(objects, 1):
        offsets.append(len(data))
        data.extend(b"%d 0 obj\n" % index + obj + b"\nendobj\n")
    start = len(data)
    data.extend(b"xref\n0 %d\n0000000000 65535 f \n" % (len(objects) + 1))
    for offset in offsets:
        data.extend(b"%010d 00000 n \n" % offset)
    data.extend(b"trailer\n<< /Size %d /Root 1 0 R >>\nstartxref\n%d\n%%%%EOF\n" % (len(objects) + 1, start))
    path.write_bytes(data)


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("work", type=Path)
    parser.add_argument("--archive", type=Path)
    args = parser.parse_args()
    work = args.work.resolve()
    work.mkdir(parents=True, exist_ok=True)

    run = PACKAGING["run"]
    cargo = os.environ.get("CARGO", "cargo")
    metadata = json.loads(run(cargo, "metadata", "--locked", "--no-deps", "--format-version", "1", capture=True))
    version = next(package["version"] for package in metadata["packages"] if package["name"] == "pdfsee")
    if os.environ.get("GITHUB_REF_TYPE") == "tag" and os.environ.get("GITHUB_REF_NAME") != f"v{version}":
        raise SystemExit(f"Git tag must match Cargo.toml (expected v{version}).")

    runtime = PACKAGING["RUNTIMES"][PACKAGING["host_target"]()]
    archive = work / "pdfium.tgz"
    if args.archive:
        if args.archive.resolve() != archive:
            shutil.copyfile(args.archive, archive)
    elif not archive.is_file():
        PACKAGING["download_pdfium"](runtime, work).replace(archive)

    # Keep repeated runs independent without deleting a previous test's files.
    with tempfile.TemporaryDirectory(prefix="test-", dir=work) as directory:
        root = Path(directory)
        library = PACKAGING["package_runtime"](runtime, archive, root, root / "lib", root / "licenses")
        write_sample(work / "smoke.pdf")
        run(
            cargo, "test", "--locked", "--", "--include-ignored",
            env={**os.environ, "PDFSEE_PDFIUM_PATH": str(library)},
        )


if __name__ == "__main__":
    main()
