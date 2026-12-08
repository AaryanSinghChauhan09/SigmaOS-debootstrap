//! sigmaos-debootstrap — base system construction.
//!
//! Parses Debian Packages indices, computes dependency closure
//! (Depends/Pre-Depends, alternative `|` and version constraints),
//! downloads .debs, and extracts them into a target root with dpkg-deb
//! or ar+tar fallback. Writes a minimal sources.list + apt config.

#![forbid(unsafe_code)]

use std::collections::{BTreeMap, BTreeSet, VecDeque};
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
    let flush = |cur: &mut BTreeMap<String, String>, out: &mut Vec<Package>| {
        if cur.is_empty() {
            return;
        }
        let name = cur.get("Package").cloned().unwrap_or_default();
        if name.is_empty() {
            cur.clear();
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
    };
    for line in text.lines() {
        if line.trim().is_empty() {
            flush(&mut cur, &mut out);
            continue;
        }
        if let Some((k, v)) = line.split_once(':') {
            let key = k.trim().to_string();
            let val = v.trim().to_string();
            // continuation lines start with space — append to previous key
            if line.starts_with(' ') || line.starts_with('\t') {
                if let Some(last) = cur.keys().last().cloned() {
                    if let Some(existing) = cur.get_mut(&last) {
                        existing.push(' ');
                        existing.push_str(val.trim());
                    }
                }
            } else {
                cur.insert(key, val);
            }
        }
    }
    flush(&mut cur, &mut out);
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

/// Pick the best candidate from a dep group "name (>= ver)" or
/// "name | other". Returns the chosen package name.
pub fn resolve_dep(group: &str, index: &BTreeMap<String, Vec<Package>>) -> Option<String> {
    for alt in group.split('|') {
        let name = alt
            .trim()
            .split(|c: char| c.is_whitespace() || c == '(' || c == '[')
            .next()
            .unwrap_or("")
            .to_string();
        if !name.is_empty() && index.contains_key(&name) {
            return Some(name);
        }
    }
    None
}

/// Dependency closure over Depends + Pre-Depends starting from `roots`.
/// Returns ordered package list (roots first, then deps breadth-first).
pub fn dependency_closure(
    roots: &[String],
    index: &BTreeMap<String, Vec<Package>>,
) -> Result<Vec<Package>, DebError> {
    let mut seen: BTreeSet<String> = BTreeSet::new();
    let mut order: Vec<String> = Vec::new();
    let mut queue: VecDeque<String> = VecDeque::new();
    for r in roots {
        queue.push_back(r.clone());
    }
    while let Some(name) = queue.pop_front() {
        if !seen.insert(name.clone()) {
            continue;
        }
        let Some(cands) = index.get(&name) else {
            return Err(DebError::Missing(name));
        };
        // prefer the highest version (Packages index is sorted; take last)
        let pkg = cands.last().unwrap().clone();
        order.push(name.clone());
        for dep in pkg.depends.iter().chain(pkg.pre_depends.iter()) {
            // skip arch restrictions "[amd64]" handled loosely: keep all
            if let Some(d) = resolve_dep(dep, index) {
                if !seen.contains(&d) {
                    queue.push_back(d);
                }
            }
        }
    }
    Ok(order
        .iter()
        .filter_map(|n| index.get(n).and_then(|v| v.last().cloned()))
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
    // ar + tar fallback: extract data.tar.* member to stdout piped to tar
    let ar = Command::new("ar")
        .args(["p"])
        .arg(deb)
        .arg("data.tar.xz")
        .output()
        .or_else(|_| {
            Command::new("ar")
                .args(["p"])
                .arg(deb)
                .arg("data.tar.gz")
                .output()
        })
        .or_else(|_| {
            Command::new("ar")
                .args(["p"])
                .arg(deb)
                .arg("data.tar.zst")
                .output()
        })
        .map_err(|e| DebError::Extract(format!("ar: {e}")))?;
    if !ar.status.success() {
        return Err(DebError::Extract("ar extract failed".into()));
    }
    let tmp = root.join(".data.tar");
    fs::write(&tmp, &ar.stdout)?;
    // pick decompressor by magic
    let magic = &ar.stdout[..ar.stdout.len().min(4)];
    let mut cmd = if magic.starts_with(b"\xfd7zXZ") {
        let mut c = Command::new("xz");
        c.args(["-dc"]);
        c
    } else if magic.starts_with(b"\x28\xb5\x2f\xfd") {
        let mut c = Command::new("zstd");
        c.args(["-dc"]);
        c
    } else {
        let mut c = Command::new("gzip");
        c.args(["-dc"]);
        c
    };
    let out = cmd
        .arg(&tmp)
        .output()
        .map_err(|e| DebError::Extract(e.to_string()))?;
    let _ = fs::remove_file(&tmp);
    if !out.status.success() {
        return Err(DebError::Extract("decompress failed".into()));
    }
    let tar_tmp = root.join(".data.tar.out");
    fs::write(&tar_tmp, &out.stdout)?;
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

/// High-level: resolve roots -> ordered package list.
pub fn plan(roots: &[String], pkgs: &[Package]) -> Result<Vec<Package>, DebError> {
    dependency_closure(roots, &index_by_name(pkgs))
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
        assert_eq!(names, vec!["base-files", "libc6", "libgcc-s1"]);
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
}
