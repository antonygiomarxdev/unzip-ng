#![forbid(unsafe_code)]

//! `diffh` -- differential harness for unzip-ng.
//!
//! Runs every case of `tests/cases` against a reference `unzip` (the oracle)
//! and against our binary (the candidate), each in a fresh temp run dir, and
//! reports the first field that differs: how the run ended, stdout, stderr or
//! the run dir tree.
//!
//! Exit code 0 when every case is identical, 1 when any differs, 2 on a usage
//! or i/o error.

mod case;
mod run;
mod tree;

use std::path::PathBuf;
use std::process::exit;

use run::Run;
use tree::Entry;

const USAGE: &str = "usage: diffh --oracle <path> --candidate <path> \
[--cases tests/cases] [--fixtures tests/fixtures] [--filter <substr>]";

fn main() {
    let argv: Vec<String> = std::env::args().skip(1).collect();
    let args = match Args::parse(&argv) {
        Ok(args) => args,
        Err(message) => {
            eprintln!("diffh: {message}");
            eprintln!("{USAGE}");
            exit(2);
        }
    };
    match compare_all(&args) {
        Ok(code) => exit(code),
        Err(message) => {
            eprintln!("diffh: {message}");
            exit(2);
        }
    }
}

#[derive(Debug)]
struct Args {
    oracle: PathBuf,
    candidate: PathBuf,
    cases: PathBuf,
    fixtures: PathBuf,
    filter: Option<String>,
}

impl Args {
    fn parse(argv: &[String]) -> Result<Args, String> {
        let mut oracle = None;
        let mut candidate = None;
        let mut cases = PathBuf::from("tests/cases");
        let mut fixtures = PathBuf::from("tests/fixtures");
        let mut filter = None;

        let mut rest = argv.iter();
        while let Some(flag) = rest.next() {
            let value = rest
                .next()
                .ok_or_else(|| format!("{flag} needs a value"))?
                .clone();
            match flag.as_str() {
                "--oracle" => oracle = Some(PathBuf::from(value)),
                "--candidate" => candidate = Some(PathBuf::from(value)),
                "--cases" => cases = PathBuf::from(value),
                "--fixtures" => fixtures = PathBuf::from(value),
                "--filter" => filter = Some(value),
                other => return Err(format!("unknown argument {other}")),
            }
        }

        Ok(Args {
            oracle: oracle.ok_or_else(|| "missing --oracle".to_string())?,
            candidate: candidate.ok_or_else(|| "missing --candidate".to_string())?,
            cases,
            fixtures,
            filter,
        })
    }
}

fn compare_all(args: &Args) -> Result<i32, String> {
    let cases = case::load(&args.cases, args.filter.as_deref())?;
    let mut identical = 0;
    for case in &cases {
        let oracle = run::execute(case, &args.oracle, &args.fixtures)?;
        let candidate = run::execute(case, &args.candidate, &args.fixtures)?;
        match first_difference(&oracle, &candidate) {
            None => {
                identical += 1;
                println!("PASS {}", case.name);
            }
            Some((field, snippet)) => {
                println!("FAIL {}: {field}", case.name);
                for line in snippet.lines() {
                    println!("  {line}");
                }
            }
        }
    }
    println!("{identical}/{} identical", cases.len());
    Ok(if identical == cases.len() { 0 } else { 1 })
}

/// The first field that differs, with a few lines showing where.
fn first_difference(oracle: &Run, candidate: &Run) -> Option<(&'static str, String)> {
    if oracle.status != candidate.status {
        return Some((
            "status",
            format!(
                "oracle:    {}\ncandidate: {}",
                oracle.status, candidate.status
            ),
        ));
    }
    if oracle.stdout != candidate.stdout {
        let snippet = first_line(&oracle.stdout, &candidate.stdout);
        return Some(("stdout", snippet));
    }
    if oracle.stderr != candidate.stderr {
        let snippet = first_line(&oracle.stderr, &candidate.stderr);
        return Some(("stderr", snippet));
    }
    if oracle.tree != candidate.tree {
        let snippet = first_entry(&oracle.tree, &candidate.tree);
        return Some(("tree", snippet));
    }
    None
}

fn first_line(oracle: &[u8], candidate: &[u8]) -> String {
    let left = split_lines(oracle);
    let right = split_lines(candidate);
    for index in 0..left.len().max(right.len()) {
        let l = left.get(index).copied();
        let r = right.get(index).copied();
        if l != r {
            return format!("oracle:    {}\ncandidate: {}", show_line(l), show_line(r));
        }
    }
    String::new()
}

fn split_lines(bytes: &[u8]) -> Vec<&[u8]> {
    bytes.split(|byte| *byte == b'\n').collect()
}

/// Lossy on purpose: this text is only ever printed to show a difference.
fn show_line(line: Option<&[u8]>) -> String {
    match line {
        None => "<no line>".to_string(),
        Some([]) => "<empty line>".to_string(),
        Some(line) => String::from_utf8_lossy(line).into_owned(),
    }
}

fn first_entry(oracle: &[Entry], candidate: &[Entry]) -> String {
    let mut paths: Vec<&[u8]> = oracle
        .iter()
        .chain(candidate)
        .map(|entry| entry.path.as_slice())
        .collect();
    paths.sort_unstable();
    paths.dedup();
    for path in paths {
        let left = oracle.iter().find(|entry| entry.path.as_slice() == path);
        let right = candidate.iter().find(|entry| entry.path.as_slice() == path);
        if left != right {
            return format!(
                "oracle:    {}\ncandidate: {}",
                show_entry(left),
                show_entry(right)
            );
        }
    }
    String::new()
}

fn show_entry(entry: Option<&Entry>) -> String {
    match entry {
        Some(entry) => entry.describe(),
        None => "<missing>".to_string(),
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::{Args, first_line};

    fn args(argv: &[&str]) -> Result<Args, String> {
        let argv: Vec<String> = argv.iter().map(|arg| arg.to_string()).collect();
        Args::parse(&argv)
    }

    #[test]
    fn needs_both_binaries() {
        let error = args(&["--oracle", "/usr/bin/unzip"]).expect_err("no candidate");
        assert_eq!(error, "missing --candidate");
        let error = args(&["--candidate", "/usr/bin/unzip"]).expect_err("no oracle");
        assert_eq!(error, "missing --oracle");
        assert_eq!(args(&[]).expect_err("nothing"), "missing --oracle");
    }

    #[test]
    fn rejects_unknown_flags_and_missing_values() {
        let error = args(&["--oracle", "/usr/bin/unzip", "--verbose"]).expect_err("unknown flag");
        assert_eq!(error, "--verbose needs a value");
        let error =
            args(&["--oracle", "/usr/bin/unzip", "--colour", "red"]).expect_err("unknown flag");
        assert_eq!(error, "unknown argument --colour");
    }

    #[test]
    fn defaults_and_overrides() {
        let parsed = args(&["--oracle", "o", "--candidate", "c"]).expect("parse");
        assert_eq!(parsed.cases, PathBuf::from("tests/cases"));
        assert_eq!(parsed.fixtures, PathBuf::from("tests/fixtures"));
        assert_eq!(parsed.filter, None);

        let parsed = args(&[
            "--oracle",
            "o",
            "--candidate",
            "c",
            "--cases",
            "a",
            "--fixtures",
            "b",
            "--filter",
            "list",
        ])
        .expect("parse");
        assert_eq!(parsed.cases, PathBuf::from("a"));
        assert_eq!(parsed.fixtures, PathBuf::from("b"));
        assert_eq!(parsed.filter.as_deref(), Some("list"));
    }

    #[test]
    fn shows_the_first_differing_line() {
        assert_eq!(first_line(b"same\n", b"same\n"), "");
        assert_eq!(
            first_line(b"same\nleft\n", b"same\nright\n"),
            "oracle:    left\ncandidate: right"
        );
        assert_eq!(
            first_line(b"only", b"only\nextra"),
            "oracle:    <no line>\ncandidate: extra"
        );
    }

    #[test]
    fn reports_a_line_whose_bytes_are_not_utf8() {
        // The two lines print the same lossy text; the difference itself is
        // found on the bytes, so a snippet is still produced.
        assert!(!first_line(b"x\xff\n", b"x\xfe\n").is_empty());
    }
}
