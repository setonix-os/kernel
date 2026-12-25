// SPDX-License-Identifier: GPL-3.0-or-later

//! Exercise the real host binary against a reservation held by another process.

#![forbid(unsafe_code)]

use std::{
    env::consts::EXE_SUFFIX,
    fs::{self, File},
    io,
    path::{Path, PathBuf},
    process::{self, Command},
};

struct TestDirectory(PathBuf);

impl Drop for TestDirectory {
    fn drop(&mut self) {
        if let Err(error) = fs::remove_dir_all(&self.0) {
            eprintln!(
                "could not remove test directory {}: {error}",
                self.0.display()
            );
        }
    }
}

#[test]
fn image_reservation_blocks_only_the_matching_target_and_profile() -> io::Result<()> {
    // Cargo designates this directory for integration tests at compile time.
    // Only take ownership of a directory we have successfully created.
    let path = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("xtask-{}", process::id()));
    fs::create_dir(&path)?;
    let dir = TestDirectory(path);
    let profile = dir.0.join("debug");
    fs::create_dir(&profile)?;
    let xtask = profile.join(format!("xtask{EXE_SUFFIX}"));
    fs::copy(env!("CARGO_BIN_EXE_xtask"), &xtask)?;

    // Use the fixture's target directory so a real developer session cannot
    // interfere with this test, or have its kernel image replaced by the test.
    let build = |args: &[&str]| Command::new(&xtask).arg("build").args(args).output();
    let lock = File::create_new(
        dir.0
            .join(".xtask-aarch64-unknown-none-softfloat-debug.lock"),
    )?;
    lock.lock()?;
    let conflict = build(&["--arch", "arm64", "--features", "provoke-exception"])?;
    assert!(!conflict.status.success());
    assert!(String::from_utf8_lossy(&conflict.stderr).contains("in use by another xtask"));

    for args in [["--arch", "x86_64"].as_slice(), &["--release"]] {
        let other = build(args)?;
        assert!(
            other.status.success(),
            "{}",
            String::from_utf8_lossy(&other.stderr)
        );
    }
    drop(lock);
    let retry = build(&[])?;
    assert!(
        retry.status.success(),
        "{}",
        String::from_utf8_lossy(&retry.stderr)
    );
    Ok(())
}
