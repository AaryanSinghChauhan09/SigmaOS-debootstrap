// SPDX-License-Identifier: GPL-3.0-or-later
//! CLI integration tests for sigmaos-debootstrap.
//! Pattern: Arrange -> Act -> Assert (AAA).

use std::fs;
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

fn temp_index(content: &str) -> std::path::PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("clock")
        .as_nanos();
    let path = std::env::temp_dir().join(format!("sigmaos_debootstrap_{nanos}.Packages"));
    fs::write(&path, content).expect("write temp index");
    path
}

#[test]
fn resolve_only_orders_predeps_before_dependents() {
    // Arrange
    let idx = temp_index(
        "Package: base-files\nVersion: 13.8\nFilename: pool/main/b/base-files/base-files_13.8_amd64.deb\nSize: 100\nDepends: libc6 (>= 2.38)\n\n\
         Package: libc6\nVersion: 2.41\nFilename: pool/main/g/glibc/libc6_2.41_amd64.deb\nSize: 200\nPre-Depends: libgcc-s1\n\n\
         Package: libgcc-s1\nVersion: 14.2\nFilename: pool/main/g/gcc/libgcc-s1_14.2_amd64.deb\nSize: 50\n\n",
    );
    let bin = env!("CARGO_BIN_EXE_sigmaos-debootstrap");

    // Act
    let out = Command::new(bin)
        .args([
            "--resolve-only",
            "--index",
            &idx.display().to_string(),
            "--arch",
            "amd64",
            "base-files",
        ])
        .output()
        .expect("run resolve-only");
    let _ = fs::remove_file(&idx);

    // Assert
    assert!(out.status.success());
    let lines: Vec<String> = String::from_utf8_lossy(&out.stdout)
        .lines()
        .map(|l| l.split_whitespace().next().unwrap_or("").to_string())
        .collect();
    assert_eq!(lines, vec!["libgcc-s1", "libc6", "base-files"]);
}

#[test]
fn help_and_failure_paths() {
    // Arrange
    let bin = env!("CARGO_BIN_EXE_sigmaos-debootstrap");

    // Act
    let help = Command::new(bin).arg("--help").output().expect("help");
    let bad_flag = Command::new(bin)
        .arg("--bogus-flag")
        .output()
        .expect("bad flag");
    let missing_idx = Command::new(bin)
        .args([
            "--resolve-only",
            "--index",
            "/tmp/no-such-sigmaos-index",
            "base-files",
        ])
        .output()
        .expect("missing index");

    // Assert
    assert!(help.status.success());
    assert!(String::from_utf8_lossy(&help.stdout).contains("sigmaos-debootstrap"));
    assert_eq!(bad_flag.status.code(), Some(2));
    assert!(!missing_idx.status.success());
}
