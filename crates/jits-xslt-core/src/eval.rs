//! XSLT template dispatch, focus management, variables, and instruction evaluation.

use std::collections::{HashMap, HashSet};

use jits_xslt_tree::{
    DocId, Document, DocumentPool, DocumentStore, NodeId, NodeKind, NodeRef, XmlParser,
    XmlRsParser, XML_NAMESPACE_URI,
};
use jits_xslt_xpath::{
    Arity, Context, CoreFunctions, EvalLimits, ExpandedName, FunctionResolver, Namespaces, Value,
    VariableResolver, XPathError, XPathFunction,
};

use crate::compile::{GlobalBinding, TemplateNode, TemplateRule};
use crate::result::{OutputBudget, ResultBuilder, ResultTree};
use crate::serialize::serialize_bytes;
use crate::{
    CompiledAttribute, CompiledAttributeValue, CompiledAvtPart, CompiledExpression, EngineConfig,
    ExpandedQName, Stylesheet, XsltError,
};

const XSLT_NAMESPACE_URI: &str = "http://www.w3.org/1999/XSL/Transform";

pub(crate) fn transform(
    stylesheet: &Stylesheet,
    xml: &str,
    config: &EngineConfig,
) -> Result<Vec<u8>, XsltError> {
    let result = build_result_tree(stylesheet, xml, config)?;
    serialize_bytes(
        &result,
        stylesheet.output_profile(),
        config.max_output_bytes,
    )
}

pub(crate) fn build_result_tree(
    stylesheet: &Stylesheet,
    xml: &str,
    config: &EngineConfig,
) -> Result<ResultTree, XsltError> {
    let source = XmlRsParser::with_secure_defaults().parse(xml)?;
    let mut documents = DocumentPool::new();
    documents.add(source);
    let budget = OutputBudget::new(config.max_output_bytes);
    let mut context = TransformContext::new(stylesheet, config, documents, budget);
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
    documents: DocumentPool,
    result: ResultBuilder,
    budget: OutputBudget,
    focus: Focus,
    current_node: NodeRef,
    depth: usize,
    scopes: Vec<HashMap<ExpandedQName, RuntimeValue>>,
    global_values: HashMap<ExpandedQName, RuntimeValue>,
    resolving_globals: HashSet<ExpandedQName>,
}

impl<'a> TransformContext<'a> {
    fn new(
        stylesheet: &'a Stylesheet,
        config: &'a EngineConfig,
        documents: DocumentPool,
        budget: OutputBudget,
    ) -> Self {
        let root = NodeRef::new(DocId::PRIMARY, NodeId::ROOT);
        Self {
            stylesheet,
            config,
            documents,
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
        }
    }

    #[allow(clippy::too_many_arguments)]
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
            let document = context.document_for(node)?;
            for rule in candidates {
                let Some(pattern) = &rule.pattern else {
                    continue;
                };
                if pattern.matches(document, node.node)? {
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

    #[allow(clippy::too_many_arguments)]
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
        let document = self.document_for(node)?.clone();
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
                    attributes,
                    children,
                } => {
                    let name = ExpandedQName {
                        namespace: namespace.clone(),
                        local: local_name.clone(),
                    };
                    let mut output_attributes = Vec::with_capacity(attributes.len());
                    for attribute in attributes {
                        let value = self.attribute_value(attribute, namespaces)?;
                        output_attributes.push((
                            ExpandedQName {
                                namespace: attribute.namespace.clone(),
                                local: attribute.local_name.clone(),
                            },
                            value,
                        ));
                    }
                    self.result
                        .start_element(name, namespaces, output_attributes, false)?;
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
            "copy" => self.instruction_copy(namespaces, children),
            "copy-of" => self.instruction_copy_of(namespaces, attributes),
            "element" => self.instruction_element(namespaces, attributes, children),
            "attribute" => self.instruction_attribute(namespaces, attributes, children),
            "comment" => self.instruction_comment(children),
            "processing-instruction" => {
                self.instruction_processing_instruction(namespaces, attributes, children)
            }
            "variable" => self.instruction_variable(namespaces, attributes, children),
            "param" => {
                let name = self.instruction_qname(attributes, namespaces, "name")?;
                let value = self.evaluate_binding(attributes, children, namespaces)?;
                self.bind_local(name, value);
                Ok(())
            }
            "message" => self.instruction_message(attributes, children),
            "sort" => Ok(()),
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
        let selected = if let Some(expression) = expression_attribute(attributes, "select") {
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
        let selected = match self.evaluate(expression, namespaces)? {
            Value::NodeSet(nodes) => nodes,
            value => {
                return Err(XsltError::Runtime(format!(
                    "xsl:for-each select must be a node-set, found {}",
                    value.type_name()
                )))
            }
        };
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
        _namespaces: &HashMap<String, String>,
        children: &[TemplateNode],
    ) -> Result<(), XsltError> {
        let document = self.document_for(self.focus.node)?.clone();
        let node = self.focus.node.node;
        match document.kind(node) {
            NodeKind::Root => self.with_child_scope(children),
            NodeKind::Element => {
                let name = ExpandedQName {
                    namespace: document.namespace_uri(node).map(str::to_owned),
                    local: document.local_name(node).to_owned(),
                };
                let source_namespaces = namespace_bindings(&document, node);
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
                self.result
                    .start_element(name, &source_namespaces, attributes, true)?;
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
            self.ensure_global(&name)?;
            if let Some(RuntimeValue::ResultTreeFragment { document, .. }) =
                self.runtime_value(&name)
            {
                let document = document.clone();
                return self.result.copy_node(&document, document.root());
            }
        }
        match self.evaluate(expression, namespaces)? {
            Value::NodeSet(nodes) => {
                for node in nodes {
                    let document = self.document_for(node)?.clone();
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
        let name = construct_name(&raw_name, namespace.as_deref(), namespaces, "xsl:element")?;
        self.result
            .start_element(name, namespaces, Vec::new(), false)?;
        let result = self.with_child_scope(children);
        self.result.end_element()?;
        result
    }

    fn instruction_attribute(
        &mut self,
        namespaces: &HashMap<String, String>,
        attributes: &[CompiledAttribute],
        children: &[TemplateNode],
    ) -> Result<(), XsltError> {
        let raw_name = self.avt_attribute(attributes, "name", namespaces)?;
        let namespace = self.optional_avt_attribute(attributes, "namespace", namespaces)?;
        let name = construct_name(&raw_name, namespace.as_deref(), namespaces, "xsl:attribute")?;
        let old_scope_count = self.scopes.len();
        self.scopes.push(HashMap::new());
        let result = self.capture_fragment(children);
        self.scopes.truncate(old_scope_count);
        let text = result?.string_value(NodeId::ROOT);
        self.result.attribute_expanded(name, namespaces, text)
    }

    fn instruction_comment(&mut self, children: &[TemplateNode]) -> Result<(), XsltError> {
        let old_scope_count = self.scopes.len();
        self.scopes.push(HashMap::new());
        let result = self.capture_fragment(children);
        self.scopes.truncate(old_scope_count);
        let text = result?.string_value(NodeId::ROOT).replace("--", "- -");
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
        let result = self.capture_fragment(children);
        self.scopes.truncate(old_scope_count);
        let _message = result?.string_value(NodeId::ROOT);
        if literal_attribute(attributes, "terminate").as_deref() == Some("yes") {
            Err(XsltError::Terminated(_message))
        } else {
            // XSLT leaves the message destination implementation-defined. There
            // is no logging sink in this API, but instantiate its content so
            // expression and instruction errors are still observed.
            Ok(())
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
        let previous = std::mem::replace(&mut self.result, ResultBuilder::new(self.budget.clone()));
        let instantiated = self.instantiate_nodes(nodes);
        let fragment_builder = std::mem::replace(&mut self.result, previous);
        instantiated?;
        Ok(fragment_builder.finish()?.document)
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
            resolved_namespaces.insert(prefix, uri);
        }
        let variables = RuntimeVariables {
            scopes: &self.scopes,
            globals: &self.global_values,
        };
        let functions = XsltFunctions::new(self.current_node, namespaces);
        let focus = self.focus.clone();
        let context = Context::with_documents(&self.documents, focus.node)
            .with_position(focus.position, focus.size)
            .with_namespaces(&resolved_namespaces)
            .with_variables(&variables)
            .with_functions(&functions)
            .with_limits(EvalLimits::secure_defaults());
        expression.evaluate(&context)
    }

    fn ensure_global(&mut self, name: &ExpandedQName) -> Result<(), XsltError> {
        if self.runtime_value(name).is_some() {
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
        self.evaluate_binding(&attributes, &binding.body, &binding.namespaces)
    }

    fn runtime_value(&self, name: &ExpandedQName) -> Option<&RuntimeValue> {
        self.scopes
            .iter()
            .rev()
            .find_map(|scope| scope.get(name))
            .or_else(|| self.global_values.get(name))
    }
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

struct XsltFunctions<'a> {
    current: RuntimeFunction<'a>,
    system_property: RuntimeFunction<'a>,
    function_available: RuntimeFunction<'a>,
    element_available: RuntimeFunction<'a>,
}

impl<'a> XsltFunctions<'a> {
    fn new(current_node: NodeRef, namespaces: &'a HashMap<String, String>) -> Self {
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

fn construct_name(
    value: &str,
    namespace: Option<&str>,
    namespaces: &HashMap<String, String>,
    description: &str,
) -> Result<ExpandedQName, XsltError> {
    let resolved = resolve_qname(value, namespaces, description)?;
    if let Some(namespace) = namespace {
        if namespace.is_empty() {
            return Ok(ExpandedQName::local(resolved.local));
        }
        return Ok(ExpandedQName::with_namespace(namespace, resolved.local));
    }
    Ok(resolved)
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

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use jits_xslt_tree::NodeId;

    use super::build_result_tree;
    use crate::{EngineConfig, ResourceLoader, Stylesheet, XsltError};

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
        let tree = build_result_tree(&sheet, xml, &cfg).unwrap();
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
        let tree = build_result_tree(&sheet, "<root><item>x</item></root>", &cfg).unwrap();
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
            build_result_tree(&sheet, "<root/>", &cfg),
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
            build_result_tree(&sheet, "<root/>", &cfg),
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
            build_result_tree(&sheet, "<root/>", &cfg),
            Err(XsltError::Terminated(msg)) if msg == "stop"
        ));
    }
}
