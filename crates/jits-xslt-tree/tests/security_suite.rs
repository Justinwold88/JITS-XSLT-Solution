//! Adversarial XML security suite for `jits-xslt-tree`.
//!
//! Runs every hostile payload in `tests/security/xml/` against the real
//! `XmlRsParser` with secure defaults and verifies a clean, typed rejection
//! with zero panics.

#![forbid(unsafe_code)]

use std::fs;
use std::path::PathBuf;

use jits_xslt_tree::{TreeError, XmlParser, XmlRsParser};

fn security_fixture_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
        .join("tests")
        .join("security")
        .join("xml")
}

/// The kind of rejection each fixture must produce.
fn expected_rejection(file_name: &str, err: &TreeError) -> bool {
    match file_name {
        "01-xxe-system.xml" => matches!(err, TreeError::ExternalEntityForbidden(_)),
        "02-xxe-public.xml" => matches!(err, TreeError::ExternalDtdForbidden(_)),
        "03-billion-laughs.xml" | "04-quadratic-blowup.xml" | "05-deep-nesting.xml" => {
            matches!(err, TreeError::LimitExceeded(_))
        }
        // Well-formedness violations, reported with a position.
        _ => matches!(
            err,
            TreeError::ParseError { .. } | TreeError::DuplicateAttribute(_)
        ),
    }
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

    let parser = XmlRsParser::with_secure_defaults();
    for fixture in fixtures {
        let name = fixture.file_name().and_then(|n| n.to_str()).unwrap_or("");
        let payload = fs::read_to_string(&fixture).expect("fixture must be valid UTF-8");
        let result = parser.parse(&payload);
        assert!(
            !matches!(result, Err(TreeError::NotImplemented)),
            "'{name}' hit a stub parser instead of real hardening"
        );
        let err = match result {
            Ok(_) => panic!("hostile XML fixture '{name}' must be rejected"),
            Err(err) => err,
        };
        assert!(
            expected_rejection(name, &err),
            "'{name}' was rejected for the wrong reason: {err}"
        );
        // The byte-oriented entry point must be just as strict.
        assert!(
            parser.parse_bytes(payload.as_bytes()).is_err(),
            "'{name}' must be rejected by parse_bytes too"
        );
    }
}
