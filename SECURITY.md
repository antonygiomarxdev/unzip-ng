# Security policy

## Supported versions

Before 0.1, only the `develop` branch is supported. After that, only the latest
release is. For a package shipped by a distribution, ask that distribution.

## Reporting a vulnerability

Do not open a public issue. Report privately through GitHub's private
vulnerability reporting at
https://github.com/antonygiomarxdev/unzip-ng/security/advisories/new, or email
`TODO(owner): security contact email`.

Include:

- the unzip-ng version or the commit;
- the archive, or a script that builds it;
- the exact command you ran;
- what happened, and what you expected;
- whether Info-ZIP unzip is also affected (`unzip -v | head -1`).

## Scope

unzip-ng is a local tool that processes untrusted archives.

In scope:

- files written or modified outside the extraction directory (`..`, absolute
  paths, symlink escape);
- resource exhaustion that bypasses our limits (zip bombs, overlapping entries);
- panics, hangs or crashes on crafted archives;
- terminal escape sequences printed from entry names;
- setuid or setgid bits kept without `-K`.

Out of scope:

- the weakness of ZipCrypto, which is supported for compatibility;
- a `-P` password being visible in the process list or the shell history;
- bugs that are only in Info-ZIP unzip; report those to your distribution.

## Coordinated disclosure

We follow coordinated vulnerability disclosure. If Info-ZIP unzip is affected as
well, we coordinate with the Debian and Ubuntu security teams. Fixes are
published as GitHub Security Advisories, and to RustSec once the crates are on
crates.io.
