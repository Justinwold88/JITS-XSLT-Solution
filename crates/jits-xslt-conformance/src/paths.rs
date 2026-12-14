//! Canonical paths: how the suite writes down the nodes a node-set holds.
//!
//! A path names one node by the steps from the root down to it, using the
//! names as the document writes them:
//!
//! | Node | Step | Example |
//! | :--- | :--- | :--- |
//! | root | the path is `/` | `/` |
//! | element | its qualified name | `/doc/p:item[2]` |
//! | text | `text()` | `/doc/para/text()[3]` |
//! | comment | `comment()` | `/doc/comment()` |
//! | processing instruction | `processing-instruction(target)` | `/processing-instruction(style)` |
//! | attribute | `@` and its qualified name | `/doc/item/@xml:lang` |
//! | namespace | `namespace::` and its prefix, `#default` for the default namespace | `/doc/namespace::p` |
//!
//! An element, text, comment or processing-instruction step gets `[n]` when
//! its parent has more than one child with the same step, `n` counting those
//! children from 1 in document order. A node of a document other than the
//! primary one is written `name.xml:` followed by its path.
//!
//! `scripts/diff_xpath_libxml2.py` writes paths the same way for libxml2's
//! results, so the two can be compared.

use jits_xslt_tree::{Document, NodeId, NodeKind};

/// The canonical path of `node` in `doc`.
#[must_use]
pub fn node_path(doc: &Document, node: NodeId) -> String {
    let mut steps = Vec::new();
    let mut current = node;
    while let Some(parent) = doc.parent(current) {
        steps.push(step(doc, parent, current));
        current = parent;
    }
    if steps.is_empty() {
        return "/".to_owned();
    }
    steps.reverse();
    format!("/{}", steps.join("/"))
}

/// The step from `parent` to `node`.
fn step(doc: &Document, parent: NodeId, node: NodeId) -> String {
    match doc.kind(node) {
        NodeKind::Attribute => return format!("@{}", doc.qualified_name(node)),
        NodeKind::Namespace => {
            return match doc.local_name(node) {
                "" => "namespace::#default".to_owned(),
                prefix => format!("namespace::{prefix}"),
            };
        }
        _ => {}
    }
    let name = label(doc, node);
    let mut same = doc
        .children(parent)
        .filter(|&child| doc.kind(child) == doc.kind(node) && label(doc, child) == name);
    // Counts the children before `node` and consumes `node` itself.
    let index = same.by_ref().take_while(|&child| child != node).count() + 1;
    if index == 1 && same.next().is_none() {
        name
    } else {
        format!("{name}[{index}]")
    }
}

fn label(doc: &Document, node: NodeId) -> String {
    match doc.kind(node) {
        NodeKind::Element => doc.qualified_name(node),
        NodeKind::Text => "text()".to_owned(),
        NodeKind::Comment => "comment()".to_owned(),
        NodeKind::ProcessingInstruction => {
            format!("processing-instruction({})", doc.local_name(node))
        }
        kind => unreachable!("a {kind:?} node is never a child"),
    }
}

/// Sorts the namespace nodes of each element by prefix, and its attributes
/// by name, leaving everything else where it is.
///
/// XPath 1.0 leaves the relative order of an element's namespace nodes, and
/// of its attribute nodes, to the implementation (§5), so the suite compares
/// both in name order. In document order the namespace nodes of one element
/// are next to each other, after the element, and its attributes follow
/// them, before its children.
pub fn sort_unordered_runs(paths: &mut [String]) {
    let mut start = 0;
    while start < paths.len() {
        let Some(owner) = owner(&paths[start]) else {
            start += 1;
            continue;
        };
        let end = start
            + paths[start..]
                .iter()
                .take_while(|path| self::owner(path) == Some(owner))
                .count();
        paths[start..end].sort();
        start = end;
    }
}

/// For the path of a namespace or attribute node, the path of its element
/// and which of the two kinds it is; `None` for any other path.
fn owner(path: &str) -> Option<(&str, &'static str)> {
    let (rest, _) = path.rsplit_once('/')?;
    let last = &path[rest.len() + 1..];
    if last.starts_with("namespace::") {
        Some((rest, "namespace"))
    } else if last.starts_with('@') {
        Some((rest, "attribute"))
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use jits_xslt_tree::{XmlParser, XmlRsParser};

    #[test]
    fn every_kind_of_node_has_a_path() {
        let xml = concat!(
            "<?xml version='1.0'?><!--before--><?style a?>",
            "<doc xmlns='urn:d' xmlns:p='urn:p'>",
            "<p:item a='1' p:b='2'>one</p:item><p:item>two<!--c-->three</p:item>",
            "<?style b?><?other c?><?style d?>",
            "</doc>",
        );
        let doc = XmlRsParser::with_secure_defaults().parse(xml).unwrap();
        let paths: Vec<_> = doc.all_nodes().map(|node| node_path(&doc, node)).collect();
        assert_eq!(
            paths,
            [
                "/",
                "/comment()",
                "/processing-instruction(style)",
                "/doc",
                "/doc/namespace::xml",
                "/doc/namespace::#default",
                "/doc/namespace::p",
                "/doc/p:item[1]",
                "/doc/p:item[1]/namespace::xml",
                "/doc/p:item[1]/namespace::#default",
                "/doc/p:item[1]/namespace::p",
                "/doc/p:item[1]/@a",
                "/doc/p:item[1]/@p:b",
                "/doc/p:item[1]/text()",
                "/doc/p:item[2]",
                "/doc/p:item[2]/namespace::xml",
                "/doc/p:item[2]/namespace::#default",
                "/doc/p:item[2]/namespace::p",
                "/doc/p:item[2]/text()[1]",
                "/doc/p:item[2]/comment()",
                "/doc/p:item[2]/text()[2]",
                "/doc/processing-instruction(style)[1]",
                "/doc/processing-instruction(other)",
                "/doc/processing-instruction(style)[2]",
            ]
        );
    }

    #[test]
    fn namespaces_and_attributes_sort_by_name_within_their_element() {
        let mut paths = [
            "/a",
            "/a/namespace::xml",
            "/a/namespace::p",
            "/a/@z",
            "/a/@p:y",
            "/a/b/namespace::z",
            "/a/b/namespace::#default",
            "/a/b/@x",
            "/a/b/text()",
            "/a/@c",
        ]
        .map(str::to_owned);
        sort_unordered_runs(&mut paths);
        assert_eq!(
            paths,
            [
                "/a",
                "/a/namespace::p",
                "/a/namespace::xml",
                "/a/@p:y",
                "/a/@z",
                "/a/b/namespace::#default",
                "/a/b/namespace::z",
                "/a/b/@x",
                "/a/b/text()",
                "/a/@c",
            ]
        );
    }
}
