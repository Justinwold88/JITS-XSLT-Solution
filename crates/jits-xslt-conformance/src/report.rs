//! The run's results: counts per section, the gate decision, the JSON report
//! for the dashboard and the per-case results for the libxml2 comparison.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::{json, Map, Value as Json};

use crate::coverage::Coverage;
use crate::run::{run_case, Actual, CaseError, Outcome};
use crate::suite::{Case, Expected, Suite};

/// Passed, failed and skipped cases.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Counts {
    /// Cases whose result matched.
    pub passed: usize,
    /// Cases whose result did not match.
    pub failed: usize,
    /// Cases with a `skip` reason, which were not run.
    pub skipped: usize,
}

impl Counts {
    /// Every case.
    #[must_use]
    pub fn total(self) -> usize {
        self.passed + self.failed + self.skipped
    }

    /// The cases that were run.
    #[must_use]
    pub fn applicable(self) -> usize {
        self.passed + self.failed
    }

    /// Passed cases as a percentage of the cases that were run, or 0 when
    /// none were.
    #[must_use]
    pub fn pass_rate(self) -> f64 {
        if self.applicable() == 0 {
            return 0.0;
        }
        self.passed as f64 * 100.0 / self.applicable() as f64
    }

    /// Whether at least `threshold` percent of the cases that were run
    /// passed. Compares `passed * 100` with `threshold * applicable` so no
    /// rounding decides a case on the boundary.
    #[must_use]
    pub fn meets(self, threshold: f64) -> bool {
        self.applicable() > 0 && self.passed as f64 * 100.0 >= threshold * self.applicable() as f64
    }

    fn add(&mut self, outcome: &Outcome) {
        match (&outcome.actual, outcome.passed) {
            (None, _) => self.skipped += 1,
            (Some(_), true) => self.passed += 1,
            (Some(_), false) => self.failed += 1,
        }
    }

    fn to_json(self) -> Json {
        json!({
            "total": self.total(),
            "applicable": self.applicable(),
            "passed": self.passed,
            "failed": self.failed,
            "skipped": self.skipped,
            "pass_rate_pct": round2(self.pass_rate()),
        })
    }
}

/// One case and how it went.
#[derive(Debug)]
pub struct CaseResult<'a> {
    /// The case.
    pub case: &'a Case,
    /// The title of its section.
    pub section: &'a str,
    /// How it went.
    pub outcome: Outcome,
}

/// A whole run.
#[derive(Debug)]
pub struct Report<'a> {
    /// The suite that was run.
    pub suite: &'a Suite,
    /// Every case, in suite order.
    pub results: Vec<CaseResult<'a>>,
    /// What the expressions cover.
    pub coverage: Coverage,
    /// The pass rate every section and the whole suite must reach.
    pub threshold: f64,
}

impl<'a> Report<'a> {
    /// Runs every case of `suite`.
    ///
    /// # Errors
    ///
    /// Returns the id of the first case that cannot be run as written, and
    /// why.
    pub fn run(suite: &'a Suite, threshold: f64) -> Result<Self, (String, CaseError)> {
        let mut results = Vec::new();
        let mut coverage = Coverage::new();
        for section in &suite.sections {
            for case in &section.cases {
                let outcome = run_case(case, suite).map_err(|e| (case.id.clone(), e))?;
                if case.skip.is_none() {
                    coverage.add(&case.query.expr, case.query.parse_limits);
                }
                results.push(CaseResult {
                    case,
                    section: &section.title,
                    outcome,
                });
            }
        }
        Ok(Self {
            suite,
            results,
            coverage,
            threshold,
        })
    }

    /// Counts for the whole suite.
    #[must_use]
    pub fn totals(&self) -> Counts {
        let mut counts = Counts::default();
        for result in &self.results {
            counts.add(&result.outcome);
        }
        counts
    }

    /// Counts per section title, in suite order.
    #[must_use]
    pub fn sections(&self) -> Vec<(&'a str, Counts)> {
        let mut sections: Vec<(&str, Counts)> = Vec::new();
        for result in &self.results {
            match sections.last_mut() {
                Some((title, counts)) if *title == result.section => counts.add(&result.outcome),
                _ => {
                    let mut counts = Counts::default();
                    counts.add(&result.outcome);
                    sections.push((result.section, counts));
                }
            }
        }
        sections
    }

    /// Counts per specification section (`2.2`, `4.1`, ...).
    #[must_use]
    pub fn spec_sections(&self) -> BTreeMap<&'a str, Counts> {
        let mut map: BTreeMap<&str, Counts> = BTreeMap::new();
        for result in &self.results {
            map.entry(&result.case.spec)
                .or_default()
                .add(&result.outcome);
        }
        map
    }

    /// Whether the whole suite and every section reach the threshold.
    #[must_use]
    pub fn gate_passed(&self) -> bool {
        self.totals().meets(self.threshold)
            && self
                .sections()
                .iter()
                .all(|(_, counts)| counts.applicable() == 0 || counts.meets(self.threshold))
    }

    /// The cases that failed.
    pub fn failures(&self) -> impl Iterator<Item = &CaseResult<'a>> {
        self.results
            .iter()
            .filter(|r| r.outcome.actual.is_some() && !r.outcome.passed)
    }

    /// The report for the dashboard. It has the keys of the XSLT report
    /// that `scripts/build_dashboard.py` reads (`suite`, `generated_at`,
    /// `pass_rate_pct`, `totals`, `categories`) with the same meaning, and
    /// that report's `skip_reasons` and `sample_failures`, and adds the
    /// rest, among them `sections`: the counts of `categories` again, in
    /// suite order.
    #[must_use]
    pub fn to_json(&self, commit: &str, generated_at: &str) -> Json {
        let totals = self.totals();
        let categories: Map<String, Json> = self
            .sections()
            .into_iter()
            .map(|(title, counts)| (title.to_owned(), counts.to_json()))
            .collect();
        // The same counts in suite order: JSON objects have no order.
        let sections: Vec<Json> = self
            .sections()
            .into_iter()
            .map(|(title, counts)| {
                let mut json = counts.to_json();
                json["title"] = json!(title);
                json
            })
            .collect();
        let spec_sections: Map<String, Json> = self
            .spec_sections()
            .into_iter()
            .map(|(spec, counts)| (spec.to_owned(), counts.to_json()))
            .collect();
        let mut skip_reasons: BTreeMap<&str, usize> = BTreeMap::new();
        for result in &self.results {
            if let Some(reason) = &result.case.skip {
                *skip_reasons.entry(reason).or_default() += 1;
            }
        }
        let coverage: Map<String, Json> = self
            .coverage
            .tallies()
            .into_iter()
            .map(|(name, tally)| {
                let missing = tally.missing();
                let value = json!({
                    "required": tally.required(),
                    "covered": tally.required() - missing.len(),
                    "missing": missing,
                    "uses": tally.counts,
                });
                (name.to_owned(), value)
            })
            .collect();
        let failures: Vec<Json> = self
            .failures()
            .map(|r| {
                json!({
                    "id": r.case.id,
                    "category": r.section,
                    "spec": r.case.spec,
                    "expr": r.case.query.expr,
                    "expected": expected_json(&r.case.expect),
                    "actual": r.outcome.actual.as_ref().map(actual_json),
                })
            })
            .collect();
        let sample_failures: Vec<Json> = self
            .failures()
            .take(50)
            .map(|r| {
                json!({
                    "test": r.case.id,
                    "category": r.section,
                    "reason": format!(
                        "{}: expected {}, got {}",
                        r.case.query.expr,
                        expected_json(&r.case.expect),
                        r.outcome.actual.as_ref().map_or(Json::Null, actual_json)
                    ),
                })
            })
            .collect();
        json!({
            "suite": self.suite.name,
            "suite_version": self.suite.version,
            "spec": self.suite.spec,
            "engine": format!("jits-xslt-xpath {}", env!("CARGO_PKG_VERSION")),
            "commit": commit,
            "generated_at": generated_at,
            "threshold_pct": self.threshold,
            "gate_passed": self.gate_passed(),
            "pass_rate_pct": round2(totals.pass_rate()),
            "totals": totals.to_json(),
            "categories": categories,
            "sections": sections,
            "spec_sections": spec_sections,
            "coverage": coverage,
            "skip_reasons": skip_reasons,
            "failures": failures,
            "sample_failures": sample_failures,
        })
    }

    /// Every case's result, for `scripts/diff_xpath_libxml2.py`. A node-set
    /// result also lists each node's value (see [`crate::run::NodeEntry`]).
    #[must_use]
    pub fn results_json(&self, commit: &str) -> Json {
        let cases: Vec<Json> = self
            .results
            .iter()
            .map(|r| {
                json!({
                    "id": r.case.id,
                    "result": r.outcome.actual.as_ref().map(result_json),
                    "passed": r.outcome.passed,
                })
            })
            .collect();
        json!({
            "suite_version": self.suite.version,
            "engine": format!("jits-xslt-xpath {}", env!("CARGO_PKG_VERSION")),
            "commit": commit,
            "cases": cases,
        })
    }

    /// The summary printed at the end of a run.
    #[must_use]
    pub fn summary(&self) -> String {
        let mut out = String::new();
        let totals = self.totals();
        let _ = writeln!(
            out,
            "XPath 1.0 conformance: {:.2}% ({} of {} cases passed, {} failed, {} skipped)",
            totals.pass_rate(),
            totals.passed,
            totals.applicable(),
            totals.failed,
            totals.skipped
        );
        for (title, counts) in self.sections() {
            let _ = writeln!(
                out,
                "  {title:<32} {:>3} of {:>3} passed ({:.2}%)",
                counts.passed,
                counts.applicable(),
                counts.pass_rate()
            );
        }
        for (name, tally) in self.coverage.tallies() {
            let missing = tally.missing();
            let _ = write!(
                out,
                "  coverage of {name}: {} of {}",
                tally.required() - missing.len(),
                tally.required()
            );
            if missing.is_empty() {
                out.push('\n');
            } else {
                let _ = writeln!(out, " (missing: {})", missing.join(", "));
            }
        }
        for r in self.failures() {
            let _ = writeln!(
                out,
                "  FAILED {} (§{}) {}\n    expected {}\n    got      {}",
                r.case.id,
                r.case.spec,
                r.case.query.expr,
                expected_json(&r.case.expect),
                r.outcome.actual.as_ref().map_or(Json::Null, actual_json)
            );
        }
        let _ = writeln!(
            out,
            "Gate (at least {}% overall and in every section): {}",
            self.threshold,
            if self.gate_passed() {
                "passed"
            } else {
                "FAILED"
            }
        );
        out
    }
}

/// A number the way the case files write it: a JSON number, or `NaN`,
/// `Infinity`, `-Infinity` or `-0` as a string.
fn number_json(n: f64) -> Json {
    if n.is_nan() {
        json!("NaN")
    } else if n == f64::INFINITY {
        json!("Infinity")
    } else if n == f64::NEG_INFINITY {
        json!("-Infinity")
    } else if n == 0.0 && n.is_sign_negative() {
        json!("-0")
    } else {
        json!(n)
    }
}

fn expected_json(expected: &Expected) -> Json {
    match expected {
        Expected::Nodes(paths) => json!({ "nodes": paths }),
        Expected::String(s) => json!({ "string": s }),
        Expected::Number(n) => json!({ "number": number_json(*n) }),
        Expected::Boolean(b) => json!({ "boolean": b }),
        Expected::Error(kind) => json!({ "error": kind.name() }),
    }
}

fn actual_json(actual: &Actual) -> Json {
    match actual {
        Actual::Nodes(nodes) => {
            let paths: Vec<&str> = nodes.iter().map(|node| node.path.as_str()).collect();
            json!({ "nodes": paths })
        }
        Actual::String(s) => json!({ "string": s }),
        Actual::Number(n) => json!({ "number": number_json(*n) }),
        Actual::Boolean(b) => json!({ "boolean": b }),
        Actual::Error(kind, message) => json!({ "error": kind.name(), "message": message }),
    }
}

/// An evaluation's result the way `--results` writes it: as in the reports,
/// and a node-set also lists each node's value (see
/// [`crate::run::NodeEntry`]).
#[must_use]
pub fn result_json(actual: &Actual) -> Json {
    let mut json = actual_json(actual);
    if let Actual::Nodes(nodes) = actual {
        let values: Vec<&str> = nodes.iter().map(|node| node.value.as_str()).collect();
        json["values"] = json!(values);
    }
    json
}

fn round2(pct: f64) -> f64 {
    (pct * 100.0).round() / 100.0
}

/// `now` in UTC as `YYYY-MM-DDTHH:MM:SSZ`.
#[must_use]
pub fn utc_timestamp(now: SystemTime) -> String {
    let seconds = now
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_secs());
    let (days, rest) = (seconds / 86_400, seconds % 86_400);
    let (year, month, day) = civil_from_days(days);
    format!(
        "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}Z",
        rest / 3600,
        rest % 3600 / 60,
        rest % 60
    )
}

/// The proleptic Gregorian date `days` days after 1970-01-01, by Howard
/// Hinnant's `civil_from_days` algorithm
/// (<https://howardhinnant.github.io/date_algorithms.html>).
fn civil_from_days(days: u64) -> (u64, u64, u64) {
    // Shifts the epoch to 0000-03-01 so that leap days end each 400-year era.
    let z = days + 719_468;
    let era = z / 146_097;
    let day_of_era = z % 146_097;
    let year_of_era =
        (day_of_era - day_of_era / 1460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let month_from_march = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * month_from_march + 2) / 5 + 1;
    let month = if month_from_march < 10 {
        month_from_march + 3
    } else {
        month_from_march - 9
    };
    let year = year_of_era + era * 400 + u64::from(month <= 2);
    (year, month, day)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn timestamps_are_utc_dates() {
        let at = |seconds| utc_timestamp(UNIX_EPOCH + Duration::from_secs(seconds));
        assert_eq!(at(0), "1970-01-01T00:00:00Z");
        assert_eq!(at(951_782_400), "2000-02-29T00:00:00Z");
        assert_eq!(at(1_700_000_000), "2023-11-14T22:13:20Z");
        assert_eq!(at(4_107_542_399), "2100-02-28T23:59:59Z");
        assert_eq!(at(4_107_542_400), "2100-03-01T00:00:00Z");
    }

    #[test]
    fn the_gate_compares_without_rounding() {
        let counts = |passed, failed| Counts {
            passed,
            failed,
            skipped: 0,
        };
        assert!(counts(9, 1).meets(90.0));
        assert!(!counts(899, 101).meets(90.0));
        assert!(counts(900, 100).meets(90.0));
        assert!(!counts(0, 0).meets(90.0));
        assert_eq!(counts(2, 1).pass_rate(), 200.0 / 3.0);
    }

    #[test]
    fn special_numbers_are_strings() {
        assert_eq!(number_json(f64::NAN), json!("NaN"));
        assert_eq!(number_json(-0.0), json!("-0"));
        assert_eq!(number_json(0.0), json!(0.0));
        assert_eq!(number_json(f64::NEG_INFINITY), json!("-Infinity"));
        assert_eq!(number_json(1.5), json!(1.5));
    }
}
