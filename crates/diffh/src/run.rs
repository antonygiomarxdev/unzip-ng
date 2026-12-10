//! Running one side (oracle or candidate) of one case in a fresh run dir.

use std::fs::{File, FileTimes, Permissions};
use std::io::{self, Write};
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use crate::case::{Case, substitute};
use crate::tree::{self, Entry};

/// Prefill mtime: 2020-01-02 03:04:04 UTC, so a prefilled file never looks
/// like one this run wrote, and the tool must leave it as it is.
const PREFILL_MTIME: Duration = Duration::from_secs(1_577_934_244);

/// Both sides get a temp dir with the same prefix: same path length keeps
/// messages that reference the path comparable.
const BIN_PREFIX: &str = "diffh-bin-";
const RUN_PREFIX: &str = "diffh-run-";

pub struct Run {
    pub exit: Option<i32>,
    pub stdout: String,
    pub stderr: String,
    pub tree: Vec<Entry>,
}

pub fn execute(case: &Case, binary: &Path, fixtures: &Path) -> Result<Run, String> {
    let fixture = fixtures.join(&case.fixture);
    if !fixture.is_file() {
        return Err(format!(
            "case {:?}: fixture {} not found",
            case.name,
            fixture.display()
        ));
    }
    let side_bin = binary
        .canonicalize()
        .map_err(|e| format!("{}: {e}", binary.display()))?;

    let bin_dir = tempdir(BIN_PREFIX)?;
    let run_dir = tempdir(RUN_PREFIX)?;
    let run_path = run_dir.path();

    // argv[0] must be `unzip` on both sides, so run a symlink of that name
    // pointing at this side's binary.
    let program = bin_dir.path().join("unzip");
    std::os::unix::fs::symlink(&side_bin, &program).map_err(iof)?;

    // The window opens before the run dir is filled, so a mtime the harness
    // itself sets to "now" (a prefill parent dir) counts as a run-clock mtime.
    let started = SystemTime::now();
    std::fs::copy(&fixture, run_path.join(&case.fixture)).map_err(iof)?;
    for (name, text) in &case.prefill {
        prefill(run_path, name, text)?;
    }

    let zip = run_path.join(&case.fixture).to_string_lossy().into_owned();
    let dir = run_path.join("out").to_string_lossy().into_owned();

    let mut command = Command::new(&program);
    for arg in &case.args {
        command.arg(substitute(arg, &zip, &dir));
    }
    let mut child = command
        .current_dir(run_path)
        .env_clear()
        .env("PATH", "/usr/bin:/bin")
        .env("LANG", "C.UTF-8")
        .env("TZ", "UTC")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(iof)?;
    if let Some(mut stdin) = child.stdin.take() {
        stdin.write_all(case.stdin.as_bytes()).map_err(iof)?;
    }
    let output = child.wait_with_output().map_err(iof)?;
    let finished = SystemTime::now();

    let root = run_path.to_string_lossy();
    Ok(Run {
        exit: output.status.code(),
        stdout: sanitize(&output.stdout, &root),
        stderr: sanitize(&output.stderr, &root),
        tree: tree::snapshot(run_path, &run_path.join(&case.fixture), (started, finished))?,
    })
}

/// Create one prefilled file: parent dirs, text, mode 0644 and a fixed mtime.
fn prefill(run_path: &Path, name: &str, text: &str) -> Result<(), String> {
    let path = run_path.join(name);
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(iof)?;
    }
    let mut file = File::create(&path).map_err(iof)?;
    file.write_all(text.as_bytes()).map_err(iof)?;
    file.set_permissions(Permissions::from_mode(0o644))
        .map_err(iof)?;
    file.set_times(FileTimes::new().set_modified(UNIX_EPOCH + PREFILL_MTIME))
        .map_err(iof)?;
    Ok(())
}

/// Replace this side's run dir path with `<RUN>`, so two runs in two temp dirs
/// say the same thing.
fn sanitize(bytes: &[u8], root: &str) -> String {
    let needle = root.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut rest = bytes;
    while let Some(at) = rest
        .windows(needle.len())
        .position(|window| window == needle)
    {
        out.extend_from_slice(&rest[..at]);
        out.extend_from_slice(b"<RUN>");
        rest = &rest[at + needle.len()..];
    }
    out.extend_from_slice(rest);
    String::from_utf8_lossy(&out).into_owned()
}

fn tempdir(prefix: &str) -> Result<tempfile::TempDir, String> {
    tempfile::Builder::new()
        .prefix(prefix)
        .tempdir()
        .map_err(iof)
}

fn iof(error: io::Error) -> String {
    format!("i/o: {error}")
}

#[cfg(test)]
mod tests {
    use super::sanitize;

    #[test]
    fn replaces_every_run_dir_mention() {
        let text =
            b"Archive:  /tmp/diffh-run-ab12cd/basic.zip\n  /tmp/diffh-run-ab12cd/out/a.txt\n";
        assert_eq!(
            sanitize(text, "/tmp/diffh-run-ab12cd"),
            "Archive:  <RUN>/basic.zip\n  <RUN>/out/a.txt\n"
        );
    }

    #[test]
    fn keeps_text_without_the_run_dir_untouched() {
        let text = "  inflating: a.txt\n".as_bytes();
        assert_eq!(
            sanitize(text, "/tmp/diffh-run-ab12cd"),
            "  inflating: a.txt\n"
        );
    }
}
