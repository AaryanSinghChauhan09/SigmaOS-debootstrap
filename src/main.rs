// SPDX-License-Identifier: GPL-3.0-or-later
#![forbid(unsafe_code)]
#![deny(clippy::all)]
//! sigmaos-debootstrap — build a base system rootfs.
//!
//! Fetches (or reads offline via `--index`) a Packages index for a
//! suite/component, resolves the dependency closure of requested packages,
//! downloads .debs, extracts them into `--target`, and writes apt sources.

use sigmaos_debootstrap::{
    download_deb, extract_deb, host_arch, parse_packages, plan_for_arch, setup_qemu,
    write_apt_config,
};
use std::env;
use std::io::Write;
use std::path::PathBuf;
use std::process::{Command, ExitCode, Stdio};

const USAGE: &str = "\
usage: sigmaos-debootstrap --suite SUITE --target DIR [--mirror URL] [--component main] [--arch amd64] [--foreign] [--resolve-only] [--index FILE] PACKAGE...\n\
       sigmaos-debootstrap --resolve-only --index FILE [--arch amd64] PACKAGE...\n\
\n\
  --foreign   Enable foreign-arch bootstrap via qemu-user-static.\n\
              Copies the appropriate qemu-<arch>-static binary into the\n\
              target rootfs so that chroot + binfmt_misc can execute the\n\
              foreign binaries inside. Requires qemu-user-static on the host.";

fn usage() -> ! {
    eprintln!("{USAGE}");
    std::process::exit(2);
}

fn help() -> ! {
    println!("{USAGE}");
    std::process::exit(0);
}

fn mirror_base(mirror: &str) -> String {
    let trimmed = mirror.trim_end_matches('/');
    if trimmed.contains("deb.debian.org") && !trimmed.ends_with("/debian") {
        format!("{trimmed}/debian")
    } else {
        trimmed.to_string()
    }
}

fn main() -> ExitCode {
    let mut suite = String::from("trixie");
    let mut target: Option<PathBuf> = None;
    let mut mirror = String::from("https://deb.debian.org/debian");
    let mut component = String::from("main");
    let mut arch = String::from("amd64");
    let mut index_file: Option<PathBuf> = None;
    let mut resolve_only = false;
    let mut foreign = false;
    let mut roots: Vec<String> = Vec::new();
    let mut args = env::args().skip(1).peekable();
    while let Some(a) = args.next() {
        match a.as_str() {
            "--suite" | "-s" => suite = args.next().unwrap_or_else(|| usage()),
            "--target" | "-t" => {
                target = Some(PathBuf::from(args.next().unwrap_or_else(|| usage())))
            }
            "--mirror" | "-m" => mirror = args.next().unwrap_or_else(|| usage()),
            "--component" | "-c" => component = args.next().unwrap_or_else(|| usage()),
            "--arch" | "-a" => arch = args.next().unwrap_or_else(|| usage()),
            "--index" | "-i" => {
                index_file = Some(PathBuf::from(args.next().unwrap_or_else(|| usage())))
            }
            "--resolve-only" => resolve_only = true,
            "--foreign" => foreign = true,
            "-h" | "--help" => help(),
            "-V" | "--version" => {
                println!("sigmaos-debootstrap 0.2.0");
                return ExitCode::SUCCESS;
            }
            _ if a.starts_with('-') => {
                eprintln!("debootstrap: unknown option {a}");
                usage();
            }
            _ => roots.push(a),
        }
    }
    if roots.is_empty() {
        usage();
    }
    if !resolve_only && target.is_none() {
        usage();
    }

    let pkgs_text = if let Some(ref idx_path) = index_file {
        match std::fs::read_to_string(idx_path) {
            Ok(t) => t,
            Err(e) => {
                eprintln!("debootstrap: cannot read index {}: {e}", idx_path.display());
                return ExitCode::FAILURE;
            }
        }
    } else {
        let Some(ref tgt) = target else {
            eprintln!("debootstrap: --target or --index is required");
            return ExitCode::from(2);
        };
        let cache = tgt.join(".debootstrap-cache");
        if let Err(e) = std::fs::create_dir_all(&cache) {
            eprintln!("debootstrap: cannot create cache dir: {e}");
            return ExitCode::FAILURE;
        }
        let base = mirror_base(&mirror);
        let urls = [
            format!("{base}/dists/{suite}/{component}/binary-{arch}/Packages.gz"),
            format!("{base}/dists/{suite}/{component}/binary-{arch}/Packages.xz"),
        ];
        let mut text = String::new();
        let mut got = false;
        for u in &urls {
            let ext = if u.ends_with("gz") { "gz" } else { "xz" };
            let dest = cache.join(format!("Packages.{ext}"));
            if download_deb(u, &dest).is_ok() {
                let data = std::fs::read(&dest).unwrap_or_default();
                text = if ext == "gz" {
                    decompress_stdin("gzip", &data)
                } else {
                    decompress_stdin("xz", &data)
                };
                if !text.is_empty() {
                    got = true;
                    break;
                }
            }
        }
        if !got {
            eprintln!("debootstrap: could not fetch Packages index from {mirror}");
            return ExitCode::FAILURE;
        }
        text
    };

    let pkgs = parse_packages(&pkgs_text);
    if pkgs.is_empty() {
        eprintln!("debootstrap: empty Packages index");
        return ExitCode::FAILURE;
    }
    eprintln!("debootstrap: {} packages in index", pkgs.len());
    let ordered = match plan_for_arch(&roots, &pkgs, &arch) {
        Ok(o) => o,
        Err(e) => {
            eprintln!("debootstrap: resolve failed: {e}");
            return ExitCode::FAILURE;
        }
    };
    eprintln!("debootstrap: {} packages to install", ordered.len());

    if resolve_only {
        for p in &ordered {
            println!("{} {} {}", p.name, p.version, p.filename);
        }
        return ExitCode::SUCCESS;
    }

    let Some(target) = target else {
        usage();
    };
    let cache = target.join(".debootstrap-cache");
    if let Err(e) = std::fs::create_dir_all(&cache) {
        eprintln!("debootstrap: cannot create target/cache dir: {e}");
        return ExitCode::FAILURE;
    }
    let base = mirror_base(&mirror);
    for (i, p) in ordered.iter().enumerate() {
        eprintln!("[{}/{}] {} {}", i + 1, ordered.len(), p.name, p.version);
        let deb_url = format!("{base}/{}", p.filename.trim_start_matches('/'));
        let deb_path = cache.join(format!("{}.deb", p.name));
        if let Err(e) = download_deb(&deb_url, &deb_path) {
            eprintln!("debootstrap: download failed for {}: {e}", p.name);
            return ExitCode::FAILURE;
        }
        if let Err(e) = extract_deb(&deb_path, &target) {
            eprintln!("debootstrap: extract {} failed: {e}", p.name);
            return ExitCode::FAILURE;
        }
    }
    if let Err(e) = write_apt_config(&target, &suite, &base) {
        eprintln!("debootstrap: apt config failed: {e}");
        return ExitCode::FAILURE;
    }
    // Foreign-arch: copy qemu-user-static into the rootfs so that
    // binfmt_misc can execute target binaries inside the chroot.
    if foreign {
        let h = host_arch();
        match setup_qemu(&target, &h, &arch) {
            Ok(true) => eprintln!("debootstrap: qemu-user-static installed for {arch} on {h}"),
            Ok(false) => eprintln!("debootstrap: native arch ({arch}) — no qemu needed"),
            Err(e) => {
                eprintln!("debootstrap: foreign-arch qemu setup failed: {e}");
                eprintln!(
                    "  hint: install qemu-user-static with 'apt-get install qemu-user-static'"
                );
                return ExitCode::FAILURE;
            }
        }
    }
    eprintln!("debootstrap: done -> {}", target.display());
    ExitCode::SUCCESS
}

/// Decompress bytes via stdin pipe to avoid predictable temp files in /tmp.
fn decompress_stdin(tool: &str, data: &[u8]) -> String {
    let Ok(mut child) = Command::new(tool)
        .arg("-dc")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
    else {
        return String::new();
    };
    if let Some(mut stdin) = child.stdin.take() {
        if stdin.write_all(data).is_err() {
            let _ = child.kill();
            let _ = child.wait();
            return String::new();
        }
    }
    match child.wait_with_output() {
        Ok(o) if o.status.success() => String::from_utf8_lossy(&o.stdout).to_string(),
        _ => String::new(),
    }
}
