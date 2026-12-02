//! Offline CLI feature tests.
//!
//! These run the built `octorun` binary end to end with a fake runner archive
//! and supplied runner and removal tokens. They never touch the network and
//! never need a GitHub token, so they run on every platform in CI.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Stdio;

use flate2::Compression;
use flate2::write::GzEncoder;
use tempfile::TempDir;

/// The platform only affects the default download name, which a local
/// `--location` bypasses, so any valid value works on every host.
const PLATFORM: &str = "linux-amd64";

fn append_file(
    builder: &mut tar::Builder<&mut GzEncoder<Vec<u8>>>,
    name: &str,
    mode: u32,
    body: &str,
) {
    let data = body.as_bytes();
    let mut header = tar::Header::new_gnu();
    header.set_size(data.len() as u64);
    header.set_mode(mode);
    header.set_cksum();
    builder.append_data(&mut header, name, data).unwrap();
}

fn archive(run_unix: &str, run_windows: &str) -> Vec<u8> {
    let mut encoder = GzEncoder::new(Vec::new(), Compression::fast());
    {
        let mut builder = tar::Builder::new(&mut encoder);
        append_file(
            &mut builder,
            "config.sh",
            0o755,
            "#!/bin/sh\nprintf '%s\\n' \"$@\" > args.txt\nexit 0\n",
        );
        append_file(
            &mut builder,
            "config.cmd",
            0o644,
            "@echo off\r\n(echo %*) > args.txt\r\nexit /b 0\r\n",
        );
        append_file(&mut builder, "run.sh", 0o755, run_unix);
        append_file(&mut builder, "run.cmd", 0o644, run_windows);
        builder.finish().unwrap();
    }
    encoder.finish().unwrap()
}

fn write_archive(dir: &Path, run_unix: &str, run_windows: &str) -> PathBuf {
    let path = dir.join("runner.tar.gz");
    fs::write(&path, archive(run_unix, run_windows)).unwrap();
    path
}

fn run(dir: &Path, name: &str, args: &[&str]) {
    let status = std::process::Command::new(env!("CARGO_BIN_EXE_octorun"))
        .arg("-d")
        .arg(dir)
        .arg("-n")
        .arg(name)
        .arg("-r")
        .arg("acme/app")
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .unwrap();
    assert!(status.success(), "octorun {args:?} failed");
}

fn runner_dir(dir: &Path, name: &str) -> PathBuf {
    dir.join(name)
}

#[test]
fn runs_the_full_runner_lifecycle() {
    let parent = TempDir::new().unwrap();
    let archive = write_archive(
        parent.path(),
        "#!/bin/sh\nexec sleep 30\n",
        "@ping -n 30 127.0.0.1 >NUL\r\n",
    );
    let archive = archive.to_str().unwrap();
    let runner = runner_dir(parent.path(), "feature");

    run(
        parent.path(),
        "feature",
        &[
            "create",
            "--overwrite",
            "-l",
            archive,
            "-p",
            PLATFORM,
            "--runner-token",
            "fake-registration",
        ],
    );
    assert!(runner.join(".gitignore").exists());
    let recorded = fs::read_to_string(runner.join("args.txt")).unwrap();
    assert!(recorded.contains("https://github.com/acme/app"));
    assert!(recorded.contains("fake-registration"));

    run(parent.path(), "feature", &["start"]);
    assert!(runner.join(".octorun.pid").exists());

    run(parent.path(), "feature", &["restart"]);
    assert!(runner.join(".octorun.pid").exists());

    run(parent.path(), "feature", &["stop"]);
    assert!(!runner.join(".octorun.pid").exists());

    run(
        parent.path(),
        "feature",
        &["remove", "--removal-token", "fake-removal"],
    );
    assert!(!runner.exists());
}

#[test]
fn downloads_a_runner_without_registering_it() {
    let parent = TempDir::new().unwrap();
    let archive = write_archive(parent.path(), "#!/bin/sh\nexit 0\n", "@exit /b 0\r\n");
    let archive = archive.to_str().unwrap();
    let runner = runner_dir(parent.path(), "bare");

    run(
        parent.path(),
        "bare",
        &[
            "create",
            "--no-configuration",
            "-l",
            archive,
            "-p",
            PLATFORM,
        ],
    );

    assert!(runner.join(".gitignore").exists());
    assert!(!runner.join(".runner").exists());
    assert!(runner.join("config.sh").exists() || runner.join("config.cmd").exists());
}

#[test]
fn temp_removes_the_runner_after_it_exits() {
    let parent = TempDir::new().unwrap();
    let archive = write_archive(parent.path(), "#!/bin/sh\nexit 0\n", "@exit /b 0\r\n");
    let archive = archive.to_str().unwrap();
    let runner = runner_dir(parent.path(), "temporary");

    run(
        parent.path(),
        "temporary",
        &[
            "temp",
            "--ephemeral",
            "-l",
            archive,
            "-p",
            PLATFORM,
            "--runner-token",
            "fake-registration",
        ],
    );

    assert!(!runner.exists());
}
