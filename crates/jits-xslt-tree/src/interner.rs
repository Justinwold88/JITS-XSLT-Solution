//! String interner for XML names and namespace URIs (see ADR-0003).
//!
//! Every element local name, attribute local name, namespace prefix, and
//! namespace URI that enters a [`Document`](crate::Document) is stored once in
//! an [`Interner`] and referred to everywhere else by a [`Symbol`]. Comparing two
//! names is then a single `u32` comparison instead of a string comparison.

use std::collections::HashMap;

/// Compact integer identifier for an interned XML name or namespace URI.
///
/// A `Symbol` is only meaningful together with the [`Interner`] that produced it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Symbol(pub u32);

impl Symbol {
    /// The empty string `""`. Used as the name of a namespace node that binds
    /// the default namespace (XPath 1.0 §5.4).
    pub const EMPTY: Symbol = Symbol(0);
    /// The reserved prefix `xml`.
    pub const XML_PREFIX: Symbol = Symbol(1);
    /// The namespace URI `http://www.w3.org/XML/1998/namespace`, bound to `xml`.
    pub const XML_NAMESPACE: Symbol = Symbol(2);
    /// The reserved prefix `xmlns`, which may never be declared or used as an
    /// element or attribute prefix.
    pub const XMLNS_PREFIX: Symbol = Symbol(3);
    /// The namespace URI `http://www.w3.org/2000/xmlns/`.
    pub const XMLNS_NAMESPACE: Symbol = Symbol(4);

    /// Returns the symbol's position in its interner's table.
    #[must_use]
    pub const fn index(self) -> usize {
        self.0 as usize
    }
}

/// The namespace URI permanently bound to the `xml` prefix.
pub const XML_NAMESPACE_URI: &str = "http://www.w3.org/XML/1998/namespace";
/// The namespace URI permanently bound to the `xmlns` prefix.
pub const XMLNS_NAMESPACE_URI: &str = "http://www.w3.org/2000/xmlns/";

/// Strings every interner starts with, in the order that matches the
/// `Symbol::*` constants above.
const PREDEFINED: [&str; 5] = ["", "xml", XML_NAMESPACE_URI, "xmlns", XMLNS_NAMESPACE_URI];

/// Maps strings to [`Symbol`]s and back.
///
/// Interning the same string twice always yields the same `Symbol`, and
/// different strings always yield different `Symbol`s.
#[derive(Debug, Clone)]
pub struct Interner {
    /// `Symbol(i)` resolves to `strings[i]`.
    strings: Vec<Box<str>>,
    /// Reverse lookup from string contents to its `Symbol`.
    lookup: HashMap<Box<str>, Symbol>,
}

impl Default for Interner {
    fn default() -> Self {
        Self::new()
    }
}

impl Interner {
    /// Creates an interner pre-loaded with the reserved strings behind
    /// [`Symbol::EMPTY`], [`Symbol::XML_PREFIX`], [`Symbol::XML_NAMESPACE`],
    /// [`Symbol::XMLNS_PREFIX`], and [`Symbol::XMLNS_NAMESPACE`].
    #[must_use]
    pub fn new() -> Self {
        let mut interner = Self {
            strings: Vec::new(),
            lookup: HashMap::new(),
        };
        for s in PREDEFINED {
            // The table is empty and has room for five entries, so this cannot fail.
            let _ = interner.intern(s);
        }
        interner
    }

    /// Returns the `Symbol` for `s`, adding it to the table if it is new.
    ///
    /// Returns `None` only if the table already holds `u32::MAX` strings.
    pub fn intern(&mut self, s: &str) -> Option<Symbol> {
        if let Some(&sym) = self.lookup.get(s) {
            return Some(sym);
        }
        let id = u32::try_from(self.strings.len()).ok()?;
        if id == u32::MAX {
            return None;
        }
        let sym = Symbol(id);
        self.strings.push(Box::from(s));
        self.lookup.insert(Box::from(s), sym);
        Some(sym)
    }

    /// Returns the `Symbol` for `s` if it was interned before, without adding it.
    ///
    /// XPath name tests use this: a name that was never interned cannot match
    /// any node in the document.
    #[must_use]
    pub fn get(&self, s: &str) -> Option<Symbol> {
        self.lookup.get(s).copied()
    }

    /// Returns the string behind `sym`.
    ///
    /// # Panics
    ///
    /// Panics if `sym` was not produced by this interner.
    #[must_use]
    pub fn resolve(&self, sym: Symbol) -> &str {
        &self.strings[sym.index()]
    }

    /// Returns the string behind `sym`, or `None` if `sym` is not from this interner.
    #[must_use]
    pub fn try_resolve(&self, sym: Symbol) -> Option<&str> {
        self.strings.get(sym.index()).map(|s| &**s)
    }

    /// Returns how many distinct strings have been interned (including the
    /// five reserved ones).
    #[must_use]
    pub fn len(&self) -> usize {
        self.strings.len()
    }

    /// Always `false`: an interner always holds the reserved strings.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.strings.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reserved_symbols_resolve_to_their_strings() {
        let interner = Interner::new();
        assert_eq!(interner.resolve(Symbol::EMPTY), "");
        assert_eq!(interner.resolve(Symbol::XML_PREFIX), "xml");
        assert_eq!(interner.resolve(Symbol::XML_NAMESPACE), XML_NAMESPACE_URI);
        assert_eq!(interner.resolve(Symbol::XMLNS_PREFIX), "xmlns");
        assert_eq!(
            interner.resolve(Symbol::XMLNS_NAMESPACE),
            XMLNS_NAMESPACE_URI
        );
        assert_eq!(interner.len(), PREDEFINED.len());
    }

    #[test]
    fn interning_is_idempotent_and_injective() {
        let mut interner = Interner::new();
        let a = interner.intern("item").unwrap();
        let b = interner.intern("price").unwrap();
        assert_eq!(interner.intern("item"), Some(a));
        assert_ne!(a, b);
        assert_eq!(interner.resolve(a), "item");
        assert_eq!(interner.resolve(b), "price");
        assert_eq!(interner.intern("xml"), Some(Symbol::XML_PREFIX));
    }

    #[test]
    fn get_does_not_insert() {
        let mut interner = Interner::new();
        assert_eq!(interner.get("missing"), None);
        let before = interner.len();
        let _ = interner.get("missing");
        assert_eq!(interner.len(), before);
        let sym = interner.intern("present").unwrap();
        assert_eq!(interner.get("present"), Some(sym));
    }

    #[test]
    fn unicode_names_round_trip() {
        let mut interner = Interner::new();
        let sym = interner.intern("überPreis_価格").unwrap();
        assert_eq!(interner.resolve(sym), "überPreis_価格");
    }

    #[test]
    fn foreign_symbol_is_rejected_by_try_resolve() {
        let interner = Interner::new();
        assert_eq!(interner.try_resolve(Symbol(9_999)), None);
    }
}
