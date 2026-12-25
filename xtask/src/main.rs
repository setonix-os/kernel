// SPDX-License-Identifier: GPL-3.0-or-later

//! Build, run and boot-test automation for the Setonix kernel.
//!
//! Invoked as `cargo xtask <command>`, via the alias in `.cargo/config.toml`.
//!
//! ```text
//! cargo xtask build     --arch aarch64 [--release]
//! cargo xtask run-qemu  --arch aarch64 [--release] [--debug]
//! cargo xtask boot-test --arch aarch64 [--release] --expect "Kaya!" [--timeout 30]
//! ```
//!
//! `boot-test` boots the kernel under QEMU and checks the serial output for each
//! expected string in order, under one deadline. CI uses the greeting to check
//! that the kernel reaches the UART and the fault report to check exception entry.

mod serial;

use std::{
    collections::HashSet,
    env,
    error::Error,
    fs::{File, TryLockError},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    time::Duration,
};

/// Shorthand for a fallible operation with a human-readable error.
type Result<T> = std::result::Result<T, Box<dyn Error>>;

/// A Tier-1 architecture.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Arch {
    /// The lead architecture in the bring-up order.
    Aarch64,
    /// The second Tier-1 architecture.
    X86_64,
}

impl Arch {
    /// Parses an architecture name as given on the command line.
    fn parse(name: &str) -> Result<Self> {
        match name {
            "aarch64" | "arm64" => Ok(Self::Aarch64),
            "x86_64" | "amd64" => Ok(Self::X86_64),
            other => Err(format!(
                "unknown architecture '{other}' (expected 'aarch64' or 'x86_64')"
            )
            .into()),
        }
    }

    /// The Rust target triple.
    ///
    /// Both are soft-float. `x86_64-unknown-none` already is; AArch64 needs the
    /// explicit `-softfloat` variant, because the plain one permits NEON and the
    /// kernel would then trap on `CPACR_EL1.FPEN` before reaching its console.
    /// See `rust-toolchain.toml` for the full reasoning.
    const fn triple(self) -> &'static str {
        match self {
            Self::Aarch64 => "aarch64-unknown-none-softfloat",
            Self::X86_64 => "x86_64-unknown-none",
        }
    }

    /// The QEMU system emulator binary.
    const fn qemu(self) -> &'static str {
        match self {
            Self::Aarch64 => "qemu-system-aarch64",
            Self::X86_64 => "qemu-system-x86_64",
        }
    }

    /// Machine arguments common to running and boot-testing.
    fn machine_args(self, el2: bool) -> Vec<&'static str> {
        match self {
            Self::Aarch64 => vec![
                "-machine",
                if el2 {
                    "virt,virtualization=on"
                } else {
                    "virt"
                },
                "-cpu",
                "cortex-a72",
                "-smp",
                "1",
                "-m",
                "512M",
            ],
            Self::X86_64 => vec!["-machine", "q35", "-smp", "1", "-m", "512M"],
        }
    }
}

fn main() {
    if let Err(error) = run() {
        eprintln!("xtask: {error}");
        std::process::exit(1);
    }
}

/// Parses the command line and dispatches.
fn run() -> Result<()> {
    let args: Vec<String> = env::args().skip(1).collect();
    let Some((command, flags)) = args.split_first() else {
        print_usage();
        return Err("no command given".into());
    };

    let options = || Options::parse(command, flags.iter().map(String::as_str));
    match command.as_str() {
        "build" => {
            let opts = options()?;
            let image = build(opts.arch, opts.release, opts.features)?;
            println!("xtask: {}", image.path.display());
            Ok(())
        }
        "run-qemu" => {
            let opts = options()?;
            run_qemu(opts.arch, opts.release, opts.debug, opts.features, opts.el2)
        }
        "boot-test" => {
            let opts = options()?;
            if opts.markers.is_empty() {
                return Err("boot-test requires --expect <string>".into());
            }
            boot_test(
                opts.arch,
                opts.release,
                &opts.markers,
                opts.timeout,
                opts.features,
                opts.el2,
            )
        }
        "help" | "--help" | "-h" => {
            if let Some(flag) = flags.first() {
                return Err(format!("unexpected argument '{flag}' for help").into());
            }
            print_usage();
            Ok(())
        }
        other => {
            print_usage();
            Err(format!("unknown command '{other}'").into())
        }
    }
}

/// Prints usage to stdout.
fn print_usage() {
    println!(
        "\
cargo xtask <command> [options]

Commands:
  build       Cross-compile the kernel
  run-qemu    Boot the kernel under QEMU, serial attached to this terminal
  boot-test   Boot under QEMU and require an expected string on the console
  help        Show this message

Options:
  --arch <aarch64|x86_64>   Target architecture (default: aarch64)
  --release                 Build with optimisations
  --features <list>         Kernel cargo features, comma-separated
                            (e.g. provoke-exception, for the exception self-test)
  --debug                   run-qemu only: halt at reset and await gdb on :1234
  --el2                     AArch64 QEMU only: start at EL2
  --expect <string>         boot-test only: require a marker (repeat to match several in order)
  --timeout <seconds>       boot-test only: deadline (default: 30)

The kernel build always passes --locked. Run xtask as `cargo xtask`, which
brings Cargo.lock up to date first; CI's `cargo --locked xtask` refuses instead."
    );
}

/// Options for one kernel build or QEMU invocation.
#[derive(Debug)]
struct Options<'a> {
    arch: Arch,
    release: bool,
    features: Option<&'a str>,
    debug: bool,
    el2: bool,
    markers: Vec<&'a str>,
    timeout: Duration,
}

impl<'a> Options<'a> {
    fn parse(command: &str, mut tokens: impl Iterator<Item = &'a str>) -> Result<Self> {
        let mut options = Self {
            arch: Arch::Aarch64,
            release: false,
            features: None,
            debug: false,
            el2: false,
            markers: Vec::new(),
            timeout: Duration::from_secs(30),
        };
        let mut seen = HashSet::new();
        while let Some(flag) = tokens.next() {
            if flag != "--expect" && !seen.insert(flag) {
                return Err(format!("duplicate argument '{flag}'").into());
            }
            let mut value = || {
                tokens
                    .next()
                    .filter(|v| !v.starts_with("--"))
                    .ok_or_else(|| format!("{flag} requires a value"))
            };
            match flag {
                "--arch" => options.arch = Arch::parse(value()?)?,
                "--release" => options.release = true,
                "--features" => options.features = Some(value()?),
                "--debug" if command == "run-qemu" => options.debug = true,
                "--el2" if matches!(command, "run-qemu" | "boot-test") => options.el2 = true,
                "--expect" if command == "boot-test" => {
                    let marker = value()?;
                    if marker.is_empty() {
                        return Err("--expect requires a non-empty string".into());
                    }
                    options.markers.push(marker);
                }
                "--timeout" if command == "boot-test" => {
                    options.timeout = Duration::from_secs(value()?.parse()?);
                }
                _ => return Err(format!("unexpected argument '{flag}' for {command}").into()),
            }
        }
        if options.el2 && options.arch != Arch::Aarch64 {
            return Err("--el2 requires --arch aarch64".into());
        }
        Ok(options)
    }
}

/// The workspace root, derived from this crate's location rather than the
/// current directory, so that `cargo xtask` behaves the same from anywhere.
///
/// The result is canonicalised and checked to hold the workspace manifest, so
/// a mangled `CARGO_MANIFEST_DIR` is reported here, at the source, rather than
/// surfacing as a confusing failure downstream. Trust model, for the avoidance
/// of doubt: cargo itself sets the variable, and xtask runs with the invoker's
/// own authority — there is no privilege boundary here for a hostile value to
/// cross. The checks are fail-closed hygiene, not a security control.
fn workspace_root() -> Result<PathBuf> {
    let manifest = env::var("CARGO_MANIFEST_DIR")?;
    let root = Path::new(&manifest)
        .parent()
        .ok_or("cannot locate workspace root from xtask manifest")?
        .canonicalize()
        .map_err(|error| format!("cannot canonicalise the workspace root: {error}"))?;
    if !root.join("Cargo.toml").is_file() {
        return Err(format!(
            "{} does not hold the workspace manifest — is CARGO_MANIFEST_DIR mangled?",
            root.display()
        )
        .into());
    }
    Ok(root)
}

/// Keeps the selected kernel and its debug symbols stable until QEMU exits.
struct KernelImage {
    path: PathBuf,
    _lock: File,
}

impl KernelImage {
    fn reserve(target_dir: &Path, arch: Arch, release: bool) -> Result<Self> {
        let profile = if release { "release" } else { "debug" };
        let path = target_dir
            .join(arch.triple())
            .join(profile)
            .join("setonix-kernel");
        // Cargo releases its build lock before QEMU opens the ELF. Another
        // xtask with different features would replace the file in that gap.
        // Leave the lock file in the target directory so every process locks
        // the same file. Closing the handle releases the reservation.
        let lock_path = target_dir.join(format!(".xtask-{}-{profile}.lock", arch.triple()));
        let lock = File::options()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(lock_path)?;
        match lock.try_lock() {
            Ok(()) => Ok(Self { path, _lock: lock }),
            Err(TryLockError::WouldBlock) => Err(format!(
                "{} is in use by another xtask. Use a separate CARGO_TARGET_DIR for parallel runs.",
                path.display()
            )
            .into()),
            Err(TryLockError::Error(error)) => Err(error.into()),
        }
    }
}

/// Cross-compiles the kernel and returns the reserved image.
///
/// The inner build is always `--locked`, which costs nothing locally: the
/// `cargo run` that started xtask has already resolved the whole workspace's
/// lockfile, so it is current by the time this runs. Under `cargo --locked
/// xtask`, as CI invokes it, both builds then refuse a stale lockfile.
fn build(arch: Arch, release: bool, features: Option<&str>) -> Result<KernelImage> {
    let root = workspace_root()?;
    // Cargo puts the running host tool in <target-dir>/<profile>/xtask.
    // Its location includes any target directory chosen by the outer cargo
    // invocation, even a command-line override the inner build cannot see.
    let xtask = env::current_exe()?;
    let target_dir = xtask
        .parent()
        .and_then(Path::parent)
        .ok_or("cannot locate the build directory containing xtask")?;
    let image = KernelImage::reserve(target_dir, arch, release)?;

    // Cargo supplies its own executable path when compiling xtask.
    let mut command = Command::new(env!("CARGO"));
    command.current_dir(&root).args([
        "build",
        "--locked",
        "--package",
        "setonix-kernel",
        "--target",
        arch.triple(),
    ]);
    command.arg("--target-dir").arg(target_dir);
    if release {
        command.arg("--release");
    }
    if let Some(features) = features {
        command.args(["--features", features]);
    }

    println!("xtask: building setonix-kernel for {}", arch.triple());
    let status = command.status()?;
    if !status.success() {
        return Err(format!("cargo build failed with {status}").into());
    }

    if !image.path.starts_with(target_dir) {
        return Err("computed image path escapes the target directory".into());
    }

    if !image.path.is_file() {
        return Err(format!(
            "expected image at {} but it is missing",
            image.path.display()
        )
        .into());
    }
    Ok(image)
}

/// Boots the kernel with the serial console attached to this terminal.
fn run_qemu(
    arch: Arch,
    release: bool,
    debug: bool,
    features: Option<&str>,
    el2: bool,
) -> Result<()> {
    let image = build(arch, release, features)?;

    let mut command = Command::new(arch.qemu());
    command.args(arch.machine_args(el2));
    // -nographic implies -display none and -serial mon:stdio, so Ctrl-A X quits.
    command.args(["-nographic", "-no-reboot"]);
    command.arg("-kernel").arg(&image.path);
    if debug {
        // The editor and gdb attach locally. QEMU's -s listens on every interface.
        command.args(["-gdb", "tcp:127.0.0.1:1234", "-S"]);
        println!("xtask: QEMU halted at reset, gdb stub on localhost:1234");
    }

    println!("xtask: {} (Ctrl-A X to quit)", arch.qemu());
    let status = command
        .status()
        .map_err(|error| missing_qemu(arch, &error))?;
    if !status.success() {
        return Err(format!("{} exited with {status}", arch.qemu()).into());
    }
    Ok(())
}

/// Boots the kernel and requires all markers to appear on the serial console in order.
fn boot_test(
    arch: Arch,
    release: bool,
    markers: &[&str],
    timeout: Duration,
    features: Option<&str>,
    el2: bool,
) -> Result<()> {
    let image = build(arch, release, features)?;

    let mut command = Command::new(arch.qemu());
    command.args(arch.machine_args(el2));
    // An explicit chardev rather than -nographic: the console must arrive on a
    // pipe we can read, and `signal=off` stops QEMU claiming Ctrl-C.
    command.args([
        "-display",
        "none",
        "-monitor",
        "none",
        "-chardev",
        "stdio,id=char0,signal=off",
        "-serial",
        "chardev:char0",
        "-no-reboot",
    ]);
    command.arg("-kernel").arg(&image.path);
    // stdin is nulled so QEMU's stdio chardev never puts the invoking terminal
    // into raw mode (the kill below would bypass its restoring atexit handler);
    // stderr is inherited so QEMU's own diagnostics reach the terminal and a
    // chatty emulator cannot block on an undrained pipe.
    command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit());

    let expected = markers
        .iter()
        .map(|marker| format!("{marker:?}"))
        .collect::<Vec<_>>()
        .join(", then ");
    println!(
        "xtask: booting under {}, expecting {expected} within {}s",
        arch.qemu(),
        timeout.as_secs()
    );

    let mut child = command
        .spawn()
        .map_err(|error| missing_qemu(arch, &error))?;
    let result = child
        .stdout
        .take()
        .ok_or_else(|| "QEMU stdout was not captured".into())
        .and_then(|stdout| serial::expect(stdout, markers, timeout));

    // The guest halts after printing. Reap the emulator on success, timeout and I/O failure.
    let _ = child.kill();
    child.wait()?;
    result?;
    println!("xtask: found {expected} — boot test passed");
    Ok(())
}

/// Turns a spawn failure into advice rather than an errno.
fn missing_qemu(arch: Arch, error: &std::io::Error) -> Box<dyn Error> {
    if error.kind() == std::io::ErrorKind::NotFound {
        return format!(
            "{} not found on PATH. The devcontainer provides it; on a host, \
             install QEMU (Debian: qemu-system-arm and qemu-system-x86).",
            arch.qemu()
        )
        .into();
    }
    format!("failed to start {}: {error}", arch.qemu()).into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn image_reservation_is_exclusive_per_target_and_profile() -> Result<()> {
        struct TestDirectory(PathBuf);

        impl Drop for TestDirectory {
            fn drop(&mut self) {
                let _ = std::fs::remove_dir_all(&self.0);
            }
        }

        // Keep the fixture with Cargo's test artefacts, including when a
        // caller chooses a custom target directory. Only a fresh directory
        // created by this test may be handed to the cleanup guard.
        let test_binary = env::current_exe()?.canonicalize()?;
        let path = test_binary.with_file_name(format!("setonix-lock-test-{}", std::process::id()));
        std::fs::create_dir(&path)?;
        let dir = TestDirectory(path);
        let reserve = |arch, release| KernelImage::reserve(&dir.0, arch, release);
        let active = reserve(Arch::Aarch64, false)?;
        let conflict = reserve(Arch::Aarch64, false)
            .err()
            .expect("image already reserved");
        assert!(conflict.to_string().contains("in use by another xtask"));
        drop(reserve(Arch::X86_64, false)?);
        drop(reserve(Arch::Aarch64, true)?);
        drop(active);
        drop(reserve(Arch::Aarch64, false)?);

        Ok(())
    }

    #[test]
    fn arch_parse_accepts_every_documented_name() {
        assert!(matches!(Arch::parse("aarch64"), Ok(Arch::Aarch64)));
        assert!(matches!(Arch::parse("arm64"), Ok(Arch::Aarch64)));
        assert!(matches!(Arch::parse("x86_64"), Ok(Arch::X86_64)));
        assert!(matches!(Arch::parse("amd64"), Ok(Arch::X86_64)));
    }

    #[test]
    fn arch_parse_rejects_unknown_names() {
        assert!(Arch::parse("riscv64").is_err());
        assert!(Arch::parse("").is_err());
    }

    #[test]
    fn triples_are_the_soft_float_targets() {
        assert_eq!(Arch::Aarch64.triple(), "aarch64-unknown-none-softfloat");
        assert_eq!(Arch::X86_64.triple(), "x86_64-unknown-none");
    }

    #[test]
    fn options_keep_defaults_and_accept_each_commands_flags() -> Result<()> {
        let build = Options::parse("build", [].into_iter())?;
        assert_eq!(build.arch, Arch::Aarch64);
        assert!(!build.release);
        assert_eq!(build.features, None);
        let run = Options::parse("run-qemu", ["--debug", "--arch", "amd64"].into_iter())?;
        assert!(run.debug);
        assert_eq!(run.arch, Arch::X86_64);
        let boot = Options::parse(
            "boot-test",
            [
                "--release",
                "--features",
                "provoke-exception",
                "--expect",
                "BRK instruction",
                "--expect",
                "Core halted.",
            ]
            .into_iter(),
        )?;
        assert!(boot.release);
        assert_eq!(boot.features, Some("provoke-exception"));
        assert_eq!(boot.markers, ["BRK instruction", "Core halted."]);
        assert_eq!(boot.timeout, Duration::from_secs(30));
        Ok(())
    }

    #[test]
    fn options_reject_flags_for_other_commands() {
        for (command, flags) in [
            ("build", &["--debug"][..]),
            ("build", &["--el2"]),
            ("build", &["--expect", "Kaya!"]),
            ("run-qemu", &["--timeout", "1"]),
            ("boot-test", &["--expect", "Kaya!", "--debug"]),
        ] {
            assert!(Options::parse(command, flags.iter().copied()).is_err());
        }
    }

    #[test]
    fn el2_is_opt_in_for_aarch64_qemu() -> Result<()> {
        let defaults = Options::parse("boot-test", std::iter::empty())?;
        assert!(defaults.arch.machine_args(defaults.el2).contains(&"virt"));
        for command in ["boot-test", "run-qemu"] {
            let el2 = Options::parse(command, ["--el2", "--arch", "arm64"].into_iter())?;
            assert!(
                el2.arch
                    .machine_args(el2.el2)
                    .contains(&"virt,virtualization=on")
            );
            assert!(Options::parse(command, ["--el2", "--arch", "x86_64"].into_iter()).is_err());
        }
        Ok(())
    }

    #[test]
    fn options_reject_repeated_and_missing_arguments() {
        for flags in [
            &["--arch"][..],
            &["--expect", "--timeout", "30"],
            &["--expect", ""],
            &["--expect", "Kaya!", "--expect"],
            &["--features", "provoke-exception", "--features"],
            &["--release", "--release"],
            &["--timeout", "1", "--timeout", "2"],
            &["--arch=aarch64"],
        ] {
            assert!(
                Options::parse("boot-test", flags.iter().copied()).is_err(),
                "{flags:?}"
            );
        }
    }

    #[test]
    fn boot_timeout_is_a_count_of_seconds() -> Result<()> {
        let options = Options::parse("boot-test", ["--timeout", "2"].into_iter())?;
        assert_eq!(options.timeout, Duration::from_secs(2));
        assert!(Options::parse("boot-test", ["--timeout", "invalid"].into_iter()).is_err());
        Ok(())
    }

    #[test]
    fn workspace_root_is_canonical_and_holds_the_manifest() {
        // Under `cargo test`, CARGO_MANIFEST_DIR is the xtask crate directory,
        // so the real workspace root must resolve and carry Cargo.toml.
        let root = workspace_root().expect("the workspace root must resolve");
        assert!(root.join("Cargo.toml").is_file());
        assert_eq!(
            root.canonicalize().expect("an existing root canonicalises"),
            root,
            "workspace_root must return the canonical form"
        );
    }
}
