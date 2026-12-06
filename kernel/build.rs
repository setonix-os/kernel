// SPDX-License-Identifier: GPL-3.0-or-later

//! Build script: hands the linker the architecture's memory layout.
//!
//! The link script cannot be named in `.cargo/config.toml`, because a relative
//! path there resolves against the directory cargo was invoked from rather than
//! against this crate. Doing it here makes the path absolute and correct however
//! the build was started.

fn main() -> Result<(), Box<dyn std::error::Error>> {
    const LINKER_SCRIPT: &str = "link/aarch64.ld";

    println!("cargo::rerun-if-changed=build.rs");

    // The x86_64 placeholder uses the default layout until its boot path lands.
    if std::env::var("CARGO_CFG_TARGET_ARCH")? != "aarch64" {
        return Ok(());
    }

    // Cargo starts build scripts in the package root and reads one directive per line.
    let path = std::env::current_dir()?.join(LINKER_SCRIPT);
    let script = path.to_str().ok_or("linker script path must be UTF-8")?;
    if script.contains(['\r', '\n']) {
        return Err("linker script path contains a line break".into());
    }
    println!("cargo::rustc-link-arg=-T{script}");
    println!("cargo::rerun-if-changed={LINKER_SCRIPT}");
    Ok(())
}
