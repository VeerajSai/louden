#!/bin/sh
# Release build of the plugin: target/release/liblouden.so. It picks AVX2 + FMA or the plain path at runtime.
set -eu
cd "$(dirname "$0")"
cargo build --release -p louden-ladspa
echo "built target/release/liblouden.so"
