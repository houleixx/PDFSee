#!/bin/bash
# Run the packaged application on an isolated X11 display using the generated PDF.
set -euo pipefail
xvfb-run -a env -u WAYLAND_DISPLAY -u PDFSEE_PDFIUM_PATH LIBGL_ALWAYS_SOFTWARE=1 bash -c '
    set -euo pipefail
    "$1" "$2" &
    pid=$!
    trap "kill $pid 2>/dev/null || true" EXIT
    timeout 25 xdotool search --sync --onlyvisible --name "smoke[.]pdf"
' pdfsee-x11 "$1" "$2"
