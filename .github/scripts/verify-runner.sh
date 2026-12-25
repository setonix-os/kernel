#!/usr/bin/env bash
# SPDX-License-Identifier: GPL-3.0-or-later
#
# Check what the Linux runner actually gave this container before Cargo,
# build scripts or test binaries see the checkout.
set -euo pipefail
mode=$1
shift
[[ $# -gt 0 && ( $mode == offline || $mode == audit ) ]] || exit 2

node .github/scripts/verify-runner.mjs "$mode"

echo "OK: $mode CI runner restrictions verified"
exec "$@"
