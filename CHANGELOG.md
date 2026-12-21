# Changelog

## Unreleased

### Fixed

- implement --resolve-only/--index, fail-fast errors, stdin decompression, and AAA tests (2026-12-19, `0e0c91c`)
- --help prints usage to stdout and exits 0 (2026-12-15, `1ff4226`)

### Changed

- fix verrevcmp to canonical dpkg algorithm (2026-12-09, `543e859`)
- Debian-fidelity fixes in dep resolution and .deb extraction (2026-12-09, `725aed1`)
- drop unused DebError import (2026-12-08, `0ee0f75`)
- drop unused imports, io::Error::other (2026-12-08, `674b525`)
- Packages index parse, dep closure, deb fetch/extract (2026-12-08, `b5174ee`)
