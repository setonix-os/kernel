// SPDX-License-Identifier: GPL-3.0-or-later

import { spawnSync } from "node:child_process";

// rust-analyzer runs this in the workspace root and reads Cargo JSON from stdout.
const shared = [
    "--package", "setonix-capability", "--package", "setonix-memory",
    "--package", "setonix-invocation", "--package", "setonix-supervision",
];
const checks = [["--package", "xtask", ...shared, "--all-targets"]];
for (const target of ["aarch64-unknown-none-softfloat", "x86_64-unknown-none"]) {
    checks.push([
        "--package", "setonix-kernel", ...shared,
        "--target", target,
    ]);
}

const clippy = ["clippy", "--locked", "--all-features", "--keep-going", "--message-format=json"];
for (const args of checks) {
    const result = spawnSync("cargo", [...clippy, ...args], { stdio: "inherit" });
    if (result.error) throw result.error;
    // Keep diagnostics from the other targets visible while one is broken.
    if (result.status !== 0) process.exitCode = 1;
}
