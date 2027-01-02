# SigmaOS-debootstrap — Development Plan

> **Last Updated:** 2027-01-02 · **Domain:** Live Image, Installer, Preseed & First-Run Polish · **Maturity:** `Implemented`

## 1. Current State & Contract

- **Description:** Base system builder: Packages index resolution, .deb download/extract, apt sources, foreign-arch via qemu-user-static; ARM SBC cross-compilation sysroot profiles (RPi4/5, OrangePi5, Rock5B, RISC-V)
- **Language / Scope:** `Rust` (2 source files, 1221 non-empty LOC, 1 test files)
- **Provides:** `sigmaos-debootstrap`, `foreign-arch-bootstrap`, `qemu-user-static-setup`, `sbc-profiles`, `arm-sbc-sysroot`
- **Depends On:** None declared
- **Test Evidence:** cargo test: 20 lib + 2 integration tests green; fmt/clippy clean; SBC profiles: rpi4/rpi5/orangepi5/rock5b/riscv64virt (arch/bootloader/dtb/package-list); --foreign flag for arm64/armhf/riscv64/ppc64el/s390x on amd64 host

## 2. Open-Source OS Parity Benchmarks

External distributions are referenced strictly as engineering benchmarks; shipped `SigmaOS-debootstrap` code and docs remain 100% SigmaOS-branded (`GPL-3.0-or-later`).

- **Fleet Domain Benchmarks:** Debian debian-installer/live-build/mmdebstrap, LMDE/Linux Mint welcome/mintstick/mintlocale, Ubuntu/Pop!_OS HWE & PipeWire, Tails ephemeral /run credentials, MX Linux live persistence.
- **Debian / Stable Baseline:** Debian `live-build`, `mmdebstrap`, `debian-installer` `preseed.cfg`, and `trixie` suite pinning
- **Cross-Distro Inspiration:** Mint `live-installer`/`mintstick`, Pop!_OS `popsicle`/recovery refresh, Bodhi minimal low-RAM, and Kali read-only forensic boot
- **Domain Engineering Rule:** Pin `trixie`, hold live credentials only in volatile `/run`, support UEFI+BIOS dual boot, and default disk writes to `--dry-run`.

## 3. Phased Development Roadmap

### Phase 1 — Active Milestone
- debootstrap second-stage (chroot dpkg --configure -a); sbc_profile exposed in sigmaos-debootstrap CLI; auto-detect from DT compatible string

### Phase 2 — Open-Source OS Parity & Hardening
- Verify `--dry-run`, `--json`, and preseed/partition validation tests (including malformed inputs).
- Confirm `make debian-audit` and `SigmaOS-ISO` hygiene checks pass.
- Document QEMU UEFI/BIOS boot-to-install verification evidence in `STATUS.md` and `wiki/`.

### Phase 3 — Fleet Integration & Release Readiness
- Keep `COMPONENT.toml` (`provides`/`depends_on`) and `tools-sigmaos.sh` synced with `SigmaOS/COMPONENTS.toml`.
- Maintain AAA + FIRST unit and `tests/` CLI integration tests (including deterministic failure-path tests).
- Sync `STATUS.md`, `CHANGELOG.md`, and `wiki/` to `origin/main` and `<repo>.wiki.git`.

## 4. Verification Gate

```sh
cargo fmt --all -- --check
cargo clippy --all-targets --all-features -- -D warnings
cargo build
cargo test
```

## 5. See Also

- [Home](Home.md)
- [README](../README.md) · [STATUS](../STATUS.md) · [COMPONENT.toml](../COMPONENT.toml)
- [Future Plan: Linux & BSD Parity](https://github.com/AaryanSinghChauhan09/SigmaOS/wiki/Future-Plan-Linux-and-BSD-Parity)
- [Competitor Parity & Gap Matrix](https://github.com/AaryanSinghChauhan09/SigmaOS/wiki/Competitor-Parity-And-Gap-Matrix)
