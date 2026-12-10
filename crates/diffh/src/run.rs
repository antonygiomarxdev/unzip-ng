//! Running one side (oracle or candidate) of one case in a fresh run dir.

use std::fs::{File, FileTimes, Permissions};
use std::io::{self, Write};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::PermissionsExt;
use std::os::unix::process::{CommandExt, ExitStatusExt};
use std::path::Path;
use std::process::{Command, ExitStatus, Stdio};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use crate::case::{Case, substitute};
use crate::tree::{self, Entry};

/// Prefill mtime: 2020-01-02 03:04:10 UTC, so a kept prefill file is told
/// apart from an extracted one by its mtime, and the tool must leave it as it
/// is.
const PREFILL_MTIME: Duration = Duration::from_secs(1_577_934_250);

/// Both sides get a temp dir with the same prefix: same path length keeps
/// messages that reference the path comparable.
const BIN_PREFIX: &str = "diffh-bin-";
const RUN_PREFIX: &str = "diffh-run-";

/// How one side ended: an exit code, or the signal that killed it.  Two runs
/// killed by different signals differ as much as two different exit codes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status {
    Code(i32),
    Signal(i32),
}

impl Status {
    fn of(status: ExitStatus) -> Status {
        match (status.code(), status.signal()) {
            (Some(code), _) => Status::Code(code),
            (None, Some(signal)) => Status::Signal(signal),
            (None, None) => Status::Signal(0),
        }
    }
}

impl std::fmt::Display for Status {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Status::Code(code) => write!(f, "exit {code}"),
            Status::Signal(signal) => write!(f, "signal {signal}"),
        }
    }
}

pub struct Run {
    pub status: Status,
    /// Raw bytes: normalizing them would hide a real difference.
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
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
    // The symlink path is what runs, but argv[0] must be `unzip` on both
    // sides, as it is for a user typing the command.
    command.arg0("unzip");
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
    // Feed stdin from its own thread: a child that exits without reading it
    // would otherwise fail this side with EPIPE instead of being compared.
    let stdin = child.stdin.take();
    let input = case.stdin.clone().into_bytes();
    let writer = std::thread::spawn(move || {
        let Some(mut stdin) = stdin else {
            return Ok(());
        };
        match stdin.write_all(&input) {
            Err(error) if error.kind() != io::ErrorKind::BrokenPipe => Err(error),
            _ => Ok(()),
        }
    });
    let output = child.wait_with_output().map_err(iof)?;
    writer
        .join()
        .map_err(|_| "i/o: the stdin writer panicked".to_string())?
        .map_err(iof)?;
    let finished = SystemTime::now();

    Ok(Run {
        status: Status::of(output.status),
        stdout: sanitize(&output.stdout, run_path),
        stderr: sanitize(&output.stderr, run_path),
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

/// Replace every mention of this side's run dir path with `<RUN>`, so two runs
/// in two temp dirs say the same thing.  Bytes stay bytes: a lossy conversion
/// here would make `x\xff` and `x\xfe` compare equal.
fn sanitize(bytes: &[u8], root: &Path) -> Vec<u8> {
    let needle = root.as_os_str().as_bytes();
    if needle.is_empty() {
        return bytes.to_vec();
    }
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
    out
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
    use std::path::Path;

    use super::{Status, sanitize};

    #[test]
    fn replaces_every_run_dir_mention() {
        let text =
            b"Archive:  /tmp/diffh-run-ab12cd/basic.zip\n  /tmp/diffh-run-ab12cd/out/a.txt\n";
        assert_eq!(
            sanitize(text, Path::new("/tmp/diffh-run-ab12cd")),
            b"Archive:  <RUN>/basic.zip\n  <RUN>/out/a.txt\n"
        );
    }

    #[test]
    fn keeps_text_without_the_run_dir_untouched() {
        let text = b"  inflating: a.txt\n";
        assert_eq!(
            sanitize(text, Path::new("/tmp/diffh-run-ab12cd")),
            b"  inflating: a.txt\n"
        );
    }

    #[test]
    fn keeps_bytes_that_are_not_utf8_distinct() {
        let root = Path::new("/tmp/diffh-run-ab12cd");
        assert_ne!(sanitize(b"x\xff\n", root), sanitize(b"x\xfe\n", root));
        assert_eq!(sanitize(b"x\xff\n", root), b"x\xff\n");
    }

    #[test]
    fn replaces_the_run_dir_inside_non_utf8_bytes() {
        let root = Path::new("/tmp/diffh-run-ab12cd");
        assert_eq!(
            sanitize(b"/tmp/diffh-run-ab12cd/out/a\xff\n", root),
            b"<RUN>/out/a\xff\n"
        );
    }

    #[test]
    fn tells_signals_and_exit_codes_apart() {
        assert_ne!(Status::Signal(15), Status::Signal(9));
        assert_ne!(Status::Code(1), Status::Signal(1));
        assert_eq!(Status::Signal(15).to_string(), "signal 15");
        assert_eq!(Status::Code(0).to_string(), "exit 0");
    }
}
