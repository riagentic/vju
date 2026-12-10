#!/bin/sh
# A Linux release that works: `ax build` packs the window alone, so this
# packs the reader utils beside it (the window finds them next to its own
# executable). Run from the project's root: `sh pack.sh`.
#
# Output: <out>/view-<version>-linux-<arch>.tar.gz with view, view-detect
# and every view-read-*, and the install scripts ax made.
set -eu
out=${1:-dist}
# Absolute, so the repack below (which runs inside a temp folder) still
# writes into the release folder the caller asked for.
mkdir -p "$out"
out=$(cd "$out" && pwd)
profile=release
target=${CARGO_TARGET_DIR:-$(cargo metadata --format-version 1 --no-deps | sed -n 's/.*"target_directory":"\([^"]*\)".*/\1/p')}

echo "pack: the app and every util ($profile)…"
cargo build -p view-app --profile "$profile"

echo "pack: ax's bundle into $out…"
mkdir -p "$out"
file=$(ax build view --out "$out" --json 2>/dev/null | sed -n 's/.*"file":"\([^"]*\.tar\.gz\)".*/\1/p' | tail -1)
if [ -z "$file" ]; then
    ax build view --out "$out"
    file=$(ls "$out"/view-*-linux-*.tar.gz | tail -1)
    file=$(basename "$file")
fi
[ -f "$out/$file" ] || { echo "pack: ax made no tar.gz (see its output above)"; exit 1; }

echo "pack: the utils into $file…"
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
tar -xzf "$out/$file" -C "$tmp"
root=$(find "$tmp" -mindepth 1 -maxdepth 1 -type d | head -1)
for b in "$target/$profile"/view-detect "$target/$profile"/view-read-*; do
    case "$b" in *.d) continue ;; esac
    [ -x "$b" ] && cp "$b" "$root/"
done
rm -f "$out/$file"
(cd "$tmp" && tar -czf "$out/$file" --owner=0 --group=0 --numeric-owner "$(basename "$root")")

echo "pack: $out/$file"
tar -tzf "$out/$file" | sed -n 's|^[^/]*/||p' | sort | tr '\n' ' '
echo
