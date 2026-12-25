// SPDX-License-Identifier: GPL-3.0-or-later

//! Exercise xtask's CLI in its own process. Running this alongside the
//! reservation test in one harness could inherit its open executable
//! during a copy and cause a transient ETXTBSY on Linux.

#![forbid(unsafe_code)]

use std::{io, process::Command};

#[test]
fn cli_reports_usage_and_refuses_bad_requests_without_launching_guests() -> io::Result<()> {
    let run = |args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_xtask"))
            .env_remove("CARGO_MANIFEST_DIR")
            .args(args)
            .output()
    };
    for help in ["--help", "-h", "help"] {
        let output = run(&[help])?;
        assert!(output.status.success());
        assert!(String::from_utf8_lossy(&output.stdout).contains("cargo xtask <command>"));
    }
    for (args, reason) in [
        ([].as_slice(), "no command given"),
        (&["unknown"], "unknown command"),
        (&["help", "--arch"], "unexpected argument"),
        (&["boot-test"], "requires --expect"),
        (
            &["run-qemu", "--arch", "x86_64", "--el2"],
            "requires --arch aarch64",
        ),
        (&["build", "--arch"], "requires a value"),
    ] {
        let output = run(args)?;
        assert_eq!(output.status.code(), Some(1));
        let message = String::from_utf8_lossy(&output.stderr);
        assert!(message.contains(reason), "{args:?} produced {message:?}");
    }
    Ok(())
}
