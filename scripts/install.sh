#!/usr/bin/env bash
set -euo pipefail

# scripts/install.sh: build and install the canonical diffuse binary
# into the local user environment (~/.cargo/bin/diffuse) using the
# toolchain pinned in rust-toolchain.toml (single source of truth).
#
#   ./scripts/install.sh            # release binary (default)
#   PROFILE=dev ./scripts/install.sh  # debug binary (used by check.sh)
#   TARGET=... ./scripts/install.sh   # override target triple (e.g. musl static)
#   INSTALL_HARVEST=1 ./scripts/install.sh  # also install harvest
#
# Without an explicit TARGET (or DIFFUSE_TARGET), no --target flag is
# passed to cargo, so the build shares the warm artifact cache with
# manual cargo runs instead of rebuilding into target/<triple>/.
#
# check.sh shells out to this script for the dev install so install logic
# lives in exactly one place.

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
. "$SCRIPT_DIR/target.sh"

# A standalone install builds at low priority with a bounded job budget, so it
# does not monopolize the machine (see target.sh).
reexec_low_priority "$0" "$@"
shape_build_resources

HOST_TARGET="$(detect_host_target)"
TARGET="${TARGET:-${DIFFUSE_TARGET:-}}"

echo "Target platform: ${TARGET:-$HOST_TARGET (cargo default)} (host: $HOST_TARGET)"

# Ensure required toolchain and target are installed before performing operations
ensure_toolchain_and_target "$TARGET" false

CARGO=(cargo)
if [ -n "$PINNED_TOOLCHAIN" ] && command -v rustup >/dev/null 2>&1; then
  CARGO=(cargo "+$PINNED_TOOLCHAIN")
fi

# harvest is opt-in: the default install ships only the diffuse CLI.
BIN_NAMES=(diffuse)
FEATURE_ARGS=()
if [ "${INSTALL_HARVEST:-}" = "1" ]; then
  BIN_NAMES+=(harvest)
  FEATURE_ARGS=(--features harvest)
fi

BINS=()
for b in "${BIN_NAMES[@]}"; do
  BINS+=(--bin "$b")
done

PROFILE="${PROFILE:-release}"
CARGO_BUILD_ARGS=(build --quiet --locked --offline -p diffuse "${FEATURE_ARGS[@]}" "${BINS[@]}")
if [ -n "$TARGET" ]; then
    CARGO_BUILD_ARGS+=(--target "$TARGET")
fi

PROFILE_DIR="release"
if [ "$PROFILE" = "dev" ]; then
  PROFILE_DIR="debug"
else
  CARGO_BUILD_ARGS+=(--release)
fi

# Build inside the workspace so dev installs reuse the warm target/ cache.
# When invoked from check.sh immediately after `cargo test --no-run --workspace
# --all-targets`, SKIP_BUILD=1 reuses the already-built `target/debug/diffuse`
# binary instead of re-resolving workspace features without dev-dependencies.
if [ "${SKIP_BUILD:-0}" != "1" ]; then
  (cd "$WORKSPACE_ROOT" && "${CARGO[@]}" "${CARGO_BUILD_ARGS[@]}" "$@")
fi

EFFECTIVE_TARGET="${TARGET:-$HOST_TARGET}"
BIN_EXT=""
case "$EFFECTIVE_TARGET" in
  *windows*) BIN_EXT=".exe" ;;
esac

TARGET_SUBDIR=""
if [ -n "$TARGET" ]; then
  TARGET_SUBDIR="$TARGET/"
fi

BIN_DIR="${CARGO_HOME:-$HOME/.cargo}/bin"
mkdir -p "$BIN_DIR"

for b in "${BIN_NAMES[@]}"; do
  src_bin="$WORKSPACE_ROOT/target/${TARGET_SUBDIR}${PROFILE_DIR}/${b}${BIN_EXT}"
  dst_bin="$BIN_DIR/${b}${BIN_EXT}"
  tmp_bin="$BIN_DIR/.${b}.tmp.$$"
  cp "$src_bin" "$tmp_bin"
  chmod +x "$tmp_bin"
  mv -f "$tmp_bin" "$dst_bin"
done

echo "diffuse binary installed to $BIN_DIR/diffuse${BIN_EXT} ($PROFILE, ${TARGET:-$HOST_TARGET (cargo default)})"

# Install the Pi extension (only if Pi is installed)
SKIP_BUILD="${SKIP_BUILD:-0}" PROFILE="$PROFILE" TARGET="$TARGET" "$WORKSPACE_ROOT/extension/pi/scripts/install.sh"
