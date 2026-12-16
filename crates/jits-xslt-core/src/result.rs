//! XSLT result-tree construction and serialization metadata.

use std::cell::Cell;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::rc::Rc;

use jits_xslt_tree::{Document, DocumentBuilder, NodeId, NodeKind, XML_NAMESPACE_URI};

use crate::{ExpandedQName, XsltError};

/// Shared eager output accounting used by the primary result and RTF builders.
#[derive(Debug, Clone)]
pub(crate) struct OutputBudget {
    used: Rc<Cell<usize>>,
    limit: usize,
}

impl OutputBudget {
    pub(crate) fn new(limit: usize) -> Self {
        Self {
            used: Rc::new(Cell::new(0)),
            limit,
        }
    }

    fn charge(&self, bytes: usize) -> Result<(), XsltError> {
        let used = self.used.get().saturating_add(bytes);
        if used > self.limit {
            return Err(XsltError::OutputLimitExceeded(self.limit));
        }
        self.used.set(used);
        Ok(())
    }
}

/// A completed result document with XSLT-only text serialization flags.
#[derive(Debug, Clone)]
pub(crate) struct ResultTree {
    pub(crate) document: Document,
    pub(crate) disable_output_escaping: HashSet<NodeId>,
}

#[derive(Debug, Clone)]
struct BufferedAttribute {
    name: ExpandedQName,
    lexical_name: String,
    value: String,
}

/// An attribute from an `xsl:attribute-set`: its expanded name, the prefix
/// written in its `name` attribute (if any), and its value.
pub(crate) type SetAttribute = (ExpandedQName, Option<String>, String);

/// Builds a result tree while buffering pending attributes and namespaces.
#[derive(Debug)]
pub(crate) struct ResultBuilder {
    builder: DocumentBuilder,
    budget: OutputBudget,
    pending_start: bool,
    pending_attributes: Vec<BufferedAttribute>,
    pending_namespaces: BTreeMap<String, String>,
    pending_text: String,
    pending_text_has_doe: bool,
    pending_doe_node: Option<NodeId>,
    doe_nodes: HashSet<NodeId>,
    namespace_stack: Vec<HashMap<String, String>>,
    generated_prefix: usize,
}

impl ResultBuilder {
    pub(crate) fn new(budget: OutputBudget) -> Self {
        Self {
            builder: DocumentBuilder::new(),
            budget,
            pending_start: false,
            pending_attributes: Vec::new(),
            pending_namespaces: BTreeMap::new(),
            pending_text: String::new(),
            pending_text_has_doe: false,
            pending_doe_node: None,
            doe_nodes: HashSet::new(),
            namespace_stack: vec![HashMap::from([(
                "xml".to_owned(),
                XML_NAMESPACE_URI.to_owned(),
            )])],
            generated_prefix: 0,
        }
    }

    pub(crate) fn start_element(
        &mut self,
        name: ExpandedQName,
        preferred_namespaces: &HashMap<String, String>,
        attributes: impl IntoIterator<Item = (ExpandedQName, String)>,
        preserve_namespaces: bool,
    ) -> Result<(), XsltError> {
        self.start_element_with_hints(
            name,
            None,
            preferred_namespaces,
            attributes
                .into_iter()
                .map(|(name, value)| (name, None, value)),
            preserve_namespaces,
        )
    }

    /// Starts an element like [`Self::start_element`], but tries
    /// `prefix_hint` (the prefix written in an `xsl:element` name, `""` when
    /// it was written unprefixed) and each attribute's own hint before
    /// falling back to other prefixes. A `None` hint keeps the old choice.
    pub(crate) fn start_element_with_hints(
        &mut self,
        name: ExpandedQName,
        prefix_hint: Option<&str>,
        preferred_namespaces: &HashMap<String, String>,
        attributes: impl IntoIterator<Item = SetAttribute>,
        preserve_namespaces: bool,
    ) -> Result<(), XsltError> {
        self.start_element_with_namespaces(
            name,
            prefix_hint,
            preferred_namespaces,
            &[],
            attributes,
            preserve_namespaces,
        )
    }

    /// Starts an element like [`Self::start_element_with_hints`], and first
    /// gives it the namespace nodes in `copied`, as a literal result element
    /// copies its stylesheet namespaces (XSLT 1.0 section 7.1.1). A binding
    /// already in scope with the same URI is not declared again.
    pub(crate) fn start_element_with_namespaces(
        &mut self,
        name: ExpandedQName,
        prefix_hint: Option<&str>,
        preferred_namespaces: &HashMap<String, String>,
        copied: &[(String, String)],
        attributes: impl IntoIterator<Item = SetAttribute>,
        preserve_namespaces: bool,
    ) -> Result<(), XsltError> {
        self.flush_pending_start()?;
        self.flush_text()?;

        let mut scope = self.namespace_stack.last().cloned().unwrap_or_default();
        let mut declarations = BTreeMap::new();
        for (prefix, uri) in copied {
            if prefix == "xml" || uri.is_empty() {
                continue;
            }
            bind_namespace(prefix, uri, &mut scope, &mut declarations);
        }
        if preserve_namespaces {
            for (prefix, uri) in preferred_namespaces {
                if prefix == "xml" {
                    continue;
                }
                bind_namespace(prefix, uri, &mut scope, &mut declarations);
            }
        }

        let element_name = Self::fixup_name(
            &mut self.generated_prefix,
            &name,
            prefix_hint,
            preferred_namespaces,
            false,
            &mut scope,
            &mut declarations,
        )?;
        let namespace_bytes = declarations.iter().fold(0usize, |total, (prefix, uri)| {
            total.saturating_add(prefix.len()).saturating_add(uri.len())
        });
        self.budget
            .charge(element_name.len().saturating_add(namespace_bytes))?;
        self.builder.start_element(&element_name)?;
        self.namespace_stack.push(scope);
        self.pending_namespaces = declarations;
        self.pending_start = true;

        for (attribute_name, attribute_hint, value) in attributes {
            let lexical_name = Self::fixup_name(
                &mut self.generated_prefix,
                &attribute_name,
                attribute_hint.as_deref(),
                preferred_namespaces,
                true,
                self.namespace_stack
                    .last_mut()
                    .expect("element scope was pushed"),
                &mut self.pending_namespaces,
            )?;
            self.attribute(attribute_name, lexical_name, value)?;
        }
        Ok(())
    }

    pub(crate) fn attribute(
        &mut self,
        name: ExpandedQName,
        lexical_name: String,
        value: String,
    ) -> Result<(), XsltError> {
        if !self.pending_start {
            // XSLT recovery used by libxslt ignores xsl:attribute after a child.
            return Ok(());
        }
        self.budget
            .charge(lexical_name.len().saturating_add(value.len()))?;
        if let Some(existing) = self
            .pending_attributes
            .iter_mut()
            .find(|attribute| attribute.name == name)
        {
            existing.lexical_name = lexical_name;
            existing.value = value;
        } else {
            self.pending_attributes.push(BufferedAttribute {
                name,
                lexical_name,
                value,
            });
        }
        Ok(())
    }

    /// Adds a computed attribute, trying `prefix_hint` (the prefix written in
    /// an `xsl:attribute` name) first when it picks the output prefix.
    pub(crate) fn attribute_expanded(
        &mut self,
        name: ExpandedQName,
        prefix_hint: Option<&str>,
        preferred_namespaces: &HashMap<String, String>,
        value: String,
    ) -> Result<(), XsltError> {
        if !self.pending_start {
            return Ok(());
        }
        let lexical_name = Self::fixup_name(
            &mut self.generated_prefix,
            &name,
            prefix_hint,
            preferred_namespaces,
            true,
            self.namespace_stack
                .last_mut()
                .expect("an open result element has a namespace scope"),
            &mut self.pending_namespaces,
        )?;
        self.attribute(name, lexical_name, value)
    }

    pub(crate) fn add_namespace(&mut self, prefix: String, uri: String) -> Result<(), XsltError> {
        if !self.pending_start || prefix == "xml" {
            return Ok(());
        }
        self.budget.charge(prefix.len().saturating_add(uri.len()))?;
        let scope = self
            .namespace_stack
            .last_mut()
            .expect("an open result element has a namespace scope");
        bind_namespace(&prefix, &uri, scope, &mut self.pending_namespaces);
        Ok(())
    }

    pub(crate) fn text(
        &mut self,
        text: &str,
        disable_output_escaping: bool,
    ) -> Result<(), XsltError> {
        if text.is_empty() {
            return Ok(());
        }
        self.flush_pending_start()?;
        self.budget.charge(text.len())?;
        self.pending_text.push_str(text);
        self.pending_text_has_doe |= disable_output_escaping;
        Ok(())
    }

    pub(crate) fn comment(&mut self, text: &str) -> Result<(), XsltError> {
        self.flush_pending_start()?;
        self.flush_text()?;
        self.budget.charge(text.len())?;
        self.builder.comment(text)?;
        self.commit_doe_marker();
        Ok(())
    }

    pub(crate) fn processing_instruction(
        &mut self,
        target: &str,
        data: &str,
    ) -> Result<(), XsltError> {
        self.flush_pending_start()?;
        self.flush_text()?;
        self.budget
            .charge(target.len().saturating_add(data.len()))?;
        self.builder.processing_instruction(target, data)?;
        self.commit_doe_marker();
        Ok(())
    }

    pub(crate) fn end_element(&mut self) -> Result<(), XsltError> {
        self.flush_pending_start()?;
        self.flush_text()?;
        self.builder.end_element()?;
        self.commit_doe_marker();
        if self.namespace_stack.len() > 1 {
            self.namespace_stack.pop();
        }
        Ok(())
    }

    pub(crate) fn copy_node(&mut self, document: &Document, node: NodeId) -> Result<(), XsltError> {
        match document.kind(node) {
            NodeKind::Root => {
                for child in document.children(node) {
                    self.copy_node(document, child)?;
                }
            }
            NodeKind::Element => {
                let name = ExpandedQName {
                    namespace: document.namespace_uri(node).map(str::to_owned),
                    local: document.local_name(node).to_owned(),
                };
                let namespaces = namespace_bindings(document, node);
                let attributes = document
                    .attributes(node)
                    .map(|attribute| {
                        (
                            ExpandedQName {
                                namespace: document.namespace_uri(attribute).map(str::to_owned),
                                local: document.local_name(attribute).to_owned(),
                            },
                            document.value(attribute).to_owned(),
                        )
                    })
                    .collect::<Vec<_>>();
                self.start_element(name, &namespaces, attributes, true)?;
                for child in document.children(node) {
                    self.copy_node(document, child)?;
                }
                self.end_element()?;
            }
            NodeKind::Attribute => {
                let name = ExpandedQName {
                    namespace: document.namespace_uri(node).map(str::to_owned),
                    local: document.local_name(node).to_owned(),
                };
                let lexical_name = document.qualified_name(node);
                self.attribute(name, lexical_name, document.value(node).to_owned())?;
            }
            NodeKind::Namespace => self.add_namespace(
                document.local_name(node).to_owned(),
                document.value(node).to_owned(),
            )?,
            NodeKind::Text => self.text(document.value(node), false)?,
            NodeKind::Comment => self.comment(document.value(node))?,
            NodeKind::ProcessingInstruction => {
                self.processing_instruction(document.local_name(node), document.value(node))?
            }
        }
        Ok(())
    }

    pub(crate) fn finish(mut self) -> Result<ResultTree, XsltError> {
        self.flush_pending_start()?;
        self.flush_text()?;
        let document = self.builder.finish()?;
        if let Some(node) = self.pending_doe_node.take() {
            if document.node_count() > node.index() && document.kind(node) == NodeKind::Text {
                self.doe_nodes.insert(node);
            }
        }
        Ok(ResultTree {
            document,
            disable_output_escaping: self.doe_nodes,
        })
    }

    fn flush_pending_start(&mut self) -> Result<(), XsltError> {
        if !self.pending_start {
            return Ok(());
        }
        for (prefix, uri) in std::mem::take(&mut self.pending_namespaces) {
            self.builder
                .namespace((!prefix.is_empty()).then_some(prefix.as_str()), &uri)?;
        }
        for attribute in std::mem::take(&mut self.pending_attributes) {
            self.builder
                .attribute(&attribute.lexical_name, &attribute.value)?;
        }
        self.pending_start = false;
        Ok(())
    }

    fn flush_text(&mut self) -> Result<(), XsltError> {
        if self.pending_text.is_empty() {
            return Ok(());
        }
        let text = std::mem::take(&mut self.pending_text);
        let has_doe = std::mem::take(&mut self.pending_text_has_doe);
        self.builder.text(&text)?;
        if has_doe {
            self.pending_doe_node = Some(NodeId(self.builder.node_count() as u32));
        }
        Ok(())
    }

    fn commit_doe_marker(&mut self) {
        if let Some(node) = self.pending_doe_node.take() {
            if self.builder.node_count() > node.index() {
                self.doe_nodes.insert(node);
            } else {
                self.pending_doe_node = Some(node);
            }
        }
    }

    fn fixup_name(
        generated_prefix: &mut usize,
        name: &ExpandedQName,
        prefix_hint: Option<&str>,
        preferred: &HashMap<String, String>,
        attribute: bool,
        scope: &mut HashMap<String, String>,
        declarations: &mut BTreeMap<String, String>,
    ) -> Result<String, XsltError> {
        let Some(namespace) = name.namespace.as_deref() else {
            if !attribute && scope.get("").is_some_and(|uri| !uri.is_empty()) {
                bind_namespace("", "", scope, declarations);
            }
            return Ok(name.local.clone());
        };
        if namespace == XML_NAMESPACE_URI {
            return Ok(format!("xml:{}", name.local));
        }

        // 1. The prefix written in the instruction's `name`, when it can be
        //    bound here without changing a binding the element already uses.
        if let Some(hint) = prefix_hint.filter(|hint| usable_hint(hint)) {
            let declared_here = declarations.get(hint).map(String::as_str);
            let usable = if attribute {
                scope.get(hint).map_or(true, |uri| uri == namespace)
            } else {
                // A child element may shadow an outer binding of the prefix,
                // but not one declared on this same element.
                declared_here.map_or(true, |uri| uri == namespace)
            };
            if usable {
                bind_namespace(hint, namespace, scope, declarations);
                return Ok(format!("{hint}:{}", name.local));
            }
        }

        // 2. An element name written without a prefix (hint `Some("")`) takes
        //    the default namespace, unless this element already declares a
        //    different default.
        if prefix_hint == Some("")
            && !attribute
            && declarations.get("").map_or(true, |uri| uri == namespace)
        {
            bind_namespace("", namespace, scope, declarations);
            return Ok(name.local.clone());
        }

        // 3. Otherwise reuse a stylesheet or in-scope prefix for the URI, or
        //    generate one. An attribute never takes a prefix that the element
        //    already binds to a different URI.
        let mut preferred_prefixes = preferred
            .iter()
            .filter(|(_, uri)| uri.as_str() == namespace)
            .map(|(prefix, _)| prefix.as_str())
            .filter(|prefix| !attribute || scope.get(*prefix).map_or(true, |uri| uri == namespace))
            .collect::<Vec<_>>();
        preferred_prefixes.sort_unstable();
        let candidate = if !attribute && preferred.get("").is_some_and(|uri| uri == namespace) {
            Some("")
        } else {
            preferred_prefixes
                .into_iter()
                .find(|prefix| !prefix.is_empty())
                .or_else(|| {
                    scope
                        .iter()
                        .filter(|(prefix, uri)| {
                            uri.as_str() == namespace && (!attribute || !prefix.is_empty())
                        })
                        .map(|(prefix, _)| prefix.as_str())
                        .min()
                })
        };
        let prefix = if let Some(prefix) = candidate {
            prefix.to_owned()
        } else {
            let prefix = loop {
                let candidate = format!("ns{}", *generated_prefix);
                *generated_prefix = (*generated_prefix).saturating_add(1);
                if !scope.contains_key(&candidate) {
                    break candidate;
                }
            };
            prefix
        };
        bind_namespace(&prefix, namespace, scope, declarations);
        if prefix.is_empty() {
            Ok(name.local.clone())
        } else {
            Ok(format!("{prefix}:{}", name.local))
        }
    }
}

/// Whether a prefix from an instruction's `name` may be declared in the
/// result: not empty and not one of the reserved `xml` / `xmlns` prefixes
/// (an `xml`-prefixed name in the XML namespace is handled before this).
fn usable_hint(prefix: &str) -> bool {
    !prefix.is_empty() && prefix != "xml" && prefix != "xmlns"
}

fn bind_namespace(
    prefix: &str,
    uri: &str,
    scope: &mut HashMap<String, String>,
    declarations: &mut BTreeMap<String, String>,
) {
    if scope.get(prefix).is_some_and(|existing| existing == uri) {
        return;
    }
    if uri.is_empty() {
        scope.remove(prefix);
    } else {
        scope.insert(prefix.to_owned(), uri.to_owned());
    }
    declarations.insert(prefix.to_owned(), uri.to_owned());
}

fn namespace_bindings(document: &Document, node: NodeId) -> HashMap<String, String> {
    document
        .namespaces(node)
        .map(|namespace| {
            (
                document.local_name(namespace).to_owned(),
                document.value(namespace).to_owned(),
            )
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use jits_xslt_tree::NodeKind;

    use super::{OutputBudget, ResultBuilder};
    use crate::{ExpandedQName, XsltError};

    #[test]
    fn duplicate_attributes_use_last_wins_and_ignore_attributes_after_child() {
        let mut builder = ResultBuilder::new(OutputBudget::new(4096));
        builder
            .start_element(
                ExpandedQName::local("out"),
                &HashMap::new(),
                Vec::new(),
                false,
            )
            .unwrap();
        builder
            .attribute(
                ExpandedQName::local("k"),
                "k".to_owned(),
                "first".to_owned(),
            )
            .unwrap();
        builder
            .attribute(
                ExpandedQName::local("k"),
                "k".to_owned(),
                "second".to_owned(),
            )
            .unwrap();
        builder.text("body", false).unwrap();
        builder
            .attribute(
                ExpandedQName::local("late"),
                "late".to_owned(),
                "ignored".to_owned(),
            )
            .unwrap();
        builder.end_element().unwrap();

        let tree = builder.finish().unwrap();
        let root = tree.document.document_element().unwrap();
        let attrs: Vec<_> = tree
            .document
            .attributes(root)
            .map(|id| (tree.document.local_name(id), tree.document.value(id)))
            .collect();
        assert_eq!(attrs, vec![("k", "second")]);
        assert_eq!(tree.document.string_value(root), "body");
    }

    #[test]
    fn tracks_disable_output_escaping_by_text_node_id() {
        let mut builder = ResultBuilder::new(OutputBudget::new(4096));
        builder
            .start_element(
                ExpandedQName::local("p"),
                &HashMap::new(),
                Vec::new(),
                false,
            )
            .unwrap();
        builder.text("<b>raw</b>", true).unwrap();
        builder.end_element().unwrap();

        let tree = builder.finish().unwrap();
        let p = tree.document.document_element().unwrap();
        let text_id = tree
            .document
            .children(p)
            .find(|&id| tree.document.kind(id) == NodeKind::Text)
            .unwrap();
        assert!(tree.disable_output_escaping.contains(&text_id));
    }

    #[test]
    fn enforces_shared_output_budget_eagerly() {
        let mut builder = ResultBuilder::new(OutputBudget::new(4));
        assert!(matches!(
            builder.text("12345", false),
            Err(XsltError::OutputLimitExceeded(4))
        ));
    }
}
