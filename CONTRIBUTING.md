# Contributing to unzip-ng

## Before you start

Open an issue before writing code for a new option or a behavior change, so the
behavior can be agreed on first. Small fixes can go straight to a pull request.

## Development setup

The code builds anywhere with a Rust toolchain of 1.93 or newer:

```sh
cargo build --release
```

Testing needs Linux with the real unzip installed at `/usr/bin/unzip`, because
the differential harness runs both sides. Without a Linux machine, use the image
CI uses:

```sh
docker run -it -v "$PWD":/src -w /src debian:trixie
```

Inside it, install the same packages as `.github/workflows/ci.yml`, and Rust:

```sh
apt-get update && apt-get install -y --no-install-recommends unzip zip curl build-essential git ca-certificates python3
curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs \
  | sh -s -- -y --profile minimal --default-toolchain stable --component clippy,rustfmt
. "$HOME/.cargo/env"
```

Then run the same gates CI runs:

```sh
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

And the differential gate:

```sh
unzip -v | head -1
dpkg -s unzip | grep ^Version
cargo build -p diffh
target/debug/diffh --oracle /usr/bin/unzip --candidate /usr/bin/unzip
```

The last command runs the real unzip on both sides, so it proves the harness
works on the machine. Run against your build with `--candidate` pointing at your
own binary; every case in `tests/cases` must come out identical.

## The compatibility rule

The real unzip defines the behavior. Every behavior change adds or updates a
case in `tests/cases`. A deliberate difference, such as a security refusal, gets
an entry in [DIFFERENCES.md](DIFFERENCES.md) with its reason.

## Clean-room rule

You may read the unzip manual and observe the binary. Do not copy Info-ZIP
source code, tables taken from its code, or manual text.

## Branches (gitflow)

- `main` holds releases only. From the first release (0.1.0) on, every commit
  on `main` is a tagged release.
- `develop` is the integration branch and the default branch.
- `feature/<short-name>` branches from `develop` and is merged back into
  `develop`.
- `release/X.Y.Z` branches from `develop` and receives only the version bump,
  the changelog and fixes. It is merged into `main`, `main` is tagged `vX.Y.Z`,
  and the branch is merged back into `develop`.
- `hotfix/X.Y.Z` branches from `main` and is merged into `main`, then
  back-merged into `develop` (or into an open `release/*` branch).

Only the maintainer merges. Feature pull requests are squash-merged; release and
hotfix pull requests use a merge commit.

## Commit messages (Conventional Commits 1.0.0)

The format is `type(scope)!: summary`, as defined by
[Conventional Commits 1.0.0](https://www.conventionalcommits.org/en/v1.0.0/).

- Types: `feat` `fix` `docs` `style` `refactor` `perf` `test` `build` `ci`
  `chore` `revert`.
- Scopes in use: `diffh`, `core`, `cli`, `deps`.
- A breaking change is marked with `!` before the colon, or with a
  `BREAKING CHANGE:` footer.
- The summary is imperative, lower case, and has no trailing period.
- Examples from this repository: `feat(diffh): add differential harness against
  the real unzip` and `fix(diffh): compare raw bytes and invoke both sides as
  unzip`.

The pull request title follows the same format, because it becomes the squash
commit. CI checks the `type(scope): summary` format of every commit subject and
of the PR title; lower case and no trailing period are the convention, checked
in review.

## Sign-off (DCO)

Every commit carries a `Signed-off-by: Name <email>` trailer, added by
`git commit -s`, certifying the
[Developer Certificate of Origin 1.1](https://developercertificate.org). To fix a
branch whose commits lack it, run `git rebase --signoff develop`. Pull requests
must be signed off. An automated DCO check will be enabled on pull requests.
There is no CLA.

## AI-assisted contributions

This project is built with AI coding agents under human review. Contributors may
use AI tools, but they own and must understand every line they submit, and the
DCO sign-off applies.

## Reporting security issues

Never report a suspected vulnerability in a public issue. See
[SECURITY.md](SECURITY.md).

## License of contributions

Licensed under either of [Apache License 2.0](LICENSE-APACHE) or [MIT
license](LICENSE-MIT) at your option.

Unless you explicitly state otherwise, any contribution intentionally submitted
for inclusion in the work by you, as defined in the Apache-2.0 license, shall be
dual licensed as above, without any additional terms or conditions.
