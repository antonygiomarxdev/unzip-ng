# unzip-ng

[![CI](https://github.com/antonygiomarxdev/unzip-ng/actions/workflows/ci.yml/badge.svg)](https://github.com/antonygiomarxdev/unzip-ng/actions/workflows/ci.yml)
[![License: MIT OR Apache-2.0](https://img.shields.io/badge/license-MIT%20OR%20Apache--2.0-blue)](#license)

unzip-ng is a Rust implementation of `unzip`, compatible with Debian's Info-ZIP
unzip 6.0, with compatibility measured by differential tests against the real
binary.

## Status

Pre-release. Not for production, and not yet a drop-in replacement.

Milestone M1 is done: a differential harness plus 22 core cases that produce
identical results against Debian trixie's `unzip 6.0-29+deb13u1` in CI. Next is
M2, core extraction.

## Why

Info-ZIP UnZip 6.0 is from 2009 and has had no release since; the distributions
carry the security patches. See the [Debian security tracker for
unzip](https://security-tracker.debian.org/tracker/unzip).

## How compatibility is measured

`diffh` runs each case in `tests/cases` against `/usr/bin/unzip` and against
unzip-ng, and compares the raw bytes of stdout, stderr and the exit status, plus
the files written (content hash, type, mode, mtime, symlink target). CI runs the
gate in `debian:trixie`.

Intentional differences from the real binary are listed in
[DIFFERENCES.md](DIFFERENCES.md).

## Security

unzip-ng processes untrusted archives, so it aims to be safe by default: no
writes outside the target directory, and limits against zip bombs. See
[SECURITY.md](SECURITY.md) for the policy and how to report a problem.

## Building

```sh
cargo build --release
```

The minimum supported Rust version is 1.93. Tests need Linux with unzip
installed, or the `debian:trixie` container; see [CONTRIBUTING.md](CONTRIBUTING.md).

## Contributing

Read [CONTRIBUTING.md](CONTRIBUTING.md) and the
[Code of Conduct](CODE_OF_CONDUCT.md). Development is gitflow: pull requests
target `develop`. Commit messages and pull request titles follow
[Conventional Commits](https://www.conventionalcommits.org/en/v1.0.0/).
Contributions are signed off under the
[Developer Certificate of Origin (DCO)](https://developercertificate.org).

## License

Licensed under either of [Apache License 2.0](LICENSE-APACHE) or [MIT
license](LICENSE-MIT) at your option.

Unless you explicitly state otherwise, any contribution intentionally submitted
for inclusion in the work by you, as defined in the Apache-2.0 license, shall be
dual licensed as above, without any additional terms or conditions.
