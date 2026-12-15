//! sigmaos-debootstrap — build a base system rootfs.
//!
//! Fetches the Debian Packages index for a suite/component, resolves the
//! dependency closure of requested packages, downloads .debs, extracts
//! them into --target, and writes apt sources.

use sigmaos_debootstrap::{
    download_deb, extract_deb, parse_packages, plan_for_arch, write_apt_config,
};
use std::env;
use std::path::PathBuf;
use std::process::ExitCode;

const USAGE: &str = "usage: sigmaos-debootstrap --suite SUITE --target DIR [--mirror URL] [--component main] PACKAGE...\n       sigmaos-debootstrap --fetch-index URL --cache DIR   (pre-fetch Packages)";

fn usage() -> ! {
    eprintln!("{USAGE}");
    std::process::exit(2);
}

fn help() -> ! {
    println!("{USAGE}");
    std::process::exit(0);
}

fn main() -> ExitCode {
    let mut suite = String::from("trixie");
    let mut target: Option<PathBuf> = None;
    let mut mirror = String::from("https://deb.debian.org/debian");
    let mut component = String::from("main");
    let mut arch = String::from("amd64");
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
            "--resolve-only" => {}
            "-h" | "--help" => help(),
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
    let target = match target {
        Some(t) => t,
        None => usage(),
    };
    // fetch Packages index (cached under target/.debootstrap-cache)
    let cache = target.join(".debootstrap-cache");
    std::fs::create_dir_all(&cache).ok();
    let index_url = format!(
        "{}/{}/dists/{}/{}/binary-{}/Packages.xz",
        mirror.trim_end_matches('/'),
        if mirror.contains("deb.debian.org") {
            "debian"
        } else {
            ""
        },
        suite,
        component,
        arch
    );
    // Packages.xz needs decompression — fetch .gz variant fallback chain
    let urls = [
        format!(
            "{}/{}/dists/{}/{}/binary-{}/Packages.gz",
            mirror.trim_end_matches('/'),
            if mirror.contains("deb.debian.org") {
                "debian"
            } else {
                ""
            },
            suite,
            component,
            arch
        ),
        index_url.clone(),
    ];
    let mut pkgs_text = String::new();
    let mut got = false;
    for u in &urls {
        let dest = cache.join(format!(
            "Packages.{}",
            if u.ends_with("gz") { "gz" } else { "xz" }
        ));
        if download_deb(u, &dest).is_ok() {
            let data = std::fs::read(&dest).unwrap_or_default();
            pkgs_text = if u.ends_with("gz") {
                gunzip(&data)
            } else {
                xzdec(&data)
            };
            if !pkgs_text.is_empty() {
                got = true;
                break;
            }
        }
    }
    if !got {
        eprintln!("debootstrap: could not fetch Packages index from {mirror}");
        return ExitCode::FAILURE;
    }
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
    std::fs::create_dir_all(&target).ok();
    for (i, p) in ordered.iter().enumerate() {
        eprintln!("[{}/{}] {} {}", i + 1, ordered.len(), p.name, p.version);
        let deb_url = format!("{}/{}", mirror.trim_end_matches('/'), p.filename);
        let deb_path = cache.join(format!("{}.deb", p.name));
        if download_deb(&deb_url, &deb_path).is_err() {
            eprintln!("debootstrap: download failed for {}", p.name);
            continue;
        }
        if let Err(e) = extract_deb(&deb_path, &target) {
            eprintln!("debootstrap: extract {} failed: {e}", p.name);
        }
    }
    if let Err(e) = write_apt_config(&target, &suite, &mirror) {
        eprintln!("debootstrap: apt config: {e}");
    }
    eprintln!("debootstrap: done -> {}", target.display());
    ExitCode::SUCCESS
}

fn gunzip(data: &[u8]) -> String {
    use std::io::Read;
    let mut out = Vec::new();
    if let Ok(mut d) = flate2_decode(data) {
        d.read_to_end(&mut out).ok();
    }
    String::from_utf8_lossy(&out).to_string()
}

fn flate2_decode(data: &[u8]) -> std::io::Result<Box<dyn std::io::Read + Send>> {
    // minimal gzip decoder via system gzip -dc on a temp file is simplest;
    // use std::process to avoid a dependency
    let tmp = std::env::temp_dir().join(format!("sigmaos-dcb-{}", std::process::id()));
    std::fs::write(&tmp, data)?;
    let out = std::process::Command::new("gzip")
        .args(["-dc"])
        .arg(&tmp)
        .output()?;
    let _ = std::fs::remove_file(&tmp);
    if !out.status.success() {
        return Err(std::io::Error::other("gzip -dc failed"));
    }
    Ok(Box::new(std::io::Cursor::new(out.stdout)))
}

fn xzdec(data: &[u8]) -> String {
    let tmp = std::env::temp_dir().join(format!("sigmaos-dcb-{}", std::process::id()));
    let _ = std::fs::write(&tmp, data);
    let out = std::process::Command::new("xz")
        .args(["-dc"])
        .arg(&tmp)
        .output();
    let _ = std::fs::remove_file(&tmp);
    match out {
        Ok(o) if o.status.success() => String::from_utf8_lossy(&o.stdout).to_string(),
        _ => String::new(),
    }
}
