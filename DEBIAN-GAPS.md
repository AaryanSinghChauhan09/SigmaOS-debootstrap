# SigmaOS-debootstrap — Gaps to Become a Complete Debian Linux Distribution Component

> **Component:** `SigmaOS-debootstrap` · **Language:** `rust` · **Declared Status:** `Implemented`
> **Description:** Base system builder: Packages index resolution, .deb download/extract, apt sources, foreign-arch via qemu-user-static; ARM SBC cross-compilation sysroot profiles (RPi4/5, OrangePi5, Rock5B, RISC-V)

## Current Debian-Track Readiness Snapshot

- **`.deb` Builder (`scripts/build-deb.sh` / `debian/control`):** Present
- **Registered in `SigmaOS-pkgs-deb` (`trixie-sigmaos`):** Yes
- **`debian/` Packaging Metadata:** Present
- **Tests (`tests/` or inline):** Present
- **CI Workflows (`.github/workflows/`):** Present
- **Wiki Staging (`wiki/Home.md`):** Present
- **Rust Memory Safety:** Enforced (`#![forbid(unsafe_code)]`)
- **Contract Provides:** `sigmaos-debootstrap`, `foreign-arch-bootstrap`, `qemu-user-static-setup`, `sbc-profiles`, `arm-sbc-sysroot`
- **Next Declared Milestone:** debootstrap second-stage (chroot dpkg --configure -a); sbc_profile exposed in sigmaos-debootstrap CLI; auto-detect from DT compatible string

## Gaps to Fill for Full Debian Distribution Parity

- [ ] **Clean-room `piuparts` & `autopkgtest` (DEP-8):** Verify install -> upgrade -> purge lifecycle in a clean `debian:trixie` chroot (`piuparts`) and add `debian/tests/control` smoke tests.
- [ ] **Reproducible build & multiarch parity:** Verify deterministic output with pinned `SOURCE_DATE_EPOCH` and cross-build parity for both `amd64` and `arm64`.

## References

- [SigmaOS Debian Edition & Packaging Guide](https://github.com/AaryanSinghChauhan09/SigmaOS/wiki/Debian-Edition-And-Packaging-Guide)
- [SigmaOS Debian & Derivatives Gap Analysis](https://github.com/AaryanSinghChauhan09/SigmaOS/wiki/Debian-And-Derivatives-Gap-Analysis)
- [SigmaOS-pkgs-deb Overlay](https://github.com/AaryanSinghChauhan09/SigmaOS-pkgs-deb)
- [SigmaOS-ISO Live & Installer](https://github.com/AaryanSinghChauhan09/SigmaOS-ISO)
