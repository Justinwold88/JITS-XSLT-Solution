//! Bounded XML, HTML 4.01, and text output for completed result trees.

use std::collections::{BTreeMap, HashMap};
use std::fmt::Write as _;

use jits_xslt_tree::{Document, NodeId, NodeKind, XML_NAMESPACE_URI};

use crate::{OutputMethod, OutputProfile, XsltError};

use crate::result::ResultTree;

const HTML_VOID_ELEMENTS: &[&str] = &[
    "area", "base", "basefont", "br", "col", "frame", "hr", "img", "input", "isindex", "link",
    "meta", "param",
];

const HTML_BOOLEAN_ATTRIBUTES: &[&str] = &[
    "checked", "compact", "declare", "defer", "disabled", "ismap", "multiple", "nohref",
    "noresize", "noshade", "nowrap", "readonly", "selected",
];

const HTML_BLOCK_ELEMENTS: &[&str] = &[
    "address",
    "article",
    "aside",
    "blockquote",
    "body",
    "caption",
    "center",
    "dd",
    "details",
    "dir",
    "div",
    "dl",
    "dt",
    "fieldset",
    "figcaption",
    "figure",
    "footer",
    "form",
    "h1",
    "h2",
    "h3",
    "h4",
    "h5",
    "h6",
    "head",
    "header",
    "hgroup",
    "hr",
    "html",
    "legend",
    "li",
    "main",
    "menu",
    "nav",
    "noframes",
    "ol",
    "p",
    "section",
    "summary",
    "table",
    "tbody",
    "td",
    "tfoot",
    "th",
    "thead",
    "tr",
    "ul",
];

pub(crate) fn serialize_bytes(
    tree: &ResultTree,
    profile: &OutputProfile,
    max_output_bytes: usize,
) -> Result<Vec<u8>, XsltError> {
    let method = profile
        .method
        .clone()
        .unwrap_or_else(|| detect_method(&tree.document));
    let text = match method {
        OutputMethod::Text => serialize_text(&tree.document, max_output_bytes)?,
        OutputMethod::Xml => serialize_markup(tree, profile, false, max_output_bytes)?,
        OutputMethod::Html => serialize_markup(tree, profile, true, max_output_bytes)?,
        OutputMethod::Other(name) => {
            return Err(XsltError::Serialization(format!(
                "no serializer is registered for output method {{{}}}{}",
                name.namespace.as_deref().unwrap_or_default(),
                name.local
            )))
        }
    };
    let bytes = encode_output(&text, profile.encoding.as_deref())?;
    if bytes.len() > max_output_bytes {
        return Err(XsltError::OutputLimitExceeded(max_output_bytes));
    }
    Ok(bytes)
}

fn detect_method(document: &Document) -> OutputMethod {
    let mut first_element = None;
    for child in document.children(document.root()) {
        match document.kind(child) {
            NodeKind::Element => {
                first_element = Some(child);
                break;
            }
            NodeKind::Text
                if !document
                    .value(child)
                    .chars()
                    .all(|character| matches!(character, ' ' | '\t' | '\r' | '\n')) =>
            {
                return OutputMethod::Xml;
            }
            _ => {}
        }
    }
    if first_element.is_some_and(|element| {
        document.namespace_uri(element).is_none()
            && document.local_name(element).eq_ignore_ascii_case("html")
    }) {
        OutputMethod::Html
    } else {
        OutputMethod::Xml
    }
}

fn serialize_text(document: &Document, max_output_bytes: usize) -> Result<String, XsltError> {
    fn collect(
        document: &Document,
        node: NodeId,
        output: &mut String,
        max_output_bytes: usize,
    ) -> Result<(), XsltError> {
        match document.kind(node) {
            NodeKind::Text => {
                output.push_str(document.value(node));
                check_string_limit(output, max_output_bytes)?;
            }
            NodeKind::Root | NodeKind::Element => {
                for child in document.children(node) {
                    collect(document, child, output, max_output_bytes)?;
                }
            }
            NodeKind::Attribute
            | NodeKind::Namespace
            | NodeKind::Comment
            | NodeKind::ProcessingInstruction => {}
        }
        Ok(())
    }
    let mut output = String::new();
    collect(document, document.root(), &mut output, max_output_bytes)?;
    Ok(output)
}

fn serialize_markup(
    tree: &ResultTree,
    profile: &OutputProfile,
    html: bool,
    max_output_bytes: usize,
) -> Result<String, XsltError> {
    let document = &tree.document;
    let mut output = String::new();
    if !html && profile.omit_xml_declaration != Some(true) {
        let version = profile.version.as_deref().unwrap_or("1.0");
        let encoding = profile.encoding.as_deref().unwrap_or("UTF-8");
        let _ = write!(
            output,
            "<?xml version=\"{version}\" encoding=\"{encoding}\""
        );
        if let Some(standalone) = profile.standalone {
            output.push_str(if standalone {
                " standalone=\"yes\""
            } else {
                " standalone=\"no\""
            });
        }
        output.push_str("?>");
        check_string_limit(&output, max_output_bytes)?;
    }

    let mut state = SerializeState {
        tree,
        profile,
        html,
        indent: profile.indent.unwrap_or(html),
        doctype_written: false,
        max_output_bytes,
    };
    let parent_namespaces = HashMap::from([("xml".to_owned(), XML_NAMESPACE_URI.to_owned())]);
    for child in document.children(document.root()) {
        if document.kind(child) == NodeKind::Element && !state.doctype_written {
            state.write_doctype(&mut output, &document.qualified_name(child))?;
            check_string_limit(&output, max_output_bytes)?;
        }
        write_node(
            &mut state,
            document,
            child,
            &parent_namespaces,
            html,
            false,
            0,
            &mut output,
        )?;
    }
    Ok(output)
}

struct SerializeState<'a> {
    tree: &'a ResultTree,
    profile: &'a OutputProfile,
    html: bool,
    indent: bool,
    doctype_written: bool,
    max_output_bytes: usize,
}

impl SerializeState<'_> {
    fn write_doctype(&mut self, output: &mut String, document_name: &str) -> Result<(), XsltError> {
        self.doctype_written = true;
        if self.profile.doctype_public.is_none() && self.profile.doctype_system.is_none() {
            return Ok(());
        }
        let root_name = if self.html { "html" } else { document_name };
        let _ = write!(output, "<!DOCTYPE {root_name}");
        match (
            self.profile.doctype_public.as_deref(),
            self.profile.doctype_system.as_deref(),
        ) {
            (Some(public), Some(system)) => {
                write_identifier(output, " PUBLIC ", public)?;
                write_identifier(output, " ", system)?;
            }
            (Some(public), None) => write_identifier(output, " PUBLIC ", public)?,
            (None, Some(system)) => write_identifier(output, " SYSTEM ", system)?,
            (None, None) => {}
        }
        output.push('>');
        check_string_limit(output, self.max_output_bytes)?;
        Ok(())
    }
}

fn write_identifier(output: &mut String, separator: &str, value: &str) -> Result<(), XsltError> {
    let quote = if !value.contains('"') {
        '"'
    } else if !value.contains('\'') {
        '\''
    } else {
        return Err(XsltError::Serialization(
            "doctype identifier contains both quote characters".to_owned(),
        ));
    };
    output.push_str(separator);
    output.push(quote);
    output.push_str(value);
    output.push(quote);
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn write_node(
    state: &mut SerializeState<'_>,
    document: &Document,
    node: NodeId,
    parent_namespaces: &HashMap<String, String>,
    html_context: bool,
    raw_text: bool,
    depth: usize,
    output: &mut String,
) -> Result<(), XsltError> {
    match document.kind(node) {
        NodeKind::Root => {
            for child in document.children(node) {
                write_node(
                    state,
                    document,
                    child,
                    parent_namespaces,
                    html_context,
                    raw_text,
                    depth,
                    output,
                )?;
            }
        }
        NodeKind::Element => write_element(
            state,
            document,
            node,
            parent_namespaces,
            html_context,
            depth,
            output,
        )?,
        NodeKind::Text => {
            let value = document.value(node);
            if raw_text || state.tree.disable_output_escaping.contains(&node) {
                output.push_str(value);
            } else if state.profile.cdata_section_elements.iter().any(|name| {
                name.namespace.as_deref()
                    == document.namespace_uri(document.parent(node).unwrap_or(NodeId::ROOT))
                    && document
                        .parent(node)
                        .is_some_and(|parent| name.local == document.local_name(parent))
            }) && !state.html
            {
                output.push_str("<![CDATA[");
                output.push_str(&value.replace("]]>", "]]]]><![CDATA[>"));
                output.push_str("]]>");
            } else if html_context {
                escape_html_text(value, output);
            } else {
                escape_xml_text(value, output);
            }
        }
        NodeKind::Comment => {
            output.push_str("<!--");
            output.push_str(document.value(node));
            output.push_str("-->");
        }
        NodeKind::ProcessingInstruction => {
            output.push_str("<?");
            output.push_str(document.local_name(node));
            if !document.value(node).is_empty() {
                output.push(' ');
                output.push_str(document.value(node));
            }
            output.push_str(if html_context { ">" } else { "?>" });
        }
        NodeKind::Attribute | NodeKind::Namespace => {}
    }
    check_string_limit(output, state.max_output_bytes)?;
    Ok(())
}

fn write_element(
    state: &mut SerializeState<'_>,
    document: &Document,
    node: NodeId,
    parent_namespaces: &HashMap<String, String>,
    inherited_html: bool,
    depth: usize,
    output: &mut String,
) -> Result<(), XsltError> {
    let namespace_uri = document.namespace_uri(node);
    let html_context = inherited_html && namespace_uri.is_none();
    let html_element = state.html && html_context;
    let lexical_name = document.qualified_name(node);
    output.push('<');
    output.push_str(&lexical_name);

    let mut current_namespaces = namespace_bindings(document, node);
    if namespace_uri.is_none()
        && !current_namespaces.contains_key("")
        && parent_namespaces.contains_key("")
    {
        current_namespaces.insert(String::new(), String::new());
    }
    if let Some(namespace_uri) = namespace_uri {
        if let Some(prefix) = document.prefix(node) {
            current_namespaces
                .entry(prefix.to_owned())
                .or_insert_with(|| namespace_uri.to_owned());
        } else {
            current_namespaces
                .entry(String::new())
                .or_insert_with(|| namespace_uri.to_owned());
        }
    }

    let mut declarations = BTreeMap::new();
    for (prefix, uri) in &current_namespaces {
        if prefix == "xml" || parent_namespaces.get(prefix) == Some(uri) {
            continue;
        }
        declarations.insert(prefix.as_str(), uri.as_str());
    }
    for (prefix, uri) in declarations {
        output.push_str(" xmlns");
        if !prefix.is_empty() {
            output.push(':');
            output.push_str(prefix);
        }
        output.push_str("=\"");
        escape_xml_attribute(uri, output);
        output.push('"');
    }

    for attribute in document.attributes(node) {
        let name = document.qualified_name(attribute);
        let value = document.value(attribute);
        output.push(' ');
        output.push_str(&name);
        if html_element && document.namespace_uri(attribute).is_none() {
            let local = document.local_name(attribute);
            if HTML_BOOLEAN_ATTRIBUTES
                .iter()
                .any(|boolean| boolean.eq_ignore_ascii_case(local))
                && value.eq_ignore_ascii_case(local)
            {
                continue;
            }
        }
        output.push_str("=\"");
        if html_element {
            escape_html_attribute(value, output);
        } else {
            escape_xml_attribute(value, output);
        }
        output.push('"');
    }

    let children = document.children(node).collect::<Vec<_>>();
    if children.is_empty() {
        if html_element
            && HTML_VOID_ELEMENTS
                .iter()
                .any(|name| name.eq_ignore_ascii_case(document.local_name(node)))
        {
            output.push('>');
        } else if html_element {
            output.push_str("></");
            output.push_str(&lexical_name);
            output.push('>');
        } else {
            output.push_str("/>");
        }
        check_string_limit(output, state.max_output_bytes)?;
        return Ok(());
    }
    output.push('>');
    check_string_limit(output, state.max_output_bytes)?;

    let indent_children = state.indent
        && !preserves_whitespace(document, node)
        && children
            .iter()
            .all(|&child| document.kind(child) != NodeKind::Text)
        && (!state.html || html_children_can_be_indented(document, node, &children));
    let raw_children = html_element
        && matches!(
            document.local_name(node).to_ascii_lowercase().as_str(),
            "script" | "style"
        );
    for child in children {
        if indent_children {
            output.push('\n');
            write_indentation(output, depth + 1);
        }
        write_node(
            state,
            document,
            child,
            &current_namespaces,
            html_context,
            raw_children,
            depth + 1,
            output,
        )?;
    }
    if indent_children {
        output.push('\n');
        write_indentation(output, depth);
    }
    if !(html_element
        && HTML_VOID_ELEMENTS
            .iter()
            .any(|name| name.eq_ignore_ascii_case(document.local_name(node))))
    {
        output.push_str("</");
        output.push_str(&lexical_name);
        output.push('>');
    }
    check_string_limit(output, state.max_output_bytes)?;
    Ok(())
}

fn write_indentation(output: &mut String, depth: usize) {
    for _ in 0..depth {
        output.push_str("  ");
    }
}

fn preserves_whitespace(document: &Document, node: NodeId) -> bool {
    let mut current = Some(node);
    while let Some(element) = current {
        let xml_space = document.attributes(element).find(|&attribute| {
            document.namespace_uri(attribute) == Some(XML_NAMESPACE_URI)
                && document.local_name(attribute) == "space"
        });
        if let Some(attribute) = xml_space {
            match document.value(attribute) {
                "preserve" => return true,
                "default" => return false,
                _ => {}
            }
        }
        current = document.parent(element);
    }
    false
}

fn html_children_can_be_indented(document: &Document, node: NodeId, children: &[NodeId]) -> bool {
    if document.namespace_uri(node).is_some()
        || !HTML_BLOCK_ELEMENTS
            .iter()
            .any(|name| name.eq_ignore_ascii_case(document.local_name(node)))
    {
        return false;
    }
    children.iter().all(|&child| match document.kind(child) {
        NodeKind::Element => {
            document.namespace_uri(child).is_none()
                && HTML_BLOCK_ELEMENTS
                    .iter()
                    .any(|name| name.eq_ignore_ascii_case(document.local_name(child)))
        }
        NodeKind::Comment | NodeKind::ProcessingInstruction => true,
        _ => false,
    })
}

fn check_string_limit(output: &str, max_output_bytes: usize) -> Result<(), XsltError> {
    if output.len() > max_output_bytes {
        Err(XsltError::OutputLimitExceeded(max_output_bytes))
    } else {
        Ok(())
    }
}

fn namespace_bindings(document: &Document, element: NodeId) -> HashMap<String, String> {
    document
        .namespaces(element)
        .map(|node| {
            (
                document.local_name(node).to_owned(),
                document.value(node).to_owned(),
            )
        })
        .collect()
}

fn escape_xml_text(value: &str, output: &mut String) {
    for character in value.chars() {
        match character {
            '&' => output.push_str("&amp;"),
            '<' => output.push_str("&lt;"),
            '>' => output.push_str("&gt;"),
            _ => output.push(character),
        }
    }
}

fn escape_xml_attribute(value: &str, output: &mut String) {
    for character in value.chars() {
        match character {
            '&' => output.push_str("&amp;"),
            '<' => output.push_str("&lt;"),
            '"' => output.push_str("&quot;"),
            '\t' => output.push_str("&#x9;"),
            '\n' => output.push_str("&#xA;"),
            '\r' => output.push_str("&#xD;"),
            _ => output.push(character),
        }
    }
}

fn escape_html_text(value: &str, output: &mut String) {
    for character in value.chars() {
        match character {
            '&' => output.push_str("&amp;"),
            '<' => output.push_str("&lt;"),
            _ => output.push(character),
        }
    }
}

fn escape_html_attribute(value: &str, output: &mut String) {
    for character in value.chars() {
        match character {
            '&' => output.push_str("&amp;"),
            '"' => output.push_str("&quot;"),
            _ => output.push(character),
        }
    }
}

fn encode_output(value: &str, encoding: Option<&str>) -> Result<Vec<u8>, XsltError> {
    match encoding.unwrap_or("UTF-8").to_ascii_uppercase().as_str() {
        "UTF-8" | "UTF8" => Ok(value.as_bytes().to_vec()),
        "UTF-16" | "UTF-16LE" | "UTF16" | "UTF16LE" => {
            let mut bytes = Vec::with_capacity(value.len().saturating_mul(2).saturating_add(2));
            if encoding.is_some_and(|name| name.eq_ignore_ascii_case("UTF-16")) {
                bytes.extend_from_slice(&[0xFF, 0xFE]);
            }
            for unit in value.encode_utf16() {
                bytes.extend_from_slice(&unit.to_le_bytes());
            }
            Ok(bytes)
        }
        "UTF-16BE" | "UTF16BE" => {
            let mut bytes = Vec::with_capacity(value.len().saturating_mul(2));
            for unit in value.encode_utf16() {
                bytes.extend_from_slice(&unit.to_be_bytes());
            }
            Ok(bytes)
        }
        other => Err(XsltError::Serialization(format!(
            "unsupported output encoding `{other}`"
        ))),
    }
}

#[cfg(test)]
mod tests {
    use super::{detect_method, serialize_bytes};
    use crate::result::{OutputBudget, ResultBuilder};
    use crate::{ExpandedQName, OutputMethod, OutputProfile};
    use jits_xslt_tree::XML_NAMESPACE_URI;
    use std::collections::HashMap;

    fn nested_elements(root: &str, children: &[&str]) -> crate::result::ResultTree {
        let mut builder = ResultBuilder::new(OutputBudget::new(4096));
        builder
            .start_element(
                ExpandedQName::local(root),
                &HashMap::new(),
                Vec::new(),
                false,
            )
            .unwrap();
        for child in children {
            builder
                .start_element(
                    ExpandedQName::local(*child),
                    &HashMap::new(),
                    Vec::new(),
                    false,
                )
                .unwrap();
            builder.end_element().unwrap();
        }
        builder.end_element().unwrap();
        builder.finish().unwrap()
    }

    #[test]
    fn auto_detection_requires_unnamespaced_html_and_only_preceding_whitespace() {
        let budget = OutputBudget::new(4096);
        let mut builder = ResultBuilder::new(budget);
        builder
            .start_element(
                ExpandedQName::local("HTML"),
                &HashMap::new(),
                Vec::new(),
                false,
            )
            .unwrap();
        builder.end_element().unwrap();
        let tree = builder.finish().unwrap();
        assert_eq!(detect_method(&tree.document), OutputMethod::Html);
        assert_eq!(
            serialize_bytes(&tree, &OutputProfile::default(), 4096).unwrap(),
            b"<HTML></HTML>"
        );
    }

    #[test]
    fn xml_defaults_to_a_declaration_and_no_added_indentation() {
        let tree = nested_elements("root", &["a", "b"]);
        assert_eq!(
            serialize_bytes(&tree, &OutputProfile::default(), 4096).unwrap(),
            b"<?xml version=\"1.0\" encoding=\"UTF-8\"?><root><a/><b/></root>"
        );
    }

    #[test]
    fn explicit_xml_indent_adds_whitespace_only_between_element_children() {
        let tree = nested_elements("root", &["a", "b"]);
        let profile = OutputProfile {
            method: Some(OutputMethod::Xml),
            indent: Some(true),
            omit_xml_declaration: Some(true),
            ..OutputProfile::default()
        };
        assert_eq!(
            serialize_bytes(&tree, &profile, 4096).unwrap(),
            b"<root>\n  <a/>\n  <b/>\n</root>"
        );
    }

    #[test]
    fn html_defaults_to_indentation_for_element_only_content() {
        let tree = nested_elements("html", &["head", "body"]);
        let profile = OutputProfile {
            method: Some(OutputMethod::Html),
            ..OutputProfile::default()
        };
        assert_eq!(
            serialize_bytes(&tree, &profile, 4096).unwrap(),
            b"<html>\n  <head></head>\n  <body></body>\n</html>"
        );
    }

    #[test]
    fn html_does_not_insert_whitespace_between_inline_children() {
        let tree = nested_elements("div", &["span", "a"]);
        let profile = OutputProfile {
            method: Some(OutputMethod::Html),
            ..OutputProfile::default()
        };
        assert_eq!(
            serialize_bytes(&tree, &profile, 4096).unwrap(),
            b"<div><span></span><a></a></div>"
        );
    }

    #[test]
    fn xml_space_preserve_suppresses_added_indentation() {
        let mut builder = ResultBuilder::new(OutputBudget::new(4096));
        builder
            .start_element(
                ExpandedQName::local("root"),
                &HashMap::new(),
                vec![(
                    ExpandedQName::with_namespace(XML_NAMESPACE_URI, "space"),
                    "preserve".to_owned(),
                )],
                false,
            )
            .unwrap();
        for child in ["a", "b"] {
            builder
                .start_element(
                    ExpandedQName::local(child),
                    &HashMap::new(),
                    Vec::new(),
                    false,
                )
                .unwrap();
            builder.end_element().unwrap();
        }
        builder.end_element().unwrap();
        let tree = builder.finish().unwrap();
        let profile = OutputProfile {
            method: Some(OutputMethod::Xml),
            indent: Some(true),
            omit_xml_declaration: Some(true),
            ..OutputProfile::default()
        };

        assert_eq!(
            serialize_bytes(&tree, &profile, 4096).unwrap(),
            b"<root xml:space=\"preserve\"><a/><b/></root>"
        );
    }
}
