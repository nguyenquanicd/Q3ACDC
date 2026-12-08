#!/bin/sh
# Install Q3ACDC from an unpacked release folder (Linux, macOS).
#   ./install.sh [--prefix <dir>] [--uninstall]
# Default prefix: ~/.local (binaries in <prefix>/bin, docs in
# <prefix>/share/q3acdc). Nothing outside the prefix is changed.
set -eu
here=$(cd "$(dirname "$0")" && pwd)
prefix="$HOME/.local"
uninstall=""
while [ $# -gt 0 ]; do
    case "$1" in
        --prefix) prefix="$2"; shift 2 ;;
        --uninstall) uninstall=1; shift ;;
        *) echo "usage: ./install.sh [--prefix <dir>] [--uninstall]" >&2; exit 2 ;;
    esac
done
share="$prefix/share/q3acdc"

if [ -n "$uninstall" ]; then
    rm -f "$prefix/bin/q3acdc" "$prefix/bin/q3acdc-check"
    rm -rf "$share"
    echo "removed Q3ACDC from $prefix"
    exit 0
fi

[ -x "$here/bin/q3acdc" ] || {
    echo "bin/q3acdc not found next to install.sh: run it from the unpacked release folder" >&2
    exit 1
}
mkdir -p "$prefix/bin" "$share/docs"
cp "$here/bin/q3acdc" "$here/bin/q3acdc-check" "$prefix/bin/"
cp "$here"/docs/* "$share/docs/"
cp "$here/README.txt" "$share/"
"$prefix/bin/q3acdc" version
echo "installed to $prefix"
case ":$PATH:" in
    *":$prefix/bin:"*) ;;
    *) echo "add $prefix/bin to your PATH to run q3acdc from anywhere" ;;
esac
