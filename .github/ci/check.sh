#!/usr/bin/env bash
# Everything that CI checks. The three builds run side by side, each in a directory of its own. Then
# the tests run side by side, and after them, with nothing beside them, the checks that measure time.
set -euo pipefail

logs=$(mktemp -d)
bin=$(mktemp -d)
# Beside the directory of the tests, so that they outlive the container too.
kept=${CARGO_TARGET_DIR%/*}
declare -A running
# Of each program. Some thirty of them run side by side, and with a thread for each core in every one, tests wait for
# the processor longer than they give each other.
export RUST_TEST_THREADS=4

start() {
    local name=$1
    shift
    {
        code=0
        "$@" &>"$logs/$name.log" || code=$?
        echo "$code $SECONDS" >"$logs/$name.end"
    } &
    running[$name]=$!
}

# Prints a check that ended, and says whether it passed.
report() {
    local name=$1 code seconds
    if ! read -r code seconds <"$logs/$name.end"; then
        echo "::error::$name did not end"
        return 1
    fi
    if ((code)); then
        cat "$logs/$name.log"
        echo "::error::$name failed after $seconds s"
        return 1
    fi
    echo "::group::$name passed after $seconds s"
    cat "$logs/$name.log"
    echo "::endgroup::"
}

# Waits for one of them. Nothing that comes after it makes sense if it failed.
need() {
    wait "${running[$1]}" || true
    unset "running[$1]"
    report "$1" || exit 1
}

# Waits for all that still run, prints them in the order in which they ended, and fails if one of them failed.
finish() {
    local failed=0 name
    wait
    while IFS=$'\t' read -r _ name; do
        report "$name" || failed=1
    done < <(for name in "${!running[@]}"; do
        printf '%s\t%s\n' "$(cut -d' ' -f2 "$logs/$name.end" 2>/dev/null || echo 0)" "$name"
    done | sort -n)
    running=()
    return $failed
}

lint() {
    CARGO_TARGET_DIR=$kept/lint cargo clippy --workspace --all-targets --locked -- -D warnings
}

# The window on its own, because the tests turn on the test support of gpui.
window() {
    CARGO_TARGET_DIR=$kept/window cargo build --locked -p bc-daemon -p bc-ui
}

programs() {
    cargo test --workspace --locked --no-run --message-format=json-render-diagnostics >"$logs/programs.json" \
        && cargo build --workspace --locked --example fake-daemon \
        && cargo build --locked -p xtask
}

echo "$(nproc) cores, load $(cut -d' ' -f1-3 /proc/loadavg)"

# What older dependencies and compilers left behind is never cleaned up otherwise.
for dir in "$CARGO_TARGET_DIR" "$kept/lint" "$kept/window"; do
    mkdir -p "$dir"
    if (($(du -sm "$dir" | cut -f1) > 6000)); then
        rm -rf "$dir"
    fi
done

cargo fmt --all --check
start lint lint
start window window
start programs programs

need programs
need window
need lint
echo "built after $SECONDS s"

mapfile -t tests < <(jq -r 'select(.profile.test and .executable)
    | [(.manifest_path | rtrimstr("/Cargo.toml")), .target.name, .executable] | @tsv' "$logs/programs.json")
((${#tests[@]}))
start doc cargo test --workspace --locked --doc
# cargo test would run the programs one after the other. And a program with many tests runs as several:
# in one process its tests wait for each other, most of all those that start other programs.
timed=()
for test in "${tests[@]}"; do
    IFS=$'\t' read -r crate name program <<<"$test"
    names=()
    while read -r one; do
        # A test in a module of this name has a limit in milliseconds.
        if [[ $one == budgets::* ]]; then
            timed+=("$crate"$'\t'"$program"$'\t'"$one")
        else
            names+=("$one")
        fi
    done < <("$program" --list --format terse | sed -n 's/: test$//p')
    if ((${#names[@]} == 0)); then
        start "${crate##*/}:$name" env -C "$crate" "$program" --skip budgets::
        continue
    fi
    parts=$(((${#names[@]} + 39) / 40))
    for ((part = 0; part < parts; part++)); do
        mine=()
        for ((i = part; i < ${#names[@]}; i += parts)); do
            mine+=("${names[i]}")
        done
        start "${crate##*/}:$name.$part" env -C "$crate" "$program" --exact "${mine[@]}"
    done
done
finish
echo "tested after $SECONDS s"

for test in "${timed[@]}"; do
    IFS=$'\t' read -r crate program one <<<"$test"
    start "${crate##*/}:$one" env -C "$crate" "$program" --exact "$one"
done
mkdir "$bin/examples"
cp "$kept"/window/debug/{battlecruiser,battlecruiserd} "$bin"
cp "$CARGO_TARGET_DIR/debug/examples/fake-daemon" "$bin/examples"
xtask=$CARGO_TARGET_DIR/debug/xtask
start perf-real "$xtask" perf --quick --bin-dir "$bin" --out perf-real.json
start perf-fake "$xtask" perf --quick --bin-dir "$bin" --out perf-fake.json --daemon fake
finish
