# SigmaOS-debootstrap Wiki

Welcome to the SigmaOS-debootstrap documentation.

Base system builder: Packages index resolution, .deb download/extract, apt sources.

## Pages

- [debootstrap_Wiki](debootstrap_Wiki.md)

## Quick links

- [README](../README.md) — quick-start and usage
- [COMPONENT.toml](../COMPONENT.toml) — SigmaOS component metadata
- [STATUS.md](../STATUS.md) — component status and agent notes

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
