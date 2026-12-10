//! Reading one case file from `tests/cases`.

use std::collections::BTreeMap;
use std::path::{Component, Path};

use serde::Deserialize;

/// One case: the fixture, the argv, and the state the run dir starts in.
///
/// Unknown keys are an error, so a typo in a case file cannot silently do
/// nothing.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Case {
    /// Must equal the file stem.
    pub name: String,
    /// File in the fixtures dir, copied into the run dir under the same name.
    pub fixture: String,
    /// Argv after the program name; `{zip}` and `{dir}` are substituted.
    #[serde(default)]
    pub args: Vec<String>,
    /// Bytes written to the child's stdin.
    #[serde(default)]
    pub stdin: String,
    /// Kept for the case files' own documentation; parsed so that a typo in it
    /// is rejected like any other unknown key, but never used.
    #[serde(default, rename = "note")]
    _note: String,
    /// Files created in the run dir before the run: relative path -> text.
    #[serde(default)]
    pub prefill: BTreeMap<String, String>,
}

/// Substitute `{zip}` and `{dir}` in one argv element.
pub fn substitute(arg: &str, zip: &str, dir: &str) -> String {
    arg.replace("{zip}", zip).replace("{dir}", dir)
}

impl Case {
    fn parse(path: &Path) -> Result<Case, String> {
        let text = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
        let case: Case = toml::from_str(&text).map_err(|e| format!("{}: {e}", path.display()))?;
        let stem = path
            .file_stem()
            .and_then(|stem| stem.to_str())
            .unwrap_or_default();
        if case.name != stem {
            return Err(format!(
                "{}: name {:?} must equal the file stem {stem:?}",
                path.display(),
                case.name
            ));
        }
        for key in case.prefill.keys() {
            if !stays_inside(key) {
                return Err(format!(
                    "{}: case {:?}: prefill {key:?} must be a plain relative path \
                     inside the run dir",
                    path.display(),
                    case.name
                ));
            }
        }
        Ok(case)
    }
}

/// A prefill key may only name a plain relative path: no `..`, no `.`, no
/// root, no empty key.  Anything else writes outside the run dir.
fn stays_inside(key: &str) -> bool {
    !key.is_empty()
        && Path::new(key)
            .components()
            .all(|part| matches!(part, Component::Normal(_)))
}

/// Read every `*.toml` case in `dir`, in name order, keeping the ones whose
/// name contains `filter`.
pub fn load(dir: &Path, filter: Option<&str>) -> Result<Vec<Case>, String> {
    let listing = std::fs::read_dir(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let mut cases = Vec::new();
    for item in listing {
        let item = item.map_err(|e| format!("{}: {e}", dir.display()))?;
        let path = item.path();
        if path.extension().and_then(|ext| ext.to_str()) != Some("toml") {
            continue;
        }
        cases.push(Case::parse(&path)?);
    }
    if let Some(filter) = filter {
        cases.retain(|case| case.name.contains(filter));
    }
    cases.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(cases)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    const MINIMAL: &str = r#"
name = "extract-basic"
fixture = "basic.zip"
args = ["{zip}", "-d", "{dir}"]
note = "plain extract"
[prefill]
"out/a.txt" = "old\n"
"#;

    fn write_case(dir: &Path, stem: &str, text: &str) -> PathBuf {
        let path = dir.join(format!("{stem}.toml"));
        std::fs::write(&path, text).expect("write case");
        path
    }

    #[test]
    fn substitutes_both_placeholders() {
        assert_eq!(substitute("{zip}", "/run/a.zip", "/run/out"), "/run/a.zip");
        assert_eq!(substitute("-d", "/run/a.zip", "/run/out"), "-d");
        assert_eq!(substitute("{dir}", "/run/a.zip", "/run/out"), "/run/out");
        assert_eq!(
            substitute("{zip}{dir}", "/run/a.zip", "/run/out"),
            "/run/a.zip/run/out"
        );
        assert_eq!(substitute("{zap}", "/run/a.zip", "/run/out"), "{zap}");
    }

    #[test]
    fn parses_a_full_case() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = write_case(dir.path(), "extract-basic", MINIMAL);
        let case = Case::parse(&path).expect("parse");
        assert_eq!(case.name, "extract-basic");
        assert_eq!(case.fixture, "basic.zip");
        assert_eq!(case.args, ["{zip}", "-d", "{dir}"]);
        assert_eq!(case.stdin, "");
        assert_eq!(case.prefill["out/a.txt"], "old\n");
    }

    #[test]
    fn rejects_unknown_keys() {
        let dir = tempfile::tempdir().expect("tempdir");
        let text = MINIMAL.replace("[prefill]", "colour = \"blue\"\n[prefill]");
        let path = write_case(dir.path(), "extract-basic", &text);
        let error = Case::parse(&path).expect_err("unknown key must fail");
        assert!(error.contains("unknown field"), "{error}");
    }

    #[test]
    fn rejects_a_name_that_is_not_the_file_stem() {
        let dir = tempfile::tempdir().expect("tempdir");
        let text = MINIMAL.replace("extract-basic", "extract-basics");
        let path = write_case(dir.path(), "extract-basic", &text);
        let error = Case::parse(&path).expect_err("wrong name must fail");
        assert!(error.contains("must equal the file stem"), "{error}");
    }

    #[test]
    fn rejects_a_prefill_that_leaves_the_run_dir() {
        let dir = tempfile::tempdir().expect("tempdir");
        for key in ["../escape", "/abs", "out/../../escape", "", "."] {
            let text = MINIMAL.replace("\"out/a.txt\"", &format!("{key:?}"));
            let path = write_case(dir.path(), "extract-basic", &text);
            let error = Case::parse(&path).expect_err("escape must fail");
            assert!(error.contains("prefill"), "{error}");
            assert!(error.contains("\"extract-basic\""), "{error}");
        }
    }

    #[test]
    fn loads_in_name_order_and_filters() {
        let dir = tempfile::tempdir().expect("tempdir");
        for stem in ["list", "extract-basic", "list-verbose"] {
            write_case(dir.path(), stem, &MINIMAL.replace("extract-basic", stem));
        }
        write_case(dir.path(), "notes", "not a case\n");
        std::fs::rename(dir.path().join("notes.toml"), dir.path().join("notes.txt"))
            .expect("rename");

        let all = load(dir.path(), None).expect("load");
        let names: Vec<&str> = all.iter().map(|case| case.name.as_str()).collect();
        assert_eq!(names, ["extract-basic", "list", "list-verbose"]);

        let filtered = load(dir.path(), Some("list")).expect("load");
        let names: Vec<&str> = filtered.iter().map(|case| case.name.as_str()).collect();
        assert_eq!(names, ["list", "list-verbose"]);
    }
}
