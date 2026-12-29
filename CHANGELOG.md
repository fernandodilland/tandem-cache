# Changelog

All notable changes to this project are documented here. The format is based on
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and this project adheres
to [Semantic Versioning](https://semver.org/).

## [Unreleased]

## [1.0.0] - 2026-12-29

First release.

### Added

- `TandemCache`, a cache in memory and in Valkey or Redis.
- Copies in memory that the server keeps up to date.
- One loader at a time, within a process and between processes.
- Early loads when the server takes longer than usual.

[Unreleased]: https://github.com/fernandodilland/tandem-cache/compare/v1.0.0...HEAD
[1.0.0]: https://github.com/fernandodilland/tandem-cache/releases/tag/v1.0.0
