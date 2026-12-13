//! `jits-xslt` — `xsltproc`-style command-line front end for `JITS-XSLT-Solution`.

#![forbid(unsafe_code)]

use std::env;
use std::fs;
use std::process::ExitCode;

use jits_xslt_core::{EngineConfig, Stylesheet};

fn print_usage() {
    println!("jits-xslt {}", env!("CARGO_PKG_VERSION"));
    println!("Usage: jits-xslt <stylesheet.xsl> <input.xml>");
    println!("       jits-xslt --help | --version");
}

fn run(args: &[String]) -> Result<String, String> {
    if args.is_empty() || args.iter().any(|a| a == "-h" || a == "--help") {
        print_usage();
        return Ok(String::new());
    }

    if args.iter().any(|a| a == "-V" || a == "--version") {
        println!("jits-xslt {}", env!("CARGO_PKG_VERSION"));
        return Ok(String::new());
    }

    if args.len() != 2 {
        return Err("expected <stylesheet.xsl> <input.xml>".to_owned());
    }

    let xsl = fs::read_to_string(&args[0])
        .map_err(|err| format!("failed to read stylesheet '{}': {err}", args[0]))?;
    let xml = fs::read_to_string(&args[1])
        .map_err(|err| format!("failed to read input XML '{}': {err}", args[1]))?;

    let config = EngineConfig::secure_defaults();
    let stylesheet = Stylesheet::compile(&xsl, &config).map_err(|err| err.to_string())?;
    stylesheet.transform(&xml).map_err(|err| err.to_string())
}

fn main() -> ExitCode {
    let args: Vec<String> = env::args().skip(1).collect();
    match run(&args) {
        Ok(output) => {
            if !output.is_empty() {
                print!("{output}");
            }
            ExitCode::SUCCESS
        }
        Err(err) => {
            eprintln!("jits-xslt: {err}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn help_flag_succeeds() {
        let args = vec!["--help".to_owned()];
        assert!(run(&args).is_ok());
    }

    #[test]
    fn wrong_arity_returns_error() {
        let args = vec!["only-one-file.xsl".to_owned()];
        assert!(run(&args).is_err());
    }
}
