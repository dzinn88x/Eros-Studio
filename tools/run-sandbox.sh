#!/usr/bin/env bash
# Copyright (C) 2026 ItsAlphaNeon
# SPDX-License-Identifier: GPL-3.0-or-later
# This file is part of Eros Studio: https://github.com/dzinn88x/Eros-Studio (a fork of Lemon Studio)

# Eros Studio: builds the app and the plugin helper (eros-plugin-host), then starts the app. Third-party CLAP and
# VST 3 plugins run in helper processes by default (EROS_SANDBOX=0 turns it off; see docs/crash-guard-design.md).
# Linux and macOS.
#
#   tools/run-sandbox.sh [--debug] [--no-build] [--dry-run] [-- app arguments...]
#
#   --debug     build and run the debug profile (faster to build) instead of release
#   --no-build  start what is already built
#   --dry-run   build, then only print what would be started
set -euo pipefail

profile=release
build=1
dry=0
while [ $# -gt 0 ]; do
    case "$1" in
        --debug) profile=debug ;;
        --no-build) build=0 ;;
        --dry-run) dry=1 ;;
        -h|--help) sed -n '2,10p' "$0" | sed 's/^# \{0,1\}//'; exit 0 ;;
        --) shift; break ;;
        *) echo "unknown option: $1 (try --help)" >&2; exit 2 ;;
    esac
    shift
done

root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$root"

if [ "$build" = 1 ]; then
    flags=(-p erosstudio -p os-sandbox)
    [ "$profile" = release ] && flags+=(--release)
    cargo build "${flags[@]}"
fi

target="${CARGO_TARGET_DIR:-$root/target}"
app="$target/$profile/erosstudio"
helper="$target/$profile/eros-plugin-host"
for f in "$app" "$helper"; do
    [ -x "$f" ] || { echo "missing $f (run without --no-build)" >&2; exit 1; }
done

export EROS_SANDBOX=1
export EROS_PLUGIN_HOST="$helper"

echo "EROS_SANDBOX=1 EROS_PLUGIN_HOST=$helper $app $*"
echo "(while it runs: pgrep -a eros-plugin-host lists one helper per third-party CLAP plugin)"
[ "$dry" = 1 ] && exit 0
exec "$app" "$@"
