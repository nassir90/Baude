#!/bin/sh
# Builds Baude for the Web into web/dist, which baude-server serves (--web): the WebAssembly (the web profile,
# then wasm-opt when it's installed), wasm-bindgen's JavaScript glue, the page, and the icons from schema/icons.
# Prints the shipped sizes, raw, gzip and brotli.
set -eu
here=$(cd "$(dirname "$0")" && pwd)
target=${CARGO_TARGET_DIR:-$here/../target}
out=$here/dist
cd "$here/.."
cargo build --locked -p baude-web --target wasm32-unknown-unknown --profile web
rm -rf "$out"
mkdir -p "$out/icons"
wasm-bindgen --target web --no-typescript --out-dir "$out" --out-name baude \
    "$target/wasm32-unknown-unknown/web/baude_web.wasm"
if command -v wasm-opt >/dev/null 2>&1; then
    # (the features Rust's wasm32-unknown-unknown target compiles for, which every current browser has)
    wasm-opt -Oz --enable-bulk-memory --enable-mutable-globals --enable-nontrapping-float-to-int \
        --enable-sign-ext --enable-reference-types --enable-multivalue \
        "$out/baude_bg.wasm" -o "$out/baude_bg.wasm"
fi
cp "$here/index.html" "$out/"
for set in adwaita baude lucide; do
    cp "$here/../../schema/icons/$set/"*.svg "$out/icons/"
done
for file in "$out/baude_bg.wasm" "$out/baude.js"; do
    raw=$(wc -c < "$file")
    gz=$(gzip -9 -c "$file" | wc -c)
    br=$( (command -v brotli >/dev/null 2>&1 && brotli -q 11 -c "$file" | wc -c) || echo "-")
    echo "$(basename "$file"): $raw bytes, gzip $gz, brotli $br" | tr -s ' '
done
