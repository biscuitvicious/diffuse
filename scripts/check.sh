#!/usr/bin/env bash

# Exit on error
set -e
set -o pipefail

# Option parsing below consumes "$@"; the low-priority re-exec must forward the
# original command line verbatim, so capture it first.
ORIGINAL_ARGS=("$@")

# Default modes
fmt_mode=apply
clippy_mode=apply
no_test=false
cross="check"
no_install=false
TARGET_EXPLICIT=false
if [ -n "${TARGET:-}" ] || [ -n "${DIFFUSE_TARGET:-}" ]; then
    TARGET_EXPLICIT=true
fi
TARGET="${TARGET:-${DIFFUSE_TARGET:-}}"

# Option parsing loop
while [[ $# -gt 0 ]]; do
    case "$1" in
        --no-fmt)
            fmt_mode="no"
            shift
            ;;
        --no-clippy)
            clippy_mode="no"
            shift
            ;;
        --no-test)
            no_test=true
            shift
            ;;
        --no-cross)
            cross=false
            shift
            ;;
        --cross | --cross=test)
            cross="test"
            shift
            ;;
        --cross=check)
            cross="check"
            shift
            ;;
        --cross=*)
            echo "Invalid value for --cross: '${1#*=}' (expected 'check' or 'test')" >&2
            exit 1
            ;;
        --no-install)
            no_install=true
            shift
            ;;
        --target)
            TARGET="$2"
            TARGET_EXPLICIT=true
            shift 2
            ;;
        --target=*)
            TARGET="${1#*=}"
            TARGET_EXPLICIT=true
            shift
            ;;
        --jobs)
            DIFFUSE_JOBS="$2"
            export DIFFUSE_JOBS
            shift 2
            ;;
        --jobs=*)
            DIFFUSE_JOBS="${1#*=}"
            export DIFFUSE_JOBS
            shift
            ;;
        *)
            echo "Unknown flag: $1" >&2
            exit 1
            ;;
    esac
done

# The cross-target verifier forwards this so `--no-test` builds cross test
# binaries with `cargo test --no-run` instead of running them.
export DIFFUSE_CHECK_NO_TEST="$no_test"

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
. "$SCRIPT_DIR/target.sh"

# Keep the machine responsive: low CPU priority plus a bounded job budget that
# every nested cargo invocation inherits (see target.sh).
reexec_low_priority "$0" "${ORIGINAL_ARGS[@]}"
shape_build_resources

HOST_TARGET="$(detect_host_target)"
# Only pass an explicit --target to cargo invocations when the user asked
# for one (--target flag or TARGET/DIFFUSE_TARGET env). Otherwise cargo
# uses its default target directory, sharing the warm artifact cache with
# manual cargo runs instead of rebuilding into target/<triple>/.
TARGET_ARGS=()
if [ "$TARGET_EXPLICIT" = true ] && [ -n "$TARGET" ]; then
    TARGET_ARGS=(--target "$TARGET")
fi

# Helper to measure duration in seconds
time_diff_sec() {
    local start="$1"
    local end="$2"
    awk "BEGIN {printf \"%.2f\", ($end - $start)/1000000000}"
}

total_start=$(date +%s%N)
echo "-----{ diffuse: CHECK, FIX & VERIFY }-----"
if [ -n "$TARGET" ]; then
    echo "Target platform: $TARGET (host: $HOST_TARGET)"
else
    echo "Target platform: $HOST_TARGET (cargo default; shared cache)"
fi

# Ensure required toolchain, components, and target are installed before performing operations
ensure_toolchain_and_target "$TARGET"

# 1. Format (apply directly in a single pass; unchanged files are left untouched)
if [ "$fmt_mode" != "no" ]; then
    echo
    echo "-----{ FORMAT: APPLY }-----"
    t_start=$(date +%s%N)
    cargo fmt --all
    t_end=$(date +%s%N)
    echo "-----{ FORMAT: ALL CLEAR ($(time_diff_sec "$t_start" "$t_end")s) }-----"
fi

# 2. Clippy checking / auto-fixing
# `cargo clippy --fix` can downgrade non-auto-fixable lints (e.g.
# `too_many_arguments`) to warnings and cache the resulting artifacts, causing
# a subsequent `-D warnings` check to replay the warning and still exit 0.
clippy_has_diagnostics() {
    printf '%s\n' "$1" | sed 's/\x1b\[[0-9;]*m//g' | grep -qE '^(warning|error)(\[|:)'
}

if [ "$clippy_mode" != "no" ]; then
    echo
    echo "-----{ CLIPPY: CHECK & FIX }-----"
    t_start=$(date +%s%N)
    CLIPPY_FEATURE_ARGS=()
    if [ "$TARGET_EXPLICIT" = true ] && [ -n "$TARGET" ] && [ "$TARGET" != "$HOST_TARGET" ]; then
        target_builder="$(detect_target_builder "$TARGET" "$HOST_TARGET" || true)"
        if [ "$target_builder" != "cargo" ]; then
            CLIPPY_FEATURE_ARGS=(--no-default-features)
        fi
    fi
    CLIPPY_CMD=(cargo clippy "${TARGET_ARGS[@]}" "${CLIPPY_FEATURE_ARGS[@]}" --quiet --no-deps --workspace --all-targets -- -D warnings)
    clippy_status=0
    clippy_out=$("${CLIPPY_CMD[@]}" 2>&1) || clippy_status=$?
    if [ "$clippy_status" -ne 0 ] || clippy_has_diagnostics "$clippy_out"; then
        echo "-----{ CLIPPY: WARNINGS DETECTED, APPLYING FIXES }-----"
        cargo clippy --fix --allow-dirty --allow-staged --no-deps --all-targets --workspace "${TARGET_ARGS[@]}" "${CLIPPY_FEATURE_ARGS[@]}" -- -D warnings 2>&1 | grep -vE '^[[:space:]]*(Checking|Compiling|Finished)[[:space:]]' || true
        echo "-----{ CLIPPY: RE-CHECKING AFTER FIX }-----"
        recheck_status=0
        recheck_out=$("${CLIPPY_CMD[@]}" 2>&1) || recheck_status=$?
        if [ -n "$recheck_out" ]; then
            printf '%s\n' "$recheck_out"
        fi
        if [ "$recheck_status" -ne 0 ] || clippy_has_diagnostics "$recheck_out"; then
            exit 1
        fi
    fi
    t_end=$(date +%s%N)
    echo "-----{ CLIPPY: ALL CLEAR ($(time_diff_sec "$t_start" "$t_end")s) }-----"
fi

# 3-5. Build workspace, compile tests, and run workspace tests for the primary target
if [ "$no_test" != true ]; then
    if [ "$TARGET_EXPLICIT" != true ] || [ -z "$TARGET" ]; then
        echo
        echo "-----{ BUILD: CARGO BUILD WORKSPACE }-----"
        t_start=$(date +%s%N)
        cargo build --workspace --quiet
        t_end=$(date +%s%N)
        echo "-----{ BUILD: ALL CLEAR ($(time_diff_sec "$t_start" "$t_end")s) }-----"

        echo
        echo "-----{ BUILD TESTS: CARGO TEST --NO-RUN }-----"
        t_start=$(date +%s%N)
        cargo test --workspace --no-run --all-targets --quiet
        t_end=$(date +%s%N)
        echo "-----{ BUILD TESTS: ALL CLEAR ($(time_diff_sec "$t_start" "$t_end")s) }-----"

        echo
        echo "-----{ TEST: CARGO TEST (WARM RUN) }-----"
        t_start=$(date +%s%N)
        cargo test --quiet --workspace
        t_end=$(date +%s%N)
        echo "-----{ TEST: ALL CLEAR ($(time_diff_sec "$t_start" "$t_end")s) }-----"
    else
        IFS=$'\t' read -r target_tier target_builder target_runner target_detail < <(resolve_target_plan "$TARGET" "$HOST_TARGET")
        echo
        echo "-----{ TARGET VERIFY ($TARGET): $target_tier ($target_detail) }-----"
        t_start=$(date +%s%N)
        run_target_verification "$TARGET" "$target_tier" "$target_builder" "$target_runner"
        t_end=$(date +%s%N)
        echo "-----{ TARGET VERIFY ($TARGET): ALL CLEAR ($target_tier, $(time_diff_sec "$t_start" "$t_end")s) }-----"
    fi
fi

# 6. Automatic Dev Install
if [ "$no_install" != true ]; then
    if [ "$TARGET_EXPLICIT" = true ] && [ -n "$TARGET" ] && ! target_runs_natively "$TARGET" "$HOST_TARGET"; then
        echo
        echo "-----{ INSTALL: SKIPPED (NON-NATIVE TARGET $TARGET) }-----"
    else
        echo
        echo "-----{ INSTALL: DEV BINARY }-----"
        t_start=$(date +%s%N)
        # When Step 3 ran `cargo build --workspace`, the dev `diffuse` binary in
        # target/debug/ is already freshly built; skip the redundant build unless
        # --no-test was passed or INSTALL_HARVEST=1 is set.
        install_skip_build=0
        if [ "$no_test" != true ] && [ "$TARGET_EXPLICIT" != true ] && [ "${INSTALL_HARVEST:-}" != "1" ]; then
            install_skip_build=1
        fi
        SKIP_BUILD="$install_skip_build" PROFILE=dev TARGET="$TARGET" "$SCRIPT_DIR/install.sh"
        t_end=$(date +%s%N)
        echo "-----{ INSTALL: ALL CLEAR ($(time_diff_sec "$t_start" "$t_end")s) }-----"
    fi
fi

# 7. Cross-target verification across all non-host CI release targets
#    Default: fast strict compile check (`--cross=check`: `cargo check --tests` with `-D warnings`; opt out with `--no-cross`).
#    With `--cross` / `--cross=test`: auto-detects available cross toolchains and runners on
#    the current host and executes the highest achievable tier per target:
#      test  -> full workspace tests (native, Rosetta 2, binfmt_misc/QEMU, or Wine)
#      build -> full workspace test binary compilation & linking (--no-run)
#      check -> strict compile check (RUSTFLAGS="-D warnings" cargo check --tests)
if [ "$cross" != false ] && [ "$TARGET_EXPLICIT" != true ]; then
    echo
    if [ "$cross" = "test" ]; then
        echo "-----{ CROSS-VERIFY: CI RELEASE TARGETS (FULL MATRIX AUTO-TIERED) }-----"
    else
        echo "-----{ CROSS-CHECK: CI RELEASE TARGETS (COMPILE-ONLY) }-----"
    fi
    t_start=$(date +%s%N)

    cross_targets=()
    cross_tiers=()
    cross_builders=()
    cross_runners=()
    cross_details=()

    if [ "$cross" = "test" ]; then
        echo "Cross-target plan (host: $HOST_TARGET):"
    fi
    for cross_target in "${CI_RELEASE_TARGETS[@]}"; do
        if [ "$cross_target" = "$HOST_TARGET" ]; then
            continue
        fi
        if [ "$cross" = "test" ]; then
            IFS=$'\t' read -r tier builder runner detail < <(resolve_target_plan "$cross_target" "$HOST_TARGET")
            printf '  %-28s %-6s (%s)\n' "$cross_target" "$tier" "$detail"
        else
            tier="check"
            builder="none"
            runner="none"
            detail="cargo check --tests"
        fi
        cross_targets+=("$cross_target")
        cross_tiers+=("$tier")
        cross_builders+=("$builder")
        cross_runners+=("$runner")
        cross_details+=("$detail")
    done

    tested_count=0
    built_count=0
    checked_count=0

    for i in "${!cross_targets[@]}"; do
        cross_target="${cross_targets[$i]}"
        tier="${cross_tiers[$i]}"
        builder="${cross_builders[$i]}"
        runner="${cross_runners[$i]}"
        detail="${cross_details[$i]}"

        ensure_toolchain_and_target "$cross_target"
        if [ "$cross" = "test" ]; then
            echo
            echo "[$cross_target] running $tier ($detail)..."
        fi
        step_start=$(date +%s%N)
        run_target_verification "$cross_target" "$tier" "$builder" "$runner"
        step_end=$(date +%s%N)
        echo "[$cross_target] $tier passed ($(time_diff_sec "$step_start" "$step_end")s)"

        case "$tier" in
            test)  tested_count=$((tested_count + 1)) ;;
            build) built_count=$((built_count + 1)) ;;
            check) checked_count=$((checked_count + 1)) ;;
        esac
    done

    t_end=$(date +%s%N)
    if [ "$cross" = "test" ]; then
        echo
        echo "-----{ CROSS-VERIFY: ALL CLEAR (${tested_count} tested, ${built_count} built-only, ${checked_count} checked, $(time_diff_sec "$t_start" "$t_end")s) }-----"
    else
        echo "-----{ CROSS-CHECK: ALL CLEAR (${checked_count} targets, $(time_diff_sec "$t_start" "$t_end")s) }-----"
    fi
fi

total_end=$(date +%s%N)
echo
echo "-----{ DONE: ALL CHECKS PASSED CLEANLY! ($(time_diff_sec "$total_start" "$total_end")s) }-----"
if [ "$cross" != "test" ] && [ "$TARGET_EXPLICIT" != true ]; then
    echo "Tip: run ./scripts/check.sh --cross (= --cross=test) for the full cross-platform test matrix (recommended before pushing to release or after cross-platform sensitive changes)."
fi
