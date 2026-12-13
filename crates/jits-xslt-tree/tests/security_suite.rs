//! Adversarial XML security suite for `jits-xslt-tree`.
//!
//! Runs every hostile payload in `tests/security/xml/` against the active `XmlParser`
//! implementation and verifies clean rejection with zero panics.

#![forbid(unsafe_code)]

use std::fs;
use std::path::PathBuf;

use jits_xslt_tree::{Document, TreeError, XmlParser};

/// Temporary Phase 1 placeholder parser.
///
/// TODO(step-2.2): Replace with `QuickXmlParser::with_secure_defaults()` and assert
/// `!matches!(result, Err(TreeError::NotImplemented))` so every hostile payload is
/// verified against real hardening errors.
struct Phase1StubParser;

impl XmlParser for Phase1StubParser {
    fn parse(&self, _xml: &str) -> Result<Document, TreeError> {
        Err(TreeError::NotImplemented)
    }
}

fn security_fixture_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
        .join("tests")
        .join("security")
        .join("xml")
}

#[test]
fn hostile_xml_fixtures_are_rejected_without_panic() {
    let dir = security_fixture_dir();
    let mut fixtures: Vec<PathBuf> = fs::read_dir(&dir)
        .expect("tests/security/xml directory must exist")
        .map(|entry| entry.expect("readable dir entry").path())
        .filter(|path| path.extension().and_then(|e| e.to_str()) == Some("xml"))
        .collect();
    fixtures.sort();

    assert!(
        fixtures.len() >= 12,
        "expected at least 12 hostile XML fixtures, found {}",
        fixtures.len()
    );

    let parser = Phase1StubParser;
    for fixture in fixtures {
        let payload = fs::read_to_string(&fixture).expect("fixture must be valid UTF-8");
        let result = parser.parse(&payload);
        assert!(
            result.is_err(),
            "hostile XML fixture '{}' must be rejected",
            fixture.display()
        );
    }
}
