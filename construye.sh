#!/bin/sh
# Compila el motor (nativo y WebAssembly) y empaqueta el visor en un solo HTML.
set -e
cd "$(dirname "$0")"
W=engine/target/wasm32-unknown-unknown/release/colibri.wasm
(cd engine && cargo build --release)
(cd engine && RUSTFLAGS="-C target-feature=+simd128,+bulk-memory,+nontrapping-fptoint,+sign-ext,+mutable-globals -C link-arg=-zstack-size=4194304" \
  cargo build --release --lib --target wasm32-unknown-unknown)
if command -v wasm-opt >/dev/null; then
  wasm-opt -O3 --enable-simd --enable-bulk-memory --enable-nontrapping-float-to-int --enable-sign-ext --enable-mutable-globals "$W" -o "$W.opt" && W="$W.opt"
fi
mkdir -p dist
[ -f web/empaqueta.py ] && python3 web/empaqueta.py "$W" dist/colibri.html
ls -l dist
