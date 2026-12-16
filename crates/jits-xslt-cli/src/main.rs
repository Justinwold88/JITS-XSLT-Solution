//! `jits-xslt` — `xsltproc`-style command-line front end and static XML/XSLT security scanner.

#![forbid(unsafe_code)]

mod scan;

use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use jits_xslt_core::{
    EngineConfig, NoopResourceLoader, ResourceLoader, Stylesheet, TransformOptions, XsltError,
};

use crate::scan::{scan_paths, FailThreshold, OutputFormat};

struct CliArgs {
    stylesheet: PathBuf,
    input: PathBuf,
    output: Option<PathBuf>,
    allow_external_resources: bool,
    max_output_bytes: Option<usize>,
    string_params: Vec<(String, String)>,
}

struct FsResourceLoader;

impl ResourceLoader for FsResourceLoader {
    fn load(&self, uri: &str) -> Result<String, XsltError> {
        let path = file_uri_to_path(uri)?;
        fs::read_to_string(&path).map_err(|err| {
            XsltError::Runtime(format!(
                "failed to load external resource '{}' ({}): {err}",
                uri,
                path.display()
            ))
        })
    }
}

fn path_to_file_uri(path: &Path) -> String {
    let abs = fs::canonicalize(path)
        .or_else(|_| env::current_dir().map(|cwd| cwd.join(path)))
        .unwrap_or_else(|_| path.to_path_buf());
    let raw = abs.to_string_lossy().replace('\\', "/");
    let mut encoded = String::with_capacity(raw.len() + 8);
    encoded.push_str("file://");
    if !raw.starts_with('/') {
        encoded.push('/');
    }
    for byte in raw.as_bytes() {
        match *byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' | b'/' | b':' => {
                encoded.push(*byte as char)
            }
            other => {
                use std::fmt::Write as _;
                let _ = write!(&mut encoded, "%{other:02X}");
            }
        }
    }
    encoded
}

fn file_uri_to_path(uri: &str) -> Result<PathBuf, XsltError> {
    let without_scheme = if let Some(rest) = uri.strip_prefix("file://") {
        rest
    } else if uri.contains("://") {
        return Err(XsltError::Runtime(format!(
            "unsupported URI scheme for filesystem loader: {uri}"
        )));
    } else {
        uri
    };

    let decoded = percent_decode(without_scheme)?;
    Ok(PathBuf::from(decoded))
}

fn percent_decode(input: &str) -> Result<String, XsltError> {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut idx = 0;
    while idx < bytes.len() {
        if bytes[idx] == b'%' {
            if idx + 2 >= bytes.len() {
                return Err(XsltError::Runtime(format!(
                    "malformed percent-encoding in URI: {input}"
                )));
            }
            let hi = hex_digit(bytes[idx + 1])
                .ok_or_else(|| XsltError::Runtime(format!("invalid hex in URI: {input}")))?;
            let lo = hex_digit(bytes[idx + 2])
                .ok_or_else(|| XsltError::Runtime(format!("invalid hex in URI: {input}")))?;
            out.push((hi << 4) | lo);
            idx += 3;
        } else {
            out.push(bytes[idx]);
            idx += 1;
        }
    }
    String::from_utf8(out)
        .map_err(|err| XsltError::Runtime(format!("non-UTF-8 file URI path: {err}")))
}

const fn hex_digit(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

fn print_usage() {
    println!("jits-xslt {}", env!("CARGO_PKG_VERSION"));
    println!("Usage: jits-xslt [OPTIONS] <stylesheet.xsl> <input.xml>");
    println!("       jits-xslt scan [SCAN_OPTIONS] <path>...");
    println!("       jits-xslt --help | --version");
    println!();
    println!("Transform Options:");
    println!("  --stringparam <name> <value>  Bind a top-level string parameter (repeatable)");
    println!("  -o, --output <path>           Write serialized bytes to a file");
    println!("  --allow-external-resources    Allow local file:// xsl:include/import/document()");
    println!("  --max-output-bytes <bytes>    Override maximum output size (default: 33554432)");
    println!();
    println!("Scan Options:");
    println!("  --format <text|sarif>         Output format (default: text)");
    println!("  -o, --output <path>           Write scan report to a file");
    println!("  --fail-on <none|error|warning|note>  Exit non-zero at severity (default: error)");
}

fn parse_args(args: &[String]) -> Result<Option<CliArgs>, String> {
    if args.is_empty() || args.iter().any(|a| a == "-h" || a == "--help") {
        print_usage();
        return Ok(None);
    }

    if args.iter().any(|a| a == "-V" || a == "--version") {
        println!("jits-xslt {}", env!("CARGO_PKG_VERSION"));
        return Ok(None);
    }

    let mut output: Option<PathBuf> = None;
    let mut allow_external_resources = false;
    let mut max_output_bytes: Option<usize> = None;
    let mut string_params: Vec<(String, String)> = Vec::new();
    let mut positional: Vec<String> = Vec::new();

    let mut idx = 0;
    while idx < args.len() {
        match args[idx].as_str() {
            "--stringparam" => {
                if idx + 2 >= args.len() {
                    return Err("--stringparam requires <name> <value>".to_owned());
                }
                string_params.push((args[idx + 1].clone(), args[idx + 2].clone()));
                idx += 3;
            }
            "-o" | "--output" => {
                if idx + 1 >= args.len() {
                    return Err("--output requires a file path".to_owned());
                }
                output = Some(PathBuf::from(&args[idx + 1]));
                idx += 2;
            }
            "--allow-external-resources" => {
                allow_external_resources = true;
                idx += 1;
            }
            "--max-output-bytes" => {
                if idx + 1 >= args.len() {
                    return Err("--max-output-bytes requires an integer".to_owned());
                }
                let parsed = args[idx + 1]
                    .parse::<usize>()
                    .map_err(|_| format!("invalid --max-output-bytes value '{}'", args[idx + 1]))?;
                max_output_bytes = Some(parsed);
                idx += 2;
            }
            flag if flag.starts_with('-') => {
                return Err(format!("unknown option '{flag}'"));
            }
            value => {
                positional.push(value.to_owned());
                idx += 1;
            }
        }
    }

    if positional.len() != 2 {
        return Err("expected <stylesheet.xsl> <input.xml>".to_owned());
    }

    Ok(Some(CliArgs {
        stylesheet: PathBuf::from(&positional[0]),
        input: PathBuf::from(&positional[1]),
        output,
        allow_external_resources,
        max_output_bytes,
        string_params,
    }))
}

fn run_scan(args: &[String]) -> Result<(String, bool), String> {
    if args.iter().any(|a| a == "-h" || a == "--help") {
        print_usage();
        return Ok((String::new(), false));
    }

    let mut format = OutputFormat::Text;
    let mut output: Option<PathBuf> = None;
    let mut fail_on = FailThreshold::Error;
    let mut targets: Vec<PathBuf> = Vec::new();

    let mut idx = 0;
    while idx < args.len() {
        match args[idx].as_str() {
            "--format" => {
                if idx + 1 >= args.len() {
                    return Err("--format requires <text|sarif>".to_owned());
                }
                format = OutputFormat::parse(&args[idx + 1])?;
                idx += 2;
            }
            "-o" | "--output" => {
                if idx + 1 >= args.len() {
                    return Err("--output requires a file path".to_owned());
                }
                output = Some(PathBuf::from(&args[idx + 1]));
                idx += 2;
            }
            "--fail-on" => {
                if idx + 1 >= args.len() {
                    return Err("--fail-on requires <none|error|warning|note>".to_owned());
                }
                fail_on = FailThreshold::parse(&args[idx + 1])?;
                idx += 2;
            }
            flag if flag.starts_with('-') => {
                return Err(format!("unknown scan option '{flag}'"));
            }
            path => {
                targets.push(PathBuf::from(path));
                idx += 1;
            }
        }
    }

    if targets.is_empty() {
        targets.push(PathBuf::from("."));
    }

    let report = scan_paths(&targets)?;
    let rendered = match format {
        OutputFormat::Text => report.format_text(),
        OutputFormat::Sarif => report.format_sarif(),
    };
    let should_fail = report.should_fail(fail_on);

    if let Some(out_path) = &output {
        fs::write(out_path, rendered.as_bytes()).map_err(|err| {
            format!(
                "failed to write scan output '{}': {err}",
                out_path.display()
            )
        })?;
        return Ok((String::new(), should_fail));
    }

    Ok((rendered, should_fail))
}

fn run(args: &[String]) -> Result<(String, bool), String> {
    if args.first().is_some_and(|a| a == "scan") {
        return run_scan(&args[1..]);
    }

    let Some(cli) = parse_args(args)? else {
        return Ok((String::new(), false));
    };

    let xsl = fs::read_to_string(&cli.stylesheet).map_err(|err| {
        format!(
            "failed to read stylesheet '{}': {err}",
            cli.stylesheet.display()
        )
    })?;
    let xml = fs::read_to_string(&cli.input)
        .map_err(|err| format!("failed to read input XML '{}': {err}", cli.input.display()))?;

    let mut config = EngineConfig::secure_defaults();
    config.allow_external_resources = cli.allow_external_resources;
    if let Some(limit) = cli.max_output_bytes {
        config.max_output_bytes = limit;
    }

    let xsl_uri = path_to_file_uri(&cli.stylesheet);
    let xml_uri = path_to_file_uri(&cli.input);

    let noop = NoopResourceLoader;
    let fs_loader = FsResourceLoader;
    let loader: &dyn ResourceLoader = if cli.allow_external_resources {
        &fs_loader
    } else {
        &noop
    };

    let stylesheet = Stylesheet::compile_with_loader(&xsl, &config, loader, Some(&xsl_uri))
        .map_err(|err| err.to_string())?;

    // Each xsl:message goes to standard error, as xsltproc writes it.
    let emit_message = |message: &str| eprintln!("{message}");
    let mut options = TransformOptions::new()
        .with_base_uri(&xml_uri)
        .with_loader(loader)
        .with_message_handler(&emit_message);
    for (name, value) in &cli.string_params {
        options = options.with_string_param(name.as_str(), value.as_str());
    }

    if let Some(out_path) = &cli.output {
        let bytes = stylesheet
            .transform_to_bytes_with_options(&xml, &options)
            .map_err(|err| err.to_string())?;
        fs::write(out_path, bytes)
            .map_err(|err| format!("failed to write output '{}': {err}", out_path.display()))?;
        Ok((String::new(), false))
    } else {
        let text = stylesheet
            .transform_with_options(&xml, &options)
            .map_err(|err| err.to_string())?;
        Ok((text, false))
    }
}

fn main() -> ExitCode {
    let args: Vec<String> = env::args().skip(1).collect();
    match run(&args) {
        Ok((output, should_fail)) => {
            if !output.is_empty() {
                print!("{output}");
            }
            if should_fail {
                ExitCode::FAILURE
            } else {
                ExitCode::SUCCESS
            }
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

    #[test]
    fn parses_stringparam_output_and_external_flags() {
        let args = vec![
            "--allow-external-resources".to_owned(),
            "--stringparam".to_owned(),
            "greeting".to_owned(),
            "hello".to_owned(),
            "--max-output-bytes".to_owned(),
            "4096".to_owned(),
            "-o".to_owned(),
            "out.html".to_owned(),
            "style.xsl".to_owned(),
            "data.xml".to_owned(),
        ];
        let parsed = parse_args(&args)
            .expect("valid flags should parse")
            .expect("should return CliArgs");
        assert!(parsed.allow_external_resources);
        assert_eq!(parsed.max_output_bytes, Some(4096));
        assert_eq!(parsed.output, Some(PathBuf::from("out.html")));
        assert_eq!(
            parsed.string_params,
            vec![("greeting".to_owned(), "hello".to_owned())]
        );
        assert_eq!(parsed.stylesheet, PathBuf::from("style.xsl"));
        assert_eq!(parsed.input, PathBuf::from("data.xml"));
    }

    #[test]
    fn file_uri_round_trips_spaces_and_rejects_http() {
        let uri = "file:///tmp/my%20folder/test.xml";
        assert_eq!(
            file_uri_to_path(uri).expect("file URI should decode"),
            PathBuf::from("/tmp/my folder/test.xml")
        );
        assert!(file_uri_to_path("https://example.org/a.xml").is_err());
    }

    #[test]
    fn scan_subcommand_runs_on_security_fixtures() {
        let fixtures = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../tests/security/xml");
        let args = vec![
            "scan".to_owned(),
            "--format".to_owned(),
            "sarif".to_owned(),
            "--fail-on".to_owned(),
            "none".to_owned(),
            fixtures.to_string_lossy().into_owned(),
        ];
        let (out, should_fail) = run(&args).expect("scan should succeed");
        assert!(!should_fail);
        assert!(out.contains("\"version\": \"2.1.0\""));
        assert!(out.contains("JITS-SEC-001"));
    }
}
