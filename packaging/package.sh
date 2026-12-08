#!/usr/bin/env bash
# Build and package Q3ACDC into dist/ (brainstorm §0 "Đóng gói"):
#   Windows  q3acdc-<ver>-windows-<arch>.zip      static CRT
#   Linux    q3acdc-<ver>-linux-<arch>.tar.gz     (--target <arch>-unknown-linux-musl: static, "-musl")
#   macOS    q3acdc-<ver>-macos-universal.tar.gz  (--universal: arm64 + x86-64 via lipo)
# Each archive holds bin/, docs/, an install script and README.txt, and its
# SHA-256 goes into dist/SHA256SUMS.
#
# Signing: when Q3ACDC_SIGN_CMD is set, it is run with each binary as its last
# argument before archiving (signtool on Windows, codesign on macOS; see
# .github/workflows/release.yml). Without it the binaries are unsigned.
#
# usage: packaging/package.sh [--target <triple>] [--universal]
set -euo pipefail
cd "$(dirname "$0")/.."

target=""
universal=""
while [ $# -gt 0 ]; do
    case "$1" in
        --target) target="$2"; shift 2 ;;
        --universal) universal=1; shift ;;
        *) echo "usage: packaging/package.sh [--target <triple>] [--universal]" >&2; exit 2 ;;
    esac
done

version=$(sed -n '/^\[workspace.package\]/,/^\[/s/^version = "\(.*\)"/\1/p' Cargo.toml)
[ -n "$version" ] || { echo "no workspace version in Cargo.toml" >&2; exit 1; }

case "${target:-$(uname -s)}" in
    *windows* | MINGW* | MSYS* | CYGWIN*) os=windows ;;
    *apple* | Darwin) os=macos ;;
    *linux* | Linux) os=linux ;;
    *) echo "unknown platform: ${target:-$(uname -s)}" >&2; exit 1 ;;
esac
exe=""
[ "$os" = windows ] && exe=".exe"
if [ -n "$target" ]; then
    arch=${target%%-*}
else
    arch=$(uname -m)
fi
case "$arch" in
    amd64) arch=x86_64 ;;
    arm64) arch=aarch64 ;;
esac
platform="$os-$arch"
case "$target" in *musl*) platform="$platform-musl" ;; esac
[ -n "$universal" ] && platform="macos-universal"

# a target dir of its own: release flags here must not rebuild the dev tree
tdir=target/package
flags=""
[ "$os" = windows ] && flags="-C target-feature=+crt-static"

build() { # build [<triple>] -> prints the directory holding the binaries
    local t="${1:-}"
    RUSTFLAGS="$flags" cargo build --release --locked --target-dir "$tdir" \
        -p q3acdc-app -p q3acdc-check ${t:+--target "$t"} >&2
    echo "$tdir/${t:+$t/}release"
}

name="q3acdc-$version-$platform"
stage="dist/$name"
rm -rf "$stage"
mkdir -p "$stage/bin" "$stage/docs"

if [ -n "$universal" ]; then
    [ "$os" = macos ] || { echo "--universal is for macOS" >&2; exit 1; }
    a=$(build aarch64-apple-darwin)
    x=$(build x86_64-apple-darwin)
    for b in q3acdc q3acdc-check; do
        lipo -create -output "$stage/bin/$b" "$a/$b" "$x/$b"
    done
else
    d=$(build "$target")
    for b in q3acdc q3acdc-check; do
        cp "$d/$b$exe" "$stage/bin/"
    done
fi

# smoke test (skipped when cross-compiling to another architecture)
if [ -z "$target" ] || [ -n "$universal" ] || [ "${target%%-*}" = "$(uname -m)" ]; then
    "$stage/bin/q3acdc$exe" version
fi

if [ -n "${Q3ACDC_SIGN_CMD:-}" ]; then
    for b in "$stage"/bin/*; do
        # shellcheck disable=SC2086  # the command carries its own arguments
        $Q3ACDC_SIGN_CMD "$b"
    done
fi

cp docs/Q3ACDC_SPEC_P0.md docs/P0_RESULTS.md docs/P1_P3_RESULTS.md "$stage/docs/"
cp packaging/README.txt "$stage/"
if [ "$os" = windows ]; then
    cp packaging/install.ps1 "$stage/"
else
    cp packaging/install.sh "$stage/"
    chmod +x "$stage/install.sh" "$stage"/bin/*
fi

cd dist
if [ "$os" = windows ]; then
    archive="$name.zip"
    rm -f "$archive"
    powershell -NoProfile -Command "Compress-Archive -Path '$name' -DestinationPath '$archive'"
else
    archive="$name.tar.gz"
    tar -czf "$archive" "$name"
fi
if command -v sha256sum >/dev/null; then
    sum=$(sha256sum "$archive")
else
    sum=$(shasum -a 256 "$archive")
fi
touch SHA256SUMS
grep -v " \*\?$archive\$" SHA256SUMS > SHA256SUMS.new || true
echo "$sum" >> SHA256SUMS.new
sort -k2 SHA256SUMS.new > SHA256SUMS
rm SHA256SUMS.new
echo "dist/$archive"
