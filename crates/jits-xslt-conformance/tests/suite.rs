//! The suite in `tests/conformance/xpath` loads, covers the whole of XPath
//! 1.0 and passes the gate, so `cargo test` catches what the CI job would.

use std::path::{Path, PathBuf};

use jits_xslt_conformance::coverage::CORE_FUNCTIONS;
use jits_xslt_conformance::report::Report;
use jits_xslt_conformance::suite::{self, Suite};

fn load() -> Suite {
    let dir: PathBuf = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/conformance/xpath");
    suite::load(&dir).unwrap_or_else(|e| panic!("the suite does not load: {e}"))
}

#[test]
fn every_section_of_the_spec_has_cases() {
    let suite = load();
    let titles: Vec<&str> = suite.sections.iter().map(|s| s.title.as_str()).collect();
    assert_eq!(
        titles,
        [
            "§2 Location Paths",
            "§3 Expressions",
            "§4 Core Function Library",
            "§5 Data Model",
            "Errors and limits",
        ]
    );
    for section in &suite.sections {
        assert!(!section.cases.is_empty(), "{} has no cases", section.title);
    }
    let total: usize = suite.sections.iter().map(|s| s.cases.len()).sum();
    assert!(total >= 300, "only {total} cases");
}

#[test]
fn the_cases_use_every_axis_node_test_operator_and_function() {
    let suite = load();
    let report = Report::run(&suite, 90.0).unwrap_or_else(|(id, e)| panic!("{id}: {}", e.0));
    for (name, tally) in report.coverage.tallies() {
        assert_eq!(tally.missing(), Vec::<&str>::new(), "coverage of {name}");
    }
    assert_eq!(report.coverage.axes.required(), 13);
    assert_eq!(report.coverage.functions.required(), CORE_FUNCTIONS.len());
}

#[test]
fn the_suite_passes_the_gate() {
    let suite = load();
    let report = Report::run(&suite, 90.0).unwrap_or_else(|(id, e)| panic!("{id}: {}", e.0));
    assert!(report.gate_passed(), "{}", report.summary());
}
