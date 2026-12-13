//! Step 2.1 acceptance tests: hand-built documents, every link, document order.

use jits_xslt_tree::{
    Document, DocumentBuilder, NodeId, NodeKind, Symbol, TreeError, XML_NAMESPACE_URI,
};

/// Builds:
///
/// ```xml
/// <?xml-stylesheet href="s.xsl"?>
/// <!--top-->
/// <cat:catalog xmlns:cat="urn:cat" xmlns="urn:default" version="2">
///   <book id="b1" xml:lang="en"><title>Rust</title><price>10</price></book>
///   tail<!--c--><?pi data?>
///   <book id="b2" xmlns=""><title>XSLT</title></book>
/// </cat:catalog>
/// ```
fn catalog() -> Document {
    let mut b = DocumentBuilder::new();
    b.processing_instruction("xml-stylesheet", "href=\"s.xsl\"")
        .unwrap();
    b.comment("top").unwrap();
    b.start_element("cat:catalog").unwrap();
    b.attribute("version", "2").unwrap(); // reported before the xmlns on purpose
    b.namespace(Some("cat"), "urn:cat").unwrap();
    b.namespace(None, "urn:default").unwrap();
    {
        b.start_element("book").unwrap();
        b.attribute("id", "b1").unwrap();
        b.attribute("xml:lang", "en").unwrap();
        b.start_element("title").unwrap();
        b.text("Rust").unwrap();
        b.end_element().unwrap();
        b.start_element("price").unwrap();
        b.text("10").unwrap();
        b.end_element().unwrap();
        b.end_element().unwrap();
    }
    b.text("tail").unwrap();
    b.comment("c").unwrap();
    b.processing_instruction("pi", "data").unwrap();
    {
        b.start_element("book").unwrap();
        b.attribute("id", "b2").unwrap();
        b.namespace(None, "").unwrap();
        b.start_element("title").unwrap();
        b.text("XSLT").unwrap();
        b.end_element().unwrap();
        b.end_element().unwrap();
    }
    b.end_element().unwrap();
    b.finish().unwrap()
}

/// Walks the tree by following links only, in XPath document order
/// (node, its namespaces, its attributes, then its children).
fn preorder_by_links(doc: &Document, id: NodeId, out: &mut Vec<NodeId>) {
    out.push(id);
    out.extend(doc.namespaces(id));
    out.extend(doc.attributes(id));
    let mut child = doc.first_child(id);
    while let Some(c) = child {
        preorder_by_links(doc, c, out);
        child = doc.next_sibling(c);
    }
}

/// Checks every structural invariant of the arena.
fn assert_links_consistent(doc: &Document) {
    // NodeId order is pre-order document order, and every node is reachable.
    let mut order = Vec::new();
    preorder_by_links(doc, doc.root(), &mut order);
    let expected: Vec<NodeId> = doc.all_nodes().collect();
    assert_eq!(order, expected, "link walk must visit 0..n in order");

    assert_eq!(doc.parent(doc.root()), None);
    assert_eq!(doc.kind(doc.root()), NodeKind::Root);

    for id in doc.all_nodes() {
        let kind = doc.kind(id);
        assert!(doc.subtree_end(id) > id);

        // Children: parent links back, siblings are symmetric, ids increase.
        let children: Vec<NodeId> = doc.children(id).collect();
        let mut reversed: Vec<NodeId> = doc.children(id).rev().collect();
        reversed.reverse();
        assert_eq!(children, reversed);
        assert_eq!(children.first().copied(), doc.first_child(id));
        assert_eq!(children.last().copied(), doc.last_child(id));
        for (i, &c) in children.iter().enumerate() {
            assert_eq!(doc.parent(c), Some(id));
            assert!(doc.is_descendant_of(c, id));
            assert!(c < doc.subtree_end(id));
            let prev = if i == 0 { None } else { Some(children[i - 1]) };
            assert_eq!(doc.prev_sibling(c), prev);
            assert_eq!(doc.next_sibling(c), children.get(i + 1).copied());
            if let Some(p) = prev {
                assert!(p < c);
                assert!(
                    doc.subtree_end(p) <= c,
                    "siblings' subtrees must not overlap"
                );
            }
            assert!(!matches!(
                doc.kind(c),
                NodeKind::Root | NodeKind::Attribute | NodeKind::Namespace
            ));
        }

        // Attributes and namespace nodes: owned by the element, never siblings.
        for owned in doc.namespaces(id).chain(doc.attributes(id)) {
            assert_eq!(kind, NodeKind::Element);
            assert_eq!(doc.parent(owned), Some(id));
            assert_eq!(doc.prev_sibling(owned), None);
            assert_eq!(doc.next_sibling(owned), None);
            assert_eq!(doc.first_child(owned), None);
            assert!(!doc.is_descendant_of(owned, id));
        }
        for ns in doc.namespaces(id) {
            assert_eq!(doc.kind(ns), NodeKind::Namespace);
        }
        for a in doc.attributes(id) {
            assert_eq!(doc.kind(a), NodeKind::Attribute);
        }

        // Ancestors end at the root and are in decreasing document order.
        let ancestors: Vec<NodeId> = doc.ancestors(id).collect();
        if id != doc.root() {
            assert_eq!(ancestors.last().copied(), Some(doc.root()));
        }
        assert!(ancestors.windows(2).all(|w| w[0] > w[1]));
        assert!(ancestors.iter().all(|&a| a < id));

        // No two adjacent text siblings (XPath 1.0 §5.7).
        if kind == NodeKind::Text {
            assert!(!doc.value(id).is_empty());
            if let Some(n) = doc.next_sibling(id) {
                assert_ne!(doc.kind(n), NodeKind::Text);
            }
        }
    }
}

fn element_named(doc: &Document, local: &str, nth: usize) -> NodeId {
    doc.all_nodes()
        .filter(|&n| doc.kind(n) == NodeKind::Element && doc.local_name(n) == local)
        .nth(nth)
        .unwrap()
}

#[test]
fn catalog_links_are_consistent() {
    assert_links_consistent(&catalog());
}

#[test]
fn root_children_and_document_element() {
    let doc = catalog();
    let kinds: Vec<NodeKind> = doc.children(doc.root()).map(|c| doc.kind(c)).collect();
    assert_eq!(
        kinds,
        [
            NodeKind::ProcessingInstruction,
            NodeKind::Comment,
            NodeKind::Element
        ]
    );
    let catalog = doc.document_element().unwrap();
    assert_eq!(doc.qualified_name(catalog), "cat:catalog");
    assert_eq!(doc.local_name(catalog), "catalog");
    assert_eq!(doc.prefix(catalog), Some("cat"));
    assert_eq!(doc.namespace_uri(catalog), Some("urn:cat"));
}

#[test]
fn element_children_in_order() {
    let doc = catalog();
    let catalog = doc.document_element().unwrap();
    let kinds: Vec<NodeKind> = doc.children(catalog).map(|c| doc.kind(c)).collect();
    assert_eq!(
        kinds,
        [
            NodeKind::Element,
            NodeKind::Text,
            NodeKind::Comment,
            NodeKind::ProcessingInstruction,
            NodeKind::Element,
        ]
    );
}

#[test]
fn namespace_nodes_are_in_scope_per_element() {
    let doc = catalog();
    let prefixes = |el: NodeId| -> Vec<(String, String)> {
        let mut v: Vec<(String, String)> = doc
            .namespaces(el)
            .map(|ns| (doc.local_name(ns).to_owned(), doc.string_value(ns)))
            .collect();
        v.sort();
        v
    };
    let xml = ("xml".to_owned(), XML_NAMESPACE_URI.to_owned());
    let cat = ("cat".to_owned(), "urn:cat".to_owned());
    let dflt = (String::new(), "urn:default".to_owned());

    let catalog = doc.document_element().unwrap();
    assert_eq!(
        prefixes(catalog),
        vec![dflt.clone(), cat.clone(), xml.clone()]
    );

    // Inherited by descendants, each with its own namespace nodes.
    let title1 = element_named(&doc, "title", 0);
    assert_eq!(prefixes(title1), vec![dflt, cat.clone(), xml.clone()]);
    assert!(doc
        .namespaces(title1)
        .all(|ns| doc.parent(ns) == Some(title1)));

    // xmlns="" removes the default namespace.
    let book2 = element_named(&doc, "book", 1);
    assert_eq!(prefixes(book2), vec![cat, xml]);
    let title2 = element_named(&doc, "title", 1);
    assert_eq!(doc.namespace_uri(title2), None);

    // Namespace nodes have no namespace URI themselves and no prefix.
    for ns in doc.namespaces(catalog) {
        assert_eq!(doc.namespace_uri(ns), None);
        assert_eq!(doc.prefix(ns), None);
    }
}

#[test]
fn names_resolve_against_scope() {
    let doc = catalog();
    let book1 = element_named(&doc, "book", 0);
    assert_eq!(doc.namespace_uri(book1), Some("urn:default"));
    assert_eq!(doc.prefix(book1), None);

    // Unprefixed attributes are in no namespace even with a default namespace.
    let id = doc.attribute_by_name(book1, "id").unwrap();
    assert_eq!(doc.namespace_uri(id), None);
    assert_eq!(doc.string_value(id), "b1");

    let lang = doc
        .attributes(book1)
        .find(|&a| doc.local_name(a) == "lang")
        .unwrap();
    assert_eq!(doc.namespace_uri(lang), Some(XML_NAMESPACE_URI));
    assert_eq!(doc.qualified_name(lang), "xml:lang");
    let lang_sym = doc.interner().get("lang").unwrap();
    assert_eq!(
        doc.attribute(book1, Some(Symbol::XML_NAMESPACE), lang_sym),
        Some(lang)
    );
    assert_eq!(doc.attribute(book1, None, lang_sym), None);

    let cat = doc.interner().get("cat").unwrap();
    assert_eq!(
        doc.lookup_namespace(book1, Some(cat)),
        doc.interner().get("urn:cat")
    );
    assert_eq!(
        doc.lookup_namespace(book1, None),
        doc.interner().get("urn:default")
    );
    let book2 = element_named(&doc, "book", 1);
    assert_eq!(doc.lookup_namespace(book2, None), None);
}

#[test]
fn xmlns_declarations_are_not_attributes() {
    let doc = catalog();
    let catalog = doc.document_element().unwrap();
    let names: Vec<String> = doc
        .attributes(catalog)
        .map(|a| doc.qualified_name(a))
        .collect();
    assert_eq!(names, ["version"]);
}

#[test]
fn document_order_puts_namespaces_then_attributes_then_children() {
    let doc = catalog();
    let book1 = element_named(&doc, "book", 0);
    let last_ns = doc.namespaces(book1).next_back().unwrap();
    let first_attr = doc.attributes(book1).next().unwrap();
    let last_attr = doc.attributes(book1).next_back().unwrap();
    let first_child = doc.first_child(book1).unwrap();
    assert!(book1 < doc.namespaces(book1).next().unwrap());
    assert!(last_ns < first_attr);
    assert!(last_attr < first_child);
    // Attributes of an element precede everything after the element's start tag.
    let price = element_named(&doc, "price", 0);
    assert!(last_attr < price);
}

#[test]
fn string_values_follow_xpath_section_5() {
    let doc = catalog();
    let root = doc.root();
    let catalog = doc.document_element().unwrap();

    // Root/element: concatenated descendant text, not comments/PIs/attributes.
    assert_eq!(doc.string_value(root), "Rust10tailXSLT");
    assert_eq!(doc.string_value(catalog), "Rust10tailXSLT");
    assert_eq!(doc.string_value(element_named(&doc, "book", 0)), "Rust10");
    assert_eq!(doc.string_value(element_named(&doc, "price", 0)), "10");

    let mut comments = doc
        .all_nodes()
        .filter(|&n| doc.kind(n) == NodeKind::Comment);
    assert_eq!(doc.string_value(comments.next().unwrap()), "top");
    assert_eq!(doc.string_value(comments.next().unwrap()), "c");

    let pis: Vec<NodeId> = doc
        .all_nodes()
        .filter(|&n| doc.kind(n) == NodeKind::ProcessingInstruction)
        .collect();
    assert_eq!(doc.local_name(pis[0]), "xml-stylesheet");
    assert_eq!(doc.string_value(pis[0]), "href=\"s.xsl\"");
    assert_eq!(doc.local_name(pis[1]), "pi");
    assert_eq!(doc.string_value(pis[1]), "data");

    let tail = doc
        .children(catalog)
        .find(|&c| doc.kind(c) == NodeKind::Text)
        .unwrap();
    assert_eq!(doc.string_value(tail), "tail");
    assert_eq!(doc.value(catalog), "");
}

#[test]
fn adjacent_text_is_coalesced() {
    let mut b = DocumentBuilder::new();
    b.start_element("p").unwrap();
    b.text("a").unwrap();
    b.text("").unwrap();
    b.text("b&").unwrap();
    b.text("c").unwrap();
    b.start_element("br").unwrap();
    b.end_element().unwrap();
    b.text("d").unwrap();
    b.comment("x").unwrap();
    b.text("e").unwrap();
    b.text("").unwrap();
    b.end_element().unwrap();
    let doc = b.finish().unwrap();
    assert_links_consistent(&doc);

    let p = doc.document_element().unwrap();
    let texts: Vec<&str> = doc
        .children(p)
        .filter(|&c| doc.kind(c) == NodeKind::Text)
        .map(|c| doc.value(c))
        .collect();
    assert_eq!(texts, ["ab&c", "d", "e"]);
    assert_eq!(doc.children(p).count(), 5);
    assert_eq!(doc.string_value(p), "ab&cde");
}

#[test]
fn empty_and_whitespace_documents() {
    let mut b = DocumentBuilder::new();
    b.start_element("empty").unwrap();
    b.end_element().unwrap();
    let doc = b.finish().unwrap();
    assert_links_consistent(&doc);
    let e = doc.document_element().unwrap();
    assert_eq!(doc.first_child(e), None);
    assert_eq!(doc.attributes(e).len(), 0);
    assert_eq!(doc.namespaces(e).len(), 1); // just xml
    assert_eq!(doc.string_value(e), "");

    let mut b = DocumentBuilder::new();
    b.start_element("ws").unwrap();
    b.text("  \n\t ").unwrap();
    b.end_element().unwrap();
    let doc = b.finish().unwrap();
    assert_eq!(doc.string_value(doc.document_element().unwrap()), "  \n\t ");
}

#[test]
fn unicode_text_and_names() {
    let mut b = DocumentBuilder::new();
    b.start_element("価格").unwrap();
    b.attribute("währung", "€").unwrap();
    b.text("𝄞 ünï").unwrap();
    b.end_element().unwrap();
    let doc = b.finish().unwrap();
    let el = doc.document_element().unwrap();
    assert_eq!(doc.local_name(el), "価格");
    let attr = doc.attribute_by_name(el, "währung").unwrap();
    assert_eq!(doc.string_value(attr), "€");
    assert_eq!(doc.string_value(el), "𝄞 ünï");
}

#[test]
fn deep_nesting_does_not_recurse() {
    const DEPTH: usize = 20_000;
    let mut b = DocumentBuilder::new();
    for _ in 0..DEPTH {
        b.start_element("d").unwrap();
    }
    b.text("leaf").unwrap();
    for _ in 0..DEPTH {
        b.end_element().unwrap();
    }
    let doc = b.finish().unwrap();
    let top = doc.document_element().unwrap();
    assert_eq!(doc.string_value(top), "leaf");
    let leaf = doc.all_nodes().next_back().unwrap();
    assert_eq!(doc.kind(leaf), NodeKind::Text);
    assert_eq!(doc.ancestors(leaf).count(), DEPTH + 1);
    assert!(doc.is_descendant_of(leaf, top));
}

#[test]
fn siblings_and_descendant_relationships() {
    let doc = catalog();
    let book1 = element_named(&doc, "book", 0);
    let book2 = element_named(&doc, "book", 1);
    let title1 = element_named(&doc, "title", 0);
    let price = element_named(&doc, "price", 0);

    assert_eq!(doc.next_sibling(title1), Some(price));
    assert_eq!(doc.prev_sibling(price), Some(title1));
    assert_eq!(doc.prev_sibling(title1), None);
    assert_eq!(doc.next_sibling(price), None);
    assert_eq!(doc.next_sibling(book2), None);

    assert!(doc.is_descendant_of(price, book1));
    assert!(!doc.is_descendant_of(price, book2));
    assert!(!doc.is_descendant_of(book1, book1));
    assert!(doc.is_descendant_of(book2, doc.root()));
    assert!(doc.subtree_end(book1) <= book2);
}

#[test]
fn foreign_node_ids_are_rejected_by_get() {
    let doc = catalog();
    let past_end = u32::try_from(doc.node_count()).unwrap();
    assert!(doc.get(NodeId(past_end)).is_none());
    assert!(doc.get(NodeId(0)).is_some());
}

#[test]
fn documents_are_send_and_sync() {
    fn assert_send_sync<T: Send + Sync>() {}
    assert_send_sync::<Document>();
}

// ----- builder errors ---------------------------------------------------------

#[test]
fn undeclared_prefixes_are_rejected() {
    let mut b = DocumentBuilder::new();
    b.start_element("x:a").unwrap();
    assert_eq!(
        b.end_element(),
        Err(TreeError::UndeclaredPrefix("x:a".to_owned()))
    );

    let mut b = DocumentBuilder::new();
    b.start_element("a").unwrap();
    b.attribute("y:b", "1").unwrap();
    assert_eq!(
        b.text("t"),
        Err(TreeError::UndeclaredPrefix("y:b".to_owned()))
    );

    // A prefix declared on a sibling is not in scope.
    let mut b = DocumentBuilder::new();
    b.start_element("r").unwrap();
    b.start_element("p:a").unwrap();
    b.namespace(Some("p"), "urn:p").unwrap();
    b.end_element().unwrap();
    b.start_element("p:b").unwrap();
    assert!(matches!(
        b.end_element(),
        Err(TreeError::UndeclaredPrefix(_))
    ));
}

#[test]
fn duplicate_attributes_are_rejected_by_expanded_name() {
    let mut b = DocumentBuilder::new();
    b.start_element("a").unwrap();
    b.attribute("x", "1").unwrap();
    b.attribute("x", "2").unwrap();
    assert_eq!(
        b.end_element(),
        Err(TreeError::DuplicateAttribute("x".to_owned()))
    );

    // Different prefixes, same namespace URI: still a duplicate.
    let mut b = DocumentBuilder::new();
    b.start_element("a").unwrap();
    b.namespace(Some("p"), "urn:same").unwrap();
    b.namespace(Some("q"), "urn:same").unwrap();
    b.attribute("p:x", "1").unwrap();
    b.attribute("q:x", "2").unwrap();
    assert_eq!(
        b.end_element(),
        Err(TreeError::DuplicateAttribute("q:x".to_owned()))
    );

    // Same local name, different namespaces: fine.
    let mut b = DocumentBuilder::new();
    b.start_element("a").unwrap();
    b.namespace(Some("p"), "urn:p").unwrap();
    b.attribute("x", "1").unwrap();
    b.attribute("p:x", "2").unwrap();
    b.end_element().unwrap();
    let doc = b.finish().unwrap();
    assert_eq!(doc.attributes(doc.document_element().unwrap()).len(), 2);
}

#[test]
fn reserved_namespace_rules_are_enforced() {
    let try_decl = |prefix: Option<&str>, uri: &str| {
        let mut b = DocumentBuilder::new();
        b.start_element("a").unwrap();
        b.namespace(prefix, uri)
    };
    let invalid =
        |r: Result<(), TreeError>| matches!(r, Err(TreeError::InvalidNamespaceDeclaration(_)));
    assert!(invalid(try_decl(Some("xmlns"), "urn:x")));
    assert!(invalid(try_decl(Some("xml"), "urn:not-xml")));
    assert!(invalid(try_decl(Some("p"), XML_NAMESPACE_URI)));
    assert!(invalid(try_decl(None, XML_NAMESPACE_URI)));
    assert!(invalid(try_decl(
        Some("p"),
        "http://www.w3.org/2000/xmlns/"
    )));
    assert!(invalid(try_decl(Some("p"), "")));
    assert!(try_decl(Some("xml"), XML_NAMESPACE_URI).is_ok());
    assert!(try_decl(None, "").is_ok());

    let mut b = DocumentBuilder::new();
    b.start_element("a").unwrap();
    b.namespace(Some("p"), "urn:1").unwrap();
    assert!(invalid(b.namespace(Some("p"), "urn:2")));

    let mut b = DocumentBuilder::new();
    assert!(matches!(
        b.start_element("xmlns:a"),
        Err(TreeError::InvalidName(_))
    ));
    b.start_element("a").unwrap();
    assert!(matches!(
        b.attribute("xmlns", "urn:x"),
        Err(TreeError::InvalidName(_))
    ));
    assert!(matches!(
        b.attribute("xmlns:p", "urn:x"),
        Err(TreeError::InvalidName(_))
    ));
}

#[test]
fn malformed_names_are_rejected() {
    let mut b = DocumentBuilder::new();
    for bad in ["", ":a", "a:", "a:b:c"] {
        assert!(
            matches!(b.start_element(bad), Err(TreeError::InvalidName(_))),
            "{bad:?} should be rejected"
        );
    }
}

#[test]
fn unbalanced_events_are_rejected() {
    let mut b = DocumentBuilder::new();
    assert!(matches!(b.end_element(), Err(TreeError::MalformedTree(_))));
    assert!(matches!(
        b.attribute("a", "1"),
        Err(TreeError::MalformedTree(_))
    ));
    assert!(matches!(
        b.namespace(None, "urn:x"),
        Err(TreeError::MalformedTree(_))
    ));

    let mut b = DocumentBuilder::new();
    b.start_element("a").unwrap();
    b.text("x").unwrap();
    assert!(matches!(
        b.attribute("late", "1"),
        Err(TreeError::MalformedTree(_))
    ));
    assert!(matches!(b.finish(), Err(TreeError::MalformedTree(_))));
}

#[test]
fn result_tree_fragment_shape_is_allowed() {
    // XSLT result tree fragments: text and several elements under the root.
    let mut b = DocumentBuilder::new();
    b.text("lead ").unwrap();
    b.start_element("a").unwrap();
    b.end_element().unwrap();
    b.start_element("b").unwrap();
    b.text("x").unwrap();
    b.end_element().unwrap();
    let doc = b.finish().unwrap();
    assert_links_consistent(&doc);
    assert_eq!(doc.children(doc.root()).count(), 3);
    assert_eq!(doc.string_value(doc.root()), "lead x");
}
