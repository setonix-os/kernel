#!/usr/bin/env bash
# SPDX-License-Identifier: GPL-3.0-or-later
#
# Pull requests check the complete locked graph offline. The scheduled job
# adds a live RustSec scan so a newly published advisory can trigger a failure
# even when the lockfile has not changed.
set -euo pipefail

if [[ $# -gt 1 || ( $# -eq 1 && $1 != --audit ) ]]; then
    echo "usage: $0 [--audit]" >&2
    exit 2
fi

script_dir=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
cd "${script_dir}/../.."

node .github/scripts/check-workspace.mjs
cargo deny --workspace --all-features --frozen check -D warnings bans licenses sources

if [[ ${1-} == --audit ]]; then
    # cargo-audit fetches the latest advisory database by default.
    cargo audit --deny warnings
fi
