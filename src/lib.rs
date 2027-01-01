//! sigmaos-debootstrap — base system construction.
//!
//! Parses Debian Packages indices, computes dependency closure
//! (Depends/Pre-Depends, alternative `|` and version constraints),
//! downloads .debs, and extracts them into a target root with dpkg-deb
//! or ar+tar fallback. Writes a minimal sources.list + apt config.

#![forbid(unsafe_code)]

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::fs;
use std::path::Path;
use std::process::Command;

#[derive(Debug, Clone)]
pub struct Package {
    pub name: String,
    pub version: String,
    pub filename: String,
    pub size: u64,
    pub depends: Vec<String>,
    pub pre_depends: Vec<String>,
}

#[derive(Debug)]
pub enum DebError {
    Io(std::io::Error),
    Parse(String),
    Missing(String),
    Download(String),
    Extract(String),
}
impl fmt::Display for DebError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            DebError::Io(e) => write!(f, "{e}"),
            DebError::Parse(m) => write!(f, "parse: {m}"),
            DebError::Missing(m) => write!(f, "missing: {m}"),
            DebError::Download(m) => write!(f, "download: {m}"),
            DebError::Extract(m) => write!(f, "extract: {m}"),
        }
    }
}
impl std::error::Error for DebError {}
impl From<std::io::Error> for DebError {
    fn from(e: std::io::Error) -> Self {
        DebError::Io(e)
    }
}

/// Parse a Debian Packages index (stanzas of "Key: value").
pub fn parse_packages(text: &str) -> Vec<Package> {
    let mut out = Vec::new();
    let mut cur: BTreeMap<String, String> = BTreeMap::new();
    let mut last_key: Option<String> = None;
    let flush = |cur: &mut BTreeMap<String, String>,
                 last_key: &mut Option<String>,
                 out: &mut Vec<Package>| {
        if cur.is_empty() {
            return;
        }
        let name = cur.get("Package").cloned().unwrap_or_default();
        if name.is_empty() {
            cur.clear();
            *last_key = None;
            return;
        }
        out.push(Package {
            name,
            version: cur.get("Version").cloned().unwrap_or_default(),
            filename: cur.get("Filename").cloned().unwrap_or_default(),
            size: cur.get("Size").and_then(|s| s.parse().ok()).unwrap_or(0),
            depends: split_deps(cur.get("Depends").map(|s| s.as_str()).unwrap_or("")),
            pre_depends: split_deps(cur.get("Pre-Depends").map(|s| s.as_str()).unwrap_or("")),
        });
        cur.clear();
        *last_key = None;
    };
    for line in text.lines() {
        if line.trim().is_empty() {
            flush(&mut cur, &mut last_key, &mut out);
            continue;
        }
        // continuation lines start with space and may contain no ':'
        if (line.starts_with(' ') || line.starts_with('\t')) && last_key.is_some() {
            let lk = last_key.clone().unwrap();
            let val = line.trim();
            if let Some(existing) = cur.get_mut(&lk) {
                existing.push(' ');
                existing.push_str(val);
            }
            continue;
        }
        if let Some((k, v)) = line.split_once(':') {
            let key = k.trim().to_string();
            let val = v.trim().to_string();
            cur.insert(key.clone(), val);
            last_key = Some(key);
        }
    }
    flush(&mut cur, &mut last_key, &mut out);
    out
}

/// Split a Depends field into package names, dropping version
/// constraints, arch qualifiers and alternative-group handling stays at
/// the caller (we keep the whole "a | b" group as one entry resolved by
/// first satisfiable alternative).
fn split_deps(field: &str) -> Vec<String> {
    field
        .split(',')
        .map(|g| g.trim().to_string())
        .filter(|g| !g.is_empty())
        .collect()
}

/// Index packages by name.
pub fn index_by_name(pkgs: &[Package]) -> BTreeMap<String, Vec<Package>> {
    let mut m: BTreeMap<String, Vec<Package>> = BTreeMap::new();
    for p in pkgs {
        m.entry(p.name.clone()).or_default().push(p.clone());
    }
    m
}

/// One alternative inside a dependency group: `name (>= ver) [arch]`.
#[derive(Debug, Clone, PartialEq)]
pub struct DepAlt {
    pub name: String,
    pub constraint: Option<(String, String)>,
    pub arch: Option<String>,
}

/// Split a Depends-style field into `|`-separated alternative groups.
pub fn split_alternatives(group: &str) -> Vec<DepAlt> {
    group
        .split('|')
        .filter_map(|alt| {
            let alt = alt.trim();
            if alt.is_empty() {
                return None;
            }
            // arch qualifier: last [ ... ] group
            let (rest, arch) = match alt.rfind('[') {
                Some(i) if alt.ends_with(']') => {
                    (alt[..i].trim(), Some(alt[i + 1..alt.len() - 1].to_string()))
                }
                _ => (alt, None),
            };
            // version constraint: first ( ... ) group
            let (name, constraint) = match rest.find('(') {
                Some(i) => {
                    let name = rest[..i].trim().to_string();
                    let inner = rest[i + 1..].trim_end_matches(')').trim();
                    let mut it = inner.splitn(2, char::is_whitespace);
                    let op = it.next().unwrap_or("").to_string();
                    let ver = it.next().unwrap_or("").trim().to_string();
                    (name, Some((op, ver)))
                }
                None => (rest.trim().to_string(), None),
            };
            if name.is_empty() {
                return None;
            }
            Some(DepAlt {
                name,
                constraint,
                arch,
            })
        })
        .collect()
}

/// Debian arch-qualifier match: comma-separated terms, `!` negates,
/// `any`/`linux-any` match everything (all SigmaOS arches are Linux).
pub fn arch_matches(spec: &str, arch: &str) -> bool {
    spec.split(',').any(|term| {
        let t = term.trim();
        if let Some(neg) = t.strip_prefix('!') {
            !arch_term_matches(neg.trim(), arch)
        } else {
            arch_term_matches(t, arch)
        }
    })
}

fn arch_term_matches(term: &str, arch: &str) -> bool {
    term == "any"
        || term == "linux-any"
        || term == arch
        || (term.starts_with("any-") && &term[4..] == arch)
}

/// Debian version comparison (deb-version(7)): epoch, then upstream
/// and revision compared in alternating non-digit/digit runs; `~`
/// sorts before everything including the empty string.
pub fn deb_version_cmp(a: &str, b: &str) -> std::cmp::Ordering {
    use std::cmp::Ordering;
    fn split_epoch(v: &str) -> (u64, &str) {
        match v.split_once(':') {
            Some((e, rest)) => (e.parse().unwrap_or(0), rest),
            None => (0, v),
        }
    }
    fn split_rev(v: &str) -> (&str, &str) {
        match v.rfind('-') {
            Some(i) => (&v[..i], &v[i + 1..]),
            None => (v, ""),
        }
    }
    fn verrevcmp(a: &str, b: &str) -> Ordering {
        // Canonical dpkg verrevcmp: order() maps NUL→0, '~'→-1,
        // alphanumerics→ASCII, everything else→ASCII+256. Digit runs
        // compare numerically after leading-zero stripping.
        fn order(c: u8) -> i32 {
            match c {
                0 => 0,
                b'~' => -1,
                c if c.is_ascii_alphanumeric() => c as i32,
                c => c as i32 + 256,
            }
        }
        let (mut a, mut b) = (a.as_bytes(), b.as_bytes());
        loop {
            let mut first_diff = 0i32;
            // Non-digit portions char-by-char (digits compare via order()).
            while a.first().is_some_and(|c| !c.is_ascii_digit())
                || b.first().is_some_and(|c| !c.is_ascii_digit())
            {
                let ac = order(*a.first().unwrap_or(&0));
                let bc = order(*b.first().unwrap_or(&0));
                if ac != bc {
                    return if ac < bc {
                        Ordering::Less
                    } else {
                        Ordering::Greater
                    };
                }
                if !a.is_empty() {
                    a = &a[1..];
                }
                if !b.is_empty() {
                    b = &b[1..];
                }
            }
            while a.first() == Some(&b'0') {
                a = &a[1..];
            }
            while b.first() == Some(&b'0') {
                b = &b[1..];
            }
            while a.first().is_some_and(u8::is_ascii_digit)
                && b.first().is_some_and(u8::is_ascii_digit)
            {
                if first_diff == 0 {
                    first_diff = *a.first().unwrap() as i32 - *b.first().unwrap() as i32;
                }
                a = &a[1..];
                b = &b[1..];
            }
            if a.first().is_some_and(u8::is_ascii_digit) {
                return Ordering::Greater;
            }
            if b.first().is_some_and(u8::is_ascii_digit) {
                return Ordering::Less;
            }
            if first_diff != 0 {
                return if first_diff < 0 {
                    Ordering::Less
                } else {
                    Ordering::Greater
                };
            }
            if a.is_empty() && b.is_empty() {
                return Ordering::Equal;
            }
        }
    }
    let (ea, ra) = split_epoch(a);
    let (eb, rb) = split_epoch(b);
    if ea != eb {
        return ea.cmp(&eb);
    }
    let (ua, da) = split_rev(ra);
    let (ub, db) = split_rev(rb);
    verrevcmp(ua, ub).then_with(|| verrevcmp(da, db))
}

/// Does `version` satisfy a `(op ver)` constraint?
pub fn satisfies_constraint(version: &str, constraint: &(String, String)) -> bool {
    let ord = deb_version_cmp(version, &constraint.1);
    match constraint.0.as_str() {
        "<<" => ord == std::cmp::Ordering::Less,
        "<=" => ord != std::cmp::Ordering::Greater,
        "=" | "==" => ord == std::cmp::Ordering::Equal,
        ">=" => ord != std::cmp::Ordering::Less,
        ">>" => ord == std::cmp::Ordering::Greater,
        _ => true, // unknown op: don't filter
    }
}

/// Best candidate for a dependency group under `arch`: first `|`
/// alternative that is arch-applicable and has an index entry wins;
/// within it, the highest version satisfying the constraint.
pub fn resolve_dep(group: &str, index: &BTreeMap<String, Vec<Package>>) -> Option<String> {
    resolve_dep_arch(group, index, "any")
}

/// Arch-aware variant of [`resolve_dep`].
pub fn resolve_dep_arch(
    group: &str,
    index: &BTreeMap<String, Vec<Package>>,
    arch: &str,
) -> Option<String> {
    for alt in split_alternatives(group) {
        // arch "any"/"" means unknown target — don't filter qualifiers
        if let Some(spec) = &alt.arch {
            if arch != "any" && !arch.is_empty() && !arch_matches(spec, arch) {
                continue;
            }
        }
        let Some(cands) = index.get(&alt.name) else {
            continue;
        };
        let ok: Vec<&Package> = match &alt.constraint {
            Some(c) => cands
                .iter()
                .filter(|p| satisfies_constraint(&p.version, c))
                .collect(),
            None => cands.iter().collect(),
        };
        if let Some(best) = ok
            .iter()
            .max_by(|a, b| deb_version_cmp(&a.version, &b.version))
        {
            return Some(best.name.clone());
        }
    }
    None
}

/// Dependency closure over Depends + Pre-Depends starting from `roots`.
/// Packages are emitted dependencies-first (post-order DFS) so
/// pre-depends unpack before their dependents, matching dpkg ordering.
pub fn dependency_closure(
    roots: &[String],
    index: &BTreeMap<String, Vec<Package>>,
) -> Result<Vec<Package>, DebError> {
    dependency_closure_arch(roots, index, "any")
}

/// Arch-aware closure; `arch` filters `[ ... ]` dependency qualifiers.
pub fn dependency_closure_arch(
    roots: &[String],
    index: &BTreeMap<String, Vec<Package>>,
    arch: &str,
) -> Result<Vec<Package>, DebError> {
    let mut emitted: BTreeSet<String> = BTreeSet::new();
    let mut visiting: BTreeSet<String> = BTreeSet::new();
    let mut order: Vec<String> = Vec::new();

    fn visit(
        name: &str,
        index: &BTreeMap<String, Vec<Package>>,
        arch: &str,
        emitted: &mut BTreeSet<String>,
        visiting: &mut BTreeSet<String>,
        order: &mut Vec<String>,
    ) -> Result<(), DebError> {
        if emitted.contains(name) || !visiting.insert(name.to_string()) {
            return Ok(());
        }
        let cands = index
            .get(name)
            .ok_or_else(|| DebError::Missing(name.to_string()))?;
        let pkg = cands
            .iter()
            .max_by(|a, b| deb_version_cmp(&a.version, &b.version))
            .unwrap()
            .clone();
        // pre-depends must be present before this package unpacks
        for dep in pkg.pre_depends.iter().chain(pkg.depends.iter()) {
            if let Some(d) = resolve_dep_arch(dep, index, arch) {
                visit(&d, index, arch, emitted, visiting, order)?;
            }
        }
        visiting.remove(name);
        if emitted.insert(name.to_string()) {
            order.push(name.to_string());
        }
        Ok(())
    }

    for r in roots {
        visit(r, index, arch, &mut emitted, &mut visiting, &mut order)?;
    }
    Ok(order
        .iter()
        .filter_map(|n| {
            index.get(n).and_then(|v| {
                v.iter()
                    .max_by(|a, b| deb_version_cmp(&a.version, &b.version))
                    .cloned()
            })
        })
        .collect())
}

/// Fetch a .deb via curl/wget (https-capable transport).
pub fn download_deb(url: &str, dest: &Path) -> Result<(), DebError> {
    for tool in ["curl", "wget"] {
        let ok = if tool == "curl" {
            Command::new("curl")
                .args(["-fsSL", "-o"])
                .arg(dest)
                .arg(url)
                .status()
        } else {
            Command::new("wget")
                .args(["-q", "-O"])
                .arg(dest)
                .arg(url)
                .status()
        };
        if let Ok(st) = ok {
            if st.success() {
                return Ok(());
            }
        }
    }
    Err(DebError::Download(url.to_string()))
}

/// Extract a .deb into target root. Prefers dpkg-deb, falls back to
/// ar + tar.
pub fn extract_deb(deb: &Path, root: &Path) -> Result<(), DebError> {
    fs::create_dir_all(root)?;
    // dpkg-deb path
    if Command::new("dpkg-deb")
        .arg("--version")
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false)
    {
        let st = Command::new("dpkg-deb")
            .args(["-x"])
            .arg(deb)
            .arg(root)
            .status()?;
        if st.success() {
            return Ok(());
        }
    }
    // ar + tar fallback: extract the first available data.tar.* member.
    // `ar p` exits nonzero when the member is absent, so try each in turn.
    let mut payload: Option<Vec<u8>> = None;
    for member in [
        "data.tar.xz",
        "data.tar.zst",
        "data.tar.gz",
        "data.tar.bz2",
        "data.tar",
    ] {
        match Command::new("ar").args(["p"]).arg(deb).arg(member).output() {
            Ok(o) if o.status.success() => {
                payload = Some(o.stdout);
                break;
            }
            _ => continue,
        }
    }
    let payload = payload.ok_or_else(|| DebError::Extract("ar extract failed".into()))?;
    // pick decompressor by magic bytes
    let (decomp, arg): (&str, &str) = if payload.starts_with(b"\xfd7zXZ\x00") {
        ("xz", "-dc")
    } else if payload.starts_with(b"\x28\xb5\x2f\xfd") {
        ("zstd", "-dc")
    } else if payload.starts_with(b"\x1f\x8b") {
        ("gzip", "-dc")
    } else if payload.starts_with(b"BZh") {
        ("bzip2", "-dc")
    } else {
        ("cat", "")
    };
    let tmp = root.join(".data.tar");
    fs::write(&tmp, &payload)?;
    let tar_bytes = if arg.is_empty() {
        // uncompressed tar — nothing to decompress
        payload
    } else {
        let out = Command::new(decomp)
            .arg(arg)
            .arg(&tmp)
            .output()
            .map_err(|e| DebError::Extract(format!("{decomp}: {e}")))?;
        if !out.status.success() {
            let _ = fs::remove_file(&tmp);
            return Err(DebError::Extract("decompress failed".into()));
        }
        out.stdout
    };
    let _ = fs::remove_file(&tmp);
    let tar_tmp = root.join(".data.tar.out");
    fs::write(&tar_tmp, &tar_bytes)?;
    let st = Command::new("tar")
        .args(["-xf"])
        .arg(&tar_tmp)
        .args(["-C"])
        .arg(root)
        .status()?;
    let _ = fs::remove_file(&tar_tmp);
    if !st.success() {
        return Err(DebError::Extract("tar extract failed".into()));
    }
    Ok(())
}

/// Write minimal sources.list + apt.conf.d for the new root.
pub fn write_apt_config(root: &Path, suite: &str, mirror: &str) -> Result<(), DebError> {
    let etc = root.join("etc/apt");
    fs::create_dir_all(&etc)?;
    fs::write(
        etc.join("sources.list"),
        format!("deb {mirror} {suite} main\ndeb {mirror} {suite}-updates main\n"),
    )?;
    fs::create_dir_all(etc.join("apt.conf.d"))?;
    fs::write(
        etc.join("apt.conf.d/99sigmaos"),
        "APT::Install-Recommends \"false\";\nAPT::Install-Suggests \"false\";\n",
    )?;
    Ok(())
}

/// Supported foreign architectures and their qemu binary names.
///
/// Returns the qemu-user-static binary name for `target_arch` when
/// building on an `amd64` host.  Returns `None` for native builds or
/// unsupported pairs.
pub fn qemu_binary_for_arch(host_arch: &str, target_arch: &str) -> Option<&'static str> {
    if host_arch == target_arch {
        return None;
    }
    match (host_arch, target_arch) {
        ("amd64", "arm64") | ("x86_64", "arm64") => Some("qemu-aarch64-static"),
        ("amd64", "armhf") | ("x86_64", "armhf") => Some("qemu-arm-static"),
        ("amd64", "armel") | ("x86_64", "armel") => Some("qemu-arm-static"),
        ("amd64", "riscv64") | ("x86_64", "riscv64") => Some("qemu-riscv64-static"),
        ("amd64", "ppc64el") | ("x86_64", "ppc64el") => Some("qemu-ppc64le-static"),
        ("amd64", "s390x") | ("x86_64", "s390x") => Some("qemu-s390x-static"),
        ("amd64", "mipsel") | ("x86_64", "mipsel") => Some("qemu-mipsel-static"),
        ("amd64", "mips64el") | ("x86_64", "mips64el") => Some("qemu-mips64el-static"),
        _ => None,
    }
}

/// Copy qemu-user-static binary into `root` for foreign-arch chroot support.
///
/// This copies `/usr/bin/<qemu_binary>` (from the host's
/// `qemu-user-static` package) into `<root>/usr/bin/` so that
/// `binfmt_misc` can find it when executing foreign binaries inside the
/// chroot.  On Debian/Ubuntu the binary is at `/usr/bin/qemu-<arch>-static`;
/// on Arch it is `/usr/bin/qemu-<arch>-static` from `qemu-user-static`.
///
/// Returns `Ok(false)` when no qemu binary is needed (native arch).
/// Returns `Ok(true)` when the binary was copied successfully.
/// Returns `Err` when `host_arch != target_arch` but the qemu binary is absent.
pub fn setup_qemu(root: &Path, host_arch: &str, target_arch: &str) -> Result<bool, DebError> {
    let qemu_bin = match qemu_binary_for_arch(host_arch, target_arch) {
        None => return Ok(false),
        Some(b) => b,
    };
    // Try common host paths for qemu-user-static binaries.
    let host_paths: &[&str] = &["/usr/bin", "/usr/lib/qemu", "/usr/local/bin"];
    let mut src: Option<std::path::PathBuf> = None;
    for dir in host_paths {
        let p = std::path::Path::new(dir).join(qemu_bin);
        if p.is_file() {
            src = Some(p);
            break;
        }
    }
    let src = src.ok_or_else(|| {
        DebError::Extract(format!(
            "qemu-user-static binary '{qemu_bin}' not found on host — \
             install qemu-user-static (apt-get install qemu-user-static)"
        ))
    })?;
    let dest_dir = root.join("usr/bin");
    fs::create_dir_all(&dest_dir)?;
    let dest = dest_dir.join(qemu_bin);
    fs::copy(&src, &dest)
        .map_err(|e| DebError::Extract(format!("cannot copy {}: {e}", src.display())))?;
    // Make the binary executable.
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let perms = std::fs::Permissions::from_mode(0o755);
        fs::set_permissions(&dest, perms)?;
    }
    Ok(true)
}

/// Return the host architecture string (dpkg-style).
///
/// Reads `/etc/debian_version` or falls back to `uname -m` mapping.
pub fn host_arch() -> String {
    // Try dpkg --print-architecture first (most reliable on Debian hosts).
    if let Ok(out) = Command::new("dpkg").arg("--print-architecture").output() {
        if out.status.success() {
            let s = String::from_utf8_lossy(&out.stdout).trim().to_string();
            if !s.is_empty() {
                return s;
            }
        }
    }
    // Fall back to uname -m → dpkg arch name mapping.
    if let Ok(out) = Command::new("uname").arg("-m").output() {
        let machine = String::from_utf8_lossy(&out.stdout).trim().to_string();
        return match machine.as_str() {
            "x86_64" => "amd64".into(),
            "aarch64" => "arm64".into(),
            "armv7l" | "armv6l" => "armhf".into(),
            "riscv64" => "riscv64".into(),
            other => other.to_string(),
        };
    }
    "amd64".into()
}

/// High-level: resolve roots -> ordered package list.
pub fn plan(roots: &[String], pkgs: &[Package]) -> Result<Vec<Package>, DebError> {
    dependency_closure(roots, &index_by_name(pkgs))
}

/// Arch-aware variant of [`plan`].
pub fn plan_for_arch(
    roots: &[String],
    pkgs: &[Package],
    arch: &str,
) -> Result<Vec<Package>, DebError> {
    dependency_closure_arch(roots, &index_by_name(pkgs), arch)
}

// ─── ARM SBC cross-compilation sysroot profiles ───────────────────────────────

/// A named ARM SBC board profile for cross-compilation sysroot builds.
///
/// Each profile specifies the target Debian architecture, a list of
/// essential packages to bootstrap, and board-specific firmware/dtb
/// packages that must be present in the sysroot for first-boot.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SbcProfile {
    /// Short board name (slug), e.g. `"rpi4"`.
    pub board: String,
    /// Human-readable board name.
    pub display_name: String,
    /// Debian architecture, e.g. `"arm64"`.
    pub arch: String,
    /// Kernel package name in the Debian/Ubuntu/SigmaOS archive.
    pub kernel_package: String,
    /// Board-specific firmware and device-tree packages.
    pub firmware_packages: Vec<String>,
    /// Base packages always included in the sysroot (beyond the debootstrap set).
    pub extra_packages: Vec<String>,
    /// U-Boot or extlinux boot script template identifier.
    pub bootloader_type: SbcBootloader,
    /// Device-tree blob filename (relative to `/boot/dtbs/`), if applicable.
    pub dtb_file: Option<String>,
}

/// The boot mechanism used by the board.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SbcBootloader {
    /// Raspberry Pi `config.txt` + `cmdline.txt` (firmware-controlled).
    RpiConfig,
    /// U-Boot with `extlinux/extlinux.conf`.
    Extlinux,
    /// U-Boot with `uEnv.txt`.
    UEnvTxt,
    /// UEFI boot (e.g. RPi5 with UEFI firmware installed).
    Uefi,
}

impl SbcBootloader {
    /// Human-readable name.
    pub fn name(self) -> &'static str {
        match self {
            Self::RpiConfig => "rpi-config",
            Self::Extlinux => "extlinux",
            Self::UEnvTxt => "uenv-txt",
            Self::Uefi => "uefi",
        }
    }
}

/// Built-in SBC profiles for common single-board computers.
///
/// Returns a profile for the given board slug, or `None` for unknown boards.
///
/// Supported board slugs:
/// - `rpi4`, `rpi5` — Raspberry Pi 4 / Pi 5
/// - `orangepi5` — Orange Pi 5 (RK3588S)
/// - `rock5b` — ROCK 5B (RK3588)
/// - `riscv64virt` — RISC-V 64-bit virtual/QEMU (riscv64 arch)
pub fn sbc_profile(board: &str) -> Option<SbcProfile> {
    match board {
        "rpi4" => Some(SbcProfile {
            board: "rpi4".into(),
            display_name: "Raspberry Pi 4 Model B".into(),
            arch: "arm64".into(),
            kernel_package: "linux-image-raspi".into(),
            firmware_packages: vec![
                "raspi-firmware".into(),
                "firmware-brcm80211".into(),
                "wireless-regdb".into(),
            ],
            extra_packages: vec!["cloud-initramfs-growroot".into(), "systemd-resolved".into()],
            bootloader_type: SbcBootloader::RpiConfig,
            dtb_file: Some("broadcom/bcm2711-rpi-4-b.dtb".into()),
        }),
        "rpi5" => Some(SbcProfile {
            board: "rpi5".into(),
            display_name: "Raspberry Pi 5".into(),
            arch: "arm64".into(),
            kernel_package: "linux-image-raspi".into(),
            firmware_packages: vec![
                "raspi-firmware".into(),
                "firmware-brcm80211".into(),
                "wireless-regdb".into(),
            ],
            extra_packages: vec!["cloud-initramfs-growroot".into()],
            bootloader_type: SbcBootloader::RpiConfig,
            dtb_file: Some("broadcom/bcm2712-rpi-5-b.dtb".into()),
        }),
        "orangepi5" => Some(SbcProfile {
            board: "orangepi5".into(),
            display_name: "Orange Pi 5 (RK3588S)".into(),
            arch: "arm64".into(),
            kernel_package: "linux-image-rockchip-rk3588".into(),
            firmware_packages: vec![
                "firmware-linux-free".into(),
                "wireless-regdb".into(),
                "u-boot-menu".into(),
            ],
            extra_packages: vec!["initramfs-tools".into()],
            bootloader_type: SbcBootloader::Extlinux,
            dtb_file: Some("rockchip/rk3588s-orangepi-5.dtb".into()),
        }),
        "rock5b" => Some(SbcProfile {
            board: "rock5b".into(),
            display_name: "ROCK 5B (RK3588)".into(),
            arch: "arm64".into(),
            kernel_package: "linux-image-rockchip-rk3588".into(),
            firmware_packages: vec![
                "firmware-linux-free".into(),
                "wireless-regdb".into(),
                "u-boot-menu".into(),
            ],
            extra_packages: vec!["initramfs-tools".into()],
            bootloader_type: SbcBootloader::Extlinux,
            dtb_file: Some("rockchip/rk3588-rock-5b.dtb".into()),
        }),
        "riscv64virt" => Some(SbcProfile {
            board: "riscv64virt".into(),
            display_name: "RISC-V 64-bit Virtual (QEMU/virt)".into(),
            arch: "riscv64".into(),
            kernel_package: "linux-image-riscv64".into(),
            firmware_packages: vec!["opensbi".into(), "u-boot-qemu".into()],
            extra_packages: vec!["initramfs-tools".into()],
            bootloader_type: SbcBootloader::UEnvTxt,
            dtb_file: None,
        }),
        _ => None,
    }
}

/// Return the list of all known board slugs.
pub fn sbc_boards() -> &'static [&'static str] {
    &["rpi4", "rpi5", "orangepi5", "rock5b", "riscv64virt"]
}

/// Build the full package list for a sysroot build: debootstrap minbase +
/// kernel + firmware + extra packages.
///
/// This list is suitable as input to [`plan_for_arch`] against the target
/// arch's Packages index.
pub fn sbc_package_list(profile: &SbcProfile) -> Vec<String> {
    let mut pkgs = vec![
        // Essential debootstrap minbase subset.
        "base-files".into(),
        "base-passwd".into(),
        "bash".into(),
        "coreutils".into(),
        "diffutils".into(),
        "e2fsprogs".into(),
        "findutils".into(),
        "grep".into(),
        "gzip".into(),
        "hostname".into(),
        "init".into(),
        "libacl1".into(),
        "libc6".into(),
        "login".into(),
        "ncurses-base".into(),
        "sed".into(),
        "sysvinit-utils".into(),
        "tar".into(),
        "util-linux".into(),
        // Networking essentials.
        "iproute2".into(),
        "iputils-ping".into(),
        "systemd-networkd".into(),
        "systemd-resolved".into(),
        "openssh-server".into(),
        // Kernel.
        profile.kernel_package.clone(),
    ];
    pkgs.extend(profile.firmware_packages.iter().cloned());
    pkgs.extend(profile.extra_packages.iter().cloned());
    pkgs
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = "Package: base-files\nVersion: 12.4\nFilename: pool/main/b/base-files/base-files_12.4_amd64.deb\nSize: 100\nDepends: libc6 (>= 2.34)\n\nPackage: libc6\nVersion: 2.36\nFilename: pool/main/g/glibc/libc6_2.36_amd64.deb\nSize: 200\nPre-Depends: libgcc-s1\n\nPackage: libgcc-s1\nVersion: 12.2\nFilename: pool/main/g/gcc/libgcc-s1_12.2_amd64.deb\nSize: 50\n\n";

    #[test]
    fn parse_index() {
        let pkgs = parse_packages(SAMPLE);
        assert_eq!(pkgs.len(), 3);
        assert_eq!(pkgs[0].name, "base-files");
        assert_eq!(pkgs[0].depends, vec!["libc6 (>= 2.34)"]);
    }

    #[test]
    fn closure_orders_deps() {
        let pkgs = parse_packages(SAMPLE);
        let plan = plan(&["base-files".into()], &pkgs).unwrap();
        let names: Vec<&str> = plan.iter().map(|p| p.name.as_str()).collect();
        // dependencies-first: libgcc-s1 (pre-dep of libc6) unpacks first
        assert_eq!(names, vec!["libgcc-s1", "libc6", "base-files"]);
    }

    #[test]
    fn continuation_lines_join_fields() {
        // Arrange — Depends wrapped across lines must merge into one field
        let text = "Package: foo\nVersion: 1.0\nDepends: liba (>= 1.0),\n libb,\n libcc1\n\n";
        let pkgs = parse_packages(text);
        assert_eq!(pkgs.len(), 1);
        assert_eq!(pkgs[0].name, "foo");
        assert_eq!(pkgs[0].depends, vec!["liba (>= 1.0)", "libb", "libcc1"]);
    }

    #[test]
    fn version_constraint_selects_candidate() {
        // Arrange — two versions; constraint admits only the newer
        let text = "Package: libx\nVersion: 1.0\nFilename: a.deb\n\nPackage: libx\nVersion: 2.0\nFilename: b.deb\n\n";
        let idx = index_by_name(&parse_packages(text));
        // Act & Assert
        assert_eq!(resolve_dep("libx (>= 1.5)", &idx).as_deref(), Some("libx"));
        let plan = dependency_closure(&["libx".into()], &idx).unwrap();
        assert_eq!(plan[0].version, "2.0");
    }

    #[test]
    fn arch_qualifier_filters() {
        // Arrange — dep only applies on arm64
        let text = "Package: foo\nVersion: 1\nFilename: f.deb\nDepends: bar [arm64] | baz\n\nPackage: bar\nVersion: 1\nFilename: b.deb\n\nPackage: baz\nVersion: 1\nFilename: z.deb\n\n";
        let idx = index_by_name(&parse_packages(text));
        // Act & Assert — amd64 skips bar, falls to baz
        assert_eq!(
            resolve_dep_arch("bar [arm64] | baz", &idx, "amd64").as_deref(),
            Some("baz")
        );
        assert_eq!(
            resolve_dep_arch("bar [arm64] | baz", &idx, "arm64").as_deref(),
            Some("bar")
        );
    }

    #[test]
    fn deb_version_ordering() {
        use std::cmp::Ordering::*;
        assert_eq!(deb_version_cmp("1.0", "1.0"), Equal);
        assert_eq!(deb_version_cmp("1.10", "1.9"), Greater);
        assert_eq!(deb_version_cmp("1:1.0", "2.0"), Greater); // epoch wins
        assert_eq!(deb_version_cmp("1.0~rc1", "1.0"), Less); // tilde pre-release
        assert_eq!(deb_version_cmp("1.0-1", "1.0-2"), Less); // revision
                                                             // Verified against `dpkg --compare-versions`:
        assert_eq!(deb_version_cmp("1.0a", "1.0.1"), Less); // '.' > letters
        assert_eq!(deb_version_cmp("1.0-0", "1.0"), Equal); // "-0" == none
        assert_eq!(deb_version_cmp("1a", "11"), Less);
    }

    #[test]
    fn alternatives_resolve() {
        let idx = index_by_name(&parse_packages(SAMPLE));
        assert_eq!(
            resolve_dep("libfoo | libc6", &idx).as_deref(),
            Some("libc6")
        );
        assert_eq!(resolve_dep("nonexistent", &idx), None);
    }

    // --- Foreign-arch / qemu-user-static tests ---------------------------

    #[test]
    fn qemu_binary_native_is_none() {
        // Arrange + Act + Assert — same host and target arch: no qemu needed.
        assert_eq!(qemu_binary_for_arch("amd64", "amd64"), None);
        assert_eq!(qemu_binary_for_arch("arm64", "arm64"), None);
    }

    #[test]
    fn qemu_binary_foreign_arch_mapping() {
        // Arrange + Act + Assert
        assert_eq!(
            qemu_binary_for_arch("amd64", "arm64"),
            Some("qemu-aarch64-static")
        );
        assert_eq!(
            qemu_binary_for_arch("amd64", "armhf"),
            Some("qemu-arm-static")
        );
        assert_eq!(
            qemu_binary_for_arch("amd64", "riscv64"),
            Some("qemu-riscv64-static")
        );
        assert_eq!(
            qemu_binary_for_arch("amd64", "ppc64el"),
            Some("qemu-ppc64le-static")
        );
        assert_eq!(
            qemu_binary_for_arch("x86_64", "arm64"),
            Some("qemu-aarch64-static")
        );
    }

    #[test]
    fn setup_qemu_native_noop() {
        // Arrange
        let dir = std::env::temp_dir().join(format!("dbs-qemu-native-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        // Act — same arch: should succeed without doing anything
        let result = setup_qemu(&dir, "amd64", "amd64").unwrap();
        // Assert
        assert!(!result); // false = nothing to do
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn setup_qemu_foreign_fails_gracefully_when_binary_absent() {
        // Arrange — use a fake target root; no qemu binary on the host path
        let dir = std::env::temp_dir().join(format!("dbs-qemu-foreign-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        // Act — arm64 on amd64, but qemu binary path is absent
        // (CI runners typically don't have qemu-user-static; this tests the error path)
        let result = setup_qemu(&dir, "amd64", "arm64");
        // Assert — either Ok(true) (binary was found and copied) or
        //          Err(...) (binary not installed) — either is acceptable.
        match result {
            Ok(true) => {
                // qemu-aarch64-static was found and copied — verify it landed
                let dest = dir.join("usr/bin/qemu-aarch64-static");
                assert!(dest.is_file(), "expected qemu binary at {}", dest.display());
            }
            Err(DebError::Extract(msg)) => {
                assert!(msg.contains("qemu-aarch64-static"), "unexpected err: {msg}");
            }
            other => panic!("unexpected result: {other:?}"),
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn host_arch_returns_nonempty_string() {
        // Arrange + Act
        let arch = host_arch();
        // Assert — must be a non-empty dpkg-style arch name
        assert!(!arch.is_empty());
        assert!(arch
            .chars()
            .all(|c| c.is_alphanumeric() || c == '_' || c == '-'));
    }

    // ─── SBC profile tests ────────────────────────────────────────────────────

    #[test]
    fn test_sbc_profile_rpi4_aaa() {
        // Arrange & Act
        let p = sbc_profile("rpi4").unwrap();
        // Assert
        assert_eq!(p.arch, "arm64");
        assert_eq!(p.bootloader_type, SbcBootloader::RpiConfig);
        assert!(p.firmware_packages.contains(&"raspi-firmware".to_string()));
        assert!(p.dtb_file.as_deref().unwrap().contains("bcm2711"));
        assert_eq!(p.bootloader_type.name(), "rpi-config");
    }

    #[test]
    fn test_sbc_profile_rpi5_aaa() {
        let p = sbc_profile("rpi5").unwrap();
        assert_eq!(p.arch, "arm64");
        assert!(p.dtb_file.as_deref().unwrap().contains("bcm2712"));
    }

    #[test]
    fn test_sbc_profile_orangepi5_aaa() {
        let p = sbc_profile("orangepi5").unwrap();
        assert_eq!(p.arch, "arm64");
        assert_eq!(p.bootloader_type, SbcBootloader::Extlinux);
        assert!(p.dtb_file.as_deref().unwrap().contains("rk3588s"));
    }

    #[test]
    fn test_sbc_profile_rock5b_aaa() {
        let p = sbc_profile("rock5b").unwrap();
        assert_eq!(p.bootloader_type, SbcBootloader::Extlinux);
        assert!(p.dtb_file.as_deref().unwrap().contains("rk3588"));
    }

    #[test]
    fn test_sbc_profile_riscv64_aaa() {
        let p = sbc_profile("riscv64virt").unwrap();
        assert_eq!(p.arch, "riscv64");
        assert_eq!(p.bootloader_type, SbcBootloader::UEnvTxt);
        assert!(p.dtb_file.is_none());
    }

    #[test]
    fn test_sbc_profile_unknown_returns_none_aaa() {
        assert!(sbc_profile("unknown_board_xyz").is_none());
    }

    #[test]
    fn test_sbc_all_boards_have_profiles_aaa() {
        // Every slug in sbc_boards() must resolve.
        for board in sbc_boards() {
            assert!(
                sbc_profile(board).is_some(),
                "missing profile for board '{board}'"
            );
        }
    }

    #[test]
    fn test_sbc_package_list_includes_kernel_and_firmware_aaa() {
        let p = sbc_profile("rpi4").unwrap();
        let pkgs = sbc_package_list(&p);
        assert!(pkgs.contains(&"linux-image-raspi".to_string()));
        assert!(pkgs.contains(&"raspi-firmware".to_string()));
        assert!(pkgs.contains(&"libc6".to_string()));
        // Must not be empty
        assert!(pkgs.len() > 10);
    }
}
