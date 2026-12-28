#!/bin/sh
# `wasm-bindgen-test-runner`, under which a test that hangs fails. From the root of the workspace:
# CARGO_TARGET_WASM32_UNKNOWN_UNKNOWN_RUNNER=.github/scripts/wasm-test-runner.sh
guard=$(cd "$(dirname "$0")" && pwd)/fail-a-hung-test.cjs
NODE_OPTIONS="--require \"$guard\" $NODE_OPTIONS" exec wasm-bindgen-test-runner "$@"
