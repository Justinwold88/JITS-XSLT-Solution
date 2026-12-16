//! XSLT template dispatch, focus management, variables, and instruction evaluation.

use std::borrow::Cow;
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::sync::Arc;

use jits_xslt_tree::{
    AttributeType, DocId, Document, DocumentBuilder, DocumentStore, NodeId, NodeKind, NodeRef,
    XML_NAMESPACE_URI,
};
use jits_xslt_xpath::{
    Arity, Context, CoreFunctions, EvalLimits, ExpandedName, FunctionResolver, Namespaces, Value,
    VariableResolver, XPathError, XPathFunction,
};

use crate::compile::{
    AttributeSetDefinition, DecimalFormat, GlobalBinding, KeyDefinition, OutputMethod,
    OutputProfile, SpaceNameTest, SpaceRule, TemplateNode, TemplateRule,
};
use crate::decimal::format_number as format_decimal_number;
use crate::documents::{parse_xml_text, DocumentKey, TransformDocuments};
use crate::numbering::{format_numbers, needs_string_recovery};
use crate::pattern::{KeyPatternResolver, Pattern};
use crate::result::{OutputBudget, ResultBuilder, ResultTree, SetAttribute};
use crate::serialize::{serialize_bytes, serialize_string};
use crate::sort::{compare_keys, CaseOrder, SortDataType, SortOrder, SortSettings, SortValue};
use crate::{
    resolve_relative_uri, CompiledAttribute, CompiledAttributeValue, CompiledAvtPart,
    CompiledExpression, EngineConfig, ExpandedQName, ResourceLoader, Stylesheet, TransformOptions,
    XsltError,
};

const XSLT_NAMESPACE_URI: &str = "http://www.w3.org/1999/XSL/Transform";

pub(crate) fn build_result_tree(
    stylesheet: &Stylesheet,
    xml: &str,
    config: &EngineConfig,
    options: &TransformOptions<'_>,
) -> Result<ResultTree, XsltError> {
    let mut source = parse_xml_text(xml)?;
    if stylesheet.space_rules.iter().any(|rule| !rule.preserve) {
        source = strip_source_whitespace(&source, &stylesheet.space_rules)?;
    }
    let documents = TransformDocuments::new(source, options.base_uri);
    let budget = OutputBudget::new(config.max_output_bytes);
    let mut context = TransformContext::new(stylesheet, config, documents, budget, options.loader);
    context.message_handler = options.message_handler;
    context.bind_top_level_params(options)?;
    context.dispatch(
        NodeRef::primary(NodeId::ROOT),
        None,
        1,
        1,
        None,
        HashMap::new(),
    )?;
    context.result.finish()
}

/// Transforms `xml` and returns the serialized result in the output encoding.
pub(crate) fn transform(
    stylesheet: &Stylesheet,
    xml: &str,
    config: &EngineConfig,
    options: &TransformOptions<'_>,
) -> Result<Vec<u8>, XsltError> {
    let result = build_result_tree(stylesheet, xml, config, options)?;
    serialize_bytes(
        &result,
        stylesheet.output_profile(),
        config.max_output_bytes,
    )
}

/// Transforms `xml` and returns the serialized result as a Rust string, with
/// characters the output encoding cannot hold already escaped.
pub(crate) fn transform_to_string(
    stylesheet: &Stylesheet,
    xml: &str,
    config: &EngineConfig,
    options: &TransformOptions<'_>,
) -> Result<String, XsltError> {
    let result = build_result_tree(stylesheet, xml, config, options)?;
    serialize_string(
        &result,
        stylesheet.output_profile(),
        config.max_output_bytes,
    )
}

fn strip_source_whitespace(source: &Document, rules: &[SpaceRule]) -> Result<Document, XsltError> {
    let mut builder = DocumentBuilder::new();
    if let Some(dtd) = source.dtd() {
        builder.set_dtd(dtd.clone());
    }
    let mut namespaces = HashMap::new();
    namespaces.insert("xml".to_owned(), XML_NAMESPACE_URI.to_owned());
    copy_filtered_children(
        source,
        NodeId::ROOT,
        &mut builder,
        rules,
        &namespaces,
        false,
    )?;
    Ok(builder.finish()?)
}

fn copy_filtered_children(
    source: &Document,
    parent: NodeId,
    builder: &mut DocumentBuilder,
    rules: &[SpaceRule],
    inherited_namespaces: &HashMap<String, String>,
    inherited_preserve: bool,
) -> Result<(), XsltError> {
    for child in source.children(parent) {
        match source.kind(child) {
            NodeKind::Element => {
                let preserve = source.attributes(child).find_map(|attribute| {
                    (source.namespace_uri(attribute) == Some(XML_NAMESPACE_URI)
                        && source.local_name(attribute) == "space")
                        .then_some(source.value(attribute))
                });
                let preserve = match preserve {
                    Some("preserve") => true,
                    Some("default") => false,
                    _ => inherited_preserve,
                };
                let mut namespaces = inherited_namespaces.clone();
                builder.start_element(&source.qualified_name(child))?;
                for namespace in source.namespaces(child) {
                    let prefix = source.local_name(namespace);
                    if prefix == "xml" {
                        continue;
                    }
                    let uri = source.value(namespace);
                    let changed = namespaces.get(prefix).map(String::as_str).unwrap_or("") != uri;
                    if changed {
                        if prefix.is_empty() {
                            builder.namespace(None, uri)?;
                        } else if !uri.is_empty() {
                            builder.namespace(Some(prefix), uri)?;
                        }
                    }
                    namespaces.insert(prefix.to_owned(), uri.to_owned());
                }
                // An undeclared default namespace is absent from the XPath
                // namespace axis. Recreate its reset when the output builder
                // inherited a non-empty default from the parent.
                if source
                    .namespaces(child)
                    .all(|namespace| !source.local_name(namespace).is_empty())
                    && namespaces
                        .get("")
                        .is_some_and(|namespace| !namespace.is_empty())
                {
                    builder.namespace(None, "")?;
                    namespaces.insert(String::new(), String::new());
                }
                let element_name = source.qualified_name(child);
                for attribute in source.attributes(child) {
                    let attribute_name = source.qualified_name(attribute);
                    let is_declared_id = source
                        .dtd()
                        .and_then(|dtd| dtd.attribute_decl(&element_name, &attribute_name))
                        .is_some_and(|declaration| declaration.ty == AttributeType::Id);
                    let is_xml_id = source.namespace_uri(attribute) == Some(XML_NAMESPACE_URI)
                        && source.local_name(attribute) == "id";
                    if is_declared_id || is_xml_id {
                        builder.id_attribute(&attribute_name, source.value(attribute))?;
                    } else {
                        builder.attribute(&attribute_name, source.value(attribute))?;
                    }
                }
                copy_filtered_children(source, child, builder, rules, &namespaces, preserve)?;
                builder.end_element()?;
            }
            NodeKind::Text => {
                let parent_is_stripped = source.kind(parent) == NodeKind::Element
                    && !inherited_preserve
                    && should_strip_element(source, parent, rules);
                if !parent_is_stripped || !source.value(child).chars().all(is_xml_whitespace) {
                    builder.text(source.value(child))?;
                }
            }
            NodeKind::Comment => builder.comment(source.value(child))?,
            NodeKind::ProcessingInstruction => {
                builder.processing_instruction(source.local_name(child), source.value(child))?
            }
            NodeKind::Root | NodeKind::Attribute | NodeKind::Namespace => {}
        }
    }
    Ok(())
}

fn should_strip_element(document: &Document, element: NodeId, rules: &[SpaceRule]) -> bool {
    rules
        .iter()
        .filter_map(|rule| {
            let matches = match &rule.test {
                SpaceNameTest::Any => true,
                SpaceNameTest::Namespace(namespace) => {
                    document.namespace_uri(element) == Some(namespace.as_str())
                }
                SpaceNameTest::Name(name) => {
                    document.namespace_uri(element) == name.namespace.as_deref()
                        && document.local_name(element) == name.local
                }
            };
            matches.then_some((
                rule.import_precedence,
                match &rule.test {
                    SpaceNameTest::Any => -0.5_f64,
                    SpaceNameTest::Namespace(_) => -0.25_f64,
                    SpaceNameTest::Name(_) => 0.0_f64,
                },
                rule.document_order,
                rule.preserve,
            ))
        })
        .max_by(|left, right| {
            left.0
                .cmp(&right.0)
                .then_with(|| left.1.total_cmp(&right.1))
                .then_with(|| left.2.cmp(&right.2))
        })
        .is_some_and(|rule| !rule.3)
}

fn is_xml_whitespace(character: char) -> bool {
    matches!(character, ' ' | '\t' | '\r' | '\n')
}

#[derive(Debug, Clone)]
struct Focus {
    node: NodeRef,
    mode: Option<ExpandedQName>,
    position: usize,
    size: usize,
    current_rule: Option<TemplateRule>,
}

#[derive(Debug, Clone)]
enum RuntimeValue {
    XPath(Value),
    ResultTreeFragment {
        document: Document,
        xpath_value: Value,
    },
}

impl RuntimeValue {
    fn from_xpath(value: Value) -> Self {
        Self::XPath(value)
    }

    fn xpath_value(&self) -> &Value {
        match self {
            Self::XPath(value) => value,
            Self::ResultTreeFragment { xpath_value, .. } => xpath_value,
        }
    }
}

struct TransformContext<'a> {
    stylesheet: &'a Stylesheet,
    config: &'a EngineConfig,
    documents: TransformDocuments,
    loader: &'a dyn ResourceLoader,
    result: ResultBuilder,
    budget: OutputBudget,
    focus: Focus,
    current_node: NodeRef,
    depth: usize,
    scopes: Vec<HashMap<ExpandedQName, RuntimeValue>>,
    global_values: HashMap<ExpandedQName, RuntimeValue>,
    resolving_globals: HashSet<ExpandedQName>,
    key_cache: RefCell<KeyIndexCache>,
    /// The stylesheet module whose instructions are running, for the base
    /// URI of `document()` and for `document('')`.
    module: usize,
    /// An XSLT error raised inside an XPath function. `XPathError` cannot
    /// carry it, so the function parks it here and `evaluate` returns it in
    /// place of the XPath error that unwound the evaluation.
    function_error: RefCell<Option<XsltError>>,
    /// Receives each `xsl:message`, from [`TransformOptions::message_handler`].
    message_handler: Option<&'a dyn Fn(&str)>,
}

impl<'a> TransformContext<'a> {
    fn new(
        stylesheet: &'a Stylesheet,
        config: &'a EngineConfig,
        documents: TransformDocuments,
        budget: OutputBudget,
        loader: &'a dyn ResourceLoader,
    ) -> Self {
        let root = NodeRef::new(DocId::PRIMARY, NodeId::ROOT);
        Self {
            stylesheet,
            config,
            documents,
            loader,
            result: ResultBuilder::new(budget.clone()),
            budget,
            focus: Focus {
                node: root,
                mode: None,
                position: 1,
                size: 1,
                current_rule: None,
            },
            current_node: root,
            depth: 0,
            scopes: Vec::new(),
            global_values: HashMap::new(),
            resolving_globals: HashSet::new(),
            key_cache: RefCell::new(KeyIndexCache::default()),
            module: 0,
            function_error: RefCell::new(None),
            message_handler: None,
        }
    }

    /// Binds the caller's values to the stylesheet's top-level `xsl:param`s
    /// (XSLT 1.0 §11.4). A bound parameter never evaluates its default.
    fn bind_top_level_params(&mut self, options: &TransformOptions<'_>) -> Result<(), XsltError> {
        for (name, value) in &options.params {
            if matches!(value, Value::NodeSet(nodes) if !nodes.is_empty()) {
                return Err(XsltError::Runtime(format!(
                    "top-level parameter `{}` cannot be bound to a non-empty node-set",
                    name.local
                )));
            }
            let declared = self
                .stylesheet
                .global_variables
                .iter()
                .any(|binding| binding.is_param && binding.name == *name);
            if declared {
                self.global_values
                    .insert(name.clone(), RuntimeValue::XPath(value.clone()));
            }
        }
        Ok(())
    }

    fn dispatch(
        &mut self,
        node: NodeRef,
        mode: Option<ExpandedQName>,
        position: usize,
        size: usize,
        below_precedence: Option<u64>,
        params: HashMap<ExpandedQName, RuntimeValue>,
    ) -> Result<(), XsltError> {
        self.enter_frame(|context| {
            let candidates = context
                .stylesheet
                .ranked_rules(mode.as_ref())
                .into_iter()
                .filter(|rule| {
                    below_precedence.map_or(true, |precedence| rule.import_precedence < precedence)
                })
                .cloned()
                .collect::<Vec<_>>();
            for rule in candidates {
                let Some(pattern) = &rule.pattern else {
                    continue;
                };
                if context.pattern_matches_node(pattern, node, false)? {
                    return context.apply_rule(rule, node, mode, position, size, params);
                }
            }
            context.apply_builtin(node, mode, position, size)
        })
    }

    fn enter_frame<T>(
        &mut self,
        operation: impl FnOnce(&mut Self) -> Result<T, XsltError>,
    ) -> Result<T, XsltError> {
        if self.depth >= self.config.max_recursion_depth {
            return Err(XsltError::RecursionLimitExceeded(
                self.config.max_recursion_depth,
            ));
        }
        self.depth += 1;
        let result = operation(self);
        self.depth -= 1;
        result
    }

    fn document_for(&self, node: NodeRef) -> Result<&Document, XsltError> {
        self.documents.document(node.doc).ok_or_else(|| {
            XsltError::Runtime(format!(
                "node refers to an unavailable document {:?}",
                node.doc
            ))
        })
    }

    fn apply_rule(
        &mut self,
        rule: TemplateRule,
        node: NodeRef,
        mode: Option<ExpandedQName>,
        position: usize,
        size: usize,
        params: HashMap<ExpandedQName, RuntimeValue>,
    ) -> Result<(), XsltError> {
        let previous_focus = self.focus.clone();
        let previous_current = self.current_node;
        let previous_scope_count = self.scopes.len();
        let previous_module = std::mem::replace(&mut self.module, rule.module);
        self.focus = Focus {
            node,
            mode,
            position,
            size,
            current_rule: Some(rule.clone()),
        };
        self.current_node = node;
        self.scopes.push(HashMap::new());
        let result = self.instantiate_template(&rule, params);
        self.scopes.truncate(previous_scope_count);
        self.focus = previous_focus;
        self.current_node = previous_current;
        self.module = previous_module;
        result
    }

    fn instantiate_template(
        &mut self,
        rule: &TemplateRule,
        params: HashMap<ExpandedQName, RuntimeValue>,
    ) -> Result<(), XsltError> {
        let mut body_start = 0;
        while let Some(TemplateNode::Instruction {
            local_name,
            namespaces,
            attributes,
            children,
        }) = rule.body.get(body_start)
        {
            if local_name != "param" {
                break;
            }
            let name = self.instruction_qname(attributes, namespaces, "name")?;
            let value = if let Some(value) = params.get(&name) {
                value.clone()
            } else {
                self.evaluate_binding(attributes, children, namespaces)?
            };
            self.bind_local(name, value);
            body_start += 1;
        }
        self.instantiate_nodes(&rule.body[body_start..])
    }

    fn apply_builtin(
        &mut self,
        node: NodeRef,
        mode: Option<ExpandedQName>,
        position: usize,
        size: usize,
    ) -> Result<(), XsltError> {
        let previous_focus = self.focus.clone();
        let previous_current = self.current_node;
        self.focus = Focus {
            node,
            mode: mode.clone(),
            position,
            size,
            current_rule: None,
        };
        self.current_node = node;
        let document = (*self.document_for(node)?).clone();
        let result = match document.kind(node.node) {
            NodeKind::Root | NodeKind::Element => {
                let children = document.children(node.node).collect::<Vec<_>>();
                let child_size = children.len();
                let mut outcome = Ok(());
                for (index, child) in children.into_iter().enumerate() {
                    if let Err(error) = self.dispatch(
                        NodeRef::new(node.doc, child),
                        mode.clone(),
                        index + 1,
                        child_size,
                        None,
                        HashMap::new(),
                    ) {
                        outcome = Err(error);
                        break;
                    }
                }
                outcome
            }
            NodeKind::Text | NodeKind::Attribute => {
                self.result.text(document.value(node.node), false)
            }
            NodeKind::Namespace | NodeKind::Comment | NodeKind::ProcessingInstruction => Ok(()),
        };
        self.focus = previous_focus;
        self.current_node = previous_current;
        result
    }

    fn instantiate_nodes(&mut self, nodes: &[TemplateNode]) -> Result<(), XsltError> {
        for node in nodes {
            match node {
                TemplateNode::Text(text) => self.result.text(text, false)?,
                TemplateNode::LiteralElement {
                    namespace,
                    local_name,
                    namespaces,
                    result_namespaces,
                    attribute_sets,
                    attributes,
                    children,
                } => {
                    // xsl:namespace-alias (§7.1.1) renames the namespaces of
                    // literal result elements and their attributes only.
                    let mut aliased_namespaces = Cow::Borrowed(&**namespaces);
                    let name = ExpandedQName {
                        namespace: self.alias_namespace(namespace, &mut aliased_namespaces),
                        local: local_name.clone(),
                    };
                    let mut output_attributes = self.collect_attribute_sets(attribute_sets)?;
                    output_attributes.reserve(attributes.len());
                    for attribute in attributes {
                        let value = self.attribute_value(attribute, namespaces)?;
                        // A no-namespace attribute is not in the default
                        // namespace, so `#default` never renames it.
                        let attribute_namespace = if attribute.namespace.is_some() {
                            self.alias_namespace(&attribute.namespace, &mut aliased_namespaces)
                        } else {
                            None
                        };
                        output_attributes.push((
                            ExpandedQName {
                                namespace: attribute_namespace,
                                local: attribute.local_name.clone(),
                            },
                            None,
                            value,
                        ));
                    }
                    // XSLT 1.0 section 7.1.1: the element also gets the
                    // stylesheet's namespace nodes, with an aliased namespace
                    // replaced by its result namespace.
                    let copied = self.alias_copied_namespaces(result_namespaces);
                    self.result.start_element_with_namespaces(
                        name,
                        None,
                        &aliased_namespaces,
                        &copied,
                        output_attributes,
                        false,
                    )?;
                    let old_scope_count = self.scopes.len();
                    self.scopes.push(HashMap::new());
                    let result = self.instantiate_nodes(children);
                    self.scopes.truncate(old_scope_count);
                    result?;
                    self.result.end_element()?;
                }
                TemplateNode::Instruction {
                    local_name,
                    namespaces,
                    attributes,
                    children,
                } => self.instantiate_instruction(local_name, namespaces, attributes, children)?,
                TemplateNode::ForwardCompatibleUnknown { fallbacks, .. } => {
                    if fallbacks.is_empty() {
                        return Err(XsltError::Runtime(
                            "unknown XSLT instruction has no xsl:fallback".to_owned(),
                        ));
                    }
                    for fallback in fallbacks {
                        self.instantiate_nodes(fallback)?;
                    }
                }
            }
        }
        Ok(())
    }

    /// Applies `xsl:namespace-alias` to the namespace nodes a literal result
    /// element copies. A namespace aliased to no namespace is dropped.
    fn alias_copied_namespaces(&self, namespaces: &[(String, String)]) -> Vec<(String, String)> {
        namespaces
            .iter()
            .filter_map(|(prefix, uri)| {
                match self.stylesheet.namespace_aliases.get(&Some(uri.clone())) {
                    Some(alias) => alias
                        .result_namespace
                        .clone()
                        .map(|result| (prefix.clone(), result)),
                    None => Some((prefix.clone(), uri.clone())),
                }
            })
            .collect()
    }

    /// Applies `xsl:namespace-alias` to a literal result node's namespace.
    /// When an alias applies, `preferred` gains the alias's result prefix so
    /// the result tree declares the namespace with the prefix the stylesheet
    /// asked for, even where that prefix is not in scope.
    fn alias_namespace(
        &self,
        namespace: &Option<String>,
        preferred: &mut Cow<'_, HashMap<String, String>>,
    ) -> Option<String> {
        let Some(alias) = self.stylesheet.namespace_aliases.get(namespace) else {
            return namespace.clone();
        };
        if let Some(result_namespace) = &alias.result_namespace {
            let bound = preferred.get(&alias.result_prefix);
            if bound != Some(result_namespace) {
                preferred
                    .to_mut()
                    .insert(alias.result_prefix.clone(), result_namespace.clone());
            }
        }
        alias.result_namespace.clone()
    }

    fn instantiate_instruction(
        &mut self,
        local_name: &str,
        namespaces: &HashMap<String, String>,
        attributes: &[CompiledAttribute],
        children: &[TemplateNode],
    ) -> Result<(), XsltError> {
        match local_name {
            "apply-templates" => self.instruction_apply_templates(namespaces, attributes, children),
            "apply-imports" => self.instruction_apply_imports(namespaces, attributes, children),
            "call-template" => self.instruction_call_template(namespaces, attributes, children),
            "text" => self.instruction_text(attributes, children),
            "value-of" => self.instruction_value_of(namespaces, attributes),
            "if" => self.instruction_if(namespaces, attributes, children),
            "choose" => self.instruction_choose(children),
            "for-each" => self.instruction_for_each(namespaces, attributes, children),
            "copy" => self.instruction_copy(namespaces, attributes, children),
            "copy-of" => self.instruction_copy_of(namespaces, attributes),
            "element" => self.instruction_element(namespaces, attributes, children),
            "attribute" => self.instruction_attribute(namespaces, attributes, children),
            "comment" => self.instruction_comment(children),
            "processing-instruction" => {
                self.instruction_processing_instruction(namespaces, attributes, children)
            }
            "number" => self.instruction_number(namespaces, attributes),
            "variable" => self.instruction_variable(namespaces, attributes, children),
            "param" => {
                let name = self.instruction_qname(attributes, namespaces, "name")?;
                let value = self.evaluate_binding(attributes, children, namespaces)?;
                self.bind_local(name, value);
                Ok(())
            }
            "message" => self.instruction_message(attributes, children),
            "sort" => Ok(()),
            // XSLT 1.0 section 15: an `xsl:fallback` inside an instruction the
            // processor implements does nothing.
            "fallback" => Ok(()),
            _ => Err(XsltError::Runtime(format!(
                "instruction xsl:{local_name} is not implemented"
            ))),
        }
    }

    fn instruction_apply_templates(
        &mut self,
        namespaces: &HashMap<String, String>,
        attributes: &[CompiledAttribute],
        children: &[TemplateNode],
    ) -> Result<(), XsltError> {
        let mut selected = if let Some(expression) = expression_attribute(attributes, "select") {
            match self.evaluate(expression, namespaces)? {
                Value::NodeSet(nodes) => nodes,
                value => {
                    return Err(XsltError::Runtime(format!(
                        "xsl:apply-templates select must be a node-set, found {}",
                        value.type_name()
                    )))
                }
            }
        } else {
            let document = self.document_for(self.focus.node)?;
            document
                .children(self.focus.node.node)
                .map(|node| NodeRef::new(self.focus.node.doc, node))
                .collect()
        };
        let mode = literal_attribute(attributes, "mode")
            .map(|value| resolve_qname(&value, namespaces, "xsl:apply-templates mode"))
            .transpose()?;
        self.sort_nodes(&mut selected, children)?;
        let params = self.with_params(children, namespaces)?;
        let size = selected.len();
        for (index, node) in selected.into_iter().enumerate() {
            self.dispatch(node, mode.clone(), index + 1, size, None, params.clone())?;
        }
        Ok(())
    }

    fn instruction_apply_imports(
        &mut self,
        namespaces: &HashMap<String, String>,
        _attributes: &[CompiledAttribute],
        children: &[TemplateNode],
    ) -> Result<(), XsltError> {
        let rule = self.focus.current_rule.clone().ok_or_else(|| {
            XsltError::Runtime("xsl:apply-imports has no active template rule".to_owned())
        })?;
        let params = self.with_params(children, namespaces)?;
        self.dispatch(
            self.focus.node,
            self.focus.mode.clone(),
            self.focus.position,
            self.focus.size,
            Some(rule.import_precedence),
            params,
        )
    }

    fn instruction_call_template(
        &mut self,
        namespaces: &HashMap<String, String>,
        attributes: &[CompiledAttribute],
        children: &[TemplateNode],
    ) -> Result<(), XsltError> {
        let name = self.instruction_qname(attributes, namespaces, "name")?;
        let rule = self
            .stylesheet
            .template_rules()
            .iter()
            .filter(|rule| rule.name.as_ref() == Some(&name))
            .max_by_key(|rule| (rule.import_precedence, rule.document_order))
            .cloned()
            .ok_or_else(|| {
                XsltError::Runtime(format!("named template `{}` was not found", name.local))
            })?;
        let params = self.with_params(children, namespaces)?;
        let focus = self.focus.clone();
        self.enter_frame(|context| {
            context.apply_rule(
                rule,
                focus.node,
                focus.mode,
                focus.position,
                focus.size,
                params,
            )
        })
    }

    fn instruction_value_of(
        &mut self,
        namespaces: &HashMap<String, String>,
        attributes: &[CompiledAttribute],
    ) -> Result<(), XsltError> {
        let expression = expression_attribute(attributes, "select").ok_or_else(|| {
            XsltError::Runtime("xsl:value-of has no select expression".to_owned())
        })?;
        let value = self.evaluate(expression, namespaces)?;
        let text = value.to_string(&self.documents);
        let doe =
            literal_attribute(attributes, "disable-output-escaping").as_deref() == Some("yes");
        self.result.text(&text, doe)
    }

    fn instruction_text(
        &mut self,
        attributes: &[CompiledAttribute],
        children: &[TemplateNode],
    ) -> Result<(), XsltError> {
        let doe =
            literal_attribute(attributes, "disable-output-escaping").as_deref() == Some("yes");
        for child in children {
            match child {
                TemplateNode::Text(text) => self.result.text(text, doe)?,
                _ => self.instantiate_nodes(std::slice::from_ref(child))?,
            }
        }
        Ok(())
    }

    fn instruction_if(
        &mut self,
        namespaces: &HashMap<String, String>,
        attributes: &[CompiledAttribute],
        children: &[TemplateNode],
    ) -> Result<(), XsltError> {
        let expression = expression_attribute(attributes, "test")
            .ok_or_else(|| XsltError::Runtime("xsl:if has no test expression".to_owned()))?;
        if self.evaluate(expression, namespaces)?.to_boolean() {
            self.with_child_scope(children)
        } else {
            Ok(())
        }
    }

    fn instruction_choose(&mut self, children: &[TemplateNode]) -> Result<(), XsltError> {
        for child in children {
            let TemplateNode::Instruction {
                local_name,
                namespaces,
                attributes,
                children,
            } = child
            else {
                continue;
            };
            if local_name == "when" {
                let expression = expression_attribute(attributes, "test").ok_or_else(|| {
                    XsltError::Runtime("xsl:when has no test expression".to_owned())
                })?;
                if self.evaluate(expression, namespaces)?.to_boolean() {
                    return self.with_child_scope(children);
                }
            } else if local_name == "otherwise" {
                return self.with_child_scope(children);
            }
        }
        Ok(())
    }

    fn instruction_for_each(
        &mut self,
        namespaces: &HashMap<String, String>,
        attributes: &[CompiledAttribute],
        children: &[TemplateNode],
    ) -> Result<(), XsltError> {
        let expression = expression_attribute(attributes, "select").ok_or_else(|| {
            XsltError::Runtime("xsl:for-each has no select expression".to_owned())
        })?;
        let mut selected = match self.evaluate(expression, namespaces)? {
            Value::NodeSet(nodes) => nodes,
            value => {
                return Err(XsltError::Runtime(format!(
                    "xsl:for-each select must be a node-set, found {}",
                    value.type_name()
                )))
            }
        };
        self.sort_nodes(&mut selected, children)?;
        let old_focus = self.focus.clone();
        let old_current = self.current_node;
        let size = selected.len();
        for (index, node) in selected.into_iter().enumerate() {
            self.focus.node = node;
            self.focus.position = index + 1;
            self.focus.size = size;
            self.current_node = node;
            let result = self.with_child_scope(children);
            if let Err(error) = result {
                self.focus = old_focus;
                self.current_node = old_current;
                return Err(error);
            }
        }
        self.focus = old_focus;
        self.current_node = old_current;
        Ok(())
    }

    fn instruction_copy(
        &mut self,
        namespaces: &HashMap<String, String>,
        attributes: &[CompiledAttribute],
        children: &[TemplateNode],
    ) -> Result<(), XsltError> {
        let document = (*self.document_for(self.focus.node)?).clone();
        let node = self.focus.node.node;
        match document.kind(node) {
            NodeKind::Root => self.with_child_scope(children),
            NodeKind::Element => {
                let name = ExpandedQName {
                    namespace: document.namespace_uri(node).map(str::to_owned),
                    local: document.local_name(node).to_owned(),
                };
                let source_namespaces = namespace_bindings(&document, node);
                let set_names = self.attribute_set_names(attributes, namespaces)?;
                let set_attributes = self.collect_attribute_sets(&set_names)?;
                self.result.start_element_with_hints(
                    name,
                    None,
                    &source_namespaces,
                    set_attributes,
                    true,
                )?;
                let result = self.with_child_scope(children);
                self.result.end_element()?;
                result
            }
            NodeKind::Attribute => self.result.attribute(
                ExpandedQName {
                    namespace: document.namespace_uri(node).map(str::to_owned),
                    local: document.local_name(node).to_owned(),
                },
                document.qualified_name(node),
                document.value(node).to_owned(),
            ),
            NodeKind::Namespace => self.result.add_namespace(
                document.local_name(node).to_owned(),
                document.value(node).to_owned(),
            ),
            NodeKind::Text => self.result.text(document.value(node), false),
            NodeKind::Comment => self.result.comment(document.value(node)),
            NodeKind::ProcessingInstruction => self
                .result
                .processing_instruction(document.local_name(node), document.value(node)),
        }
    }

    fn instruction_copy_of(
        &mut self,
        namespaces: &HashMap<String, String>,
        attributes: &[CompiledAttribute],
    ) -> Result<(), XsltError> {
        let expression = expression_attribute(attributes, "select")
            .ok_or_else(|| XsltError::Runtime("xsl:copy-of has no select expression".to_owned()))?;
        if let Some(name) = simple_variable_reference(expression.source(), namespaces)? {
            if self.runtime_value(&name).is_none() {
                self.ensure_global(&name)?;
            }
            if let Some(RuntimeValue::ResultTreeFragment { document, .. }) =
                self.runtime_value(&name)
            {
                let document = (*document).clone();
                return self.result.copy_node(&document, document.root());
            }
        }
        match self.evaluate(expression, namespaces)? {
            Value::NodeSet(nodes) => {
                for node in nodes {
                    let document = (*self.document_for(node)?).clone();
                    self.result.copy_node(&document, node.node)?;
                }
                Ok(())
            }
            value => self.result.text(&value.to_string(&self.documents), false),
        }
    }

    fn instruction_element(
        &mut self,
        namespaces: &HashMap<String, String>,
        attributes: &[CompiledAttribute],
        children: &[TemplateNode],
    ) -> Result<(), XsltError> {
        let raw_name = self.avt_attribute(attributes, "name", namespaces)?;
        let namespace = self.optional_avt_attribute(attributes, "namespace", namespaces)?;
        let constructed = construct_name(
            &raw_name,
            namespace.as_deref(),
            namespaces,
            "xsl:element",
            false,
        )?;
        let set_names = self.attribute_set_names(attributes, namespaces)?;
        let set_attributes = self.collect_attribute_sets(&set_names)?;
        self.result.start_element_with_hints(
            constructed.name,
            constructed.prefix_hint.as_deref(),
            namespaces,
            set_attributes,
            false,
        )?;
        let result = self.with_child_scope(children);
        self.result.end_element()?;
        result
    }

    fn attribute_set_names(
        &self,
        attributes: &[CompiledAttribute],
        namespaces: &HashMap<String, String>,
    ) -> Result<Vec<ExpandedQName>, XsltError> {
        literal_attribute(attributes, "use-attribute-sets")
            .unwrap_or_default()
            .split([' ', '\t', '\r', '\n'])
            .filter(|token| !token.is_empty())
            .map(|token| resolve_qname(token, namespaces, "use-attribute-sets"))
            .collect()
    }

    fn collect_attribute_sets(
        &mut self,
        names: &[ExpandedQName],
    ) -> Result<Vec<SetAttribute>, XsltError> {
        let mut attributes = Vec::new();
        let mut active = Vec::new();
        for name in names {
            self.append_attribute_set(name, &mut active, &mut attributes)?;
        }
        Ok(attributes)
    }

    fn append_attribute_set(
        &mut self,
        name: &ExpandedQName,
        active: &mut Vec<ExpandedQName>,
        output: &mut Vec<SetAttribute>,
    ) -> Result<(), XsltError> {
        if active.contains(name) {
            return Err(XsltError::Runtime(format!(
                "circular xsl:attribute-set reference involving `{}`",
                name.local
            )));
        }
        let matching = self
            .stylesheet
            .attribute_sets
            .iter()
            .filter(|set| &set.name == name)
            .cloned()
            .collect::<Vec<AttributeSetDefinition>>();
        if matching.is_empty() {
            return Err(XsltError::Runtime(format!(
                "xsl:attribute-set `{}` was not found",
                name.local
            )));
        }
        active.push(name.clone());
        for set in matching {
            for dependency in &set.uses {
                self.append_attribute_set(dependency, active, output)?;
            }
            let previous_module = std::mem::replace(&mut self.module, set.module);
            // XSLT 1.0 section 7.1.4: an attribute set sees only top-level
            // variables and parameters, never the variables of the template
            // that uses it. The focus stays the template's current node.
            let previous_scopes = std::mem::take(&mut self.scopes);
            let appended = self.append_attribute_set_body(&set, output);
            self.scopes = previous_scopes;
            self.module = previous_module;
            appended?;
        }
        active.pop();
        Ok(())
    }

    fn append_attribute_set_body(
        &mut self,
        set: &AttributeSetDefinition,
        output: &mut Vec<SetAttribute>,
    ) -> Result<(), XsltError> {
        for node in &set.body {
            let TemplateNode::Instruction {
                local_name,
                namespaces,
                attributes,
                children,
            } = node
            else {
                continue;
            };
            if local_name != "attribute" {
                continue;
            }
            let raw_name = self.avt_attribute(attributes, "name", namespaces)?;
            let namespace = self.optional_avt_attribute(attributes, "namespace", namespaces)?;
            let constructed = construct_name(
                &raw_name,
                namespace.as_deref(),
                namespaces,
                "xsl:attribute",
                true,
            )?;
            let previous_scope_count = self.scopes.len();
            self.scopes.push(HashMap::new());
            let fragment = self.capture_fragment(children);
            self.scopes.truncate(previous_scope_count);
            let value = fragment?.string_value(NodeId::ROOT);
            output.push((constructed.name, constructed.prefix_hint, value));
        }
        Ok(())
    }

    fn instruction_attribute(
        &mut self,
        namespaces: &HashMap<String, String>,
        attributes: &[CompiledAttribute],
        children: &[TemplateNode],
    ) -> Result<(), XsltError> {
        let raw_name = self.avt_attribute(attributes, "name", namespaces)?;
        let namespace = self.optional_avt_attribute(attributes, "namespace", namespaces)?;
        let constructed = construct_name(
            &raw_name,
            namespace.as_deref(),
            namespaces,
            "xsl:attribute",
            true,
        )?;
        let old_scope_count = self.scopes.len();
        self.scopes.push(HashMap::new());
        let result = self.capture_fragment(children);
        self.scopes.truncate(old_scope_count);
        let text = result?.string_value(NodeId::ROOT);
        self.result.attribute_expanded(
            constructed.name,
            constructed.prefix_hint.as_deref(),
            namespaces,
            text,
        )
    }

    fn instruction_comment(&mut self, children: &[TemplateNode]) -> Result<(), XsltError> {
        let old_scope_count = self.scopes.len();
        self.scopes.push(HashMap::new());
        let result = self.capture_fragment(children);
        self.scopes.truncate(old_scope_count);
        let text = comment_text(&result?.string_value(NodeId::ROOT));
        self.result.comment(&text)
    }

    fn instruction_processing_instruction(
        &mut self,
        namespaces: &HashMap<String, String>,
        attributes: &[CompiledAttribute],
        children: &[TemplateNode],
    ) -> Result<(), XsltError> {
        let target = self.avt_attribute(attributes, "name", namespaces)?;
        let old_scope_count = self.scopes.len();
        self.scopes.push(HashMap::new());
        let result = self.capture_fragment(children);
        self.scopes.truncate(old_scope_count);
        let mut data = result?.string_value(NodeId::ROOT);
        if data.contains("?>") {
            data = data.replace("?>", "? >");
        }
        self.result.processing_instruction(&target, data.trim())
    }

    fn instruction_variable(
        &mut self,
        namespaces: &HashMap<String, String>,
        attributes: &[CompiledAttribute],
        children: &[TemplateNode],
    ) -> Result<(), XsltError> {
        let name = self.instruction_qname(attributes, namespaces, "name")?;
        let value = self.evaluate_binding(attributes, children, namespaces)?;
        self.bind_local(name, value);
        Ok(())
    }

    fn instruction_message(
        &mut self,
        attributes: &[CompiledAttribute],
        children: &[TemplateNode],
    ) -> Result<(), XsltError> {
        let old_scope_count = self.scopes.len();
        self.scopes.push(HashMap::new());
        let result = self.capture_result_tree(children);
        self.scopes.truncate(old_scope_count);
        let fragment = result?;
        // XSLT leaves the message destination implementation-defined. The
        // content is always instantiated, so expression and instruction
        // errors are still observed, and goes to the caller's handler, if
        // any, as an XML fragment, so element markup survives.
        if let Some(handler) = self.message_handler {
            let profile = OutputProfile {
                method: Some(OutputMethod::Xml),
                omit_xml_declaration: Some(true),
                ..OutputProfile::default()
            };
            let serialized = serialize_string(&fragment, &profile, self.config.max_output_bytes)?;
            handler(&serialized);
        }
        if literal_attribute(attributes, "terminate").as_deref() == Some("yes") {
            Err(XsltError::Terminated(
                fragment.document.string_value(NodeId::ROOT),
            ))
        } else {
            Ok(())
        }
    }

    fn instruction_number(
        &mut self,
        namespaces: &HashMap<String, String>,
        attributes: &[CompiledAttribute],
    ) -> Result<(), XsltError> {
        let format = self
            .optional_avt_attribute(attributes, "format", namespaces)?
            .unwrap_or_else(|| "1".to_owned());
        if let Some(letter_value) =
            self.optional_avt_attribute(attributes, "letter-value", namespaces)?
        {
            if !letter_value.is_empty()
                && !matches!(letter_value.as_str(), "alphabetic" | "traditional")
            {
                return Err(XsltError::Runtime(format!(
                    "invalid xsl:number letter-value `{letter_value}`"
                )));
            }
        }
        let _lang = self.optional_avt_attribute(attributes, "lang", namespaces)?;
        let grouping_separator = self
            .optional_avt_attribute(attributes, "grouping-separator", namespaces)?
            .map(|value| {
                let mut chars = value.chars();
                let character = chars.next().ok_or_else(|| {
                    XsltError::Runtime(
                        "xsl:number grouping-separator must contain one character".to_owned(),
                    )
                })?;
                if chars.next().is_some() {
                    return Err(XsltError::Runtime(
                        "xsl:number grouping-separator must contain one character".to_owned(),
                    ));
                }
                Ok(character)
            })
            .transpose()?;
        let grouping_size = self
            .optional_avt_attribute(attributes, "grouping-size", namespaces)?
            .map(|value| {
                value
                    .parse::<usize>()
                    .ok()
                    .filter(|size| *size > 0)
                    .ok_or_else(|| {
                        XsltError::Runtime(format!("invalid xsl:number grouping-size `{value}`"))
                    })
            })
            .transpose()?;
        let numbers = if let Some(expression) = expression_attribute(attributes, "value") {
            let value = self
                .evaluate(expression, namespaces)?
                .to_number(&self.documents);
            if needs_string_recovery(value) {
                // XSLT 1.0 section 7.7 (erratum E24): NaN, an infinity or a
                // number below 0.5 is an error the processor may recover
                // from by writing string(number) instead.
                let text = Value::Number(value).to_string(&self.documents);
                return self.result.text(&text, false);
            }
            vec![(value + 0.5).floor()]
        } else {
            for pattern in ["count", "from"]
                .into_iter()
                .filter_map(|name| pattern_attribute(attributes, name))
            {
                for source in pattern.predicate_sources() {
                    for name in variable_references(source, pattern.namespaces())? {
                        if self.runtime_value(&name).is_none() {
                            self.ensure_global(&name)?;
                        }
                    }
                }
            }
            self.numbering_sequence(attributes)?
        };
        let output = format_numbers(&numbers, &format, grouping_separator, grouping_size);
        self.result.text(&output, false)
    }

    fn numbering_sequence(&self, attributes: &[CompiledAttribute]) -> Result<Vec<f64>, XsltError> {
        let level = literal_attribute(attributes, "level").unwrap_or_else(|| "single".to_owned());
        if !matches!(level.as_str(), "single" | "multiple" | "any") {
            return Err(XsltError::Runtime(format!(
                "invalid xsl:number level `{level}`"
            )));
        }
        let count_pattern = pattern_attribute(attributes, "count");
        let from_pattern = pattern_attribute(attributes, "from");
        let node = self.focus.node;
        let document = self.document_for(node)?;
        let matches = |pattern: &Pattern, candidate: NodeId| {
            self.pattern_matches_node(pattern, NodeRef::new(node.doc, candidate), true)
        };
        let matches: &PatternMatcher<'_> = &matches;
        match level.as_str() {
            "single" => {
                // The first ancestor-or-self that matches `count`, searching
                // no higher than the nearest ancestor-or-self matching
                // `from`. That `from` node may itself be counted.
                let mut candidate = Some(node.node);
                while let Some(current) = candidate {
                    if count_matches(matches, count_pattern, document, current, node.node)? {
                        return Ok(vec![sibling_number(
                            matches,
                            document,
                            current,
                            count_pattern,
                            node.node,
                        )? as f64]);
                    }
                    if pattern_matches(matches, from_pattern, current)? {
                        return Ok(Vec::new());
                    }
                    candidate = document.parent(current);
                }
                Ok(Vec::new())
            }
            "multiple" => {
                let mut candidates = Vec::new();
                let mut current = Some(node.node);
                while let Some(candidate) = current {
                    if count_matches(matches, count_pattern, document, candidate, node.node)? {
                        candidates.push(candidate);
                    }
                    if pattern_matches(matches, from_pattern, candidate)? {
                        break;
                    }
                    current = document.parent(candidate);
                }
                candidates.reverse();
                candidates
                    .into_iter()
                    .map(|candidate| {
                        sibling_number(matches, document, candidate, count_pattern, node.node)
                            .map(|number| number as f64)
                    })
                    .collect()
            }
            "any" => {
                // The preceding and ancestor-or-self axes in document order:
                // every node up to and including this one, leaving out
                // attribute and namespace nodes other than this node itself.
                let mut nodes = Vec::new();
                for candidate in document.all_nodes() {
                    if candidate > node.node {
                        break;
                    }
                    if candidate != node.node
                        && matches!(
                            document.kind(candidate),
                            NodeKind::Attribute | NodeKind::Namespace
                        )
                    {
                        continue;
                    }
                    nodes.push(candidate);
                }
                let start = if let Some(from_pattern) = from_pattern {
                    let mut boundary = None;
                    for (index, candidate) in nodes.iter().enumerate().rev() {
                        if matches(from_pattern, *candidate)? {
                            // The `from` node itself is counted when it
                            // matches `count`.
                            boundary = Some(index);
                            break;
                        }
                    }
                    boundary.unwrap_or(0)
                } else {
                    0
                };
                let mut number = 0usize;
                for candidate in nodes.into_iter().skip(start) {
                    if count_matches(matches, count_pattern, document, candidate, node.node)? {
                        number = number.saturating_add(1);
                    }
                }
                Ok(if number == 0 {
                    Vec::new()
                } else {
                    vec![number as f64]
                })
            }
            _ => unreachable!(),
        }
    }

    fn evaluate_binding(
        &mut self,
        attributes: &[CompiledAttribute],
        children: &[TemplateNode],
        namespaces: &HashMap<String, String>,
    ) -> Result<RuntimeValue, XsltError> {
        if let Some(expression) = expression_attribute(attributes, "select") {
            return self
                .evaluate(expression, namespaces)
                .map(RuntimeValue::from_xpath);
        }
        let old_scope_count = self.scopes.len();
        self.scopes.push(HashMap::new());
        let fragment = self.capture_fragment(children);
        self.scopes.truncate(old_scope_count);
        let document = fragment?;
        let string_value = document.string_value(NodeId::ROOT);
        Ok(RuntimeValue::ResultTreeFragment {
            document,
            xpath_value: Value::String(string_value),
        })
    }

    fn with_params(
        &mut self,
        children: &[TemplateNode],
        namespaces: &HashMap<String, String>,
    ) -> Result<HashMap<ExpandedQName, RuntimeValue>, XsltError> {
        let mut params = HashMap::new();
        for child in children {
            let TemplateNode::Instruction {
                local_name,
                namespaces: child_namespaces,
                attributes,
                children,
            } = child
            else {
                continue;
            };
            if local_name != "with-param" {
                continue;
            }
            let name = self.instruction_qname(attributes, child_namespaces, "name")?;
            let value = self.evaluate_binding(attributes, children, child_namespaces)?;
            params.insert(name, value);
        }
        let _ = namespaces;
        Ok(params)
    }

    fn with_child_scope(&mut self, children: &[TemplateNode]) -> Result<(), XsltError> {
        let old_scope_count = self.scopes.len();
        self.scopes.push(HashMap::new());
        let result = self.instantiate_nodes(children);
        self.scopes.truncate(old_scope_count);
        result
    }

    fn capture_fragment(&mut self, nodes: &[TemplateNode]) -> Result<Document, XsltError> {
        Ok(self.capture_result_tree(nodes)?.document)
    }

    /// Instantiates `nodes` into a separate result tree, keeping the
    /// `disable-output-escaping` marks a serializer needs.
    fn capture_result_tree(&mut self, nodes: &[TemplateNode]) -> Result<ResultTree, XsltError> {
        let previous = std::mem::replace(&mut self.result, ResultBuilder::new(self.budget.clone()));
        let instantiated = self.instantiate_nodes(nodes);
        let fragment_builder = std::mem::replace(&mut self.result, previous);
        instantiated?;
        fragment_builder.finish()
    }

    fn attribute_value(
        &mut self,
        attribute: &CompiledAttribute,
        namespaces: &HashMap<String, String>,
    ) -> Result<String, XsltError> {
        match &attribute.value {
            CompiledAttributeValue::Literal(value) => Ok(value.clone()),
            CompiledAttributeValue::Avt(parts) => self.evaluate_avt(parts, namespaces),
            CompiledAttributeValue::Expression(expression) => Ok(self
                .evaluate(expression, namespaces)?
                .to_string(&self.documents)),
            CompiledAttributeValue::Pattern(_) => Ok(String::new()),
        }
    }

    fn avt_attribute(
        &mut self,
        attributes: &[CompiledAttribute],
        name: &str,
        namespaces: &HashMap<String, String>,
    ) -> Result<String, XsltError> {
        let attribute = attributes
            .iter()
            .find(|attribute| attribute.namespace.is_none() && attribute.local_name == name)
            .ok_or_else(|| XsltError::Runtime(format!("required attribute `{name}` is missing")))?;
        self.attribute_value(attribute, namespaces)
    }

    fn optional_avt_attribute(
        &mut self,
        attributes: &[CompiledAttribute],
        name: &str,
        namespaces: &HashMap<String, String>,
    ) -> Result<Option<String>, XsltError> {
        attributes
            .iter()
            .find(|attribute| attribute.namespace.is_none() && attribute.local_name == name)
            .map(|attribute| self.attribute_value(attribute, namespaces))
            .transpose()
    }

    fn evaluate_avt(
        &mut self,
        parts: &[CompiledAvtPart],
        namespaces: &HashMap<String, String>,
    ) -> Result<String, XsltError> {
        let mut result = String::new();
        for part in parts {
            match part {
                CompiledAvtPart::Literal(text) => result.push_str(text),
                CompiledAvtPart::Expression(expression) => {
                    result.push_str(
                        &self
                            .evaluate(expression, namespaces)?
                            .to_string(&self.documents),
                    );
                }
            }
        }
        Ok(result)
    }

    fn instruction_qname(
        &self,
        attributes: &[CompiledAttribute],
        namespaces: &HashMap<String, String>,
        attribute_name: &str,
    ) -> Result<ExpandedQName, XsltError> {
        let value = literal_attribute(attributes, attribute_name)
            .ok_or_else(|| XsltError::Runtime(format!("`{attribute_name}` is missing")))?;
        resolve_qname(&value, namespaces, attribute_name)
    }

    fn bind_local(&mut self, name: ExpandedQName, value: RuntimeValue) {
        if let Some(scope) = self.scopes.last_mut() {
            scope.insert(name, value);
        }
    }

    /// Matches `node` against `pattern`. A pattern anchored by `key()` gets
    /// the transformation's key index, built on demand over the node's own
    /// document (XSLT 1.0 section 5.2).
    ///
    /// With `with_variables`, step predicates can read the variables in
    /// scope. Only `xsl:number` `count` and `from` ask for that; template
    /// and key patterns stay variable-free (XSLT 1.0 sections 5.3 and 12.2).
    fn pattern_matches_node(
        &self,
        pattern: &Pattern,
        node: NodeRef,
        with_variables: bool,
    ) -> Result<bool, XsltError> {
        let variables = RuntimeVariables {
            scopes: &self.scopes,
            globals: &self.global_values,
        };
        let predicate_base = with_variables.then(|| {
            Context::with_documents(&self.documents, node)
                .with_variables(&variables)
                .with_limits(EvalLimits::secure_defaults())
        });
        if !pattern.has_key_anchor() {
            return match &predicate_base {
                Some(base) => pattern.matches_in_context(base, node.node, None),
                None => pattern.matches(self.document_for(node)?, node.node),
            }
            .map_err(Into::into);
        }
        let mut resolved_namespaces = Namespaces::new();
        for (prefix, uri) in pattern.namespaces() {
            if !prefix.is_empty() {
                resolved_namespaces.insert(prefix, uri);
            }
        }
        let functions = XsltFunctions::new(
            self.current_node,
            pattern.namespaces(),
            &self.stylesheet.keys,
            &self.key_cache,
            &self.stylesheet.decimal_formats,
            DocumentFunction {
                stylesheet: self.stylesheet,
                allow_external_resources: self.config.allow_external_resources,
                documents: &self.documents,
                loader: self.loader,
                module: self.module,
                error: &self.function_error,
            },
        );
        let context = Context::with_documents(&self.documents, node)
            .with_position(1, 1)
            .with_namespaces(&resolved_namespaces)
            .with_variables(&variables)
            .with_functions(&functions)
            .with_limits(EvalLimits::secure_defaults());
        let matched = match_with_key_index(
            pattern,
            &context,
            &self.stylesheet.keys,
            &self.key_cache,
            node.node,
            predicate_base.as_ref(),
        );
        match self.function_error.take() {
            Some(error) if matched.is_err() => Err(error),
            _ => matched.map_err(Into::into),
        }
    }

    fn evaluate(
        &mut self,
        expression: &CompiledExpression,
        namespaces: &HashMap<String, String>,
    ) -> Result<Value, XsltError> {
        for name in variable_references(expression.source(), namespaces)? {
            if self.runtime_value(&name).is_none() {
                self.ensure_global(&name)?;
            }
        }
        let mut resolved_namespaces = Namespaces::new();
        for (prefix, uri) in namespaces {
            if !prefix.is_empty() {
                resolved_namespaces.insert(prefix, uri);
            }
        }
        let variables = RuntimeVariables {
            scopes: &self.scopes,
            globals: &self.global_values,
        };
        let functions = XsltFunctions::new(
            self.current_node,
            namespaces,
            &self.stylesheet.keys,
            &self.key_cache,
            &self.stylesheet.decimal_formats,
            DocumentFunction {
                stylesheet: self.stylesheet,
                allow_external_resources: self.config.allow_external_resources,
                documents: &self.documents,
                loader: self.loader,
                module: self.module,
                error: &self.function_error,
            },
        );
        let focus = self.focus.clone();
        let context = Context::with_documents(&self.documents, focus.node)
            .with_position(focus.position, focus.size)
            .with_namespaces(&resolved_namespaces)
            .with_variables(&variables)
            .with_functions(&functions)
            .with_limits(EvalLimits::secure_defaults());
        let value = expression.evaluate(&context);
        match self.function_error.take() {
            Some(error) if value.is_err() => Err(error),
            _ => value,
        }
    }

    /// Applies the leading `xsl:sort` children to a selected node list.
    /// Sort attributes are AVTs and are evaluated once against the caller's
    /// focus. Each select expression is then evaluated once for every node
    /// using that node's original position and size; `sort_by` is stable.
    fn sort_nodes(
        &mut self,
        nodes: &mut Vec<NodeRef>,
        children: &[TemplateNode],
    ) -> Result<(), XsltError> {
        let sort_nodes = children
            .iter()
            .filter_map(|child| match child {
                TemplateNode::Instruction {
                    local_name,
                    namespaces,
                    attributes,
                    ..
                } if local_name == "sort" => Some((namespaces.clone(), attributes.clone())),
                _ => None,
            })
            .collect::<Vec<_>>();
        if sort_nodes.is_empty() {
            return Ok(());
        }

        let mut settings = Vec::with_capacity(sort_nodes.len());
        let mut expressions = Vec::with_capacity(sort_nodes.len());
        for (namespaces, attributes) in &sort_nodes {
            let data_type =
                match self.optional_avt_attribute(attributes, "data-type", namespaces)? {
                    Some(value) if value == "number" => SortDataType::Number,
                    _ => SortDataType::Text,
                };
            let order = match self
                .optional_avt_attribute(attributes, "order", namespaces)?
                .as_deref()
            {
                None | Some("ascending") => SortOrder::Ascending,
                Some("descending") => SortOrder::Descending,
                Some(value) => {
                    return Err(XsltError::Runtime(format!(
                        "invalid xsl:sort order `{value}`"
                    )))
                }
            };
            let case_order = match self
                .optional_avt_attribute(attributes, "case-order", namespaces)?
                .as_deref()
            {
                None => None,
                Some("upper-first") => Some(CaseOrder::UpperFirst),
                Some("lower-first") => Some(CaseOrder::LowerFirst),
                Some(value) => {
                    return Err(XsltError::Runtime(format!(
                        "invalid xsl:sort case-order `{value}`"
                    )))
                }
            };
            // `lang` is deliberately evaluated here too: it can contain an
            // AVT and therefore has runtime errors even when collation falls
            // back to the processor's default Unicode comparison.
            let _lang = self.optional_avt_attribute(attributes, "lang", namespaces)?;
            settings.push(SortSettings {
                data_type,
                order,
                case_order,
            });
            expressions.push(expression_attribute(attributes, "select").cloned());
        }
        if nodes.len() < 2 {
            if let Some(node) = nodes.first().copied() {
                let old_focus = self.focus.clone();
                let old_current = self.current_node;
                let key_result = (|| {
                    for ((namespace, _), expression) in sort_nodes.iter().zip(&expressions) {
                        self.focus.node = node;
                        self.focus.position = 1;
                        self.focus.size = 1;
                        self.current_node = node;
                        if let Some(expression) = expression {
                            let _ = self.evaluate(expression, namespace)?;
                        }
                    }
                    Ok::<_, XsltError>(())
                })();
                self.focus = old_focus;
                self.current_node = old_current;
                key_result?;
            }
            return Ok(());
        }

        let original_focus = self.focus.clone();
        let original_current = self.current_node;
        let size = nodes.len();
        let rows = (|| {
            let mut rows = Vec::with_capacity(size);
            for (index, node) in nodes.iter().copied().enumerate() {
                self.focus.node = node;
                self.focus.position = index + 1;
                self.focus.size = size;
                self.current_node = node;
                let mut values = Vec::with_capacity(expressions.len());
                for (key_index, ((namespace, _), expression)) in
                    sort_nodes.iter().zip(&expressions).enumerate()
                {
                    let value = match expression {
                        Some(expression) => self.evaluate(expression, namespace)?,
                        None => Value::NodeSet(vec![node]),
                    };
                    values.push(match settings[key_index].data_type {
                        SortDataType::Text => SortValue::Text(value.to_string(&self.documents)),
                        SortDataType::Number => SortValue::Number(value.to_number(&self.documents)),
                    });
                }
                rows.push((node, values));
            }
            Ok::<_, XsltError>(rows)
        })();
        self.focus = original_focus;
        self.current_node = original_current;
        let mut rows = rows?;
        rows.sort_by(|left, right| compare_keys(&left.1, &right.1, &settings));
        nodes.clear();
        nodes.extend(rows.into_iter().map(|(node, _)| node));
        Ok(())
    }

    fn ensure_global(&mut self, name: &ExpandedQName) -> Result<(), XsltError> {
        // Check the globals alone: a local variable with the same name must
        // not stop the global from being evaluated.
        if self.global_values.contains_key(name) {
            return Ok(());
        }
        if !self.resolving_globals.insert(name.clone()) {
            return Err(XsltError::Runtime(format!(
                "circular global variable dependency for `{}`",
                name.local
            )));
        }
        let definition = self
            .stylesheet
            .global_variables
            .iter()
            .find(|binding| binding.name == *name)
            .cloned()
            .ok_or_else(|| {
                XsltError::XPath(XPathError::UndefinedVariable {
                    name: name.local.clone(),
                })
            });
        let result = match definition {
            Ok(definition) => self.evaluate_global(&definition),
            Err(error) => Err(error),
        };
        self.resolving_globals.remove(name);
        let value = result?;
        self.global_values.insert(name.clone(), value);
        Ok(())
    }

    fn evaluate_global(&mut self, binding: &GlobalBinding) -> Result<RuntimeValue, XsltError> {
        let attributes = binding
            .select
            .as_ref()
            .map(|expression| CompiledAttribute {
                namespace: None,
                local_name: "select".to_owned(),
                value: CompiledAttributeValue::Expression(expression.clone()),
            })
            .into_iter()
            .collect::<Vec<_>>();
        // XSLT 1.0 section 11.4: a top-level binding is evaluated with the
        // source document's root as the current node, position and size 1,
        // and no local variables in scope, whichever template first needed
        // its value. Everything is restored before returning, even on error.
        let root = NodeRef::primary(NodeId::ROOT);
        let previous_module = std::mem::replace(&mut self.module, binding.module);
        let previous_scopes = std::mem::take(&mut self.scopes);
        let previous_current = std::mem::replace(&mut self.current_node, root);
        let previous_node = std::mem::replace(&mut self.focus.node, root);
        let previous_position = std::mem::replace(&mut self.focus.position, 1);
        let previous_size = std::mem::replace(&mut self.focus.size, 1);
        let value = self.evaluate_binding(&attributes, &binding.body, &binding.namespaces);
        self.focus.size = previous_size;
        self.focus.position = previous_position;
        self.focus.node = previous_node;
        self.current_node = previous_current;
        self.scopes = previous_scopes;
        self.module = previous_module;
        value
    }

    fn runtime_value(&self, name: &ExpandedQName) -> Option<&RuntimeValue> {
        self.scopes
            .iter()
            .rev()
            .find_map(|scope| scope.get(name))
            .or_else(|| self.global_values.get(name))
    }
}

fn pattern_attribute<'a>(attributes: &'a [CompiledAttribute], name: &str) -> Option<&'a Pattern> {
    attributes.iter().find_map(|attribute| {
        if attribute.namespace.is_some() || attribute.local_name != name {
            return None;
        }
        match &attribute.value {
            CompiledAttributeValue::Pattern(pattern) => Some(pattern),
            _ => None,
        }
    })
}

/// Matches a pattern against a node of the document being numbered, with the
/// runtime's key index available to `key()`-anchored patterns.
type PatternMatcher<'a> = dyn Fn(&Pattern, NodeId) -> Result<bool, XsltError> + 'a;

fn pattern_matches(
    matches: &PatternMatcher<'_>,
    pattern: Option<&Pattern>,
    node: NodeId,
) -> Result<bool, XsltError> {
    pattern.map_or(Ok(false), |pattern| matches(pattern, node))
}

fn count_matches(
    matches: &PatternMatcher<'_>,
    pattern: Option<&Pattern>,
    document: &Document,
    candidate: NodeId,
    context_node: NodeId,
) -> Result<bool, XsltError> {
    if let Some(pattern) = pattern {
        return matches(pattern, candidate);
    }
    let focus_kind = document.kind(context_node);
    let candidate_kind = document.kind(candidate);
    if focus_kind != candidate_kind {
        return Ok(false);
    }
    match focus_kind {
        NodeKind::Element | NodeKind::Attribute | NodeKind::ProcessingInstruction => Ok(document
            .namespace_uri(context_node)
            == document.namespace_uri(candidate)
            && document.local_name(context_node) == document.local_name(candidate)),
        _ => Ok(true),
    }
}

fn sibling_number(
    matches: &PatternMatcher<'_>,
    document: &Document,
    candidate: NodeId,
    pattern: Option<&Pattern>,
    context_node: NodeId,
) -> Result<usize, XsltError> {
    let Some(parent) = document.parent(candidate) else {
        return Ok(1);
    };
    let siblings = match document.kind(candidate) {
        NodeKind::Attribute => document.attributes(parent).collect::<Vec<_>>(),
        NodeKind::Namespace => document.namespaces(parent).collect::<Vec<_>>(),
        _ => document.children(parent).collect::<Vec<_>>(),
    };
    let mut count = 0usize;
    for sibling in siblings {
        if sibling == candidate {
            return Ok(count.saturating_add(1));
        }
        if count_matches(matches, pattern, document, sibling, context_node)? {
            count = count.saturating_add(1);
        }
    }
    Ok(1)
}

struct RuntimeVariables<'a> {
    scopes: &'a [HashMap<ExpandedQName, RuntimeValue>],
    globals: &'a HashMap<ExpandedQName, RuntimeValue>,
}

impl VariableResolver for RuntimeVariables<'_> {
    fn variable(&self, name: ExpandedName<'_>) -> Option<&Value> {
        self.scopes
            .iter()
            .rev()
            .find_map(|scope| {
                scope
                    .iter()
                    .find(|(key, _)| {
                        key.namespace.as_deref() == name.namespace && key.local == name.local
                    })
                    .map(|(_, value)| value.xpath_value())
            })
            .or_else(|| {
                self.globals
                    .iter()
                    .find(|(key, _)| {
                        key.namespace.as_deref() == name.namespace && key.local == name.local
                    })
                    .map(|(_, value)| value.xpath_value())
            })
    }
}

/// A built key index: each `use` value mapped to its nodes in document order.
type KeyIndex = Rc<HashMap<String, Vec<NodeId>>>;

#[derive(Debug, Default)]
struct KeyIndexCache {
    indexes: HashMap<(DocId, ExpandedQName), KeyIndex>,
    building: HashSet<(DocId, ExpandedQName)>,
}

impl KeyIndexCache {
    /// Returns the index for key `name` over the document of the context
    /// node, building it on first use. `key()` in XPath and `key()` in match
    /// patterns share this cache and its guard against recursive keys.
    fn index(
        cache: &RefCell<Self>,
        context: &Context<'_>,
        definitions: &[KeyDefinition],
        name: &ExpandedQName,
    ) -> Result<KeyIndex, XPathError> {
        let key = (context.node().doc, name.clone());
        if let Some(index) = cache.borrow().indexes.get(&key) {
            return Ok(Rc::clone(index));
        }
        if !cache.borrow_mut().building.insert(key.clone()) {
            return Err(XPathError::UnknownFunction {
                name: "recursive xsl:key definition".to_owned(),
            });
        }
        let built = build_key_index(cache, context, definitions, name);
        let mut cache = cache.borrow_mut();
        cache.building.remove(&key);
        let index = Rc::new(built?);
        cache.indexes.insert(key, Rc::clone(&index));
        Ok(index)
    }
}

fn build_key_index(
    cache: &RefCell<KeyIndexCache>,
    context: &Context<'_>,
    definitions: &[KeyDefinition],
    name: &ExpandedQName,
) -> Result<HashMap<String, Vec<NodeId>>, XPathError> {
    let document = context.document();
    let mut index: HashMap<String, Vec<NodeId>> = HashMap::new();
    let mut indexed_nodes = 0usize;
    let mut indexed_pairs = 0usize;
    for node in document.all_nodes() {
        let mut values_for_node = HashSet::new();
        for definition in definitions.iter().filter(|entry| &entry.name == name) {
            context.charge(1)?;
            let mut namespaces = Namespaces::new();
            for (prefix, uri) in &definition.namespaces {
                if !prefix.is_empty() {
                    namespaces.insert(prefix, uri);
                }
            }
            let node_context = context
                .with_node(NodeRef::new(context.node().doc, node))
                .with_position(1, 1)
                .with_namespaces(&namespaces);
            if !match_with_key_index(
                &definition.pattern,
                &node_context,
                definitions,
                cache,
                node,
                None,
            )
            .map_err(|error| match error {
                error @ XPathError::UnknownFunction { .. } => error,
                _ => XPathError::UnknownFunction {
                    name: "key() match pattern".to_owned(),
                },
            })? {
                continue;
            }
            let value = definition
                .use_expression
                .evaluate(&node_context)
                .map_err(|_| XPathError::UnknownFunction {
                    name: "xsl:key use expression".to_owned(),
                })?;
            let values = match value {
                Value::NodeSet(nodes) => nodes
                    .into_iter()
                    .map(|node| Value::NodeSet(vec![node]).to_string(context.documents()))
                    .collect::<Vec<_>>(),
                value => vec![value.to_string(context.documents())],
            };
            values_for_node.extend(values);
        }
        if !values_for_node.is_empty() {
            indexed_nodes = indexed_nodes.saturating_add(1);
            indexed_pairs = indexed_pairs.saturating_add(values_for_node.len());
            if indexed_nodes > context.limits().max_node_set_size
                || indexed_pairs > context.limits().max_node_set_size
            {
                return Err(XPathError::EvalLimitExceeded {
                    what: "key index nodes",
                    max: context.limits().max_node_set_size as u64,
                });
            }
            for value in values_for_node {
                index.entry(value).or_default().push(node);
            }
        }
    }
    Ok(index)
}

/// Resolves `key()` anchors in a match pattern against the shared key index
/// of the context node's document (XSLT 1.0 section 5.2).
struct ContextKeyResolver<'c, 'a> {
    context: &'c Context<'a>,
    definitions: &'c [KeyDefinition],
    cache: &'c RefCell<KeyIndexCache>,
    namespaces: &'c HashMap<String, String>,
    /// The first error met while building an index. The resolver trait
    /// returns `bool`, so the caller checks this after matching.
    error: RefCell<Option<XPathError>>,
}

impl KeyPatternResolver for ContextKeyResolver<'_, '_> {
    fn contains(&self, name: &str, value: &str, node: NodeId) -> bool {
        if self.error.borrow().is_some() {
            return false;
        }
        let Ok(name) = parse_lexical_qname(name, self.namespaces) else {
            return false;
        };
        if !self
            .definitions
            .iter()
            .any(|definition| definition.name == name)
        {
            return false;
        }
        match KeyIndexCache::index(self.cache, self.context, self.definitions, &name) {
            Ok(index) => index.get(value).is_some_and(|nodes| nodes.contains(&node)),
            Err(error) => {
                *self.error.borrow_mut() = Some(error);
                false
            }
        }
    }
}

/// Matches `node` (in the context node's document) against `pattern`, giving
/// `key()`-anchored branches the shared key index. Patterns without `key()`
/// skip the resolver entirely. With `predicates`, step predicates are
/// evaluated in a copy of that context, so they can read its variables.
fn match_with_key_index(
    pattern: &Pattern,
    context: &Context<'_>,
    definitions: &[KeyDefinition],
    cache: &RefCell<KeyIndexCache>,
    node: NodeId,
    predicates: Option<&Context<'_>>,
) -> Result<bool, XPathError> {
    let document = context.document();
    if !pattern.has_key_anchor() {
        return match predicates {
            Some(base) => pattern.matches_in_context(base, node, None),
            None => pattern.matches(document, node),
        };
    }
    let resolver = ContextKeyResolver {
        context,
        definitions,
        cache,
        namespaces: pattern.namespaces(),
        error: RefCell::new(None),
    };
    let matched = match predicates {
        Some(base) => pattern.matches_in_context(base, node, Some(&resolver))?,
        None => pattern.matches_with_keys(document, node, Some(&resolver))?,
    };
    if let Some(error) = resolver.error.into_inner() {
        return Err(error);
    }
    Ok(matched)
}

struct KeyFunction<'a> {
    namespaces: &'a HashMap<String, String>,
    definitions: &'a [KeyDefinition],
    cache: &'a RefCell<KeyIndexCache>,
}

impl XPathFunction for KeyFunction<'_> {
    fn arity(&self) -> Arity {
        Arity::exactly(2)
    }

    fn call(&self, context: &Context<'_>, args: Vec<Value>) -> Result<Value, XPathError> {
        let raw_name = args[0].to_string(context.documents());
        let Ok(name) = parse_lexical_qname(&raw_name, self.namespaces) else {
            return Ok(Value::NodeSet(Vec::new()));
        };
        if !self
            .definitions
            .iter()
            .any(|definition| definition.name == name)
        {
            return Ok(Value::NodeSet(Vec::new()));
        }
        let index = KeyIndexCache::index(self.cache, context, self.definitions, &name)?;

        let search_values = match &args[1] {
            Value::NodeSet(nodes) => nodes
                .iter()
                .map(|&node| Value::NodeSet(vec![node]).to_string(context.documents()))
                .collect::<Vec<_>>(),
            value => vec![value.to_string(context.documents())],
        };
        let mut results = HashSet::new();
        for value in search_values {
            if let Some(nodes) = index.get(&value) {
                results.extend(
                    nodes
                        .iter()
                        .copied()
                        .map(|node| NodeRef::new(context.node().doc, node)),
                );
                if results.len() > context.limits().max_node_set_size {
                    return Err(XPathError::EvalLimitExceeded {
                        what: "key() result nodes",
                        max: context.limits().max_node_set_size as u64,
                    });
                }
            }
        }
        Ok(Value::node_set(results.into_iter().collect()))
    }
}

struct FormatNumberFunction<'a> {
    namespaces: &'a HashMap<String, String>,
    decimal_formats: &'a [DecimalFormat],
}

impl XPathFunction for FormatNumberFunction<'_> {
    fn arity(&self) -> Arity {
        Arity::between(2, 3)
    }

    fn call(&self, context: &Context<'_>, args: Vec<Value>) -> Result<Value, XPathError> {
        let number = args[0].to_number(context.documents());
        let pattern = args[1].to_string(context.documents());
        let name = if let Some(value) = args.get(2) {
            let value = value.to_string(context.documents());
            Some(parse_lexical_qname(&value, self.namespaces).map_err(|_| {
                XPathError::UnknownFunction {
                    name: "format-number decimal format QName".to_owned(),
                }
            })?)
        } else {
            None
        };
        let format = match name {
            Some(name) => self
                .decimal_formats
                .iter()
                .find(|format| format.name.as_ref() == Some(&name)),
            None => self
                .decimal_formats
                .iter()
                .find(|format| format.name.is_none()),
        }
        .ok_or_else(|| XPathError::UnknownFunction {
            name: "format-number decimal format".to_owned(),
        })?;
        format_decimal_number(number, &pattern, format)
            .map(Value::String)
            .map_err(|_| XPathError::UnknownFunction {
                name: "format-number pattern".to_owned(),
            })
    }
}

#[derive(Debug, Clone, Copy)]
enum RuntimeFunctionKind {
    Current,
    SystemProperty,
    FunctionAvailable,
    ElementAvailable,
}

struct RuntimeFunction<'a> {
    kind: RuntimeFunctionKind,
    current_node: NodeRef,
    namespaces: &'a HashMap<String, String>,
}

impl XPathFunction for RuntimeFunction<'_> {
    fn arity(&self) -> Arity {
        match self.kind {
            RuntimeFunctionKind::Current => Arity::exactly(0),
            RuntimeFunctionKind::SystemProperty
            | RuntimeFunctionKind::FunctionAvailable
            | RuntimeFunctionKind::ElementAvailable => Arity::exactly(1),
        }
    }

    fn call(&self, context: &Context<'_>, args: Vec<Value>) -> Result<Value, XPathError> {
        match self.kind {
            RuntimeFunctionKind::Current => Ok(Value::NodeSet(vec![self.current_node])),
            RuntimeFunctionKind::SystemProperty => {
                let value = args[0].to_string(context.documents());
                let property = parse_lexical_qname(&value, self.namespaces);
                let value = match property {
                    Ok(name) if name.namespace.as_deref() == Some(XSLT_NAMESPACE_URI) => {
                        match name.local.as_str() {
                            "version" => "1".to_owned(),
                            "vendor" => "JITS-XSLT-Solution".to_owned(),
                            "vendor-url" => {
                                "https://github.com/Justinwold88/JITS-XSLT-Solution".to_owned()
                            }
                            _ => String::new(),
                        }
                    }
                    _ => String::new(),
                };
                Ok(Value::String(value))
            }
            RuntimeFunctionKind::FunctionAvailable => {
                let value = args[0].to_string(context.documents());
                let available = parse_lexical_qname(&value, self.namespaces).is_ok_and(|name| {
                    let expanded = ExpandedName {
                        namespace: name.namespace.as_deref(),
                        local: &name.local,
                    };
                    CoreFunctions::find(expanded).is_some()
                        || (name.namespace.is_none()
                            && matches!(
                                name.local.as_str(),
                                "current"
                                    | "system-property"
                                    | "function-available"
                                    | "element-available"
                                    | "key"
                                    | "format-number"
                                    | "document"
                                    | "generate-id"
                                    | "unparsed-entity-uri"
                            ))
                });
                Ok(Value::Boolean(available))
            }
            RuntimeFunctionKind::ElementAvailable => {
                let value = args[0].to_string(context.documents());
                let available = parse_lexical_qname(&value, self.namespaces).is_ok_and(|name| {
                    name.namespace.as_deref() == Some(XSLT_NAMESPACE_URI)
                        && is_available_instruction(&name.local)
                });
                Ok(Value::Boolean(available))
            }
        }
    }
}

/// XSLT 1.0 `document(object, node-set?)` (§12.1).
struct DocumentFunction<'a> {
    stylesheet: &'a Stylesheet,
    allow_external_resources: bool,
    documents: &'a TransformDocuments,
    loader: &'a dyn ResourceLoader,
    /// The module whose expression is running: string arguments resolve
    /// against its base URI, and `document('')` is its tree.
    module: usize,
    error: &'a RefCell<Option<XsltError>>,
}

/// The node whose base URI a `document()` URI reference is resolved against.
#[derive(Debug, Clone, Copy)]
enum UriBase {
    /// A node of this document (the source, or one `document()` loaded).
    Document(DocId),
    /// A node of this stylesheet module.
    Module(usize),
}

impl XPathFunction for DocumentFunction<'_> {
    fn arity(&self) -> Arity {
        Arity::between(1, 2)
    }

    fn call(&self, context: &Context<'_>, args: Vec<Value>) -> Result<Value, XPathError> {
        let explicit_base = match args.get(1) {
            None => None,
            // The base URI of the second argument's first node in document
            // order. An empty second argument leaves no base URI, which XSLT
            // 1.0 lets a processor recover from with an empty node-set.
            Some(Value::NodeSet(nodes)) => match nodes.iter().min() {
                Some(node) => Some(UriBase::Document(node.doc)),
                None => return Ok(Value::NodeSet(Vec::new())),
            },
            Some(other) => {
                return Err(XPathError::TypeError {
                    context: "the second argument of document()".to_owned(),
                    expected: "a node-set",
                    found: other.type_name(),
                })
            }
        };
        let references = match &args[0] {
            // Every node's string-value is a URI reference, resolved against
            // that node's own base URI unless a second argument gives one.
            Value::NodeSet(nodes) => nodes
                .iter()
                .map(|&node| {
                    let href = Value::NodeSet(vec![node]).to_string(context.documents());
                    (href, explicit_base.unwrap_or(UriBase::Document(node.doc)))
                })
                .collect::<Vec<_>>(),
            other => vec![(
                other.to_string(context.documents()),
                explicit_base.unwrap_or(UriBase::Module(self.module)),
            )],
        };
        let mut nodes = Vec::with_capacity(references.len());
        for (href, base) in references {
            context.charge_text(href.len())?;
            match self.load(&href, base) {
                Ok(Some(node)) => nodes.push(node),
                Ok(None) => {}
                Err(error) => {
                    // `XPathError` cannot hold an `XsltError`, so park it for
                    // `TransformContext::evaluate` and unwind with a stand-in
                    // that is only seen if nothing collects the real error.
                    let message = error.to_string();
                    *self.error.borrow_mut() = Some(error);
                    return Err(XPathError::UnknownFunction {
                        name: format!("document (failed: {message})"),
                    });
                }
            }
        }
        Ok(Value::node_set(nodes))
    }
}

impl DocumentFunction<'_> {
    /// Returns the node one URI reference names: a document's root, or the
    /// element a `#fragment` names. `None` when the fragment names nothing.
    fn load(&self, href: &str, base: UriBase) -> Result<Option<NodeRef>, XsltError> {
        let (reference, fragment) = match href.split_once('#') {
            Some((reference, fragment)) => (reference, Some(fragment)),
            None => (href, None),
        };
        let doc = if reference.is_empty() {
            // A same-document reference: `document('')` is the stylesheet
            // module itself, `document(@href)` with an empty attribute is
            // that attribute's own document. Nothing is loaded.
            match base {
                UriBase::Document(doc) => doc,
                UriBase::Module(module) => self.module_document(module)?,
            }
        } else {
            self.external_document(href, reference, base)?
        };
        let Some(fragment) = fragment else {
            return Ok(Some(NodeRef::new(doc, NodeId::ROOT)));
        };
        // A bare-name fragment selects the element with that ID, as XPointer
        // shorthand pointers do. Any other fragment syntax is not supported;
        // XSLT 1.0 lets the processor recover with an empty node-set.
        let document = self
            .documents
            .document(doc)
            .ok_or_else(|| XsltError::Runtime(format!("document {doc:?} is not in the store")))?;
        Ok(document
            .element_by_id(fragment)
            .map(|element| NodeRef::new(doc, element)))
    }

    /// The tree of stylesheet module `module`, added to the store the first
    /// time `document('')` asks for it. It is a source document from then
    /// on, so `xsl:strip-space` applies to it (§12.1).
    fn module_document(&self, module: usize) -> Result<DocId, XsltError> {
        let module_entry = self.stylesheet.modules.get(module).ok_or_else(|| {
            XsltError::Runtime(format!("stylesheet module {module} does not exist"))
        })?;
        let key = match &module_entry.base_uri {
            Some(uri) => DocumentKey::Uri(uri.clone()),
            None => DocumentKey::Module(module),
        };
        if let Some(doc) = self.documents.find(&key) {
            return Ok(doc);
        }
        let document = if self
            .stylesheet
            .space_rules
            .iter()
            .any(|rule| !rule.preserve)
        {
            Arc::new(strip_source_whitespace(
                &module_entry.document,
                &self.stylesheet.space_rules,
            )?)
        } else {
            Arc::clone(&module_entry.document)
        };
        self.documents
            .add(key, document, module_entry.base_uri.clone())
    }

    /// Loads (or finds in the cache) the document a non-empty URI reference
    /// names. `href` is the reference as written, for error messages.
    fn external_document(
        &self,
        href: &str,
        reference: &str,
        base: UriBase,
    ) -> Result<DocId, XsltError> {
        if !self.allow_external_resources {
            return Err(XsltError::ExternalResourceDisabled(href.to_owned()));
        }
        let base_uri = match base {
            UriBase::Document(doc) => self.documents.base_uri(doc),
            UriBase::Module(module) => self
                .stylesheet
                .modules
                .get(module)
                .and_then(|module| module.base_uri.as_deref()),
        };
        let uri = self.loader.resolve(base_uri, reference)?;
        // The reference had no fragment; drop any a host resolver added.
        let uri = match uri.split_once('#') {
            Some((without_fragment, _)) => without_fragment.to_owned(),
            None => uri,
        };
        let key = DocumentKey::Uri(uri.clone());
        if let Some(doc) = self.documents.find(&key) {
            return Ok(doc);
        }
        let text = self.loader.load(&uri)?;
        let mut document = parse_xml_text(&text)?;
        if self
            .stylesheet
            .space_rules
            .iter()
            .any(|rule| !rule.preserve)
        {
            document = strip_source_whitespace(&document, &self.stylesheet.space_rules)?;
        }
        self.documents.add(key, Arc::new(document), Some(uri))
    }
}

/// XSLT 1.0 `generate-id(node-set?)` (§12.4).
struct GenerateIdFunction;

impl XPathFunction for GenerateIdFunction {
    fn arity(&self) -> Arity {
        Arity::between(0, 1)
    }

    fn call(&self, context: &Context<'_>, args: Vec<Value>) -> Result<Value, XPathError> {
        let node = match args.first() {
            None => context.node(),
            Some(Value::NodeSet(nodes)) => match nodes.iter().min() {
                Some(&node) => node,
                None => return Ok(Value::String(String::new())),
            },
            Some(other) => {
                return Err(XPathError::TypeError {
                    context: "the argument of generate-id()".to_owned(),
                    expected: "a node-set",
                    found: other.type_name(),
                })
            }
        };
        let id = generated_id(node);
        context.charge_text(id.len())?;
        Ok(Value::String(id))
    }
}

/// The `generate-id()` value of `node`: an ASCII NCName built from its
/// document and node numbers, so it is the same for the same node for the
/// whole transformation and different for every other node, whatever its
/// kind or document.
fn generated_id(node: NodeRef) -> String {
    format!("id-d{}-n{}", node.doc.0, node.node.0)
}

/// XSLT 1.0 `unparsed-entity-uri(string)` (§12.4).
struct UnparsedEntityUriFunction<'a> {
    documents: &'a TransformDocuments,
}

impl XPathFunction for UnparsedEntityUriFunction<'_> {
    fn arity(&self) -> Arity {
        Arity::exactly(1)
    }

    fn call(&self, context: &Context<'_>, args: Vec<Value>) -> Result<Value, XPathError> {
        let name = args[0].to_string(context.documents());
        let doc = context.node().doc;
        let Some(system_id) = context.document().unparsed_entity_uri(&name) else {
            return Ok(Value::String(String::new()));
        };
        // A relative system identifier is relative to the document that
        // declared it. Without a base URI, or if it does not resolve, it
        // stays as written.
        let uri = match self.documents.base_uri(doc) {
            Some(base) => {
                resolve_relative_uri(Some(base), system_id).unwrap_or_else(|_| system_id.to_owned())
            }
            None => system_id.to_owned(),
        };
        context.charge_text(uri.len())?;
        Ok(Value::String(uri))
    }
}

struct XsltFunctions<'a> {
    current: RuntimeFunction<'a>,
    system_property: RuntimeFunction<'a>,
    function_available: RuntimeFunction<'a>,
    element_available: RuntimeFunction<'a>,
    key: KeyFunction<'a>,
    format_number: FormatNumberFunction<'a>,
    document: DocumentFunction<'a>,
    generate_id: GenerateIdFunction,
    unparsed_entity_uri: UnparsedEntityUriFunction<'a>,
}

impl<'a> XsltFunctions<'a> {
    fn new(
        current_node: NodeRef,
        namespaces: &'a HashMap<String, String>,
        keys: &'a [KeyDefinition],
        key_cache: &'a RefCell<KeyIndexCache>,
        decimal_formats: &'a [DecimalFormat],
        document: DocumentFunction<'a>,
    ) -> Self {
        let function = |kind| RuntimeFunction {
            kind,
            current_node,
            namespaces,
        };
        Self {
            current: function(RuntimeFunctionKind::Current),
            system_property: function(RuntimeFunctionKind::SystemProperty),
            function_available: function(RuntimeFunctionKind::FunctionAvailable),
            element_available: function(RuntimeFunctionKind::ElementAvailable),
            key: KeyFunction {
                namespaces,
                definitions: keys,
                cache: key_cache,
            },
            format_number: FormatNumberFunction {
                namespaces,
                decimal_formats,
            },
            unparsed_entity_uri: UnparsedEntityUriFunction {
                documents: document.documents,
            },
            document,
            generate_id: GenerateIdFunction,
        }
    }
}

impl FunctionResolver for XsltFunctions<'_> {
    fn function(&self, name: ExpandedName<'_>) -> Option<&dyn XPathFunction> {
        if name.namespace.is_some() {
            return CoreFunctions::find(name);
        }
        match name.local {
            "current" => Some(&self.current),
            "system-property" => Some(&self.system_property),
            "function-available" => Some(&self.function_available),
            "element-available" => Some(&self.element_available),
            "key" => Some(&self.key),
            "format-number" => Some(&self.format_number),
            "document" => Some(&self.document),
            "generate-id" => Some(&self.generate_id),
            "unparsed-entity-uri" => Some(&self.unparsed_entity_uri),
            _ => CoreFunctions::find(name),
        }
    }
}

fn is_available_instruction(name: &str) -> bool {
    matches!(
        name,
        "apply-templates"
            | "apply-imports"
            | "attribute"
            | "call-template"
            | "choose"
            | "comment"
            | "copy"
            | "copy-of"
            | "element"
            | "fallback"
            | "for-each"
            | "if"
            | "message"
            | "number"
            | "otherwise"
            | "param"
            | "processing-instruction"
            | "sort"
            | "text"
            | "value-of"
            | "variable"
            | "when"
            | "with-param"
    )
}

fn expression_attribute<'a>(
    attributes: &'a [CompiledAttribute],
    name: &str,
) -> Option<&'a CompiledExpression> {
    attributes.iter().find_map(|attribute| {
        if attribute.namespace.is_some() || attribute.local_name != name {
            return None;
        }
        match &attribute.value {
            CompiledAttributeValue::Expression(expression) => Some(expression),
            _ => None,
        }
    })
}

fn literal_attribute(attributes: &[CompiledAttribute], name: &str) -> Option<String> {
    attributes.iter().find_map(|attribute| {
        if attribute.namespace.is_some() || attribute.local_name != name {
            return None;
        }
        match &attribute.value {
            CompiledAttributeValue::Literal(value) => Some(value.clone()),
            CompiledAttributeValue::Avt(parts) => match parts.as_slice() {
                [CompiledAvtPart::Literal(value)] => Some(value.clone()),
                _ => None,
            },
            _ => None,
        }
    })
}

fn resolve_qname(
    value: &str,
    namespaces: &HashMap<String, String>,
    description: &str,
) -> Result<ExpandedQName, XsltError> {
    let mut parts = value.split(':');
    let first = parts.next().unwrap_or_default();
    let second = parts.next();
    let valid_name = |name: &str| {
        let mut chars = name.chars();
        matches!(chars.next(), Some(ch) if ch == '_' || ch.is_alphabetic())
            && chars.all(|ch| ch == '_' || ch == '-' || ch == '.' || ch.is_alphanumeric())
    };
    if !valid_name(first) || second.is_some_and(|part| !valid_name(part)) || parts.next().is_some()
    {
        return Err(XsltError::Runtime(format!(
            "invalid QName `{value}` for {description}"
        )));
    }
    match second {
        None => Ok(ExpandedQName::local(first)),
        Some(local) if first == "xml" => {
            Ok(ExpandedQName::with_namespace(XML_NAMESPACE_URI, local))
        }
        Some(local) => namespaces
            .get(first)
            .map(|uri| ExpandedQName::with_namespace(uri.clone(), local))
            .ok_or_else(|| {
                XsltError::Runtime(format!(
                    "unbound namespace prefix `{first}` in QName `{value}`"
                ))
            }),
    }
}

/// A computed `xsl:element` / `xsl:attribute` name: the expanded name plus
/// the prefix written in the `name` attribute, which the result builder tries
/// first when it picks a prefix for the output. `Some("")` records that the
/// name was written without a prefix; `None` means no hint applies (the name
/// is in no namespace).
#[derive(Debug, Clone, PartialEq, Eq)]
struct ConstructedName {
    name: ExpandedQName,
    prefix_hint: Option<String>,
}

/// Splits a lexical QName into an optional prefix and a local part, checking
/// that each part is an NCName. No namespace lookup happens here.
fn split_lexical_qname<'a>(
    value: &'a str,
    description: &str,
) -> Result<(Option<&'a str>, &'a str), XsltError> {
    let mut parts = value.split(':');
    let first = parts.next().unwrap_or_default();
    let second = parts.next();
    let valid_name = |name: &str| {
        let mut chars = name.chars();
        matches!(chars.next(), Some(ch) if ch == '_' || ch.is_alphabetic())
            && chars.all(|ch| ch == '_' || ch == '-' || ch == '.' || ch.is_alphanumeric())
    };
    if !valid_name(first) || second.is_some_and(|part| !valid_name(part)) || parts.next().is_some()
    {
        return Err(XsltError::Runtime(format!(
            "invalid QName `{value}` for {description}"
        )));
    }
    Ok(match second {
        Some(local) => (Some(first), local),
        None => (None, first),
    })
}

/// Computes the name of an `xsl:element` or `xsl:attribute` (XSLT 1.0
/// sections 7.1.2 and 7.1.3).
///
/// With a `namespace` attribute, the prefix of `name` need not be bound, so
/// the QName is only checked lexically. Without one, a prefix must be bound in
/// the instruction's scope; an unprefixed element name takes the default
/// namespace, and an unprefixed attribute name never does.
fn construct_name(
    value: &str,
    namespace: Option<&str>,
    namespaces: &HashMap<String, String>,
    description: &str,
    is_attribute: bool,
) -> Result<ConstructedName, XsltError> {
    let (prefix, local) = split_lexical_qname(value, description)?;
    if let Some(namespace) = namespace {
        match prefix {
            Some("xmlns") => {
                return Err(XsltError::Runtime(format!(
                    "the reserved prefix `xmlns` cannot be used in QName `{value}` for {description}"
                )));
            }
            Some("xml") if namespace != XML_NAMESPACE_URI => {
                return Err(XsltError::Runtime(format!(
                    "the prefix `xml` in QName `{value}` for {description} must use the XML namespace"
                )));
            }
            _ => {}
        }
        if namespace.is_empty() {
            return Ok(ConstructedName {
                name: ExpandedQName::local(local),
                prefix_hint: None,
            });
        }
        return Ok(ConstructedName {
            name: ExpandedQName::with_namespace(namespace, local),
            prefix_hint: Some(prefix.unwrap_or_default().to_owned()),
        });
    }
    if let Some(prefix) = prefix {
        let name = resolve_qname(value, namespaces, description)?;
        return Ok(ConstructedName {
            name,
            prefix_hint: Some(prefix.to_owned()),
        });
    }
    let default_namespace = if is_attribute {
        None
    } else {
        namespaces.get("").filter(|uri| !uri.is_empty())
    };
    Ok(match default_namespace {
        Some(uri) => ConstructedName {
            name: ExpandedQName::with_namespace(uri.clone(), local),
            prefix_hint: Some(String::new()),
        },
        None => ConstructedName {
            name: ExpandedQName::local(local),
            prefix_hint: None,
        },
    })
}

fn parse_lexical_qname(
    value: &str,
    namespaces: &HashMap<String, String>,
) -> Result<ExpandedQName, ()> {
    resolve_qname(value, namespaces, "QName argument").map_err(|_| ())
}

fn variable_references(
    expression: &str,
    namespaces: &HashMap<String, String>,
) -> Result<Vec<ExpandedQName>, XsltError> {
    let mut references = Vec::new();
    let mut quote = None;
    let mut cursor = 0;
    let chars = expression.char_indices().collect::<Vec<_>>();
    while cursor < chars.len() {
        let (_, character) = chars[cursor];
        if let Some(active_quote) = quote {
            if character == active_quote {
                quote = None;
            }
            cursor += 1;
            continue;
        }
        if matches!(character, '\'' | '"') {
            quote = Some(character);
            cursor += 1;
            continue;
        }
        if character != '$' {
            cursor += 1;
            continue;
        }
        let start = cursor + 1;
        let mut end = start;
        while end < chars.len() {
            let next = chars[end].1;
            if next == ':' || next == '_' || next == '-' || next == '.' || next.is_alphanumeric() {
                end += 1;
            } else {
                break;
            }
        }
        if end > start {
            let end_byte = if end < chars.len() {
                chars[end].0
            } else {
                expression.len()
            };
            let name = resolve_qname(
                &expression[chars[start].0..end_byte],
                namespaces,
                "variable reference",
            )?;
            if !references.contains(&name) {
                references.push(name);
            }
            cursor = end;
        } else {
            cursor += 1;
        }
    }
    Ok(references)
}

fn simple_variable_reference(
    expression: &str,
    namespaces: &HashMap<String, String>,
) -> Result<Option<ExpandedQName>, XsltError> {
    let expression = expression.trim();
    let Some(name) = expression.strip_prefix('$') else {
        return Ok(None);
    };
    if name.is_empty()
        || name.chars().any(|character| {
            !(character == ':'
                || character == '_'
                || character == '-'
                || character == '.'
                || character.is_alphanumeric())
        })
    {
        return Ok(None);
    }
    resolve_qname(name, namespaces, "variable reference").map(Some)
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

/// XSLT 1.0 section 7.4: a space goes after every `-` that is followed by
/// another `-` or that ends the comment, so the text can never hold `--` or
/// end with `-`. `---` becomes `- - -`, and `a-` becomes `a- `.
fn comment_text(text: &str) -> String {
    let mut fixed = String::with_capacity(text.len());
    let mut characters = text.chars().peekable();
    while let Some(character) = characters.next() {
        fixed.push(character);
        if character == '-' && matches!(characters.peek(), None | Some('-')) {
            fixed.push(' ');
        }
    }
    fixed
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use jits_xslt_tree::NodeId;

    use super::build_result_tree;
    use crate::{EngineConfig, ResourceLoader, Stylesheet, TransformOptions, XsltError};

    struct MemoryLoader {
        resources: HashMap<String, String>,
    }

    impl ResourceLoader for MemoryLoader {
        fn load(&self, uri: &str) -> Result<String, XsltError> {
            self.resources
                .get(uri)
                .cloned()
                .ok_or_else(|| XsltError::Compile(format!("missing test resource `{uri}`")))
        }
    }

    fn eval_text(xsl: &str, xml: &str) -> String {
        let cfg = EngineConfig::secure_defaults();
        let sheet = Stylesheet::compile(xsl, &cfg).unwrap();
        let tree = build_result_tree(&sheet, xml, &cfg, &TransformOptions::default()).unwrap();
        tree.document.string_value(NodeId::ROOT)
    }

    #[test]
    fn builtin_rules_and_modes_preserve_mode_across_recursion() {
        let xsl = "<xsl:stylesheet version='1.0' xmlns:xsl='http://www.w3.org/1999/XSL/Transform'>\
            <xsl:template match='/'>\
                <xsl:apply-templates select='root' mode='toc'/>|\
                <xsl:apply-templates select='root' mode='body'/>\
            </xsl:template>\
            <xsl:template match='title' mode='toc'>T:<xsl:value-of select='.'/></xsl:template>\
            <xsl:template match='title' mode='body'>B:<xsl:value-of select='.'/></xsl:template>\
        </xsl:stylesheet>";
        let xml = "<root><section><title>Intro</title></section></root>";
        assert_eq!(eval_text(xsl, xml), "T:Intro|B:Intro");
    }

    #[test]
    fn apply_imports_dispatches_lower_precedence_in_same_mode() {
        let loader = MemoryLoader {
            resources: HashMap::from([(
                "https://example.test/base.xsl".to_owned(),
                "<xsl:stylesheet version='1.0' xmlns:xsl='http://www.w3.org/1999/XSL/Transform'>\
                    <xsl:template match='item'>[<xsl:value-of select='.'/>]</xsl:template>\
                </xsl:stylesheet>"
                    .to_owned(),
            )]),
        };
        let main =
            "<xsl:stylesheet version='1.0' xmlns:xsl='http://www.w3.org/1999/XSL/Transform'>\
            <xsl:import href='base.xsl'/>\
            <xsl:template match='item'>(<xsl:apply-imports/>)</xsl:template>\
        </xsl:stylesheet>";
        let cfg = EngineConfig {
            allow_external_resources: true,
            ..EngineConfig::secure_defaults()
        };
        let sheet = Stylesheet::compile_with_loader(
            main,
            &cfg,
            &loader,
            Some("https://example.test/main.xsl"),
        )
        .unwrap();
        let tree = build_result_tree(
            &sheet,
            "<root><item>x</item></root>",
            &cfg,
            &TransformOptions::default(),
        )
        .unwrap();
        assert_eq!(tree.document.string_value(NodeId::ROOT), "([x])");
    }

    #[test]
    fn call_template_binds_params_and_enforces_recursion_limit() {
        let xsl = "<xsl:stylesheet version='1.0' xmlns:xsl='http://www.w3.org/1999/XSL/Transform'>\
            <xsl:template match='item' name='fmt'>\
                <xsl:param name='prefix' select=\"'def'\"/>\
                <xsl:value-of select='$prefix'/>=<xsl:value-of select='.'/>\
            </xsl:template>\
            <xsl:template match='/'>\
                <xsl:call-template name='fmt'>\
                    <xsl:with-param name='prefix' select=\"'hi'\"/>\
                </xsl:call-template>\
            </xsl:template>\
        </xsl:stylesheet>";
        assert_eq!(eval_text(xsl, "<root>42</root>"), "hi=42");

        let recurse =
            "<xsl:stylesheet version='1.0' xmlns:xsl='http://www.w3.org/1999/XSL/Transform'>\
            <xsl:template match='/'><xsl:call-template name='loop'/></xsl:template>\
            <xsl:template name='loop'><xsl:call-template name='loop'/></xsl:template>\
        </xsl:stylesheet>";
        let cfg = EngineConfig {
            max_recursion_depth: 12,
            ..EngineConfig::secure_defaults()
        };
        let sheet = Stylesheet::compile(recurse, &cfg).unwrap();
        assert!(matches!(
            build_result_tree(&sheet, "<root/>", &cfg, &TransformOptions::default()),
            Err(XsltError::RecursionLimitExceeded(12))
        ));
    }

    #[test]
    fn current_function_and_variables_and_cycles_work() {
        let xsl = "<xsl:stylesheet version='1.0' xmlns:xsl='http://www.w3.org/1999/XSL/Transform'>\
            <xsl:variable name='a' select='concat($b, \"!\")'/>\
            <xsl:variable name='b' select=\"'ok'\"/>\
            <xsl:template match='/doc'>\
                <xsl:value-of select='$a'/>|\
                <xsl:for-each select='refs/ref'>\
                    <xsl:value-of select='/doc/items/item[@id = current()/@target]'/>;\
                </xsl:for-each>\
                <xsl:if test='true()'>\
                    <xsl:variable name='b' select=\"'local'\"/>\
                    <xsl:value-of select='$b'/>\
                </xsl:if>|\
                <xsl:value-of select='$b'/>\
            </xsl:template>\
        </xsl:stylesheet>";
        let xml = "<doc><items><item id='a'>Alpha</item><item id='b'>Beta</item></items><refs><ref target='b'/><ref target='a'/></refs></doc>";
        assert_eq!(eval_text(xsl, xml), "ok!|Beta;Alpha;local|ok");

        let cyclic =
            "<xsl:stylesheet version='1.0' xmlns:xsl='http://www.w3.org/1999/XSL/Transform'>\
            <xsl:variable name='a' select='$b'/>\
            <xsl:variable name='b' select='$a'/>\
            <xsl:template match='/'><xsl:value-of select='$a'/></xsl:template>\
        </xsl:stylesheet>";
        let cfg = EngineConfig::secure_defaults();
        let sheet = Stylesheet::compile(cyclic, &cfg).unwrap();
        assert!(matches!(
            build_result_tree(&sheet, "<root/>", &cfg, &TransformOptions::default()),
            Err(XsltError::Runtime(_))
        ));
    }

    #[test]
    fn fallbacks_messages_and_xslt_functions_work() {
        let xsl = "<xsl:stylesheet version='1.1' xmlns:xsl='http://www.w3.org/1999/XSL/Transform'>\
            <xsl:template match='/'>\
                <xsl:if test='false()'><xsl:value-of select='['/></xsl:if>\
                <xsl:future><xsl:fallback>A</xsl:fallback><xsl:fallback>B</xsl:fallback></xsl:future>|\
                <xsl:value-of select=\"system-property('xsl:vendor')\"/>|\
                <xsl:value-of select=\"function-available('current')\"/>|\
                <xsl:value-of select=\"element-available('xsl:choose')\"/>\
            </xsl:template>\
        </xsl:stylesheet>";
        assert_eq!(eval_text(xsl, "<root/>"), "AB|JITS-XSLT-Solution|true|true");

        let term =
            "<xsl:stylesheet version='1.0' xmlns:xsl='http://www.w3.org/1999/XSL/Transform'>\
            <xsl:template match='/'><xsl:message terminate='yes'>stop</xsl:message></xsl:template>\
        </xsl:stylesheet>";
        let cfg = EngineConfig::secure_defaults();
        let sheet = Stylesheet::compile(term, &cfg).unwrap();
        assert!(matches!(
            build_result_tree(&sheet, "<root/>", &cfg, &TransformOptions::default()),
            Err(XsltError::Terminated(msg)) if msg == "stop"
        ));
    }
}
