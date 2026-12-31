#!/usr/bin/env bash
# scripts/target.sh: Target resolution, toolchain provisioning, and emulation runner detection.
# Sourced by check.sh and install.sh.

set -euo pipefail

WORKSPACE_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
PINNED_TOOLCHAIN="$(sed -n 's/^[[:space:]]*channel[[:space:]]*=[[:space:]]*"\([^"]*\)".*/\1/p' "$WORKSPACE_ROOT/rust-toolchain.toml" 2>/dev/null || echo "")"

# ── Resource shaping ────────────────────────────────────────────────────────
# Cargo saturates every core by default, and rustc plus the linker are memory
# hungry enough that a full workspace build pushes a laptop into swap. The
# helpers below bound cargo and libtest parallelism and drop CPU priority so a
# verification gate leaves the machine usable:
#
#   DIFFUSE_JOBS=<n>   compile/test with exactly <n> jobs
#   DIFFUSE_JOBS=all   use every core (no headroom)
#   DIFFUSE_JOBS=auto  three quarters of the cores (default)
#   DIFFUSE_NICE=<n>   niceness level (default 10; empty disables the re-exec)
#   CARGO_BUILD_JOBS   when already set, the computed budget is skipped

# Re-execute the calling script once at low CPU priority.
reexec_low_priority() {
    if [ -n "${DIFFUSE_LOW_PRIORITY:-}" ]; then
        return 0
    fi
    if [ -z "${DIFFUSE_NICE-10}" ]; then
        return 0
    fi
    if ! command -v nice >/dev/null 2>&1; then
        return 0
    fi
    export DIFFUSE_LOW_PRIORITY=1
    exec nice -n "${DIFFUSE_NICE-10}" "$@"
}

# Bound build/test parallelism to three quarters of the cores, leaving the rest
# for interactive work. Exports CARGO_BUILD_JOBS and RUST_TEST_THREADS so every
# nested cargo invocation (including cargo install) inherits the budget.
shape_build_resources() {
    local cores jobs niceness
    cores=$(getconf _NPROCESSORS_ONLN 2>/dev/null || nproc 2>/dev/null || echo 1)
    if [ -z "${CARGO_BUILD_JOBS:-}" ]; then
        case "${DIFFUSE_JOBS:-auto}" in
            all)
                jobs=$cores
                ;;
            auto)
                # Three quarters of the cores, leaving a quarter for
                # interactive work.
                jobs=$((cores * 3 / 4))
                if [ "$jobs" -lt 1 ]; then
                    jobs=1
                fi
                ;;
            *)
                case "$DIFFUSE_JOBS" in
                    *[!0-9]* | "")
                        echo "Invalid DIFFUSE_JOBS='$DIFFUSE_JOBS' (expected a positive integer or 'all')" >&2
                        return 1
                        ;;
                esac
                jobs=$DIFFUSE_JOBS
                ;;
        esac
        export CARGO_BUILD_JOBS=$jobs
    fi
    # Test threads follow the same budget unless the caller set their own.
    if [ -z "${RUST_TEST_THREADS:-}" ]; then
        RUST_TEST_THREADS=$CARGO_BUILD_JOBS
        export RUST_TEST_THREADS
    fi
    # Report once per process tree: check.sh re-enters this via install.sh.
    if [ -z "${DIFFUSE_RESOURCES_REPORTED:-}" ]; then
        export DIFFUSE_RESOURCES_REPORTED=1
        niceness=$(ps -o ni= -p $$ 2>/dev/null | tr -d '[:space:]')
        echo "Build resources: $CARGO_BUILD_JOBS build job(s), $RUST_TEST_THREADS test thread(s), niceness ${niceness:-?} (DIFFUSE_JOBS=<n|all> to override)"
    fi
}

# Supported target triples from rust-toolchain.toml
SUPPORTED_TARGETS=(
    "x86_64-unknown-linux-gnu"
    "x86_64-unknown-linux-musl"
    "aarch64-unknown-linux-gnu"
    "aarch64-unknown-linux-musl"
    "x86_64-apple-darwin"
    "aarch64-apple-darwin"
    "x86_64-pc-windows-msvc"
    "x86_64-pc-windows-gnu"
    "aarch64-pc-windows-msvc"
    "aarch64-linux-android"
)

# Release matrix targets built and verified in .github/workflows/dist.yml
CI_RELEASE_TARGETS=(
    "x86_64-unknown-linux-gnu"
    "x86_64-unknown-linux-musl"
    "aarch64-unknown-linux-gnu"
    "aarch64-unknown-linux-musl"
    "x86_64-apple-darwin"
    "aarch64-apple-darwin"
    "x86_64-pc-windows-msvc"
)

# Detect host target triple
detect_host_target() {
    local host=""
    if command -v rustc >/dev/null 2>&1; then
        host=$(rustc -vV 2>/dev/null | sed -n 's/^host: //p')
    fi
    if [ -n "$host" ]; then
        echo "$host"
        return 0
    fi
    local os arch
    os=$(uname -s | tr '[:upper:]' '[:lower:]')
    arch=$(uname -m)
    case "$os" in
        linux*)
            case "$arch" in
                x86_64|amd64) echo "x86_64-unknown-linux-gnu" ;;
                aarch64|arm64) echo "aarch64-unknown-linux-gnu" ;;
                *) echo "${arch}-unknown-linux-gnu" ;;
            esac
            ;;
        darwin*)
            case "$arch" in
                arm64|aarch64) echo "aarch64-apple-darwin" ;;
                *) echo "x86_64-apple-darwin" ;;
            esac
            ;;
        msys*|mingw*|cygwin*|windows*)
            case "$arch" in
                aarch64|arm64) echo "aarch64-pc-windows-msvc" ;;
                *) echo "x86_64-pc-windows-msvc" ;;
            esac
            ;;
        *)
            echo "x86_64-unknown-linux-gnu"
            ;;
    esac
}

# Check whether a target is installed in rustup for a specific toolchain
is_target_installed() {
    local target="$1"
    local toolchain="${2:-}"
    local tc_arg=()
    if [ -n "$toolchain" ]; then
        tc_arg=(--toolchain "$toolchain")
    fi
    if command -v rustup >/dev/null 2>&1; then
        rustup target list "${tc_arg[@]}" --installed 2>/dev/null | grep -Fxq "$target"
        return $?
    fi
    return 1
}

# Resolve the best target for the host platform vs available targets.
# On Linux, prefers musl for portable static binaries (install/release use).
detect_best_target() {
    local host="$1"
    case "$host" in
        x86_64-unknown-linux-*)
            # On Linux x86_64, musl produces a zero-dependency static PIE binary
            if is_target_installed "x86_64-unknown-linux-musl" "$PINNED_TOOLCHAIN"; then
                echo "x86_64-unknown-linux-musl"
            else
                echo "x86_64-unknown-linux-gnu"
            fi
            ;;
        aarch64-unknown-linux-*)
            if is_target_installed "aarch64-unknown-linux-musl" "$PINNED_TOOLCHAIN"; then
                echo "aarch64-unknown-linux-musl"
            else
                echo "aarch64-unknown-linux-gnu"
            fi
            ;;
        aarch64-apple-darwin)
            echo "aarch64-apple-darwin"
            ;;
        x86_64-apple-darwin)
            echo "x86_64-apple-darwin"
            ;;
        *windows*|*mingw*|*msys*)
            case "$host" in
                aarch64*) echo "aarch64-pc-windows-msvc" ;;
                *)
                    if is_target_installed "x86_64-pc-windows-msvc" "$PINNED_TOOLCHAIN"; then
                        echo "x86_64-pc-windows-msvc"
                    elif is_target_installed "x86_64-pc-windows-gnu" "$PINNED_TOOLCHAIN"; then
                        echo "x86_64-pc-windows-gnu"
                    else
                        echo "x86_64-pc-windows-msvc"
                    fi
                    ;;
            esac
            ;;
        *)
            echo "$host"
            ;;
    esac
}

# Resolve the native target for the host platform — always the exact host
# triple, never a cross-compiled variant. Use this for test/verify steps
# where sharing the artifact cache with the host toolchain is paramount.
detect_native_target() {
    local host="$1"
    # Strip any non-native libc variant and return the canonical host triple.
    case "$host" in
        x86_64-unknown-linux-*)  echo "x86_64-unknown-linux-gnu" ;;
        aarch64-unknown-linux-*) echo "aarch64-unknown-linux-gnu" ;;
        *)                        echo "$host" ;;
    esac
}

# Ensure toolchain and target are installed via rustup before executing operations.
# An empty target skips the triple provisioning (cargo default target).
ensure_toolchain_and_target() {
    local target="$1"

    if ! command -v rustup >/dev/null 2>&1; then
        return 0
    fi

    # 1. Pinned toolchain from rust-toolchain.toml
    if [ -n "$PINNED_TOOLCHAIN" ]; then
        if ! rustup toolchain list 2>/dev/null | grep -Fq "$PINNED_TOOLCHAIN"; then
            echo "Installing pinned toolchain $PINNED_TOOLCHAIN..."
            rustup toolchain install "$PINNED_TOOLCHAIN" --profile minimal
        fi
        if [ -n "$target" ] && ! is_target_installed "$target" "$PINNED_TOOLCHAIN"; then
            echo "Installing target $target for toolchain $PINNED_TOOLCHAIN..."
            rustup target add --toolchain "$PINNED_TOOLCHAIN" "$target"
        fi
    fi

    # Prefer musl-gcc for C dependencies (e.g. mimalloc) when building native
    # x86_64 musl static binaries, unless the caller pinned a compiler.
    if [ "$target" = "x86_64-unknown-linux-musl" ] \
        && [ -z "${CC_x86_64_unknown_linux_musl:-}" ] \
        && command -v musl-gcc >/dev/null 2>&1; then
        export CC_x86_64_unknown_linux_musl=musl-gcc
    fi
}

# Check if Apple Silicon host has Rosetta 2 available for running x86_64-apple-darwin
has_rosetta2() {
    command -v arch >/dev/null 2>&1 && arch -x86_64 /usr/bin/true >/dev/null 2>&1
}

# Check if target runs natively on host without an external emulator
target_runs_natively() {
    local target="$1"
    local host="$2"
    if [ "$target" = "$host" ]; then
        return 0
    fi
    case "$host" in
        x86_64-unknown-linux-gnu)
            case "$target" in
                x86_64-unknown-linux-musl) return 0 ;;
            esac
            ;;
        x86_64-unknown-linux-musl)
            case "$target" in
                x86_64-unknown-linux-gnu)
                    [ -x /lib64/ld-linux-x86-64.so.2 ] && return 0
                    ;;
            esac
            ;;
        aarch64-unknown-linux-gnu)
            case "$target" in
                aarch64-unknown-linux-musl) return 0 ;;
            esac
            ;;
        aarch64-unknown-linux-musl)
            case "$target" in
                aarch64-unknown-linux-gnu)
                    [ -x /lib/ld-linux-aarch64.so.1 ] && return 0
                    ;;
            esac
            ;;
        aarch64-apple-darwin)
            case "$target" in
                x86_64-apple-darwin)
                    has_rosetta2 && return 0
                    ;;
            esac
            ;;
    esac
    return 1
}

# Check whether Linux kernel binfmt_misc has an enabled handler for a foreign
# ELF architecture so both test binaries and nested child binaries (e.g.
# CARGO_BIN_EXE_diffuse in cli/golden integration tests) execute transparently.
has_binfmt_misc_for_target() {
    local target="$1"
    [ -d /proc/sys/fs/binfmt_misc ] || return 1

    local magic_needle=""
    case "$target" in
        aarch64-unknown-linux-*) magic_needle="0200b7" ;;
        x86_64-unknown-linux-*)  magic_needle="02003e" ;;
        arm-unknown-linux-*|armv7-unknown-linux-*) magic_needle="020028" ;;
        *) return 1 ;;
    esac

    local entry base
    for entry in /proc/sys/fs/binfmt_misc/*; do
        [ -f "$entry" ] || continue
        base="$(basename "$entry")"
        case "$base" in
            register|status) continue ;;
        esac
        if grep -qx "enabled" "$entry" 2>/dev/null \
            && grep -q "^magic .*${magic_needle}" "$entry" 2>/dev/null; then
            return 0
        fi
    done
    return 1
}

# Check whether a cross-GCC driver exists for the target triple and echo its
# executable name.
detect_cross_gcc() {
    local target="$1"
    local candidates=()
    case "$target" in
        x86_64-unknown-linux-musl)
            candidates=(x86_64-linux-musl-gcc musl-gcc)
            ;;
        aarch64-unknown-linux-musl)
            candidates=(aarch64-linux-musl-gcc)
            ;;
        aarch64-unknown-linux-gnu)
            candidates=(aarch64-linux-gnu-gcc)
            ;;
        x86_64-unknown-linux-gnu)
            candidates=(x86_64-linux-gnu-gcc)
            ;;
        x86_64-pc-windows-gnu)
            candidates=(x86_64-w64-mingw32-gcc)
            ;;
        *)
            return 1
            ;;
    esac

    local cc
    for cc in "${candidates[@]}"; do
        if command -v "$cc" >/dev/null 2>&1; then
            echo "$cc"
            return 0
        fi
    done
    return 1
}

# Check whether cargo-xwin and its required LLVM cross-compilation tools are
# installed (clang-cl or clang, lld-link, llvm-lib).
has_cargo_xwin_toolchain() {
    command -v cargo-xwin >/dev/null 2>&1 || return 1
    command -v lld-link >/dev/null 2>&1 || return 1
    command -v llvm-lib >/dev/null 2>&1 || return 1
    if command -v clang-cl >/dev/null 2>&1 || command -v clang >/dev/null 2>&1; then
        return 0
    fi
    return 1
}

# Check whether cargo-zigbuild and zig are installed.
has_cargo_zigbuild_toolchain() {
    command -v cargo-zigbuild >/dev/null 2>&1 && command -v zig >/dev/null 2>&1
}

# Detect the highest-capability build driver for target on host.
# Echoes one of:
#   cargo           - native cargo / Xcode / MSVC / same-arch musl-gcc
#   cargo-xwin      - MSVC cross-build on non-Windows via cargo-xwin + LLVM
#   cargo-zigbuild  - Zig-backed cross-build via cargo-zigbuild + zig
#   cargo-cross-gcc - cargo with explicit CC_<triple> and CARGO_TARGET_<TRIPLE>_LINKER
#   none            - no full C/linker cross-toolchain detected (check-only)
detect_target_builder() {
    local target="$1"
    local host="$2"
    local lower_target cc_var
    lower_target="$(echo "$target" | tr '-' '_')"
    cc_var="CC_${lower_target}"

    if [ "$target" = "$host" ]; then
        echo "cargo"
        return 0
    fi

    # Same-OS native or same-arch libc builds
    case "$host:$target" in
        x86_64-unknown-linux-*:x86_64-unknown-linux-musl|\
        aarch64-unknown-linux-*:aarch64-unknown-linux-musl)
            if [ -n "${!cc_var:-}" ] || command -v musl-gcc >/dev/null 2>&1; then
                echo "cargo"
                return 0
            elif has_cargo_zigbuild_toolchain; then
                echo "cargo-zigbuild"
                return 0
            fi
            ;;
        x86_64-unknown-linux-gnu:x86_64-unknown-linux-gnu|\
        aarch64-unknown-linux-gnu:aarch64-unknown-linux-gnu)
            echo "cargo"
            return 0
            ;;
        *-apple-darwin:*-apple-darwin)
            # Xcode / Apple clang supports universal x86_64 <-> aarch64 builds.
            echo "cargo"
            return 0
            ;;
    esac

    # Foreign-OS / foreign-arch cross toolchains
    case "$target" in
        *-pc-windows-msvc)
            if has_cargo_xwin_toolchain; then
                echo "cargo-xwin"
                return 0
            fi
            ;;
        *-unknown-linux-*)
            if has_cargo_zigbuild_toolchain; then
                echo "cargo-zigbuild"
                return 0
            elif detect_cross_gcc "$target" >/dev/null 2>&1; then
                echo "cargo-cross-gcc"
                return 0
            fi
            ;;
        *-pc-windows-gnu)
            if has_cargo_zigbuild_toolchain; then
                echo "cargo-zigbuild"
                return 0
            elif detect_cross_gcc "$target" >/dev/null 2>&1; then
                echo "cargo-cross-gcc"
                return 0
            fi
            ;;
        *-apple-darwin)
            if [ -n "${SDKROOT:-}" ] && [ -d "${SDKROOT}" ] && has_cargo_zigbuild_toolchain; then
                echo "cargo-zigbuild"
                return 0
            fi
            ;;
    esac

    echo "none"
    return 1
}

# Resolve emulator / runner for target on host.
# Echoes the executable runner command (or empty string if native/binfmt).
# Returns 0 if the target can execute tests end-to-end (including nested child
# binaries), or 1 if test execution is not supported on this host.
resolve_target_runner() {
    local target="$1"
    local host="$2"

    if target_runs_natively "$target" "$host"; then
        echo ""
        return 0
    fi

    # Check if a CARGO_TARGET_<UPPER>_RUNNER is already explicitly set in env
    local upper_target env_runner_var
    upper_target="$(echo "$target" | tr '[:lower:]-' '[:upper:]_')"
    env_runner_var="CARGO_TARGET_${upper_target}_RUNNER"
    if [ -n "${!env_runner_var:-}" ]; then
        echo "${!env_runner_var}"
        return 0
    fi

    case "$target" in
        aarch64-unknown-linux-*|x86_64-unknown-linux-*|arm-unknown-linux-*|armv7-unknown-linux-*)
            # Foreign-arch Linux binaries spawn child binaries (CARGO_BIN_EXE_diffuse)
            # during cli/golden tests, which requires kernel binfmt_misc support.
            if has_binfmt_misc_for_target "$target"; then
                echo ""
                return 0
            fi
            ;;
        *windows*)
            # Wine handles nested CreateProcess calls for child .exe binaries internally.
            if command -v wine >/dev/null 2>&1 && WINEDEBUG=-all wine --version >/dev/null 2>&1; then
                echo "wine"
                return 0
            elif command -v wine64 >/dev/null 2>&1 && WINEDEBUG=-all wine64 --version >/dev/null 2>&1; then
                echo "wine64"
                return 0
            fi
            ;;
    esac

    return 1
}

# Check whether a foreign Linux glibc target has a usable dynamic linker /
# sysroot available for qemu user-mode execution. Echoes an alternate sysroot
# prefix (suitable for QEMU_LD_PREFIX) when the loader lives outside `/`.
# Returns 0 if the target is not a glibc target or a loader is found, else 1.
detect_foreign_gnu_sysroot() {
    local target="$1"
    local loader=""
    local alt_prefix=""

    case "$target" in
        aarch64-unknown-linux-gnu)
            loader="lib/ld-linux-aarch64.so.1"
            alt_prefix="/usr/aarch64-linux-gnu"
            ;;
        x86_64-unknown-linux-gnu)
            loader="lib64/ld-linux-x86-64.so.2"
            alt_prefix="/usr/x86_64-linux-gnu"
            ;;
        *)
            return 0
            ;;
    esac

    if [ -e "/$loader" ]; then
        return 0
    fi
    if [ -n "${QEMU_LD_PREFIX:-}" ] && [ -e "${QEMU_LD_PREFIX%/}/$loader" ]; then
        return 0
    fi
    if [ -e "$alt_prefix/sys-root/$loader" ]; then
        echo "$alt_prefix/sys-root"
        return 0
    fi
    if [ -e "$alt_prefix/$loader" ]; then
        echo "$alt_prefix"
        return 0
    fi
    return 1
}

# Resolve the highest achievable verification plan for target on host.
# Prints 4 tab-separated fields:
#   tier    : test | build | check
#   builder : cargo | cargo-xwin | cargo-zigbuild | cargo-cross-gcc | none
#   runner  : native | binfmt | wine | wine64 | custom | none
#   detail  : concise human-readable summary of detected tools or missing pieces
resolve_target_plan() {
    local target="$1"
    local host="$2"

    local builder="none"
    builder="$(detect_target_builder "$target" "$host" || true)"

    if [ "$builder" = "none" ]; then
        local hint=""
        case "$target" in
            *-apple-darwin)
                hint="cargo check --tests; no macOS SDK/runner on host"
                ;;
            *-pc-windows-msvc)
                hint="cargo check --tests; install cargo-xwin + lld + llvm + clang-cl for build/test"
                ;;
            *-unknown-linux-*)
                hint="cargo check --tests; install cargo-zigbuild + zig (or musl-gcc) for build/test"
                ;;
            *)
                hint="cargo check --tests; no cross-linker toolchain detected"
                ;;
        esac
        printf 'check\tnone\tnone\t%s\n' "$hint"
        return 0
    fi

    local builder_label="$builder"
    if [ "$builder" = "cargo" ]; then
        case "$target" in
            *-unknown-linux-musl)
                if command -v musl-gcc >/dev/null 2>&1; then
                    builder_label="cargo + musl-gcc"
                fi
                ;;
        esac
    elif [ "$builder" = "cargo-cross-gcc" ]; then
        local cc=""
        cc="$(detect_cross_gcc "$target" || true)"
        [ -n "$cc" ] && builder_label="cargo + $cc"
    fi

    local upper_target env_runner_var
    upper_target="$(echo "$target" | tr '[:lower:]-' '[:upper:]_')"
    env_runner_var="CARGO_TARGET_${upper_target}_RUNNER"

    if target_runs_natively "$target" "$host"; then
        local native_note="native"
        if [ "$host" = "aarch64-apple-darwin" ] && [ "$target" = "x86_64-apple-darwin" ]; then
            native_note="Rosetta 2"
        fi
        printf 'test\t%s\tnative\t%s, %s\n' "$builder" "$builder_label" "$native_note"
        return 0
    fi

    if [ -n "${!env_runner_var:-}" ]; then
        printf 'test\t%s\tcustom\t%s + %s\n' "$builder" "$builder_label" "${!env_runner_var}"
        return 0
    fi

    case "$target" in
        aarch64-unknown-linux-*|x86_64-unknown-linux-*|arm-unknown-linux-*|armv7-unknown-linux-*)
            if has_binfmt_misc_for_target "$target"; then
                if [[ "$target" == *-unknown-linux-gnu ]] && ! detect_foreign_gnu_sysroot "$target" >/dev/null; then
                    printf 'build\t%s\tnone\t%s; binfmt_misc/qemu present, missing foreign glibc sysroot\n' "$builder" "$builder_label"
                    return 0
                fi
                printf 'test\t%s\tbinfmt\t%s + binfmt_misc/qemu\n' "$builder" "$builder_label"
                return 0
            fi
            # Check if qemu user-mode binary exists without binfmt_misc
            local qemu_hint="no emulator"
            case "$target" in
                aarch64-unknown-linux-*)
                    if command -v qemu-aarch64 >/dev/null 2>&1 || command -v qemu-aarch64-static >/dev/null 2>&1; then
                        qemu_hint="qemu present, register binfmt_misc for nested test exec"
                    else
                        qemu_hint="install qemu-aarch64-static + binfmt_misc for test exec"
                    fi
                    ;;
                x86_64-unknown-linux-*)
                    if command -v qemu-x86_64 >/dev/null 2>&1 || command -v qemu-x86_64-static >/dev/null 2>&1; then
                        qemu_hint="qemu present, register binfmt_misc for nested test exec"
                    else
                        qemu_hint="install qemu-x86_64-static + binfmt_misc for test exec"
                    fi
                    ;;
            esac
            printf 'build\t%s\tnone\t%s; %s\n' "$builder" "$builder_label" "$qemu_hint"
            return 0
            ;;
        *windows*)
            if command -v wine >/dev/null 2>&1 && WINEDEBUG=-all wine --version >/dev/null 2>&1; then
                printf 'test\t%s\twine\t%s + wine\n' "$builder" "$builder_label"
                return 0
            elif command -v wine64 >/dev/null 2>&1 && WINEDEBUG=-all wine64 --version >/dev/null 2>&1; then
                printf 'test\t%s\twine64\t%s + wine64\n' "$builder" "$builder_label"
                return 0
            fi
            printf 'build\t%s\tnone\t%s; install wine for test exec\n' "$builder" "$builder_label"
            return 0
            ;;
        *-apple-darwin)
            if [ "$host" = "aarch64-apple-darwin" ] && [ "$target" = "x86_64-apple-darwin" ]; then
                printf 'build\t%s\tnone\t%s; install Rosetta 2 for test exec\n' "$builder" "$builder_label"
            else
                printf 'build\t%s\tnone\t%s; no %s runner on host\n' "$builder" "$builder_label" "$target"
            fi
            return 0
            ;;
    esac

    printf 'build\t%s\tnone\t%s; no runner on host\n' "$builder" "$builder_label"
}

# Execute a cargo test / build / check action for a specific target using the
# resolved builder and runner inside an isolated subshell so target-specific
# environment variables never leak across targets.
#
# Usage: run_target_verification <target> <tier> <builder> <runner>
run_target_verification() {
    local target="$1"
    local tier="$2"
    local builder="$3"
    local runner="$4"

    (
        export CARGO_INCREMENTAL="${CARGO_INCREMENTAL:-0}"

        local upper_target lower_target
        upper_target="$(echo "$target" | tr '[:lower:]-' '[:upper:]_')"
        lower_target="$(echo "$target" | tr '-' '_')"

        # Configure C compiler / linker for cargo / cargo-cross-gcc / cargo-xwin
        case "$builder" in
            cargo)
                if [ "$target" = "x86_64-unknown-linux-musl" ] \
                    && [ -z "${CC_x86_64_unknown_linux_musl:-}" ] \
                    && command -v musl-gcc >/dev/null 2>&1; then
                    export CC_x86_64_unknown_linux_musl=musl-gcc
                elif [ "$target" = "aarch64-unknown-linux-musl" ] \
                    && [ -z "${CC_aarch64_unknown_linux_musl:-}" ] \
                    && command -v musl-gcc >/dev/null 2>&1; then
                    export CC_aarch64_unknown_linux_musl=musl-gcc
                fi
                ;;
            cargo-cross-gcc)
                local cc
                cc="$(detect_cross_gcc "$target")"
                export "CC_${lower_target}=$cc"
                export "CARGO_TARGET_${upper_target}_LINKER=$cc"
                ;;
            cargo-xwin)
                if ! command -v clang-cl >/dev/null 2>&1 && command -v clang >/dev/null 2>&1; then
                    export XWIN_CROSS_COMPILER=clang
                fi
                ;;
        esac

        # Configure emulator runner and emulation timing scale
        case "$runner" in
            native|none)
                ;;
            binfmt)
                if [ -z "${QEMU_LD_PREFIX:-}" ]; then
                    local sysroot=""
                    sysroot="$(detect_foreign_gnu_sysroot "$target" || true)"
                    if [ -n "$sysroot" ]; then
                        export QEMU_LD_PREFIX="$sysroot"
                    fi
                fi
                export DIFFUSE_TEST_TIMEOUT_SCALE="${DIFFUSE_TEST_TIMEOUT_SCALE:-5}"
                ;;
            wine|wine64)
                export "CARGO_TARGET_${upper_target}_RUNNER=$runner"
                export WINEDEBUG="${WINEDEBUG:--all}"
                export DIFFUSE_TEST_TIMEOUT_SCALE="${DIFFUSE_TEST_TIMEOUT_SCALE:-5}"
                ;;
            custom)
                export DIFFUSE_TEST_TIMEOUT_SCALE="${DIFFUSE_TEST_TIMEOUT_SCALE:-5}"
                ;;
        esac

        local driver=()
        case "$builder" in
            cargo-xwin)     driver=(cargo xwin) ;;
            cargo-zigbuild) driver=(cargo-zigbuild) ;;
            *)              driver=(cargo) ;;
        esac

        # Enforce zero warnings on workspace crates across all verification tiers
        # (Cargo passes --cap-lints=allow to external dependencies automatically).
        case " ${RUSTFLAGS:-} " in
            *" -D warnings "*) ;;
            *) export RUSTFLAGS="${RUSTFLAGS:+${RUSTFLAGS} }-D warnings" ;;
        esac

        case "$tier" in
            test)
                local test_args=(test --workspace --target "$target" --quiet)
                if [ "${DIFFUSE_CHECK_NO_TEST:-false}" = true ]; then
                    test_args+=(--no-run)
                fi
                "${driver[@]}" "${test_args[@]}"
                ;;
            build)
                "${driver[@]}" test --no-run --workspace --all-targets --target "$target" --quiet
                ;;
            check)
                cargo check --workspace --tests --no-default-features --target "$target" --quiet
                ;;
            *)
                echo "Unknown verification tier: $tier" >&2
                return 1
                ;;
        esac
    )
}
