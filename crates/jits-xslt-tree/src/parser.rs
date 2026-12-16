//! Hardened [`XmlParser`] backed by the `xml` crate v1.4 (the xml-rs project),
//! per ADR-0002.
//!
//! The `xml` crate does the XML 1.0 well-formedness work: tokenizing,
//! character and name checks, end-tag matching, duplicate attributes,
//! comments without `--`, reserved `xml`/`xmlns` prefixes, a single root
//! element, character references, and expansion of internal entities. This
//! module turns its event stream into [`DocumentBuilder`] calls and adds the
//! hardening layer from ADR-0002 and ADR-0004:
//!
//! - [`ParserLimits`]: input size, nesting depth, node count, attributes per
//!   element, and entity expansion budgets;
//! - external DTDs and external entities (`SYSTEM`/`PUBLIC`) are rejected;
//!   nothing is ever fetched;
//! - an amplification budget on the total text the document may hold, which
//!   stops "quadratic blowup" (one big entity referenced many times);
//! - explicit namespace declarations, recovered from the in-scope maps the
//!   crate reports, so the builder can create namespace nodes;
//! - DTD metadata: default attributes, tokenized-value normalization, the ID
//!   index for `id()`, and unparsed entities (see [`crate::dtd`]);
//! - a fix for attribute values that reference DTD entities, which the crate
//!   gets wrong (see [`raw_start_tag`]).

use std::collections::BTreeMap;

use xml::attribute::OwnedAttribute;
use xml::common::Position;
use xml::name::OwnedName;
use xml::namespace::Namespace;
use xml::reader::{ErrorKind, ParserConfig, XmlEvent};
use xml::Encoding;

use crate::builder::DocumentBuilder;
use crate::document::Document;
use crate::dtd::{collapse_spaces, AttributeType, Dtd};
use crate::{TreeError, XmlParser};

/// The highest usable [`ParserLimits::max_entity_expansion_depth`]. The `xml`
/// crate keeps this counter in a `u8` and overflows it at 255 (a panic in
/// debug builds, a silently disabled check in release builds), so larger
/// values are clamped to this.
pub const MAX_ENTITY_EXPANSION_DEPTH: u8 = 254;

/// libxml2's entity amplification factor: entity expansion may make the
/// document's text up to this many times larger than the input.
const ENTITY_AMPLIFICATION: usize = 5;

/// Hard limits applied to untrusted XML (ADR-0002, ADR-0004).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ParserLimits {
    /// Largest accepted input, in bytes. Checked before parsing starts.
    pub max_input_bytes: usize,
    /// Deepest accepted element nesting. libxml2's default is also 256.
    pub max_depth: usize,
    /// Most nodes the document may hold, counting the root and every
    /// attribute and namespace node. Each element owns one namespace node
    /// per prefix in scope, so this also stops "namespace node explosion".
    pub max_nodes: usize,
    /// Most attributes one element may have.
    pub max_attributes: usize,
    /// Most entity references expanded while expanding one reference in
    /// content or one attribute value, nested references included. The `xml`
    /// crate counts every expansion, not just nesting levels, so this bounds
    /// fan-out as well as depth: with the default of 10, an entity whose
    /// text uses 10 or more entity references in total is rejected. Values
    /// above [`MAX_ENTITY_EXPANSION_DEPTH`] are clamped.
    pub max_entity_expansion_depth: u8,
    /// Largest text an entity reference may expand to, in bytes. Also the
    /// floor of the document's text budget: the total size of all text and
    /// attribute values may not exceed this, or 5 times the input size
    /// (libxml2's amplification factor), whichever is larger.
    pub max_entity_expansion_length: usize,
}

impl ParserLimits {
    /// Limits for untrusted input.
    #[must_use]
    pub const fn secure_defaults() -> Self {
        Self {
            max_input_bytes: 16 * 1024 * 1024,
            max_depth: 256,
            max_nodes: 1_000_000,
            max_attributes: 1_024,
            max_entity_expansion_depth: 10,
            max_entity_expansion_length: 1024 * 1024,
        }
    }

    /// The most bytes of text and attribute values a document parsed from
    /// `input_len` bytes may contain. Without entities, text can never be
    /// larger than the input, so only entity expansion can reach this.
    #[must_use]
    pub fn text_budget(&self, input_len: usize) -> usize {
        self.max_entity_expansion_length
            .max(input_len.saturating_mul(ENTITY_AMPLIFICATION))
    }
}

impl Default for ParserLimits {
    fn default() -> Self {
        Self::secure_defaults()
    }
}

/// Parses XML with the `xml` crate under [`ParserLimits`].
///
/// ```
/// use jits_xslt_tree::{XmlParser, XmlRsParser};
///
/// let parser = XmlRsParser::with_secure_defaults();
/// let doc = parser.parse(r#"<a xmlns:p="urn:p"><p:b>hi</p:b></a>"#)?;
/// assert_eq!(doc.string_value(doc.root()), "hi");
/// # Ok::<(), jits_xslt_tree::TreeError>(())
/// ```
#[derive(Debug, Clone, Default)]
pub struct XmlRsParser {
    limits: ParserLimits,
}

/// Everything that changes while one document is parsed.
struct ParseState<'s> {
    builder: DocumentBuilder,
    dtd: Option<Dtd>,
    /// In-scope prefix -> URI maps of the open elements. The bottom entry is
    /// the state before the document element: no default namespace.
    scopes: Vec<BTreeMap<String, String>>,
    depth: usize,
    /// One entry per open element: whether its DTD declaration gives it
    /// element-only content.
    element_content: Vec<bool>,
    /// Bytes of text and attribute values added so far, and the cap.
    text_bytes: usize,
    text_budget: usize,
    /// The input as UTF-8 text, when it is, for [`raw_start_tag`].
    source: Option<&'s str>,
    /// Byte offset just past the current event, and its line and column.
    consumed: usize,
    line: u64,
    col: u64,
}

impl ParseState<'_> {
    /// Turns a DTD error found in the document body into a positioned parse
    /// error: a bad attribute value is malformed XML, not an unsupported DTD.
    fn positioned(&self, err: TreeError) -> TreeError {
        match err {
            TreeError::UnsupportedDtd(message) => TreeError::ParseError {
                line: self.line,
                col: self.col,
                message,
            },
            other => other,
        }
    }
}

impl XmlRsParser {
    /// A parser with custom limits.
    #[must_use]
    pub fn new(limits: ParserLimits) -> Self {
        Self { limits }
    }

    /// A parser with [`ParserLimits::secure_defaults`].
    #[must_use]
    pub fn with_secure_defaults() -> Self {
        Self::new(ParserLimits::secure_defaults())
    }

    /// The limits this parser enforces.
    #[must_use]
    pub fn limits(&self) -> &ParserLimits {
        &self.limits
    }

    /// Parses raw bytes, honoring a byte-order mark or the encoding named in
    /// the XML declaration (UTF-8, UTF-16, ISO-8859-1, or US-ASCII).
    pub fn parse_bytes(&self, bytes: &[u8]) -> Result<Document, TreeError> {
        // Byte offsets line up with the text only for UTF-8 input. UTF-16 text
        // can be valid UTF-8 too (as NUL-interleaved ASCII), so rule it out.
        let source = std::str::from_utf8(bytes)
            .ok()
            .filter(|_| !bytes.contains(&0));
        self.run(bytes, None, source)
    }

    /// Rejects oversized input before any parsing work is done.
    fn check_input_bounds(&self, input: &[u8]) -> Result<(), TreeError> {
        if input.len() > self.limits.max_input_bytes {
            return Err(TreeError::LimitExceeded("max input bytes"));
        }
        Ok(())
    }

    /// The `xml` crate settings XPath and XSLT need, plus its built-in limits.
    fn build_reader_config(&self, encoding: Option<Encoding>, text_budget: usize) -> ParserConfig {
        let l = &self.limits;
        let mut c = ParserConfig::new();
        // Whitespace, CDATA, and comments are all visible to XPath.
        c.trim_whitespace = false;
        c.whitespace_to_characters = true;
        c.cdata_to_characters = true;
        c.coalesce_characters = true;
        c.ignore_comments = false;
        // Whitespace outside the document element is not part of the data model.
        c.ignore_root_level_whitespace = true;
        // Strict XML: one document element, no unknown entities.
        c.allow_multiple_root_elements = false;
        c.replace_unknown_entity_references = false;
        c.ignore_end_of_stream = false;
        // A `&str` is already decoded, so a declared encoding must not re-decode it.
        if encoding.is_some() {
            c.override_encoding = encoding;
            c.ignore_invalid_encoding_declarations = true;
        }
        c.max_attributes = l.max_attributes;
        c.max_entity_expansion_depth = l.max_entity_expansion_depth.min(MAX_ENTITY_EXPANSION_DEPTH);
        c.max_entity_expansion_length = l.max_entity_expansion_length;
        // No single text run or attribute value can exceed the whole budget.
        c.max_data_length = text_budget;
        c.max_attribute_length = text_budget;
        c
    }

    /// Parses `bytes`. `source` is the same input as text, when it is UTF-8.
    fn run(
        &self,
        bytes: &[u8],
        encoding: Option<Encoding>,
        source: Option<&str>,
    ) -> Result<Document, TreeError> {
        self.check_input_bounds(bytes)?;
        let text_budget = self.limits.text_budget(bytes.len());
        let mut reader = self
            .build_reader_config(encoding, text_budget)
            .create_reader(bytes);
        let mut state = ParseState {
            builder: DocumentBuilder::new(),
            dtd: None,
            scopes: vec![BTreeMap::from([(String::new(), String::new())])],
            depth: 0,
            element_content: Vec::new(),
            text_bytes: 0,
            text_budget,
            source,
            consumed: 0,
            line: 1,
            col: 1,
        };
        loop {
            let event = reader.next().map_err(map_xml_error)?;
            // The reader pulls bytes one at a time, so this is exactly where
            // the current event ends in the input.
            state.consumed = bytes.len() - reader.source().len();
            let pos = reader.position();
            (state.line, state.col) = (pos.row + 1, pos.column + 1);
            if !self.handle_event(&mut state, event)? {
                break;
            }
        }
        if let Some(dtd) = state.dtd {
            state.builder.set_dtd(dtd);
        }
        state.builder.finish()
    }

    /// Applies one event. Returns `false` at the end of the document.
    fn handle_event(&self, state: &mut ParseState<'_>, event: XmlEvent) -> Result<bool, TreeError> {
        match event {
            XmlEvent::StartDocument { .. } => {}
            XmlEvent::Doctype { syntax } => self.handle_doctype(state, &syntax)?,
            XmlEvent::StartElement {
                name,
                attributes,
                namespace,
            } => self.handle_start_element(state, &name, &attributes, namespace)?,
            XmlEvent::EndElement { .. } => {
                state.depth = state.depth.saturating_sub(1);
                state.element_content.pop();
                state.scopes.pop();
                state.builder.end_element()?;
            }
            // XML 1.0 §2.10: whitespace between the children of an element
            // that the DTD declares with element-only content is element
            // content whitespace, not character data, so it gets no text node.
            // The reader reports whitespace as `Characters`, so check the text.
            XmlEvent::Characters(text) | XmlEvent::Whitespace(text)
                if state.element_content.last() == Some(&true)
                    && text.chars().all(|c| matches!(c, ' ' | '\t' | '\r' | '\n')) => {}
            XmlEvent::Characters(text) | XmlEvent::CData(text) | XmlEvent::Whitespace(text) => {
                // Text only exists inside the document element.
                if state.depth > 0 {
                    self.charge_text(state, text.len())?;
                    state.builder.text(&text)?;
                }
            }
            XmlEvent::Comment(text) => state.builder.comment(&text)?,
            XmlEvent::ProcessingInstruction { name, data } => {
                // XML 1.0 §2.6: the whitespace after the target is not data.
                let data = data.as_deref().unwrap_or("").trim_start();
                state.builder.processing_instruction(&name, data)?;
            }
            XmlEvent::EndDocument => return Ok(false),
        }
        if state.builder.node_count() > self.limits.max_nodes {
            return Err(TreeError::LimitExceeded("max node count"));
        }
        Ok(true)
    }

    /// Reads the DOCTYPE's internal subset; rejects an external DTD subset.
    fn handle_doctype(&self, state: &mut ParseState<'_>, syntax: &str) -> Result<(), TreeError> {
        let dtd = Dtd::parse(syntax, &self.limits)?;
        if let Some(system_id) = dtd.system_id() {
            return Err(TreeError::ExternalDtdForbidden(system_id.to_owned()));
        }
        state.dtd = Some(dtd);
        Ok(())
    }

    fn handle_start_element(
        &self,
        state: &mut ParseState<'_>,
        name: &OwnedName,
        attributes: &[OwnedAttribute],
        namespace: Namespace,
    ) -> Result<(), TreeError> {
        state.depth += 1;
        if state.depth > self.limits.max_depth {
            return Err(TreeError::LimitExceeded("max nesting depth"));
        }
        if attributes.len() > self.limits.max_attributes {
            return Err(TreeError::LimitExceeded("max attributes per element"));
        }
        let element = lexical(name);
        let element_content = state
            .dtd
            .as_ref()
            .is_some_and(|dtd| dtd.has_element_content(&element));
        state.element_content.push(element_content);
        state.builder.start_element(&element)?;
        declare_new_namespaces(state, &namespace)?;
        self.add_attributes(state, &element, attributes)?;
        self.add_default_attributes(state, &element, attributes)?;
        state.scopes.push(namespace.0);
        Ok(())
    }

    /// Adds the attributes written on the element, applying DTD types.
    fn add_attributes(
        &self,
        state: &mut ParseState<'_>,
        element: &str,
        attributes: &[OwnedAttribute],
    ) -> Result<(), TreeError> {
        // Raw source text is needed only when attribute values could
        // reference DTD entities (see `raw_start_tag`).
        let raw_attrs = match (&state.dtd, state.source) {
            (Some(dtd), Some(src)) if dtd.has_internal_entities() => {
                raw_start_tag(src, state.consumed, element)
            }
            _ => None,
        };
        for attr in attributes {
            let attr_name = lexical(&attr.name);
            let ty = state
                .dtd
                .as_ref()
                .and_then(|d| d.attribute_decl(element, &attr_name))
                .map_or(AttributeType::CData, |d| d.ty);
            let raw = raw_attrs
                .as_ref()
                .and_then(|r| r.iter().find(|(n, _)| *n == attr_name).map(|&(_, v)| v));
            let value = match (raw, &state.dtd) {
                (Some(raw), Some(dtd)) if references_entity(raw) => dtd
                    .attribute_value(raw, ty, &self.limits)
                    .map_err(|e| state.positioned(e))?,
                _ if ty.is_tokenized() => collapse_spaces(&attr.value),
                _ => attr.value.clone(),
            };
            self.charge_text(state, value.len())?;
            if ty == AttributeType::Id || attr_name == "xml:id" {
                state.builder.id_attribute(&attr_name, &value)?;
            } else {
                state.builder.attribute(&attr_name, &value)?;
            }
        }
        Ok(())
    }

    /// Adds DTD default and `#FIXED` attributes the element did not specify.
    fn add_default_attributes(
        &self,
        state: &mut ParseState<'_>,
        element: &str,
        attributes: &[OwnedAttribute],
    ) -> Result<(), TreeError> {
        let Some(dtd) = state.dtd.as_ref() else {
            return Ok(());
        };
        let mut defaults = Vec::new();
        for decl in dtd.attributes_for(element) {
            let Some(value) = decl.default.value() else {
                continue;
            };
            // A defaulted namespace declaration would change how names
            // already resolved; it is not supported (see ADR-0002).
            let is_xmlns = &*decl.name == "xmlns" || decl.name.starts_with("xmlns:");
            let present = attributes.iter().any(|a| lexical(&a.name) == *decl.name);
            if !is_xmlns && !present {
                defaults.push((decl.name.clone(), value.to_owned(), decl.ty));
            }
        }
        for (name, value, ty) in defaults {
            self.charge_text(state, value.len())?;
            if ty == AttributeType::Id {
                state.builder.id_attribute(&name, &value)?;
            } else {
                state.builder.attribute(&name, &value)?;
            }
        }
        Ok(())
    }

    /// Counts text against the document's amplification budget.
    fn charge_text(&self, state: &mut ParseState<'_>, len: usize) -> Result<(), TreeError> {
        state.text_bytes = state.text_bytes.saturating_add(len);
        if state.text_bytes > state.text_budget {
            return Err(TreeError::LimitExceeded(
                "entity amplification (text budget)",
            ));
        }
        Ok(())
    }
}

impl XmlParser for XmlRsParser {
    fn parse(&self, xml: &str) -> Result<Document, TreeError> {
        self.run(xml.as_bytes(), Some(Encoding::Utf8), Some(xml))
    }
}

/// Declares on the builder only the bindings that differ from the parent's.
/// The `xml` crate reports the full in-scope map for every element.
fn declare_new_namespaces(
    state: &mut ParseState<'_>,
    namespace: &Namespace,
) -> Result<(), TreeError> {
    let parent = state
        .scopes
        .last()
        .ok_or(TreeError::MalformedTree("namespace scope stack underflow"))?;
    for (prefix, uri) in &namespace.0 {
        if prefix == "xml" || prefix == "xmlns" || parent.get(prefix) == Some(uri) {
            continue;
        }
        let prefix = (!prefix.is_empty()).then_some(prefix.as_str());
        state.builder.namespace(prefix, uri)?;
    }
    Ok(())
}

/// The name as written in the source: `prefix:local` or `local`.
fn lexical(name: &OwnedName) -> String {
    match &name.prefix {
        Some(p) => format!("{p}:{}", name.local_name),
        None => name.local_name.clone(),
    }
}

/// Finds the source text of the start tag that ends at byte offset `end` and
/// returns its attributes as `(lexical name, raw value)` pairs.
///
/// Why this exists: inside an attribute value, the `xml` crate pastes an
/// entity's replacement text in as-is, without expanding the references in
/// it or normalizing its whitespace (XML 1.0 §3.3.3 requires both). So when
/// a raw value references a DTD entity, the value is recomputed from here.
///
/// A start tag cannot contain `<` (attribute values must escape it), so the
/// tag begins at the last `<` before `end`. Returns `None` when the text
/// there is not a start tag named `name`, which happens for elements that
/// came from an entity's replacement text: `end` then points just past the
/// entity reference. Callers keep the parser's value in that case.
fn raw_start_tag<'s>(src: &'s str, end: usize, name: &str) -> Option<Vec<(&'s str, &'s str)>> {
    const WS: [char; 4] = [' ', '\t', '\r', '\n'];
    let tag = src.get(..end)?.strip_suffix('>')?;
    let tag = &tag[tag.rfind('<')? + 1..];
    let tag = tag.strip_suffix('/').unwrap_or(tag);
    let mut rest = tag.strip_prefix(name)?;
    if !(rest.is_empty() || rest.starts_with(WS)) {
        return None;
    }
    let mut attrs = Vec::new();
    loop {
        rest = rest.trim_start_matches(WS);
        if rest.is_empty() {
            return Some(attrs);
        }
        let eq = rest.find('=')?;
        let attr_name = rest[..eq].trim_end_matches(WS);
        rest = rest[eq + 1..].trim_start_matches(WS);
        let quote = rest.chars().next().filter(|&q| q == '"' || q == '\'')?;
        let close = rest[1..].find(quote)?;
        attrs.push((attr_name, &rest[1..1 + close]));
        rest = &rest[close + 2..];
    }
}

/// `true` if a raw attribute value references an entity other than the five
/// predefined ones (character references do not count).
fn references_entity(raw: &str) -> bool {
    raw.split('&').skip(1).any(|after| {
        let name = after.split(';').next().unwrap_or("");
        !name.starts_with('#') && !matches!(name, "lt" | "gt" | "amp" | "apos" | "quot")
    })
}

/// Converts an `xml` crate error, keeping its position. Limit violations
/// become [`TreeError::LimitExceeded`] so callers can tell hostile input from
/// malformed input.
fn map_xml_error(err: xml::reader::Error) -> TreeError {
    let pos = err.position();
    let message = match err.kind() {
        ErrorKind::Syntax(msg) => msg.to_string(),
        ErrorKind::UnexpectedEof => "unexpected end of input".to_owned(),
        _ => err.msg(),
    };
    if message == "Entity too big" {
        return TreeError::LimitExceeded("entity expansion");
    }
    if message.starts_with("This document is larger/more complex") {
        return TreeError::LimitExceeded(
            "size limit (text budget, attribute count, or name length)",
        );
    }
    TreeError::ParseError {
        line: pos.row + 1,
        col: pos.column + 1,
        message,
    }
}
