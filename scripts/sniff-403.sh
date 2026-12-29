#!/usr/bin/env bash
# sniff-403.sh — Linux wrapper for sniff-403.py
# Usage: ./sniff-403.sh [--decrypt] [--proxy URL] [--port PORT] <command>
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "$0")" && pwd)"
exec python3 "$SCRIPT_DIR/sniff-403.py" "$@"
