# SigmaOS-debootstrap

Base system builder: Packages index resolution, .deb download/extract, apt sources

**Status:** Implemented · stability `beta` · rust · GPL-3.0-or-later

## Component Contract

- **Provides:** `sigmaos-debootstrap`
- **Depends on:** none declared
- **Test evidence:** `cargo test`
- **Next milestone:** debootstrap stages + qemu-user foreign arch

## Overview

Base system builder for the SigmaOS Debian track: resolves a package
set against a Debian archive `Packages` index, downloads the `.deb`s,
and extracts them into a target rootfs — a minimal debootstrap-style
bootstrap without needing `debootstrap` itself.

- **Category:** System
- **Language:** Rust
- **Provides:** `sigmaos-debootstrap`

## Pipeline

1. **Index** — fetches `dists/<suite>/<component>/binary-<arch>/Packages.gz`
   (or `.xz`) from the mirror, or reads a local file via `--index`.
   Cached under `<target>/.debootstrap-cache/`.
2. **Resolve** — `dependency_closure` walks `Depends`/`Pre-Depends`
   (version constraints, `|` alternatives, arch qualifiers like
   `amd64`, `any`, `all`) from the requested root packages.
3. **Fetch + extract** — downloads each `.deb` and extracts `data.tar`
   into the target (`extract_deb` handles the `ar` + tar layers).
4. **Configure** — writes the target's `apt` sources via
   `write_apt_config` so the rootfs can `apt` normally afterwards.

`--resolve-only` stops after step 2 and prints `name version filename`
per package — useful for auditing plans without network installs.

## CLI

```
sigmaos-debootstrap --suite SUITE --target DIR \
    [--mirror URL] [--component main] [--arch amd64] \
    [--resolve-only] [--index FILE] PACKAGE...
```

```sh
sigmaos-debootstrap --suite trixie --target /srv/rootfs \
    --mirror http://deb.debian.org/debian base-files bash coreutils
```

Defaults: `--suite trixie`, `--mirror https://deb.debian.org/debian`,
`--component main`, `--arch amd64`.

## Library surface

`parse_packages`, `index_by_name`, `split_alternatives`,
`arch_matches`, `deb_version_cmp`, `satisfies_constraint`,
`dependency_closure[_arch]`, `download_deb`, `extract_deb`,
`write_apt_config`, `plan[_for_arch]` — all pure/testable; the CLI is a
thin driver over them.

## Build & Test

```sh
cargo build
cargo test
cargo clippy -- -D warnings
cargo fmt --check
```

Part of the SigmaOS multi-repository component ecosystem.

## What's next

- Declared next milestone: debootstrap stages + qemu-user foreign arch
- Harden edge cases, extend differential tests against the reference behavior, and wire the component into the ISO image / dependent suites.
- Agent entry points: `AGENTS.md` (rules), `STATUS.md` (current state + fleet connections), `COMPONENT.toml` (contract), `wiki/` (full docs).

## See Also

- [SigmaOS-mmdebstrap](https://github.com/AaryanSinghChauhan09/SigmaOS-mmdebstrap) — Builds a Debian-compatible root filesystem by acquiring and installing a selected base package set
- [SigmaOS-apt](https://github.com/AaryanSinghChauhan09/SigmaOS-apt) — apt wrapper
- [SigmaOS-dpkg](https://github.com/AaryanSinghChauhan09/SigmaOS-dpkg) — dpkg database tools
- [SigmaOS-ISO](https://github.com/AaryanSinghChauhan09/SigmaOS-ISO) — Debian live image + installer

## Links

- [Repository](https://github.com/AaryanSinghChauhan09/SigmaOS-debootstrap)
- [README](../README.md) · [AGENTS](../AGENTS.md) · [COMPONENT.toml](../COMPONENT.toml)
- [SigmaOS Fleet Registry](https://github.com/AaryanSinghChauhan09/SigmaOS)
- [SigmaOS Documentation](https://github.com/AaryanSinghChauhan09/SigmaOS/wiki)
