#![forbid(unsafe_code)]
//! Core library for `unzip-ng`.
//!
//! This crate holds the pieces shared by the `unzip-ng` binary: the archive
//! reading code grows here, so the binary stays a thin shell around it.

pub mod archive;

/// Returns the version of `unzip-ng-core` that this build was compiled from.
///
/// The value is the `CARGO_PKG_VERSION` of this crate at build time.
pub fn version() -> &'static str {
    env!("CARGO_PKG_VERSION")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn version_is_not_empty() {
        assert!(!version().is_empty());
    }
}
