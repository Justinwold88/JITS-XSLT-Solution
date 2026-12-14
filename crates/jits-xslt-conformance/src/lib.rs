//! XPath 1.0 conformance runner for `JITS-XSLT-Solution`.
//!
//! The suite is data, not code: `tests/conformance/xpath/` holds
//! `suite.json`, one JSON file of cases per part of the XPath 1.0
//! Recommendation, and the XML documents the cases run against. Its
//! `README.md` describes the format. This crate reads the suite
//! ([`suite`]), evaluates every case with `jits-xslt-xpath` ([`run`]),
//! compares each result with the expected one, and reports the pass rate per
//! section, what the expressions cover ([`coverage`]) and whether the run
//! passes the gate ([`report`]). Node-sets are compared as canonical paths
//! ([`paths`]).
//!
//! The `xpath-conformance` binary is the command-line front end that CI runs.
//! The crate is test tooling: it is not published, and it sits outside the
//! core crates (`jits-xslt-tree`, `jits-xslt-xpath`, `jits-xslt-core`).

#![forbid(unsafe_code)]

pub mod coverage;
pub mod paths;
pub mod report;
pub mod run;
pub mod suite;
