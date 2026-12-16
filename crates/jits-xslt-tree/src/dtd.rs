//! Internal DTD subset metadata (see ADR-0002).
//!
//! XML parsers in Rust skip most of the `<!DOCTYPE ...>` internal subset, but
//! XPath and XSLT need three things from it:
//!
//! - which attributes are declared `ID`, so XPath `id()` can find elements;
//! - default and `#FIXED` attribute values, which must appear in the tree as
//!   if they had been written on the element;
//! - unparsed (`NDATA`) entities, for XSLT `unparsed-entity-uri()`;
//! - which elements have element-only content (`EMPTY` or a children model
//!   without `#PCDATA`), so whitespace between their children can be left
//!   out of the tree as element content whitespace (XML 1.0 §2.10, §3.2.1).
//!
//! [`Dtd::parse`] reads the DOCTYPE text and records those declarations. It
//! never fetches anything. An external DTD subset (`SYSTEM`/`PUBLIC` on the
//! DOCTYPE itself) is recorded here, and [`XmlRsParser`](crate::XmlRsParser)
//! then rejects the document (ADR-0002). External parsed entities are
//! rejected here outright, because the underlying parser would silently
//! replace references to them with nothing. Parameter entities are not
//! supported and are rejected too.

use std::collections::{HashMap, HashSet};

use crate::parser::ParserLimits;
use crate::TreeError;

/// The declared type of an attribute (XML 1.0 §3.3.1).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AttributeType {
    /// `CDATA`: any string. The only type whose values are not whitespace-collapsed.
    CData,
    /// `ID`: the value identifies its element for XPath `id()`.
    Id,
    /// `IDREF`.
    IdRef,
    /// `IDREFS`.
    IdRefs,
    /// `ENTITY`.
    Entity,
    /// `ENTITIES`.
    Entities,
    /// `NMTOKEN`.
    NmToken,
    /// `NMTOKENS`.
    NmTokens,
    /// `NOTATION (a|b)`.
    Notation,
    /// An enumeration `(a|b|c)`.
    Enumeration,
}

impl AttributeType {
    /// `true` for every type except `CDATA`. Values of tokenized types have
    /// leading and trailing spaces removed and inner runs of spaces collapsed
    /// (XML 1.0 §3.3.3).
    #[must_use]
    pub fn is_tokenized(self) -> bool {
        self != AttributeType::CData
    }
}

/// The default declaration of an attribute.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AttributeDefault {
    /// `#REQUIRED`.
    Required,
    /// `#IMPLIED`: no default.
    Implied,
    /// `#FIXED "value"` (already normalized).
    Fixed(Box<str>),
    /// `"value"` (already normalized).
    Value(Box<str>),
}

impl AttributeDefault {
    /// The value to add when the attribute is missing from an element, if any.
    #[must_use]
    pub fn value(&self) -> Option<&str> {
        match self {
            Self::Fixed(v) | Self::Value(v) => Some(v),
            Self::Required | Self::Implied => None,
        }
    }
}

/// One attribute declared in an `<!ATTLIST ...>`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AttributeDecl {
    /// The attribute's lexical QName, as written in the DTD.
    pub name: Box<str>,
    /// The declared type.
    pub ty: AttributeType,
    /// The default declaration.
    pub default: AttributeDefault,
}

/// An unparsed entity: `<!ENTITY name SYSTEM "uri" NDATA notation>`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnparsedEntity {
    /// The entity name.
    pub name: Box<str>,
    /// The system identifier (URI), unresolved.
    pub system_id: Box<str>,
    /// The public identifier, if any.
    pub public_id: Option<Box<str>>,
    /// The notation name.
    pub notation: Box<str>,
}

/// Metadata read from a document's `<!DOCTYPE ...>` declaration.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Dtd {
    name: Box<str>,
    public_id: Option<Box<str>>,
    system_id: Option<Box<str>>,
    internal_entities: Vec<(Box<str>, Box<str>)>,
    unparsed_entities: Vec<UnparsedEntity>,
    /// Element lexical QName -> its declared attributes, first declaration wins.
    attributes: HashMap<Box<str>, Vec<AttributeDecl>>,
    /// Lexical QNames of elements declared `EMPTY` or with a children content
    /// model (no `#PCDATA`).
    element_content: HashSet<Box<str>>,
}

impl Dtd {
    /// The document type name (the root element name the DTD expects).
    #[must_use]
    pub fn name(&self) -> &str {
        &self.name
    }

    /// The public identifier of the external subset, if one was named.
    #[must_use]
    pub fn public_id(&self) -> Option<&str> {
        self.public_id.as_deref()
    }

    /// The system identifier of the external subset, if one was named. It is
    /// never loaded.
    #[must_use]
    pub fn system_id(&self) -> Option<&str> {
        self.system_id.as_deref()
    }

    /// The replacement text of an internal general entity (XML 1.0 §4.5):
    /// its literal value with character references expanded and references
    /// to other general entities left in place. The parser expands
    /// references to it; this is informational.
    #[must_use]
    pub fn internal_entity(&self, name: &str) -> Option<&str> {
        self.internal_entities
            .iter()
            .find(|(n, _)| &**n == name)
            .map(|(_, v)| &**v)
    }

    /// `true` if the DTD declares at least one internal general entity.
    pub(crate) fn has_internal_entities(&self) -> bool {
        !self.internal_entities.is_empty()
    }

    /// Looks up an unparsed (`NDATA`) entity by name.
    #[must_use]
    pub fn unparsed_entity(&self, name: &str) -> Option<&UnparsedEntity> {
        self.unparsed_entities.iter().find(|e| &*e.name == name)
    }

    /// Whether the element with this lexical QName is declared with
    /// element-only content: `EMPTY`, or a children content model that does
    /// not allow `#PCDATA` (XML 1.0 §3.2). Whitespace between its children
    /// is element content whitespace, not character data.
    #[must_use]
    pub fn has_element_content(&self, element: &str) -> bool {
        self.element_content.contains(element)
    }

    /// The attributes declared for the element with this lexical QName.
    #[must_use]
    pub fn attributes_for(&self, element: &str) -> &[AttributeDecl] {
        self.attributes.get(element).map_or(&[], Vec::as_slice)
    }

    /// The declaration of one attribute of one element, by lexical QNames.
    #[must_use]
    pub fn attribute_decl(&self, element: &str, attribute: &str) -> Option<&AttributeDecl> {
        self.attributes_for(element)
            .iter()
            .find(|d| &*d.name == attribute)
    }

    /// Parses the full text of a `<!DOCTYPE ...>` declaration.
    pub fn parse(syntax: &str, limits: &ParserLimits) -> Result<Self, TreeError> {
        let mut c = Cursor { s: syntax, pos: 0 };
        let mut dtd = Dtd::default();

        c.expect("<!DOCTYPE")?;
        c.require_ws()?;
        dtd.name = c.name()?.into();
        c.skip_ws();
        if let Some((public_id, system_id)) = c.external_id()? {
            dtd.public_id = public_id.map(Into::into);
            dtd.system_id = Some(system_id.into());
            c.skip_ws();
        }
        if c.eat("[") {
            dtd.internal_subset(&mut c, limits)?;
            c.skip_ws();
        }
        c.expect(">")?;
        Ok(dtd)
    }

    fn internal_subset(
        &mut self,
        c: &mut Cursor<'_>,
        limits: &ParserLimits,
    ) -> Result<(), TreeError> {
        loop {
            c.skip_ws();
            if c.eat("]") {
                return Ok(());
            } else if c.eat("<!--") {
                c.skip_past("-->")?;
            } else if c.eat("<?") {
                c.skip_past("?>")?;
            } else if c.eat("<!ENTITY") {
                self.entity_decl(c)?;
            } else if c.eat("<!ATTLIST") {
                self.attlist_decl(c, limits)?;
            } else if c.eat("<!ELEMENT") {
                self.element_decl(c)?;
            } else if c.eat("<!NOTATION") {
                c.skip_declaration()?;
            } else if c.peek() == Some('%') {
                return Err(TreeError::UnsupportedDtd(
                    "parameter entity references are not supported".into(),
                ));
            } else {
                return Err(c.error("unexpected content in the internal DTD subset"));
            }
        }
    }

    /// Reads `<!ELEMENT name contentspec>` and records whether the content is
    /// element-only. Only the first declaration of an element counts, as with
    /// attributes; a second one is invalid XML and is otherwise ignored.
    fn element_decl(&mut self, c: &mut Cursor<'_>) -> Result<(), TreeError> {
        c.require_ws()?;
        let name = c.name()?;
        let start = c.pos;
        c.skip_declaration()?;
        let spec = c.s[start..c.pos - 1].trim();
        let element_only = spec == "EMPTY" || (spec.starts_with('(') && !spec.contains("#PCDATA"));
        if element_only && !self.element_content.contains(name) {
            self.element_content.insert(name.into());
        }
        Ok(())
    }

    fn entity_decl(&mut self, c: &mut Cursor<'_>) -> Result<(), TreeError> {
        c.require_ws()?;
        if c.peek() == Some('%') {
            return Err(TreeError::UnsupportedDtd(
                "parameter entity declarations are not supported".into(),
            ));
        }
        let name = c.name()?;
        c.require_ws()?;
        if matches!(c.peek(), Some('"' | '\'')) {
            let literal = c.quoted()?;
            c.skip_ws();
            c.expect(">")?;
            // XML 1.0 §4.2: the first declaration of an entity is binding.
            if self.internal_entity(name).is_none() {
                let text = replacement_text(literal)?;
                self.internal_entities.push((name.into(), text.into()));
            }
            return Ok(());
        }
        let (public_id, system_id) = c
            .external_id()?
            .ok_or_else(|| c.error("expected an entity value or external identifier"))?;
        c.skip_ws();
        if c.eat("NDATA") {
            c.require_ws()?;
            let notation = c.name()?;
            c.skip_ws();
            c.expect(">")?;
            if self.unparsed_entity(name).is_none() {
                self.unparsed_entities.push(UnparsedEntity {
                    name: name.into(),
                    system_id: system_id.into(),
                    public_id: public_id.map(Into::into),
                    notation: notation.into(),
                });
            }
            Ok(())
        } else {
            Err(TreeError::ExternalEntityForbidden(name.to_owned()))
        }
    }

    fn attlist_decl(&mut self, c: &mut Cursor<'_>, limits: &ParserLimits) -> Result<(), TreeError> {
        c.require_ws()?;
        let element: Box<str> = c.name()?.into();
        loop {
            c.skip_ws();
            if c.eat(">") {
                return Ok(());
            }
            let name = c.name()?;
            c.require_ws()?;
            let ty = if c.peek() == Some('(') {
                c.skip_group()?;
                AttributeType::Enumeration
            } else {
                let word = c.name()?;
                match word {
                    "CDATA" => AttributeType::CData,
                    "ID" => AttributeType::Id,
                    "IDREF" => AttributeType::IdRef,
                    "IDREFS" => AttributeType::IdRefs,
                    "ENTITY" => AttributeType::Entity,
                    "ENTITIES" => AttributeType::Entities,
                    "NMTOKEN" => AttributeType::NmToken,
                    "NMTOKENS" => AttributeType::NmTokens,
                    "NOTATION" => {
                        c.require_ws()?;
                        c.skip_group()?;
                        AttributeType::Notation
                    }
                    _ => return Err(c.error("unknown attribute type")),
                }
            };
            c.require_ws()?;
            let default = if c.eat("#REQUIRED") {
                AttributeDefault::Required
            } else if c.eat("#IMPLIED") {
                AttributeDefault::Implied
            } else if c.eat("#FIXED") {
                c.require_ws()?;
                AttributeDefault::Fixed(self.attribute_value(c.quoted()?, ty, limits)?.into())
            } else {
                AttributeDefault::Value(self.attribute_value(c.quoted()?, ty, limits)?.into())
            };

            // XML 1.0 §3.3: the first declaration of an attribute is binding.
            let decls = self.attributes.entry(element.clone()).or_default();
            if !decls.iter().any(|d| &*d.name == name) {
                decls.push(AttributeDecl {
                    name: name.into(),
                    ty,
                    default,
                });
            }
        }
    }

    /// Normalizes a raw attribute value exactly as XML 1.0 §3.3.3 specifies,
    /// using this DTD's entities:
    ///
    /// 1. line ends become `\n`;
    /// 2. a character reference appends its character unchanged (so `&#10;`
    ///    stays a newline);
    /// 3. an entity reference recursively processes the entity's replacement
    ///    text by these same rules;
    /// 4. any other whitespace character (space, tab, CR, LF) appends a space;
    /// 5. for tokenized types, spaces are then trimmed and collapsed.
    ///
    /// Used for `ATTLIST` default values, and by the parser for attribute
    /// values that reference DTD entities, because the `xml` crate inserts
    /// an entity's replacement text into attributes without expanding the
    /// references inside it.
    pub fn attribute_value(
        &self,
        raw: &str,
        ty: AttributeType,
        limits: &ParserLimits,
    ) -> Result<String, TreeError> {
        let raw = normalize_line_ends(raw);
        let mut out = String::new();
        let mut expansions = 0u8;
        let mut open = Vec::new();
        self.expand_attribute(&raw, limits, &mut expansions, &mut open, &mut out)?;
        Ok(if ty.is_tokenized() {
            collapse_spaces(&out)
        } else {
            out
        })
    }

    /// Step 3 of the §3.3.3 algorithm, applied to `text`.
    fn expand_attribute<'d>(
        &'d self,
        text: &str,
        limits: &ParserLimits,
        expansions: &mut u8,
        open: &mut Vec<&'d str>,
        out: &mut String,
    ) -> Result<(), TreeError> {
        let mut rest = text;
        while let Some(i) = rest.find(['&', '<', ' ', '\t', '\n', '\r']) {
            out.push_str(&rest[..i]);
            let special = rest.as_bytes()[i];
            rest = &rest[i + 1..];
            match special {
                b'<' => {
                    return Err(TreeError::UnsupportedDtd(
                        "'<' is not allowed in an attribute value".into(),
                    ))
                }
                b'&' => {
                    let (reference, after) = split_reference(rest)?;
                    rest = after;
                    if let Some(ch) = char_reference(reference)? {
                        out.push(ch);
                    } else if let Some(ch) = predefined_entity(reference) {
                        out.push(ch);
                    } else {
                        let (name, replacement) = self
                            .internal_entities
                            .iter()
                            .find(|(n, _)| &**n == reference)
                            .map(|(n, v)| (&**n, &**v))
                            .ok_or_else(|| self.unusable_entity(reference))?;
                        if open.contains(&name) {
                            return Err(TreeError::UnsupportedDtd(format!(
                                "entity &{name}; refers to itself"
                            )));
                        }
                        *expansions = expansions
                            .checked_add(1)
                            .filter(|&n| n <= limits.max_entity_expansion_depth)
                            .ok_or(TreeError::LimitExceeded("entity expansions"))?;
                        open.push(name);
                        self.expand_attribute(replacement, limits, expansions, open, out)?;
                        open.pop();
                    }
                }
                // Space, tab, CR, or LF.
                _ => out.push(' '),
            }
            if out.len() > limits.max_entity_expansion_length.max(text.len()) {
                return Err(TreeError::LimitExceeded("entity expansion length"));
            }
        }
        out.push_str(rest);
        Ok(())
    }

    /// The error for a reference to an entity that cannot appear in a value.
    fn unusable_entity(&self, name: &str) -> TreeError {
        if self.unparsed_entity(name).is_some() {
            TreeError::UnsupportedDtd(format!("unparsed entity &{name}; used in a value"))
        } else {
            TreeError::UnsupportedDtd(format!("undefined entity &{name};"))
        }
    }
}

/// Computes an entity's replacement text from its literal value: character
/// references are expanded, general entity references are kept (XML 1.0 §4.5).
fn replacement_text(literal: &str) -> Result<String, TreeError> {
    let literal = normalize_line_ends(literal);
    let mut out = String::with_capacity(literal.len());
    let mut rest = &*literal;
    while let Some(i) = rest.find('&') {
        out.push_str(&rest[..i]);
        let (reference, after) = split_reference(&rest[i + 1..])?;
        match char_reference(reference)? {
            Some(ch) => out.push(ch),
            None => {
                out.push('&');
                out.push_str(reference);
                out.push(';');
            }
        }
        rest = after;
    }
    out.push_str(rest);
    Ok(out)
}

/// Splits `name;rest` into `("name", "rest")`. `text` starts just after `&`.
fn split_reference(text: &str) -> Result<(&str, &str), TreeError> {
    let semi = text.find(';').filter(|&i| i > 0).ok_or_else(|| {
        TreeError::UnsupportedDtd("malformed entity or character reference".into())
    })?;
    Ok((&text[..semi], &text[semi + 1..]))
}

/// Decodes `#123` or `#x7B`. Returns `Ok(None)` for an entity name.
fn char_reference(reference: &str) -> Result<Option<char>, TreeError> {
    let Some(num) = reference.strip_prefix('#') else {
        return Ok(None);
    };
    let code = match num.strip_prefix('x') {
        Some(hex) => u32::from_str_radix(hex, 16),
        None => num.parse::<u32>(),
    };
    code.ok()
        .and_then(char::from_u32)
        .filter(|&ch| is_xml_char(ch))
        .map(Some)
        .ok_or_else(|| {
            TreeError::UnsupportedDtd(format!("invalid character reference &{reference};"))
        })
}

/// The five predefined entities (XML 1.0 §4.6).
fn predefined_entity(name: &str) -> Option<char> {
    match name {
        "lt" => Some('<'),
        "gt" => Some('>'),
        "amp" => Some('&'),
        "apos" => Some('\''),
        "quot" => Some('"'),
        _ => None,
    }
}

/// `Char` production of XML 1.0 §2.2.
fn is_xml_char(ch: char) -> bool {
    matches!(ch, '\t' | '\n' | '\r' | '\u{20}'..='\u{D7FF}' | '\u{E000}'..='\u{FFFD}' | '\u{10000}'..)
}

/// XML 1.0 §2.11: `\r\n` and lone `\r` become `\n`.
pub(crate) fn normalize_line_ends(s: &str) -> std::borrow::Cow<'_, str> {
    if s.contains('\r') {
        std::borrow::Cow::Owned(s.replace("\r\n", "\n").replace('\r', "\n"))
    } else {
        std::borrow::Cow::Borrowed(s)
    }
}

/// Removes leading and trailing spaces and collapses inner runs of spaces to
/// one, as XML 1.0 §3.3.3 requires for tokenized attribute types.
#[must_use]
pub(crate) fn collapse_spaces(s: &str) -> String {
    s.split(' ')
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

/// A small scanner over the DOCTYPE text. Every delimiter it looks for is
/// ASCII, so slicing at those positions is always on a UTF-8 boundary.
struct Cursor<'a> {
    s: &'a str,
    pos: usize,
}

impl<'a> Cursor<'a> {
    fn rest(&self) -> &'a str {
        &self.s[self.pos..]
    }

    fn peek(&self) -> Option<char> {
        self.rest().chars().next()
    }

    fn error(&self, what: &str) -> TreeError {
        TreeError::UnsupportedDtd(format!("{what} at offset {} of the DOCTYPE", self.pos))
    }

    fn eat(&mut self, lit: &str) -> bool {
        if self.rest().starts_with(lit) {
            self.pos += lit.len();
            true
        } else {
            false
        }
    }

    fn expect(&mut self, lit: &str) -> Result<(), TreeError> {
        if self.eat(lit) {
            Ok(())
        } else {
            Err(self.error(&format!("expected '{lit}'")))
        }
    }

    fn skip_ws(&mut self) -> bool {
        let start = self.pos;
        let trimmed = self
            .rest()
            .trim_start_matches([' ', '\t', '\r', '\n'])
            .len();
        self.pos = self.s.len() - trimmed;
        self.pos > start
    }

    fn require_ws(&mut self) -> Result<(), TreeError> {
        if self.skip_ws() {
            Ok(())
        } else {
            Err(self.error("expected whitespace"))
        }
    }

    /// Reads a name: everything up to whitespace or a DTD delimiter.
    fn name(&mut self) -> Result<&'a str, TreeError> {
        let rest = self.rest();
        let end = rest
            .find(|ch: char| ch.is_ascii_whitespace() || "<>[]()|,\"'%;&=".contains(ch))
            .unwrap_or(rest.len());
        let name = &rest[..end];
        if name.is_empty() {
            return Err(self.error("expected a name"));
        }
        self.pos += end;
        Ok(name)
    }

    /// Reads a `"..."` or `'...'` literal and returns its contents.
    fn quoted(&mut self) -> Result<&'a str, TreeError> {
        let quote = match self.peek() {
            Some(q @ ('"' | '\'')) => q,
            _ => return Err(self.error("expected a quoted literal")),
        };
        let body = &self.rest()[1..];
        let end = body
            .find(quote)
            .ok_or_else(|| self.error("unterminated literal"))?;
        self.pos += 1 + end + 1;
        Ok(&body[..end])
    }

    /// Reads `SYSTEM "sys"` or `PUBLIC "pub" "sys"`, if present.
    #[allow(clippy::type_complexity)]
    fn external_id(&mut self) -> Result<Option<(Option<&'a str>, &'a str)>, TreeError> {
        if self.eat("SYSTEM") {
            self.require_ws()?;
            Ok(Some((None, self.quoted()?)))
        } else if self.eat("PUBLIC") {
            self.require_ws()?;
            let public_id = self.quoted()?;
            self.require_ws()?;
            Ok(Some((Some(public_id), self.quoted()?)))
        } else {
            Ok(None)
        }
    }

    fn skip_past(&mut self, end: &str) -> Result<(), TreeError> {
        let i = self
            .rest()
            .find(end)
            .ok_or_else(|| self.error(&format!("missing '{end}'")))?;
        self.pos += i + end.len();
        Ok(())
    }

    /// Skips a parenthesized group such as `(a|b|c)`, including nesting.
    fn skip_group(&mut self) -> Result<(), TreeError> {
        let mut depth = 0usize;
        while let Some(ch) = self.peek() {
            self.pos += ch.len_utf8();
            match ch {
                '(' => depth += 1,
                ')' => {
                    depth = depth.saturating_sub(1);
                    if depth == 0 {
                        return Ok(());
                    }
                }
                _ => {}
            }
        }
        Err(self.error("unterminated group"))
    }

    /// Skips to the `>` that ends the current declaration, ignoring `>`
    /// inside quoted literals.
    fn skip_declaration(&mut self) -> Result<(), TreeError> {
        while let Some(ch) = self.peek() {
            match ch {
                '"' | '\'' => {
                    self.quoted()?;
                }
                '>' => {
                    self.pos += 1;
                    return Ok(());
                }
                _ => self.pos += ch.len_utf8(),
            }
        }
        Err(self.error("unterminated declaration"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(s: &str) -> Result<Dtd, TreeError> {
        Dtd::parse(s, &ParserLimits::secure_defaults())
    }

    #[test]
    fn plain_doctype_without_subset() {
        let dtd = parse("<!DOCTYPE html>").unwrap();
        assert_eq!(dtd.name(), "html");
        assert_eq!(dtd.system_id(), None);
    }

    #[test]
    fn external_subset_is_recorded_not_loaded() {
        let dtd = parse(
            r#"<!DOCTYPE article PUBLIC "-//OASIS//DTD DocBook XML V4.5//EN" "http://www.oasis-open.org/docbook/xml/4.5/docbookx.dtd">"#,
        )
        .unwrap();
        assert_eq!(dtd.public_id(), Some("-//OASIS//DTD DocBook XML V4.5//EN"));
        assert!(dtd.system_id().unwrap().ends_with("docbookx.dtd"));
    }

    #[test]
    fn attlists_entities_and_comments() {
        let dtd = parse(
            r#"<!DOCTYPE r [
  <!-- a comment with > inside -->
  <?pi with > inside?>
  <!ELEMENT r (item)*>
  <!ENTITY co "ACME &amp; Co">
  <!ENTITY co "ignored second declaration">
  <!ENTITY logo SYSTEM "logo.png" NDATA png>
  <!NOTATION png SYSTEM "image/png">
  <!ATTLIST item
      key   ID        #REQUIRED
      kind  (a|b)     "a"
      ver   CDATA     #FIXED "1&#x2E;0"
      tags  NMTOKENS  "  x   y  "
      who   CDATA     "&co;">
  <!ATTLIST item key CDATA #IMPLIED>
]>"#,
        )
        .unwrap();
        assert_eq!(dtd.internal_entity("co"), Some("ACME &amp; Co"));
        let logo = dtd.unparsed_entity("logo").unwrap();
        assert_eq!(&*logo.system_id, "logo.png");
        assert_eq!(&*logo.notation, "png");

        let key = dtd.attribute_decl("item", "key").unwrap();
        assert_eq!(key.ty, AttributeType::Id);
        assert_eq!(key.default, AttributeDefault::Required);
        assert_eq!(
            dtd.attribute_decl("item", "kind").unwrap().ty,
            AttributeType::Enumeration
        );
        assert_eq!(
            dtd.attribute_decl("item", "ver").unwrap().default,
            AttributeDefault::Fixed("1.0".into())
        );
        assert_eq!(
            dtd.attribute_decl("item", "tags").unwrap().default.value(),
            Some("x y")
        );
        assert_eq!(
            dtd.attribute_decl("item", "who").unwrap().default.value(),
            Some("ACME & Co")
        );
        assert_eq!(dtd.attributes_for("item").len(), 5);
        assert!(dtd.attributes_for("other").is_empty());
    }

    #[test]
    fn external_parsed_entities_are_rejected() {
        let err = parse(r#"<!DOCTYPE r [<!ENTITY xxe SYSTEM "file:///etc/passwd">]>"#);
        assert_eq!(err, Err(TreeError::ExternalEntityForbidden("xxe".into())));
        let err = parse(r#"<!DOCTYPE r [<!ENTITY xxe PUBLIC "-//X//EN" "http://evil/">]>"#);
        assert_eq!(err, Err(TreeError::ExternalEntityForbidden("xxe".into())));
    }

    #[test]
    fn parameter_entities_are_rejected() {
        assert!(matches!(
            parse(r#"<!DOCTYPE r [<!ENTITY % p SYSTEM "http://evil/x.dtd"> %p;]>"#),
            Err(TreeError::UnsupportedDtd(_))
        ));
        assert!(matches!(
            parse(r#"<!DOCTYPE r [%p;]>"#),
            Err(TreeError::UnsupportedDtd(_))
        ));
    }

    #[test]
    fn exponential_default_values_hit_the_limit() {
        let mut s = String::from("<!DOCTYPE l [<!ENTITY l0 \"lol\">");
        for i in 1..10 {
            s += &format!("<!ENTITY l{i} \"{}\">", format!("&l{};", i - 1).repeat(10));
        }
        s += "<!ATTLIST l a CDATA \"&l9;\">]>";
        assert!(matches!(parse(&s), Err(TreeError::LimitExceeded(_))));
    }

    #[test]
    fn recursive_entities_are_rejected() {
        let s = r#"<!DOCTYPE r [<!ENTITY a "&b;"><!ENTITY b "&a;"><!ATTLIST r x CDATA "&a;">]>"#;
        assert!(matches!(parse(s), Err(TreeError::UnsupportedDtd(m)) if m.contains("itself")));
    }

    #[test]
    fn replacement_text_expands_only_character_references() {
        let dtd = parse(r#"<!DOCTYPE r [<!ENTITY e "a&#38;#60;b&#x20;&other;">]>"#).unwrap();
        assert_eq!(dtd.internal_entity("e"), Some("a&#60;b &other;"));
    }

    #[test]
    fn attribute_values_follow_section_3_3_3() {
        // The example from XML 1.0 §3.3.3.
        let dtd = parse(
            r#"<!DOCTYPE r [<!ENTITY d "&#xD;"><!ENTITY a "&#xA;"><!ENTITY da "&#xD;&#xA;">]>"#,
        )
        .unwrap();
        let limits = ParserLimits::secure_defaults();
        let cdata = |raw: &str| dtd.attribute_value(raw, AttributeType::CData, &limits);
        let tokens = |raw: &str| dtd.attribute_value(raw, AttributeType::NmTokens, &limits);
        assert_eq!(cdata("\n\nxyz").unwrap(), "  xyz");
        assert_eq!(cdata("&d;&d;A&a;&#x20;&a;B&da;").unwrap(), "  A   B  ");
        assert_eq!(
            cdata("&#xD;&#xD;A&#xA;&#xA;B&#xD;&#xA;").unwrap(),
            "\r\rA\n\nB\r\n"
        );
        assert_eq!(tokens("&d;&d;A&a;&#x20;&a;B&da;").unwrap(), "A B");
        assert_eq!(tokens("\r\n\n  xyz  ").unwrap(), "xyz");
        assert!(cdata("a<b").is_err());
        assert!(cdata("&undefined;").is_err());
        assert!(cdata("&#0;").is_err());
        assert!(cdata("& b").is_err());
    }

    #[test]
    fn nested_entities_expand_in_attribute_values() {
        let dtd = parse(
            r#"<!DOCTYPE r [<!ENTITY co "ACME &amp; Co"><!ENTITY full "&co; (&#169;)"><!ENTITY bad "<b/>">]>"#,
        )
        .unwrap();
        let limits = ParserLimits::secure_defaults();
        assert_eq!(
            dtd.attribute_value("by &full;", AttributeType::CData, &limits)
                .unwrap(),
            "by ACME & Co (\u{a9})"
        );
        // An entity whose replacement text contains '<' cannot be used in a value.
        assert!(dtd
            .attribute_value("&bad;", AttributeType::CData, &limits)
            .is_err());
    }

    #[test]
    fn expansion_count_includes_sibling_references() {
        let dtd_with = |inner: usize| {
            let decls: String = (0..inner)
                .map(|i| format!("<!ENTITY e{i} \"x\">"))
                .collect();
            let refs: String = (0..inner).map(|i| format!("&e{i};")).collect();
            format!("<!DOCTYPE r [{decls}<!ENTITY all \"{refs}\"><!ATTLIST r a CDATA \"&all;\">]>")
        };
        // `&all;` plus 9 inner references is 10 expansions: allowed.
        let dtd = parse(&dtd_with(9)).unwrap();
        assert_eq!(
            dtd.attribute_decl("r", "a").unwrap().default.value(),
            Some("x".repeat(9).as_str())
        );
        assert_eq!(
            parse(&dtd_with(10)),
            Err(TreeError::LimitExceeded("entity expansions"))
        );
    }

    #[test]
    fn malformed_doctypes_are_errors_not_panics() {
        for bad in [
            "<!DOCTYPE",
            "<!DOCTYPE r [",
            "<!DOCTYPE r [<!ATTLIST",
            "<!DOCTYPE r [<!ATTLIST e a BOGUS #IMPLIED>]>",
            "<!DOCTYPE r [<!ENTITY e \"unterminated>]>",
            "<!DOCTYPE r [<!ATTLIST e a CDATA \"&undefined;\">]>",
            "<!DOCTYPE r [<!ATTLIST e a CDATA \"&#xFFFFFFFF;\">]>",
            "<!DOCTYPE r [<!ATTLIST e a (x|y>]>",
            "<!DOCTYPE r [ junk ]>",
            "<!DOCTYPE é [<!ATTLIST é ü CDATA \"ö\">]",
        ] {
            assert!(parse(bad).is_err(), "{bad:?} should fail");
        }
    }

    #[test]
    fn collapse_spaces_trims_and_joins() {
        assert_eq!(collapse_spaces("  a   b c  "), "a b c");
        assert_eq!(collapse_spaces("   "), "");
    }
}
