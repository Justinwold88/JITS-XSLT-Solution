//! `xpath-conformance`: runs the XPath 1.0 conformance suite, writes the JSON
//! report and enforces the pass-rate gate.

#![forbid(unsafe_code)]

use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};
use std::time::SystemTime;

use jits_xslt_conformance::paths::node_path;
use jits_xslt_conformance::report::{result_json, utc_timestamp, Report};
use jits_xslt_conformance::run::evaluate_query;
use jits_xslt_conformance::suite;
use jits_xslt_tree::{XmlParser, XmlRsParser};
use serde_json::json;

const USAGE: &str = "\
Usage: xpath-conformance [OPTIONS]

Runs the XPath 1.0 conformance suite against jits-xslt-xpath.

Options:
  --suite <DIR>          The suite directory [default: tests/conformance/xpath
                         in this repository]
  --out <FILE>           Write the JSON report for the dashboard to FILE
  --results <FILE>       Write every case's result to FILE, for
                         scripts/diff_xpath_libxml2.py
  --min-pass-rate <PCT>  The gate: the pass rate the whole suite and every
                         section must reach [default: 90]
  --commit <SHA>         The commit to record [default: $GITHUB_SHA, else
                         `git rev-parse HEAD`, else \"unknown\"]
  --paths <XML>          Print the canonical path of every node of an XML
                         file, for writing expected node-sets, and exit
  --queries <FILE>       Evaluate the queries in FILE instead of the suite
                         (see suite::load_queries) and exit
  --query-results <FILE> Where --queries writes the results
  -h, --help             Print this help

Exit status: 0 if the gate passes, 1 if it fails, 2 if the arguments or the
suite are wrong.";

#[derive(Debug)]
struct Options {
    paths: Option<PathBuf>,
    queries: Option<PathBuf>,
    query_results: Option<PathBuf>,
    suite: PathBuf,
    out: Option<PathBuf>,
    results: Option<PathBuf>,
    min_pass_rate: f64,
    commit: Option<String>,
}

fn parse_args(args: &[String]) -> Result<Option<Options>, String> {
    let mut options = Options {
        paths: None,
        queries: None,
        query_results: None,
        suite: Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/conformance/xpath"),
        out: None,
        results: None,
        min_pass_rate: 90.0,
        commit: None,
    };
    let mut args = args.iter();
    while let Some(arg) = args.next() {
        let mut value = || {
            args.next()
                .cloned()
                .ok_or_else(|| format!("{arg} needs a value"))
        };
        match arg.as_str() {
            "-h" | "--help" => return Ok(None),
            "--suite" => options.suite = value()?.into(),
            "--out" => options.out = Some(value()?.into()),
            "--results" => options.results = Some(value()?.into()),
            "--commit" => options.commit = Some(value()?),
            "--paths" => options.paths = Some(value()?.into()),
            "--queries" => options.queries = Some(value()?.into()),
            "--query-results" => options.query_results = Some(value()?.into()),
            "--min-pass-rate" => {
                let text = value()?;
                options.min_pass_rate = text
                    .parse()
                    .ok()
                    .filter(|pct: &f64| (0.0..=100.0).contains(pct))
                    .ok_or_else(|| format!("--min-pass-rate {text}: expected 0 to 100"))?;
            }
            other => return Err(format!("unknown argument {other}")),
        }
    }
    if options.queries.is_some() != options.query_results.is_some() {
        return Err("--queries and --query-results go together".to_owned());
    }
    Ok(Some(options))
}

/// `$GITHUB_SHA` in CI, else the checked-out commit, else `unknown`.
fn current_commit() -> String {
    if let Ok(sha) = env::var("GITHUB_SHA") {
        if !sha.is_empty() {
            return sha;
        }
    }
    Command::new("git")
        .args(["rev-parse", "HEAD"])
        .output()
        .ok()
        .filter(|output| output.status.success())
        .and_then(|output| String::from_utf8(output.stdout).ok())
        .map(|sha| sha.trim().to_owned())
        .filter(|sha| !sha.is_empty())
        .unwrap_or_else(|| "unknown".to_owned())
}

fn write_json(path: &Path, value: &serde_json::Value) -> Result<(), String> {
    if let Some(dir) = path.parent().filter(|dir| !dir.as_os_str().is_empty()) {
        fs::create_dir_all(dir).map_err(|e| format!("cannot create {}: {e}", dir.display()))?;
    }
    let text = serde_json::to_string_pretty(value).expect("JSON values always serialize");
    fs::write(path, text + "\n").map_err(|e| format!("cannot write {}: {e}", path.display()))
}

/// Prints every node of `file` with its canonical path, kind and value.
fn print_paths(file: &Path) -> Result<(), String> {
    let text =
        fs::read_to_string(file).map_err(|e| format!("cannot read {}: {e}", file.display()))?;
    let doc = XmlRsParser::with_secure_defaults()
        .parse(&text)
        .map_err(|e| format!("{}: {e}", file.display()))?;
    for node in doc.all_nodes() {
        println!(
            "{:<48} {:<22} {:?}",
            node_path(&doc, node),
            format!("{:?}", doc.kind(node)),
            doc.value(node)
        );
    }
    Ok(())
}

/// Evaluates every query in `file` and writes the results to `out`.
fn run_queries(file: &Path, out: &Path, commit: &str) -> Result<(), String> {
    let queries = suite::load_queries(file).map_err(|e| e.to_string())?;
    let mut results = Vec::new();
    for (id, query) in &queries.queries {
        let actual = evaluate_query(query, &queries.documents)
            .map_err(|e| format!("query {id} cannot be run: {}", e.0))?;
        results.push(json!({ "id": id, "result": result_json(&actual) }));
    }
    let count = results.len();
    write_json(
        out,
        &json!({
            "engine": format!("jits-xslt-xpath {}", env!("CARGO_PKG_VERSION")),
            "commit": commit,
            "results": results,
        }),
    )?;
    println!("Evaluated {count} queries from {}", file.display());
    Ok(())
}

fn run(options: &Options) -> Result<bool, String> {
    if let Some(file) = &options.paths {
        print_paths(file)?;
        return Ok(true);
    }
    if let (Some(file), Some(out)) = (&options.queries, &options.query_results) {
        let commit = options.commit.clone().unwrap_or_else(current_commit);
        run_queries(file, out, &commit)?;
        return Ok(true);
    }
    let suite = suite::load(&options.suite).map_err(|e| e.to_string())?;
    let report = Report::run(&suite, options.min_pass_rate)
        .map_err(|(id, e)| format!("case {id} cannot be run: {}", e.0))?;
    let commit = options.commit.clone().unwrap_or_else(current_commit);
    if let Some(out) = &options.out {
        let generated_at = utc_timestamp(SystemTime::now());
        write_json(out, &report.to_json(&commit, &generated_at))?;
    }
    if let Some(results) = &options.results {
        write_json(results, &report.results_json(&commit))?;
    }
    print!("{}", report.summary());
    Ok(report.gate_passed())
}

fn main() -> ExitCode {
    let args: Vec<String> = env::args().skip(1).collect();
    let options = match parse_args(&args) {
        Ok(Some(options)) => options,
        Ok(None) => {
            println!("{USAGE}");
            return ExitCode::SUCCESS;
        }
        Err(message) => {
            eprintln!("xpath-conformance: {message}\n\n{USAGE}");
            return ExitCode::from(2);
        }
    };
    match run(&options) {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => ExitCode::FAILURE,
        Err(message) => {
            eprintln!("xpath-conformance: {message}");
            ExitCode::from(2)
        }
    }
}
