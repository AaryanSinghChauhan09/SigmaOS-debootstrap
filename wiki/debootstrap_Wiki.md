# SigmaOS-debootstrap Component Wiki

Base system builder: Packages index resolution, .deb download/extract, apt sources

## Overview

SigmaOS-debootstrap is a SigmaOS component. **Language:** rust · **Tier:** 3 · **Stability:** beta

**Provides:** `sigmaos-debootstrap`

**Depends on:** (none)

**License:** GPL-3.0-or-later · **Maturity:** Implemented

**Test evidence:** cargo test

## Engineering principles

SigmaOS components follow fleet-wide rules: single responsibility,
fail-fast errors, secure defaults, SOLID/GRASP, DRY/KISS/YAGNI,
AAA + FIRST testing, SigmaOS identity only, GPL-3.0-or-later, and
`#![forbid(unsafe_code)]` outside kernel/driver modules.

## Development & verification

Run the build/test/lint gates before committing:

```sh
cargo build
cargo test
cargo clippy -- -D warnings
cargo fmt --check
```

See `AGENTS.md` and `COMPONENT.toml` for the full contract and agent rules.

## Roadmap

**Next milestone:** debootstrap stages + qemu-user foreign arch

## Debian-Track Readiness (Debian/Mint-style stability)

`sigmaos-debootstrap` is the SigmaOS analogue of Debian `debootstrap`:

- [ ] Signed `.deb` publish into `trixie-sigmaos` via `SigmaOS-pkgs-deb/scripts/publish-deb.sh` (maintainer GPG key `SIGMAOS_DEB_SIGN_KEY` from CI secrets).
- [ ] Repo served over HTTPS at `SIGMAOS_DEB_REPO_URL`; referenced when building the Debian live image.
- [ ] Installed-system verification on clean trixie: `apt install sigmaos-debootstrap`; `piuparts` install/upgrade and `autopkgtest` smoke green in CI.
- [ ] Differential tests vs Debian `debootstrap` current as point releases land; bump `COMPONENT.toml` `next_milestone` when a gate flips.

## Maintenance & R&D (Debian-like stability)

- Track Debian `debootstrap` stable releases and backport safe bootstrap semantics compatible with SigmaOS identity.
- Maintain a compatibility matrix: every debootstrap stage vs. Debian reference behavior, with exit-code fidelity notes.
- Regression watch: run bootstrap tests on every Debian point release in CI; record results in `wiki/Regression-matrix.md`.
- Research: reproducible rootfs extraction (deterministic timestamps, content-addressed package sets) for bit-identical target systems.

## See Also

- [Home](Home.md)
- [SigmaOS connector](https://github.com/AaryanSinghChauhan09/SigmaOS) — fleet registry and hub

---

*This page summarizes registry metadata; implementation details are established from the component repository's source, CI, and release evidence.*
