#!/bin/sh
set -eu
cd "$(dirname "$0")/.."
cargo build --locked -p vibe-crypto --target wasm32-unknown-unknown --release
bindgen=target/wasm-bindgen-cli/bin/wasm-bindgen
if [ ! -x "$bindgen" ]; then
    bindgen=wasm-bindgen
fi
"$bindgen" --target web --out-dir web/src/wasm target/wasm32-unknown-unknown/release/vibe_crypto.wasm
