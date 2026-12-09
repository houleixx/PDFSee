#!/usr/bin/env python3
"""Verify desktop build artifacts and publish a stable GitHub release."""

import argparse
import hashlib
import json
from pathlib import Path
import re
import shutil
import subprocess
import tempfile
from urllib.parse import urlencode

ROOT = Path(__file__).resolve().parents[1]
STABLE_TAG = re.compile(r"v(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)")


def version_tuple(tag):
    match = STABLE_TAG.fullmatch(tag)
    return tuple(map(int, match.groups())) if match else None


def sha256(path):
    with path.open("rb") as file:
        return hashlib.file_digest(file, "sha256").hexdigest()


def prepare_assets(source, destination, version):
    expected = {
        "macos-universal-notarized": [f"PDFSee-macos-{version}.dmg"],
        "windows-installer": [f"PDFSee-windows-{version}-arm64-x64.exe"],
        "linux-uos-x64": [
            f"PDFSee-linux-{version}-amd64.deb",
            f"PDFSee-linux-{version}-x86_64.rpm",
            f"PDFSee-linux-{version}-x86_64.AppImage",
        ],
        "linux-uos-arm64": [
            f"PDFSee-linux-{version}-arm64.deb",
            f"PDFSee-linux-{version}-aarch64.rpm",
            f"PDFSee-linux-{version}-arm64.AppImage",
        ],
    }
    checksums = {}
    for artifact, names in expected.items():
        for name in names:
            package = source / artifact / name
            checksum = package.with_name(f"{name}.sha256")
            digest = sha256(package)
            if checksum.read_text(encoding="utf-8").split() != [digest, name]:
                raise ValueError(f"Checksum mismatch: {package}")
            shutil.copyfile(package, destination / name)
            checksums[name] = digest

    manifest = destination / "SHA256SUMS.txt"
    manifest.write_text(
        "".join(f"{checksums[name]}  {name}\n" for name in sorted(checksums)),
        encoding="utf-8",
    )
    checksums[manifest.name] = sha256(manifest)
    return checksums


def gh(*args, capture=False):
    result = subprocess.run(
        ["gh", *args], check=True, text=True, stdout=subprocess.PIPE if capture else None
    )
    return result.stdout


def releases(repo):
    pages = json.loads(gh("api", "--paginate", "--slurp", f"repos/{repo}/releases", capture=True))
    return [release for page in pages for release in page]


def publish(repo, tag, directory, checksums):
    known = releases(repo)
    release = next((entry for entry in known if entry["tag_name"] == tag), None)
    if release is None:
        gh("api", "--silent", f"repos/{repo}/git/ref/tags/{tag}")
        release = json.loads(gh(
            "api", "--method", "POST", f"repos/{repo}/releases",
            "-f", f"tag_name={tag}", "-f", f"name=PDFSee {tag}",
            "-F", f"body=@{directory / 'notes.md'}", "-F", "draft=true", capture=True,
        ))

    if release["prerelease"]:
        raise ValueError(f"{tag} is marked as a prerelease")
    endpoint = f"repos/{repo}/releases/{release['id']}"

    def verify_assets(state):
        uploaded = {asset["name"]: asset for asset in state["assets"]}
        missing = []
        for name, digest in checksums.items():
            asset = uploaded.get(name)
            if asset is None:
                missing.append(name)
            elif asset["state"] != "uploaded" or asset.get("digest") != f"sha256:{digest}":
                raise ValueError(f"GitHub asset does not match the verified file: {name}")
        return missing

    missing = verify_assets(release)
    if not release["draft"]:
        if missing:
            raise ValueError(f"The published release is missing assets: {', '.join(missing)}")
        print(f"Already published and verified: {release['html_url']}")
        return

    for name in missing:
        query = urlencode({"name": name})
        gh(
            "api", "--silent", "--method", "POST",
            f"https://uploads.github.com/{endpoint}/assets?{query}",
            "--header", "Content-Type: application/octet-stream",
            "--input", str(directory / name),
        )

    state = json.loads(gh("api", endpoint, capture=True))
    if verify_assets(state):
        raise ValueError("GitHub did not receive all expected release assets")
    version = version_tuple(tag)
    newer_release_exists = any(
        not entry["draft"]
        and not entry["prerelease"]
        and (version_tuple(entry["tag_name"]) or (-1, -1, -1)) > version
        for entry in releases(repo)
    )
    published = json.loads(gh(
        "api", "--method", "PATCH", endpoint, "-F", "draft=false",
        "-f", f"make_latest={'false' if newer_release_exists else 'true'}", capture=True,
    ))
    if published["draft"] or verify_assets(published):
        raise ValueError(f"GitHub did not publish a complete release for {tag}")
    print(f"Published and verified: {published['html_url']}")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--repo", required=True)
    parser.add_argument("--tag", required=True)
    parser.add_argument("--artifacts", type=Path, required=True)
    args = parser.parse_args()
    if version_tuple(args.tag) is None:
        parser.error("--tag must be a stable version such as v1.1.2")
    version = args.tag[1:]
    changelog = (ROOT / "CHANGELOG.md").read_text(encoding="utf-8")
    notes = re.search(rf"^## {re.escape(version)}[ \t]*\n(.*?)(?=^## |\Z)", changelog, re.M | re.S)
    if notes is None or not notes[1].strip():
        parser.error(f"CHANGELOG.md is missing release notes for {version}")

    with tempfile.TemporaryDirectory(prefix="pdfsee-release-") as directory:
        staged = Path(directory)
        checksums = prepare_assets(args.artifacts, staged, version)
        (staged / "notes.md").write_text(notes[1].strip() + "\n", encoding="utf-8")
        publish(args.repo, args.tag, staged, checksums)


if __name__ == "__main__":
    try:
        main()
    except (OSError, ValueError, subprocess.CalledProcessError) as error:
        raise SystemExit(f"Release failed: {error}")
