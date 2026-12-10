//! The run dir snapshot the two sides are compared on.

use std::fs::File;
use std::io;
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

use sha2::{Digest, Sha256};
use walkdir::WalkDir;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    File,
    Dir,
    Symlink,
    Other,
}

impl Kind {
    fn label(self) -> &'static str {
        match self {
            Kind::File => "file",
            Kind::Dir => "dir",
            Kind::Symlink => "symlink",
            Kind::Other => "other",
        }
    }
}

/// An mtime is either fixed -- from the archive, from the prefill -- or it was
/// set by the run clock itself.  The second kind says nothing about the tool
/// (a `-d out` dir always carries the time of the run, and two runs of the same
/// tool land on different seconds), so it is recorded as `Run` and two runs
/// that both land there compare equal.  A fixed mtime is always compared
/// exactly: a tool that stamps an archive time where the other leaves the run
/// clock still fails.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mtime {
    Fixed(i64),
    Run,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    /// Path relative to the run dir, `/` separated, as raw bytes: a lossy
    /// conversion would make two different names compare equal.
    pub path: Vec<u8>,
    pub kind: Kind,
    pub mode: u32,
    pub mtime: Mtime,
    /// sha256 of the content, files only.
    pub hash: Option<String>,
    /// Link target, symlinks only, as raw bytes.
    pub target: Option<Vec<u8>>,
}

impl Entry {
    /// Lossy on purpose: this text is only ever printed to show a difference.
    pub fn describe(&self) -> String {
        let mtime = match self.mtime {
            Mtime::Fixed(secs) => secs.to_string(),
            Mtime::Run => "run".to_string(),
        };
        let mut text = format!(
            "{} {} mode {:04o} mtime {mtime}",
            String::from_utf8_lossy(&self.path),
            self.kind.label(),
            self.mode
        );
        if let Some(hash) = &self.hash {
            text.push_str(&format!(" sha256 {}", &hash[..16]));
        }
        if let Some(target) = &self.target {
            text.push_str(&format!(" -> {}", String::from_utf8_lossy(target)));
        }
        text
    }
}

/// Snapshot everything in `root`, skipping the fixture copy (the input, not an
/// output) and the run dir itself.  Symlinks are not followed.  An mtime inside
/// `run_window` was set by the run clock: see [`Mtime`].
pub fn snapshot(
    root: &Path,
    fixture: &Path,
    run_window: (SystemTime, SystemTime),
) -> Result<Vec<Entry>, String> {
    let mut entries = Vec::new();
    for item in WalkDir::new(root).follow_links(false) {
        let item = item.map_err(|e| format!("walk {}: {e}", root.display()))?;
        let path = item.path();
        if path == root || path == fixture {
            continue;
        }
        entries.push(entry(root, path, run_window)?);
    }
    entries.sort_by(|a, b| a.path.cmp(&b.path));
    Ok(entries)
}

fn entry(root: &Path, path: &Path, run_window: (SystemTime, SystemTime)) -> Result<Entry, String> {
    let meta = std::fs::symlink_metadata(path).map_err(|e| iof(path, &e))?;
    let kind = if meta.file_type().is_symlink() {
        Kind::Symlink
    } else if meta.file_type().is_dir() {
        Kind::Dir
    } else if meta.file_type().is_file() {
        Kind::File
    } else {
        Kind::Other
    };
    let modified = meta.modified().map_err(|e| iof(path, &e))?;
    let mtime = if modified >= run_window.0 && modified <= run_window.1 {
        Mtime::Run
    } else {
        Mtime::Fixed(seconds(modified))
    };
    let hash = match kind {
        Kind::File => Some(sha256(path)?),
        _ => None,
    };
    let target = match kind {
        Kind::Symlink => Some(
            std::fs::read_link(path)
                .map_err(|e| iof(path, &e))?
                .into_os_string()
                .into_vec(),
        ),
        _ => None,
    };
    let relative = path
        .strip_prefix(root)
        .map_err(|e| format!("{}: {e}", path.display()))?;
    Ok(Entry {
        path: relative.as_os_str().as_bytes().to_vec(),
        kind,
        mode: meta.permissions().mode() & 0o7777,
        mtime,
        hash,
        target,
    })
}

fn sha256(path: &Path) -> Result<String, String> {
    let mut file = File::open(path).map_err(|e| iof(path, &e))?;
    let mut hasher = Sha256::new();
    io::copy(&mut file, &mut hasher).map_err(|e| iof(path, &e))?;
    Ok(format!("{:x}", hasher.finalize()))
}

fn seconds(time: SystemTime) -> i64 {
    match time.duration_since(UNIX_EPOCH) {
        Ok(since) => since.as_secs() as i64,
        Err(before) => -(before.duration().as_secs() as i64),
    }
}

fn iof(path: &Path, error: &io::Error) -> String {
    format!("{}: {error}", path.display())
}
