#!/usr/bin/env bash
# Everything that CI checks. It builds first, then runs the checks side by side.
set -euo pipefail

logs=$(mktemp -d)
bin=$(mktemp -d)
declare -A running

start() {
    local name=$1
    shift
    "$@" &>"$logs/$name" &
    running[$!]=$name
}

# Prints each check when it ends, and fails if one of them failed.
finish() {
    local failed=0 code pid name
    while ((${#running[@]})); do
        code=0
        wait -n -p pid || code=$?
        name=${running[$pid]}
        unset "running[$pid]"
        if ((code)); then
            failed=1
            cat "$logs/$name"
            echo "::error::$name failed after $SECONDS s"
        else
            echo "::group::$name passed after $SECONDS s"
            cat "$logs/$name"
            echo "::endgroup::"
        fi
    done
    return $failed
}

# What older dependencies and compilers left behind is never cleaned up otherwise.
mkdir -p "$CARGO_TARGET_DIR"
if (($(du -sm "$CARGO_TARGET_DIR" | cut -f1) > 6000)); then
    rm -rf "$CARGO_TARGET_DIR"
fi

cargo fmt --all --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --workspace --locked --no-run --message-format=json-render-diagnostics >"$logs/build"
mapfile -t tests < <(jq -r 'select(.profile.test and .executable)
    | [(.manifest_path | rtrimstr("/Cargo.toml")), .target.name, .executable] | @tsv' "$logs/build")
((${#tests[@]}))
cargo build --workspace --locked --example fake-daemon
# The window on its own, because the tests turn on the test support of gpui.
cargo build --locked -p bc-daemon -p bc-ui
mkdir "$bin/examples"
cp "$CARGO_TARGET_DIR"/debug/{battlecruiser,battlecruiserd} "$bin"
cp "$CARGO_TARGET_DIR/debug/examples/fake-daemon" "$bin/examples"
echo "built after $SECONDS s"

start perf-real cargo xtask perf --quick --bin-dir "$bin" --out perf-real.json
start perf-fake cargo xtask perf --quick --bin-dir "$bin" --out perf-fake.json --daemon fake
start doc cargo test --workspace --locked --doc
# cargo test would run them one after the other.
for test in "${tests[@]}"; do
    IFS=$'\t' read -r crate name program <<<"$test"
    start "${crate##*/}:$name" env -C "$crate" "$program"
done
finish
