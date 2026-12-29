#!/bin/bash
# Run inside the Debian 10 container with /src read-only and /out and /smoke mounted.
set -euo pipefail

# Buster moved to the archive. APT still validates signatures on archived indexes.
printf '%s\n' \
    'deb http://archive.debian.org/debian/ buster main' \
    'deb http://archive.debian.org/debian-security/ buster/updates main' > /etc/apt/sources.list
apt-get -o Acquire::Check-Valid-Until=false update
DEBIAN_FRONTEND=noninteractive apt-get install -y --no-install-recommends \
    ca-certificates curl gcc libc6-dev make pkg-config binutils python3 \
    libgl1 libegl1 libx11-6 libx11-xcb1 libxfixes3 libxcursor1 libxi6 libxrandr2 \
    libxkbcommon0 libxkbcommon-x11-0 libwayland-client0 libwayland-cursor0 libwayland-egl1 \
    cups-client tesseract-ocr tesseract-ocr-eng tesseract-ocr-chi-sim fonts-dejavu-core fonts-noto-cjk

curl --fail --location --silent --show-error https://sh.rustup.rs > /tmp/pdfsee-rustup.sh
sh /tmp/pdfsee-rustup.sh -y --profile minimal --default-toolchain "$RUST_VERSION"
export PATH="$HOME/.cargo/bin:$PATH"
export CARGO_TARGET_DIR=/tmp/pdfsee-cargo-target
export PDFSEE_OCR_SMOKE=1

cd /src
python3 scripts/desktop-smoke.py /smoke
for format in deb tar.gz; do
    python3 scripts/package-desktop.py --format "$format" --output /out \
        --pdfium-archive /smoke/pdfium.tgz --smoke-pdf /smoke/smoke.pdf
done
unset PDFSEE_OCR_SMOKE

deb=(/out/*.deb)
test "${#deb[@]}" -eq 1
glibc=$(dpkg-deb -f "${deb[0]}" Depends | sed -nE 's/.*libc6 \(>= ([0-9.]+)\).*/\1/p')
test -n "$glibc"
dpkg --compare-versions "$glibc" le 2.28
dpkg-deb -x "${deb[0]}" /tmp/pdfsee-deb
PDFSEE_CHECK_BUNDLED_OCR=1 /tmp/pdfsee-deb/opt/pdfsee/pdfsee --check-runtime /smoke/smoke.pdf

chmod a+r /out/*
