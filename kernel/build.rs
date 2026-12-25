// SPDX-License-Identifier: GPL-3.0-or-later

//! Build script: hands the linker the architecture's memory layout.
//!
//! The link script cannot be named in `.cargo/config.toml`, because a relative
//! path there resolves against the directory cargo was invoked from rather than
//! against this crate. Doing it here makes the path absolute and correct however
//! the build was started.

#![forbid(unsafe_code)]

fn main() -> Result<(), Box<dyn std::error::Error>> {
    println!("cargo::rerun-if-changed=build.rs");

    let linker_script = match std::env::var("CARGO_CFG_TARGET_ARCH")?.as_str() {
        "aarch64" => "link/aarch64.ld",
        "x86_64" => {
            // The target defaults to PIE. The PVH loader uses fixed physical addresses.
            println!("cargo::rustc-link-arg=-no-pie");
            "link/x86_64.ld"
        }
        _ => return Ok(()),
    };

    // Cargo starts build scripts in the package root and reads one directive per line.
    let path = std::env::current_dir()?.join(linker_script);
    let script = path.to_str().ok_or("linker script path must be UTF-8")?;
    if script.contains(['\r', '\n']) {
        return Err("linker script path contains a line break".into());
    }
    println!("cargo::rustc-link-arg=-T{script}");
    println!("cargo::rerun-if-changed={linker_script}");
    Ok(())
}
