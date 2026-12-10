# Changelog

All notable changes to this project will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to
[Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

### Added

- Cargo workspace with the `unzip-ng`, `unzip-ng-core` and `diffh` crates.
- `diffh`, a differential harness against the real unzip that compares raw
  bytes.
- Reproducible zip fixtures and 22 core differential cases.
- CI on `debian:trixie` with the differential gate, cargo-deny and cargo-audit.
