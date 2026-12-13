//! Memory-safe XSLT 1.0 engine for `JITS-XSLT-Solution`.
//!
//! Core stylesheet compilation, template matching, modes, keys, sorting, numbering,
//! and output serializers are authored directly in Phase 3.

#![forbid(unsafe_code)]

use std::fmt;

use jits_xslt_tree::TreeError;
use jits_xslt_xpath::XPathError;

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
    /// Placeholder error until Phase 3 XSLT 1.0 implementation lands.
    NotImplemented,
    /// External resource loading was attempted while disabled.
    ExternalResourceDisabled(String),
    /// Underlying XML tree error.
    Tree(TreeError),
    /// Underlying XPath error.
    XPath(XPathError),
}

impl fmt::Display for XsltError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotImplemented => write!(f, "XSLT 1.0 execution is not yet implemented"),
            Self::ExternalResourceDisabled(uri) => {
                write!(f, "external resource loading is disabled for URI: {uri}")
            }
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

/// Compiled XSLT 1.0 stylesheet stub.
#[derive(Debug)]
pub struct Stylesheet {
    config: EngineConfig,
}

impl Stylesheet {
    /// Compiles an XSLT 1.0 stylesheet document.
    pub fn compile(xsl: &str, config: &EngineConfig) -> Result<Self, XsltError> {
        let _ = (xsl, config);
        Err(XsltError::NotImplemented)
    }

    /// Transforms an XML document string using the compiled stylesheet.
    pub fn transform(&self, xml: &str) -> Result<String, XsltError> {
        let _ = (xml, &self.config);
        Err(XsltError::NotImplemented)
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
