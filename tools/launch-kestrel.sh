#!/usr/bin/env bash
# Start Kestrel Range from the application launcher.
#   launch-kestrel.sh [--rebuild] [game options...]
# It always runs target/release/kestrel in this workspace, which cargo replaces on every successful build, so the
# launcher follows the latest build without being touched. With --rebuild (or when no build exists yet) it builds
# first. A build that fails leaves the previous binary in place, and that one is started.
set -u
ROOT="$(cd "$(dirname "$(readlink -f "$0")")/.." && pwd)"
BIN="$ROOT/target/release/kestrel"
LOG_DIR="/data/kestrel-scratch/launch"
mkdir -p "$LOG_DIR" 2>/dev/null || LOG_DIR="/tmp"
cd "$ROOT" || exit 1

rebuild=0
if [ "${1:-}" = "--rebuild" ]; then
    rebuild=1
    shift
fi
if [ ! -x "$BIN" ]; then
    rebuild=1
fi
if [ "$rebuild" = 1 ]; then
    command -v notify-send >/dev/null && notify-send "Kestrel Range" "Building the latest version..." || true
    if ! nice -n 10 cargo build --release -p kestrel 2>&1 | tee "$LOG_DIR/build.log"; then
        command -v notify-send >/dev/null && notify-send "Kestrel Range" "Build failed; starting the previous build. Log: $LOG_DIR/build.log" || true
    fi
fi
if [ ! -x "$BIN" ]; then
    command -v notify-send >/dev/null && notify-send "Kestrel Range" "No build to run. Log: $LOG_DIR/build.log" || true
    exit 1
fi
export KESTREL_ASSETS="$ROOT/assets"
exec "$BIN" "$@" >"$LOG_DIR/game.log" 2>&1
