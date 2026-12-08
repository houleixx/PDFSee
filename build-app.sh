#!/bin/sh
set -eu
cd "$(dirname "$0")"


profile=debug
format=zip
universal=false
while [ "$#" -gt 0 ]; do
    case "$1" in
        --release) profile=release ;;
        --dmg) profile=release; format=dmg ;;
        --universal) universal=true ;;
        *) break ;;
    esac
    shift
done

if [ "$(uname -s)" != Darwin ]; then
    printf '%s\n' 'Use scripts/package-desktop.py on Windows or Linux.' >&2
    exit 2
fi
if [ "$profile" = debug ]; then
    set -- --debug "$@"
fi
if "$universal"; then
    set -- --universal "$@"
fi
exec python3 scripts/package-desktop.py --format "$format" "$@"
