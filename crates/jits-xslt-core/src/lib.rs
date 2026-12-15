//! Memory-safe XSLT 1.0 engine for `JITS-XSLT-Solution`.
//!
//! Core stylesheet compilation, template matching, modes, keys, sorting, numbering,
//! and output serializers are authored directly in Phase 3.

#![forbid(unsafe_code)]

use std::fmt;

use jits_xslt_tree::TreeError;
use jits_xslt_xpath::XPathError;

mod avt;
mod compile;
mod decimal;
mod eval;
mod numbering;
mod pattern;
mod result;
mod serialize;
mod sort;
mod uri;

pub use avt::{parse_avt, AvtError, AvtPart};
pub use compile::{
    CompiledAttribute, CompiledAttributeValue, CompiledAvtPart, CompiledExpression, ExpandedQName,
    OutputMethod, OutputProfile, Stylesheet, TemplateNode, TemplateRule,
};
pub use pattern::{KeyPatternResolver, Pattern, PatternBranch, PatternError};
pub use uri::{resolve_relative_uri, UriError};

/// Security and execution limits for XSLT transformations (see ADR-0004).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EngineConfig {
    /// Whether `document()`, `xsl:include`, and `xsl:import` may load external URIs.
    pub allow_external_resources: bool,
    /// Maximum template recursion depth.
    pub max_recursion_depth: usize,
    /// Maximum output size in bytes.
    pub max_output_bytes: usize,
}

impl EngineConfig {
    /// Returns secure defaults: external resources disabled and bounded execution.
    #[must_use]
    pub const fn secure_defaults() -> Self {
        Self {
            allow_external_resources: false,
            max_recursion_depth: 256,
            max_output_bytes: 32 * 1024 * 1024,
        }
    }
}

impl Default for EngineConfig {
    fn default() -> Self {
        Self::secure_defaults()
    }
}

/// Synchronous resource loader trait (see ADR-0005).
pub trait ResourceLoader {
    /// Loads a referenced XML/XSLT resource by URI.
    fn load(&self, uri: &str) -> Result<String, XsltError>;

    /// Resolves a reference against its base URI.
    ///
    /// The default implementation follows RFC 3986 §5.2 and supports the
    /// documented rootless-path behavior when no base is available. Hosts
    /// with virtual resource names may override this method.
    fn resolve(&self, base_uri: Option<&str>, href: &str) -> Result<String, XsltError> {
        resolve_relative_uri(base_uri, href).map_err(|error| XsltError::Compile(error.to_string()))
    }
}

/// Default resource loader that blocks all external resource access.
#[derive(Debug, Default, Clone, Copy)]
pub struct NoopResourceLoader;

impl ResourceLoader for NoopResourceLoader {
    fn load(&self, uri: &str) -> Result<String, XsltError> {
        Err(XsltError::ExternalResourceDisabled(uri.to_owned()))
    }
}

/// Errors returned during XSLT compilation or transformation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum XsltError {
    /// Placeholder error until runtime transformation lands in Step 3.2.
    NotImplemented,
    /// Runtime transformation failed.
    Runtime(String),
    /// Output serialization failed.
    Serialization(String),
    /// The configured template recursion limit was exceeded.
    RecursionLimitExceeded(usize),
    /// The configured serialized output limit was exceeded.
    OutputLimitExceeded(usize),
    /// Transformation terminated by an `xsl:message` with `terminate="yes"`.
    Terminated(String),
    /// External resource loading was attempted while disabled.
    ExternalResourceDisabled(String),
    /// Invalid stylesheet structure or URI handling during compilation.
    Compile(String),
    /// Malformed attribute value template.
    InvalidAvt(String),
    /// Malformed XSLT match pattern.
    InvalidPattern(String),
    /// A direct or indirect import/include cycle was found.
    ImportCycle(String),
    /// Underlying XML tree error.
    Tree(TreeError),
    /// Underlying XPath error.
    XPath(XPathError),
}

impl fmt::Display for XsltError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotImplemented => write!(f, "XSLT 1.0 execution is not yet implemented"),
            Self::Runtime(message) => write!(f, "XSLT runtime error: {message}"),
            Self::Serialization(message) => write!(f, "XSLT serialization error: {message}"),
            Self::RecursionLimitExceeded(limit) => {
                write!(f, "XSLT template recursion limit exceeded: {limit}")
            }
            Self::OutputLimitExceeded(limit) => {
                write!(f, "XSLT output limit exceeded: {limit} bytes")
            }
            Self::Terminated(message) => write!(f, "XSLT transformation terminated: {message}"),
            Self::ExternalResourceDisabled(uri) => {
                write!(f, "external resource loading is disabled for URI: {uri}")
            }
            Self::Compile(message) => write!(f, "stylesheet compilation error: {message}"),
            Self::InvalidAvt(message) => write!(f, "invalid attribute value template: {message}"),
            Self::InvalidPattern(message) => write!(f, "invalid match pattern: {message}"),
            Self::ImportCycle(uri) => write!(f, "stylesheet import/include cycle at URI: {uri}"),
            Self::Tree(err) => write!(f, "tree error: {err}"),
            Self::XPath(err) => write!(f, "xpath error: {err}"),
        }
    }
}

impl std::error::Error for XsltError {}

impl From<TreeError> for XsltError {
    fn from(err: TreeError) -> Self {
        Self::Tree(err)
    }
}

impl From<XPathError> for XsltError {
    fn from(err: XPathError) -> Self {
        Self::XPath(err)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn secure_defaults_disable_external_resources() {
        let cfg = EngineConfig::secure_defaults();
        assert!(!cfg.allow_external_resources);
        assert!(cfg.max_recursion_depth > 0);
        assert!(cfg.max_output_bytes > 0);
    }

    #[test]
    fn noop_loader_rejects_external_uris() {
        let loader = NoopResourceLoader;
        assert_eq!(
            loader.load("https://example.com/secret.xml"),
            Err(XsltError::ExternalResourceDisabled(
                "https://example.com/secret.xml".to_owned()
            ))
        );
    }
}
