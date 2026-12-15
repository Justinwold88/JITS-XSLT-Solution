//! Static XML/XSLT security scanner (`jits-xslt scan`) with SARIF 2.1.0 output.

use std::fmt::Write as _;
use std::fs;
use std::path::{Path, PathBuf};

use jits_xslt_tree::{XmlParser, XmlRsParser};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Severity {
    Note,
    Warning,
    Error,
}

impl Severity {
    const fn sarif_level(self) -> &'static str {
        match self {
            Self::Note => "note",
            Self::Warning => "warning",
            Self::Error => "error",
        }
    }

    const fn label(self) -> &'static str {
        match self {
            Self::Note => "note",
            Self::Warning => "warning",
            Self::Error => "error",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FailThreshold {
    None,
    Note,
    Warning,
    Error,
}

impl FailThreshold {
    pub fn parse(value: &str) -> Result<Self, String> {
        match value {
            "none" => Ok(Self::None),
            "note" => Ok(Self::Note),
            "warning" => Ok(Self::Warning),
            "error" => Ok(Self::Error),
            other => Err(format!(
                "invalid --fail-on '{other}' (expected none|error|warning|note)"
            )),
        }
    }

    const fn triggered_by(self, severity: Severity) -> bool {
        match self {
            Self::None => false,
            Self::Note => true,
            Self::Warning => matches!(severity, Severity::Warning | Severity::Error),
            Self::Error => matches!(severity, Severity::Error),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OutputFormat {
    Text,
    Sarif,
}

impl OutputFormat {
    pub fn parse(value: &str) -> Result<Self, String> {
        match value {
            "text" => Ok(Self::Text),
            "sarif" => Ok(Self::Sarif),
            other => Err(format!("invalid --format '{other}' (expected text|sarif)")),
        }
    }
}

#[derive(Debug, Clone, Copy)]
struct RuleMeta {
    id: &'static str,
    name: &'static str,
    severity: Severity,
    cwe: &'static str,
    short_description: &'static str,
    help: &'static str,
}

const RULES: &[RuleMeta] = &[
    RuleMeta {
        id: "JITS-SEC-001",
        name: "ExternalEntityOrDtdReference",
        severity: Severity::Error,
        cwe: "CWE-611",
        short_description: "External XML entity or external DTD subset declaration (XXE risk)",
        help: "Disable external entity resolution and avoid SYSTEM/PUBLIC declarations in untrusted XML.",
    },
    RuleMeta {
        id: "JITS-SEC-002",
        name: "EntityExpansionAmplification",
        severity: Severity::Error,
        cwe: "CWE-776",
        short_description: "Nested internal DTD entity expansion (Billion Laughs / DoS risk)",
        help: "Remove nested internal DTD entity references or enforce strict expansion depth and text budgets.",
    },
    RuleMeta {
        id: "JITS-SEC-003",
        name: "ExternalXsltResourceFetch",
        severity: Severity::Warning,
        cwe: "CWE-611",
        short_description: "External XSLT resource reference via xsl:include, xsl:import, or document()",
        help: "Verify that external stylesheet and document() fetches are disabled by default (allow_external_resources = false).",
    },
    RuleMeta {
        id: "JITS-SEC-004",
        name: "DisableOutputEscapingXss",
        severity: Severity::Warning,
        cwe: "CWE-79",
        short_description: "disable-output-escaping=\"yes\" bypasses XML/HTML output escaping",
        help: "Avoid disable-output-escaping=\"yes\" on untrusted input to prevent cross-site scripting (XSS).",
    },
    RuleMeta {
        id: "JITS-SEC-005",
        name: "DangerousExtensionNamespaceOrCall",
        severity: Severity::Error,
        cwe: "CWE-94",
        short_description: "Legacy XSLT script/file-write extension namespace or instruction",
        help: "Remove msxsl:script, Xalan/Saxon Java extensions, or exsl:document/redirect:write side-effect calls.",
    },
    RuleMeta {
        id: "JITS-SEC-006",
        name: "MalformedOrHostileXmlStructure",
        severity: Severity::Note,
        cwe: "CWE-20",
        short_description: "XML fails strict well-formedness or resource-bounded parsing",
        help: "Inspect the document for malformed markup, duplicate attributes, excessive depth, or entity blowups.",
    },
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Finding {
    pub rule_id: &'static str,
    pub severity: Severity,
    pub uri: String,
    pub line: usize,
    pub column: usize,
    pub message: String,
}

#[derive(Debug, Clone)]
pub struct ScanReport {
    pub files_scanned: usize,
    pub findings: Vec<Finding>,
}

impl ScanReport {
    #[must_use]
    pub fn should_fail(&self, threshold: FailThreshold) -> bool {
        self.findings
            .iter()
            .any(|f| threshold.triggered_by(f.severity))
    }

    #[must_use]
    pub fn format_text(&self) -> String {
        let mut out = String::new();
        for f in &self.findings {
            let _ = writeln!(
                out,
                "{}:{}:{}: [{}] {} — {}",
                f.uri,
                f.line,
                f.column,
                f.severity.label(),
                f.rule_id,
                f.message
            );
        }
        let errors = self
            .findings
            .iter()
            .filter(|f| f.severity == Severity::Error)
            .count();
        let warnings = self
            .findings
            .iter()
            .filter(|f| f.severity == Severity::Warning)
            .count();
        let notes = self
            .findings
            .iter()
            .filter(|f| f.severity == Severity::Note)
            .count();
        let _ = writeln!(
            out,
            "jits-xslt scan: {} file(s) scanned, {} finding(s) ({} error, {} warning, {} note)",
            self.files_scanned,
            self.findings.len(),
            errors,
            warnings,
            notes
        );
        out
    }

    #[must_use]
    pub fn format_sarif(&self) -> String {
        let mut out = String::from("{\n");
        out.push_str("  \"$schema\": \"https://json.schemastore.org/sarif-2.1.0.json\",\n");
        out.push_str("  \"version\": \"2.1.0\",\n");
        out.push_str("  \"runs\": [\n    {\n");
        out.push_str("      \"tool\": {\n        \"driver\": {\n");
        out.push_str("          \"name\": \"jits-xslt scan\",\n");
        let _ = writeln!(
            out,
            "          \"version\": \"{}\",",
            json_escape(env!("CARGO_PKG_VERSION"))
        );
        out.push_str("          \"informationUri\": \"https://github.com/Justinwold88/JITS-XSLT-Solution\",\n");
        out.push_str("          \"rules\": [\n");
        for (idx, rule) in RULES.iter().enumerate() {
            let comma = if idx + 1 < RULES.len() { "," } else { "" };
            out.push_str("            {\n");
            let _ = writeln!(out, "              \"id\": \"{}\",", json_escape(rule.id));
            let _ = writeln!(
                out,
                "              \"name\": \"{}\",",
                json_escape(rule.name)
            );
            let _ = writeln!(
                out,
                "              \"shortDescription\": {{ \"text\": \"{}\" }},",
                json_escape(rule.short_description)
            );
            let _ = writeln!(
                out,
                "              \"help\": {{ \"text\": \"{}\" }},",
                json_escape(rule.help)
            );
            let _ = writeln!(
                out,
                "              \"defaultConfiguration\": {{ \"level\": \"{}\" }},",
                rule.severity.sarif_level()
            );
            let _ = writeln!(
                out,
                "              \"properties\": {{ \"tags\": [\"security\", \"{}\"] }}",
                json_escape(rule.cwe)
            );
            let _ = writeln!(out, "            }}{comma}");
        }
        out.push_str("          ]\n        }\n      },\n");
        out.push_str("      \"results\": [\n");
        for (idx, f) in self.findings.iter().enumerate() {
            let comma = if idx + 1 < self.findings.len() {
                ","
            } else {
                ""
            };
            out.push_str("        {\n");
            let _ = writeln!(out, "          \"ruleId\": \"{}\",", json_escape(f.rule_id));
            let _ = writeln!(
                out,
                "          \"level\": \"{}\",",
                f.severity.sarif_level()
            );
            let _ = writeln!(
                out,
                "          \"message\": {{ \"text\": \"{}\" }},",
                json_escape(&f.message)
            );
            out.push_str("          \"locations\": [\n            {\n");
            out.push_str("              \"physicalLocation\": {\n");
            let _ = writeln!(
                out,
                "                \"artifactLocation\": {{ \"uri\": \"{}\" }},",
                json_escape(&f.uri)
            );
            let _ = writeln!(
                out,
                "                \"region\": {{ \"startLine\": {}, \"startColumn\": {} }}",
                f.line.max(1),
                f.column.max(1)
            );
            out.push_str("              }\n            }\n          ]\n");
            let _ = writeln!(out, "        }}{comma}");
        }
        out.push_str("      ]\n    }\n  ]\n}\n");
        out
    }
}

fn json_escape(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for ch in input.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => {
                let _ = write!(out, "\\u{:04x}", c as u32);
            }
            c => out.push(c),
        }
    }
    out
}

fn is_scannable_extension(path: &Path) -> bool {
    let Some(ext) = path.extension().and_then(|e| e.to_str()) else {
        return false;
    };
    matches!(
        ext.to_ascii_lowercase().as_str(),
        "xml" | "xsl" | "xslt" | "xsd" | "svg" | "rss" | "atom" | "opml"
    )
}

fn collect_files(targets: &[PathBuf]) -> Result<Vec<PathBuf>, String> {
    let mut files = Vec::new();
    for target in targets {
        if target.is_file() {
            files.push(target.clone());
        } else if target.is_dir() {
            walk_dir(target, &mut files)?;
        } else {
            return Err(format!("scan target not found: '{}'", target.display()));
        }
    }
    files.sort();
    files.dedup();
    Ok(files)
}

fn walk_dir(dir: &Path, out: &mut Vec<PathBuf>) -> Result<(), String> {
    let entries = fs::read_dir(dir)
        .map_err(|err| format!("failed to read directory '{}': {err}", dir.display()))?;
    for entry in entries {
        let entry = entry.map_err(|err| format!("failed to read entry: {err}"))?;
        let path = entry.path();
        if path.is_dir() {
            let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
            if matches!(name, ".git" | "target" | "node_modules" | ".venv") {
                continue;
            }
            walk_dir(&path, out)?;
        } else if is_scannable_extension(&path) {
            out.push(path);
        }
    }
    Ok(())
}

pub fn scan_paths(targets: &[PathBuf]) -> Result<ScanReport, String> {
    let files = collect_files(targets)?;
    let parser = XmlRsParser::with_secure_defaults();
    let mut findings = Vec::new();

    for path in &files {
        let Ok(content) = fs::read_to_string(path) else {
            continue;
        };
        let uri = path.to_string_lossy().replace('\\', "/");
        scan_source(&uri, &content, &parser, &mut findings);
    }

    Ok(ScanReport {
        files_scanned: files.len(),
        findings,
    })
}

pub fn scan_source(uri: &str, content: &str, parser: &XmlRsParser, findings: &mut Vec<Finding>) {
    let mut entity_names_in_values = Vec::new();
    let mut entity_decl_count = 0usize;

    for (idx, line) in content.lines().enumerate() {
        let line_no = idx + 1;
        let lower = line.to_ascii_lowercase();

        // JITS-SEC-001: External entity / external DTD subset
        if (lower.contains("<!entity") || lower.contains("<!doctype"))
            && (lower.contains(" system ") || lower.contains(" public "))
        {
            findings.push(Finding {
                rule_id: "JITS-SEC-001",
                severity: Severity::Error,
                uri: uri.to_owned(),
                line: line_no,
                column: 1,
                message:
                    "External DTD subset or SYSTEM/PUBLIC entity declaration detected (XXE risk)"
                        .to_owned(),
            });
        }

        // JITS-SEC-002: Internal entity expansion / Billion Laughs indicators
        if lower.contains("<!entity") {
            entity_decl_count += 1;
            if let Some(quote_idx) = line.find(['"', '\'']) {
                let value = &line[quote_idx..];
                let ref_count = value.matches('&').count();
                if ref_count >= 2 || entity_decl_count > 16 {
                    entity_names_in_values.push((line_no, ref_count));
                }
            }
        }

        // JITS-SEC-003: External XSLT resource fetch
        if (lower.contains("<xsl:include") || lower.contains("<xsl:import"))
            && lower.contains("href=")
        {
            findings.push(Finding {
                rule_id: "JITS-SEC-003",
                severity: Severity::Warning,
                uri: uri.to_owned(),
                line: line_no,
                column: line.find("<xsl:").map_or(1, |c| c + 1),
                message: "External stylesheet reference via xsl:include/xsl:import".to_owned(),
            });
        }
        if let Some(doc_col) = lower.find("document(") {
            let after = &lower[doc_col + "document(".len()..];
            let trimmed = after.trim_start();
            if !(trimmed.starts_with("''") || trimmed.starts_with("\"\"")) {
                findings.push(Finding {
                    rule_id: "JITS-SEC-003",
                    severity: Severity::Warning,
                    uri: uri.to_owned(),
                    line: line_no,
                    column: doc_col + 1,
                    message: "XSLT document() call may attempt external resource loading"
                        .to_owned(),
                });
            }
        }

        // JITS-SEC-004: disable-output-escaping="yes"
        if lower.contains("disable-output-escaping")
            && (lower.contains("= \"yes\"")
                || lower.contains("=\"yes\"")
                || lower.contains("='yes'"))
        {
            findings.push(Finding {
                rule_id: "JITS-SEC-004",
                severity: Severity::Warning,
                uri: uri.to_owned(),
                line: line_no,
                column: lower.find("disable-output-escaping").map_or(1, |c| c + 1),
                message: "disable-output-escaping=\"yes\" disables XML/HTML escaping (XSS risk)"
                    .to_owned(),
            });
        }

        // JITS-SEC-005: Legacy script / side-effect extension namespaces
        for pattern in [
            "schemas.microsoft.com/xslt",
            "msxsl:script",
            "xml.apache.org/xalan",
            "saxon.sf.net",
            "exslt.org/common",
            "exsl:document",
            "redirect:write",
        ] {
            if let Some(col) = lower.find(pattern) {
                findings.push(Finding {
                    rule_id: "JITS-SEC-005",
                    severity: Severity::Error,
                    uri: uri.to_owned(),
                    line: line_no,
                    column: col + 1,
                    message: format!(
                        "Legacy XSLT extension '{pattern}' detected (code-exec/side-effect risk)"
                    ),
                });
            }
        }
    }

    for (line_no, refs) in entity_names_in_values {
        findings.push(Finding {
            rule_id: "JITS-SEC-002",
            severity: Severity::Error,
            uri: uri.to_owned(),
            line: line_no,
            column: 1,
            message: format!(
                "Nested internal DTD entity expansion detected ({refs} references; DoS amplification risk)"
            ),
        });
    }

    // JITS-SEC-006: Strict resource-bounded XML structure check
    if let Err(err) = parser.parse(content) {
        let already_flagged_dtd = findings
            .iter()
            .any(|f| f.uri == uri && matches!(f.rule_id, "JITS-SEC-001" | "JITS-SEC-002"));
        if !already_flagged_dtd {
            findings.push(Finding {
                rule_id: "JITS-SEC-006",
                severity: Severity::Note,
                uri: uri.to_owned(),
                line: 1,
                column: 1,
                message: format!("Strict XML parser rejected input: {err}"),
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_xxe_billion_laughs_doe_and_extensions() {
        let parser = XmlRsParser::with_secure_defaults();
        let mut findings = Vec::new();
        let sample = r#"<!DOCTYPE root [
  <!ENTITY xxe SYSTEM "file:///etc/passwd">
  <!ENTITY lol2 "&lol;&lol;&lol;">
]>
<xsl:stylesheet version="1.0" xmlns:xsl="http://www.w3.org/1999/XSL/Transform" xmlns:msxsl="urn:schemas-microsoft-com:xslt">
  <msxsl:script language="JScript"/>
  <xsl:template match="/">
    <xsl:value-of select="document('https://evil.example/a.xml')" disable-output-escaping="yes"/>
  </xsl:template>
</xsl:stylesheet>"#;

        scan_source("sample.xsl", sample, &parser, &mut findings);
        let ids: Vec<&str> = findings.iter().map(|f| f.rule_id).collect();
        assert!(ids.contains(&"JITS-SEC-001"), "missing XXE rule: {ids:?}");
        assert!(
            ids.contains(&"JITS-SEC-002"),
            "missing entity bomb rule: {ids:?}"
        );
        assert!(
            ids.contains(&"JITS-SEC-003"),
            "missing external doc rule: {ids:?}"
        );
        assert!(
            ids.contains(&"JITS-SEC-004"),
            "missing DOE XSS rule: {ids:?}"
        );
        assert!(
            ids.contains(&"JITS-SEC-005"),
            "missing script extension rule: {ids:?}"
        );
    }

    #[test]
    fn sarif_output_is_valid_2_1_0_shape() {
        let report = ScanReport {
            files_scanned: 1,
            findings: vec![Finding {
                rule_id: "JITS-SEC-001",
                severity: Severity::Error,
                uri: "test\"quote.xml".to_owned(),
                line: 2,
                column: 1,
                message: "XXE \"test\"".to_owned(),
            }],
        };
        let sarif = report.format_sarif();
        assert!(sarif.contains("\"version\": \"2.1.0\""));
        assert!(sarif.contains("\"ruleId\": \"JITS-SEC-001\""));
        assert!(sarif.contains("test\\\"quote.xml"));
        assert!(report.should_fail(FailThreshold::Error));
        assert!(!report.should_fail(FailThreshold::None));
    }
}
