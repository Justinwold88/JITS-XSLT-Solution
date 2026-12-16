//! Compile-time stylesheet loading, validation, and immutable rule IR.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use jits_xslt_tree::{Document, NodeId, NodeKind, XML_NAMESPACE_URI};
use jits_xslt_xpath::{CompiledExpr, Context, Value};

use crate::avt::{parse_avt, AvtPart};
use crate::pattern::Pattern;
use crate::{EngineConfig, NoopResourceLoader, ResourceLoader, TransformOptions, XsltError};

const XSLT_NAMESPACE_URI: &str = "http://www.w3.org/1999/XSL/Transform";

/// A namespace-resolved QName used for template names and modes.
///
/// It orders by namespace URI (no namespace first), then by local name, so it
/// can key a `BTreeMap` such as [`TransformOptions::params`](crate::TransformOptions::params).
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ExpandedQName {
    /// Namespace URI, or `None` for unprefixed names.
    pub namespace: Option<String>,
    /// Local name.
    pub local: String,
}

impl ExpandedQName {
    /// Creates an expanded QName in no namespace.
    #[must_use]
    pub fn local(name: impl Into<String>) -> Self {
        Self {
            namespace: None,
            local: name.into(),
        }
    }

    /// Creates an expanded QName with an explicit namespace URI.
    #[must_use]
    pub fn with_namespace(namespace: impl Into<String>, local: impl Into<String>) -> Self {
        Self {
            namespace: Some(namespace.into()),
            local: local.into(),
        }
    }
}

/// The serialization method selected by an explicit `xsl:output/@method`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OutputMethod {
    /// XSLT 1.0 XML output method.
    Xml,
    /// XSLT 1.0 HTML output method.
    Html,
    /// XSLT 1.0 text output method.
    Text,
    /// A namespace-qualified method whose behavior is host-defined.
    Other(ExpandedQName),
}

/// Merged values from every `xsl:output` declaration in the stylesheet tree.
///
/// Unspecified values remain `None`; method auto-detection and method-specific
/// defaults are applied by the serializer after the result tree is available.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct OutputProfile {
    /// Explicit output method, or `None` for result-tree auto-detection.
    pub method: Option<OutputMethod>,
    /// Requested output method version.
    pub version: Option<String>,
    /// Requested output encoding.
    pub encoding: Option<String>,
    /// Whether to omit the XML declaration.
    pub omit_xml_declaration: Option<bool>,
    /// Requested standalone declaration value.
    pub standalone: Option<bool>,
    /// Public identifier for a document type declaration.
    pub doctype_public: Option<String>,
    /// System identifier for a document type declaration.
    pub doctype_system: Option<String>,
    /// Whether the serializer may add indentation whitespace.
    pub indent: Option<bool>,
    /// Requested media type.
    pub media_type: Option<String>,
    /// Expanded names whose text children should be serialized as CDATA.
    pub cdata_section_elements: Vec<ExpandedQName>,
}

#[derive(Debug, Clone)]
struct OutputDeclaration {
    import_precedence: u64,
    document_order: u64,
    profile: OutputProfile,
}

/// A parsed XPath expression, or syntax retained for forward-compatible
/// evaluation if the XPath grammar is not supported by this processor.
#[derive(Debug, Clone, PartialEq)]
pub enum CompiledExpression {
    /// The XPath 1.0 grammar accepted the expression.
    Parsed(CompiledExpr),
    /// The source was invalid XPath but occurred in forward-compatible mode.
    Deferred(String),
}

impl CompiledExpression {
    /// Parses an expression, deferring syntax errors only in forward-compatible mode.
    pub fn compile(source: &str, forwards_compatible: bool) -> Result<Self, XsltError> {
        match CompiledExpr::compile(source) {
            Ok(expression) => Ok(Self::Parsed(expression)),
            Err(_error) if forwards_compatible => Ok(Self::Deferred(source.to_owned())),
            Err(error) => Err(XsltError::XPath(error)),
        }
    }

    /// Returns the expression's original source.
    #[must_use]
    pub fn source(&self) -> &str {
        match self {
            Self::Parsed(expression) => expression.source(),
            Self::Deferred(source) => source,
        }
    }

    /// Evaluates the expression, compiling deferred source only when used.
    pub fn evaluate(&self, context: &Context<'_>) -> Result<Value, XsltError> {
        match self {
            Self::Parsed(expression) => expression.evaluate(context).map_err(XsltError::XPath),
            Self::Deferred(source) => CompiledExpr::compile(source)
                .and_then(|expression| expression.evaluate(context))
                .map_err(XsltError::XPath),
        }
    }
}

/// A literal result or instruction attribute in the compiled stylesheet IR.
#[derive(Debug, Clone, PartialEq)]
pub struct CompiledAttribute {
    /// Namespace URI of the attribute, if any.
    pub namespace: Option<String>,
    /// Local name of the attribute.
    pub local_name: String,
    /// Parsed or preserved value.
    pub value: CompiledAttributeValue,
}

/// The compile-time representation of an attribute value.
#[derive(Debug, Clone, PartialEq)]
pub enum CompiledAttributeValue {
    /// An attribute not interpreted by XSLT.
    Literal(String),
    /// An attribute value template with parsed literal and expression pieces.
    Avt(Vec<CompiledAvtPart>),
    /// A non-AVT XPath expression attribute.
    Expression(CompiledExpression),
    /// A parsed XSLT pattern attribute.
    Pattern(Pattern),
}

/// One literal or compiled expression segment of an AVT.
#[derive(Debug, Clone, PartialEq)]
pub enum CompiledAvtPart {
    /// Literal text copied to the result.
    Literal(String),
    /// Parsed or forward-compatible deferred XPath expression.
    Expression(CompiledExpression),
}

/// A node in a compiled template body.
#[derive(Debug, Clone, PartialEq)]
pub enum TemplateNode {
    /// Character data in the stylesheet template.
    Text(String),
    /// A literal result element.
    LiteralElement {
        /// Element namespace URI, if present.
        namespace: Option<String>,
        /// Element local name.
        local_name: String,
        /// In-scope namespace bindings on the stylesheet element.
        namespaces: Arc<HashMap<String, String>>,
        /// Namespace nodes copied to the result element (XSLT 1.0 section
        /// 7.1.1): the in-scope bindings, sorted by prefix, without the XSLT
        /// namespace, excluded namespaces and extension namespaces.
        result_namespaces: Vec<(String, String)>,
        /// Attribute sets named by `xsl:use-attribute-sets`.
        attribute_sets: Vec<ExpandedQName>,
        /// Compiled output attributes.
        attributes: Vec<CompiledAttribute>,
        /// Child template nodes in source order.
        children: Vec<TemplateNode>,
    },
    /// A known XSLT instruction, retained for later execution work.
    Instruction {
        /// XSLT instruction local name.
        local_name: String,
        /// In-scope namespace bindings on the stylesheet instruction element.
        namespaces: Arc<HashMap<String, String>>,
        /// Parsed instruction attributes.
        attributes: Vec<CompiledAttribute>,
        /// Child instructions or literal result nodes.
        children: Vec<TemplateNode>,
    },
    /// Unknown XSLT instruction in forward-compatible mode.
    ///
    /// At runtime all `fallbacks` are instantiated in source order. An empty
    /// list means instantiation signals the deferred XSLT error.
    ForwardCompatibleUnknown {
        /// Unknown instruction name.
        local_name: String,
        /// The content of every direct `xsl:fallback`, in document order.
        fallbacks: Vec<Vec<TemplateNode>>,
    },
}

/// One rule in the immutable compiled template-rule list.
#[derive(Debug, Clone, PartialEq)]
pub struct TemplateRule {
    /// One independent branch of the original `match` union.
    pub pattern: Option<Pattern>,
    /// The explicit priority or this branch's XSLT default priority.
    pub priority: f64,
    /// Import precedence; larger values override lower ones.
    pub import_precedence: u64,
    /// Document order within the fully expanded stylesheet tree.
    pub document_order: u64,
    /// Namespace-resolved template mode, if present.
    pub mode: Option<ExpandedQName>,
    /// Namespace-resolved name for a named template, if present.
    pub name: Option<ExpandedQName>,
    /// Compiled template body.
    pub body: Vec<TemplateNode>,
    /// The stylesheet module the rule comes from: 0 for the principal
    /// stylesheet, then every imported or included module in the order the
    /// compiler first reached it. `document()` resolves relative URIs against
    /// this module's base URI, and `document('')` returns this module's tree.
    pub module: usize,
}

#[derive(Debug, Clone)]
pub(crate) struct GlobalBinding {
    pub(crate) name: ExpandedQName,
    pub(crate) namespaces: HashMap<String, String>,
    pub(crate) select: Option<CompiledExpression>,
    pub(crate) body: Vec<TemplateNode>,
    /// `xsl:param` (true) or `xsl:variable` (false). Only parameters take
    /// values from [`TransformOptions::params`](crate::TransformOptions::params).
    pub(crate) is_param: bool,
    pub(crate) module: usize,
}

#[derive(Debug, Clone)]
struct GlobalDeclaration {
    import_precedence: u64,
    document_order: u64,
    binding: GlobalBinding,
}

#[derive(Debug, Clone)]
pub(crate) struct KeyDefinition {
    pub(crate) name: ExpandedQName,
    pub(crate) pattern: Pattern,
    pub(crate) use_expression: CompiledExpression,
    pub(crate) namespaces: HashMap<String, String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum SpaceNameTest {
    Any,
    Namespace(String),
    Name(ExpandedQName),
}

#[derive(Debug, Clone)]
pub(crate) struct SpaceRule {
    pub(crate) test: SpaceNameTest,
    pub(crate) preserve: bool,
    pub(crate) import_precedence: u64,
    pub(crate) document_order: u64,
}

#[derive(Debug, Clone)]
pub(crate) struct AttributeSetDefinition {
    pub(crate) name: ExpandedQName,
    pub(crate) uses: Vec<ExpandedQName>,
    pub(crate) body: Vec<TemplateNode>,
    pub(crate) module: usize,
}

/// One stylesheet module: the principal stylesheet, or a module reached
/// through `xsl:import` or `xsl:include`. The tree is kept for
/// `document('')`, which returns it as if it were a source document.
#[derive(Debug, Clone)]
pub(crate) struct StylesheetModule {
    pub(crate) document: Arc<Document>,
    pub(crate) base_uri: Option<String>,
}

/// The merged result of every `xsl:namespace-alias` for one stylesheet
/// namespace (XSLT 1.0 §7.1.1). `None` stands for the null namespace, which
/// `#default` names when no default namespace is declared.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct NamespaceAlias {
    pub(crate) result_namespace: Option<String>,
    /// The prefix the alias asked for (`""` for `#default`), so the result
    /// tree can reuse it when it declares the result namespace.
    pub(crate) result_prefix: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct DecimalFormat {
    pub(crate) name: Option<ExpandedQName>,
    pub(crate) decimal_separator: char,
    pub(crate) grouping_separator: char,
    pub(crate) infinity: String,
    pub(crate) minus_sign: char,
    pub(crate) nan: String,
    pub(crate) percent: char,
    pub(crate) per_mille: char,
    pub(crate) zero_digit: char,
    pub(crate) digit: char,
    pub(crate) pattern_separator: char,
}

#[derive(Debug, Clone)]
struct Step33Declaration {
    document: Arc<Document>,
    node: NodeId,
    import_precedence: u64,
    document_order: u64,
    forwards_compatible: bool,
    module: usize,
}

/// A compiled XSLT 1.0 stylesheet and its runtime execution plan.
#[derive(Debug)]
pub struct Stylesheet {
    config: EngineConfig,
    template_rules: Vec<TemplateRule>,
    output_profile: OutputProfile,
    pub(crate) global_variables: Vec<GlobalBinding>,
    pub(crate) keys: Vec<KeyDefinition>,
    pub(crate) space_rules: Vec<SpaceRule>,
    pub(crate) attribute_sets: Vec<AttributeSetDefinition>,
    pub(crate) decimal_formats: Vec<DecimalFormat>,
    /// Every stylesheet module; index 0 is the principal stylesheet.
    pub(crate) modules: Vec<StylesheetModule>,
    /// Stylesheet namespace URI (`None` = null namespace) -> its alias.
    pub(crate) namespace_aliases: HashMap<Option<String>, NamespaceAlias>,
}

impl Stylesheet {
    /// Compiles an XSLT 1.0 stylesheet document, preserving the established signature.
    pub fn compile(xsl: &str, config: &EngineConfig) -> Result<Self, XsltError> {
        Self::compile_with_loader(xsl, config, &NoopResourceLoader, None)
    }

    /// Compiles with a host-provided loader and optional source base URI.
    pub fn compile_with_loader(
        xsl: &str,
        config: &EngineConfig,
        loader: &dyn ResourceLoader,
        base_uri: Option<&str>,
    ) -> Result<Self, XsltError> {
        let document = Arc::new(parse_xml(xsl)?);
        let mut compiler = Compiler {
            config,
            loader,
            active_uris: Vec::new(),
            next_precedence: 0,
            next_document_order: 0,
            template_rules: Vec::new(),
            output_declarations: Vec::new(),
            next_output_order: 0,
            global_declarations: Vec::new(),
            step33_declarations: Vec::new(),
            next_top_level_order: 0,
            modules: Vec::new(),
        };
        let root = document.document_element().ok_or_else(|| {
            XsltError::Compile("stylesheet document has no document element".to_owned())
        })?;
        let root_info = stylesheet_root(&document, root)?;
        let root_uri = base_uri.map(str::to_owned);
        if let Some(uri) = &root_uri {
            compiler.active_uris.push(uri.clone());
        }
        compiler.compile_module(document, root, root_uri, root_info)?;
        let (keys, space_rules, attribute_sets, decimal_formats, namespace_aliases) =
            compile_step33_declarations(&compiler.step33_declarations)?;

        Ok(Self {
            config: config.clone(),
            template_rules: compiler.template_rules,
            output_profile: merge_output_profile(compiler.output_declarations),
            global_variables: merge_global_variables(compiler.global_declarations),
            keys,
            space_rules,
            attribute_sets,
            decimal_formats,
            modules: compiler.modules,
            namespace_aliases,
        })
    }

    /// Returns compiled rules in stylesheet source/import traversal order.
    #[must_use]
    pub fn template_rules(&self) -> &[TemplateRule] {
        &self.template_rules
    }

    /// Returns the effective merged `xsl:output` profile.
    #[must_use]
    pub fn output_profile(&self) -> &OutputProfile {
        &self.output_profile
    }

    /// Returns a mode's matchable rules in conflict-resolution order:
    /// import precedence, priority, then later document order, all descending.
    #[must_use]
    pub fn ranked_rules(&self, mode: Option<&ExpandedQName>) -> Vec<&TemplateRule> {
        let mut rules: Vec<_> = self
            .template_rules
            .iter()
            .filter(|rule| rule.pattern.is_some() && rule.mode.as_ref() == mode)
            .collect();
        rules.sort_by(|left, right| {
            right
                .import_precedence
                .cmp(&left.import_precedence)
                .then_with(|| right.priority.total_cmp(&left.priority))
                .then_with(|| right.document_order.cmp(&left.document_order))
        });
        rules
    }

    /// Transforms an XML document string and returns the serialized result
    /// as a Rust string.
    ///
    /// The text is the same as [`Stylesheet::transform_to_bytes`] writes,
    /// before it is encoded: with `encoding="US-ASCII"` or `"ISO-8859-1"`
    /// every character the encoding cannot hold is already a character
    /// reference such as `&#8364;`, and with `UTF-16` the string is still
    /// UTF-8. Uses [`TransformOptions::default`].
    pub fn transform(&self, xml: &str) -> Result<String, XsltError> {
        self.transform_with_options(xml, &TransformOptions::default())
    }

    /// Transforms an XML document string into bytes in the `xsl:output`
    /// encoding. Uses [`TransformOptions::default`].
    pub fn transform_to_bytes(&self, xml: &str) -> Result<Vec<u8>, XsltError> {
        self.transform_to_bytes_with_options(xml, &TransformOptions::default())
    }

    /// Like [`Stylesheet::transform`], with a source base URI, a resource
    /// loader for `document()`, and values for top-level `xsl:param`s.
    pub fn transform_with_options(
        &self,
        xml: &str,
        options: &TransformOptions<'_>,
    ) -> Result<String, XsltError> {
        crate::eval::transform_to_string(self, xml, &self.config, options)
    }

    /// Like [`Stylesheet::transform_to_bytes`], with a source base URI, a
    /// resource loader for `document()`, and values for top-level
    /// `xsl:param`s.
    pub fn transform_to_bytes_with_options(
        &self,
        xml: &str,
        options: &TransformOptions<'_>,
    ) -> Result<Vec<u8>, XsltError> {
        crate::eval::transform(self, xml, &self.config, options)
    }
}

#[derive(Debug, Clone, Copy)]
struct RootInfo {
    root: NodeId,
    forwards_compatible: bool,
    simplified: bool,
}

#[derive(Debug, Clone)]
struct TopLevelNode {
    document: Arc<Document>,
    node: NodeId,
    base_uri: Option<String>,
    forwards_compatible: bool,
    simplified_root: bool,
    module: usize,
}

#[derive(Debug, Default)]
struct ExpandedTopLevel {
    imports: Vec<TopLevelNode>,
    declarations: Vec<TopLevelNode>,
}

struct Compiler<'a> {
    config: &'a EngineConfig,
    loader: &'a dyn ResourceLoader,
    active_uris: Vec<String>,
    next_precedence: u64,
    next_document_order: u64,
    template_rules: Vec<TemplateRule>,
    output_declarations: Vec<OutputDeclaration>,
    next_output_order: u64,
    global_declarations: Vec<GlobalDeclaration>,
    step33_declarations: Vec<Step33Declaration>,
    next_top_level_order: u64,
    modules: Vec<StylesheetModule>,
}

impl Compiler<'_> {
    /// Records a stylesheet module and returns its index in the stylesheet's
    /// module list (the `module` of the rules and bindings it declares).
    fn add_module(&mut self, document: &Arc<Document>, base_uri: Option<String>) -> usize {
        self.modules.push(StylesheetModule {
            document: Arc::clone(document),
            base_uri,
        });
        self.modules.len() - 1
    }

    fn compile_module(
        &mut self,
        document: Arc<Document>,
        root: NodeId,
        base_uri: Option<String>,
        info: RootInfo,
    ) -> Result<(), XsltError> {
        validate_root_attributes(&document, info)?;
        let module = self.add_module(&document, base_uri.clone());
        if info.simplified {
            let precedence = self.next_precedence;
            self.next_precedence = self.next_precedence.saturating_add(1);
            let body = vec![compile_element(
                &document,
                info.root,
                info.forwards_compatible,
            )?];
            let pattern = Pattern::parse("/")
                .map_err(|error| XsltError::InvalidPattern(error.to_string()))?;
            self.push_rule(Some(pattern), 0.5, precedence, None, None, body, module);
            return Ok(());
        }

        validate_import_order(&document, root)?;
        let expanded = self.expand_includes(
            Arc::clone(&document),
            root,
            base_uri.clone(),
            info.forwards_compatible,
            false,
            module,
        )?;

        for import in expanded.imports {
            let href = required_attribute(&import.document, import.node, "href")?;
            let resolved_uri = self.resolve_external(import.base_uri.as_deref(), &href)?;
            if self.active_uris.contains(&resolved_uri) {
                return Err(XsltError::ImportCycle(resolved_uri));
            }
            let source = self.loader.load(&resolved_uri)?;
            let imported = Arc::new(parse_xml(&source)?);
            let imported_root = imported.document_element().ok_or_else(|| {
                XsltError::Compile(format!("imported stylesheet `{resolved_uri}` has no root"))
            })?;
            let root_info = stylesheet_root(&imported, imported_root)?;
            self.active_uris.push(resolved_uri.clone());
            let result = self.compile_module(
                imported,
                imported_root,
                Some(resolved_uri.clone()),
                root_info,
            );
            self.active_uris.pop();
            result?;
        }

        let precedence = self.next_precedence;
        self.next_precedence = self.next_precedence.saturating_add(1);
        for declaration in expanded.declarations {
            if declaration.simplified_root {
                let body = vec![compile_element(
                    &declaration.document,
                    declaration.node,
                    declaration.forwards_compatible,
                )?];
                let pattern = Pattern::parse("/")
                    .map_err(|error| XsltError::InvalidPattern(error.to_string()))?;
                self.push_rule(
                    Some(pattern),
                    0.5,
                    precedence,
                    None,
                    None,
                    body,
                    declaration.module,
                );
                continue;
            }
            self.step33_declarations.push(Step33Declaration {
                document: Arc::clone(&declaration.document),
                node: declaration.node,
                import_precedence: precedence,
                document_order: self.next_top_level_order,
                forwards_compatible: declaration.forwards_compatible,
                module: declaration.module,
            });
            self.next_top_level_order = self.next_top_level_order.saturating_add(1);
            compile_top_level_node(
                &declaration.document,
                declaration.node,
                declaration.forwards_compatible,
                precedence,
                declaration.module,
                &mut self.next_document_order,
                &mut self.template_rules,
                &mut self.output_declarations,
                &mut self.next_output_order,
                &mut self.global_declarations,
            )?;
        }
        Ok(())
    }

    fn expand_includes(
        &mut self,
        document: Arc<Document>,
        root: NodeId,
        base_uri: Option<String>,
        forwards_compatible: bool,
        mut seen_non_import: bool,
        module: usize,
    ) -> Result<ExpandedTopLevel, XsltError> {
        validate_import_order(&document, root)?;
        let mut expanded = ExpandedTopLevel::default();
        for child in element_children(&document, root) {
            if is_xsl(&document, child, "import") {
                if seen_non_import {
                    return Err(XsltError::Compile(
                        "xsl:import must precede every other top-level element".to_owned(),
                    ));
                }
                expanded.imports.push(TopLevelNode {
                    document: Arc::clone(&document),
                    node: child,
                    base_uri: base_uri.clone(),
                    forwards_compatible,
                    simplified_root: false,
                    module,
                });
            } else if is_xsl(&document, child, "include") {
                let href = required_attribute(&document, child, "href")?;
                let resolved_uri = self.resolve_external(base_uri.as_deref(), &href)?;
                if self.active_uris.contains(&resolved_uri) {
                    return Err(XsltError::ImportCycle(resolved_uri));
                }
                let source = self.loader.load(&resolved_uri)?;
                let included = Arc::new(parse_xml(&source)?);
                let included_root = included.document_element().ok_or_else(|| {
                    XsltError::Compile(format!("included stylesheet `{resolved_uri}` has no root"))
                })?;
                let root_info = stylesheet_root(&included, included_root)?;
                let included_module = self.add_module(&included, Some(resolved_uri.clone()));
                self.active_uris.push(resolved_uri.clone());
                let result = if root_info.simplified {
                    let mut nested = ExpandedTopLevel::default();
                    nested.declarations.push(TopLevelNode {
                        document: Arc::clone(&included),
                        node: included_root,
                        base_uri: Some(resolved_uri.clone()),
                        forwards_compatible: root_info.forwards_compatible,
                        simplified_root: true,
                        module: included_module,
                    });
                    Ok(nested)
                } else {
                    // XSLT 1.0 section 2.6.2: an included module may start
                    // with its own xsl:import elements. The import-first rule
                    // applies within each module, so what came before the
                    // xsl:include in this module doesn't count against it.
                    // Its imports move up to follow this module's imports.
                    self.expand_includes(
                        Arc::clone(&included),
                        included_root,
                        Some(resolved_uri.clone()),
                        root_info.forwards_compatible,
                        false,
                        included_module,
                    )
                };
                self.active_uris.pop();
                let nested = result?;
                if !nested.declarations.is_empty() {
                    seen_non_import = true;
                }
                expanded.imports.extend(nested.imports);
                expanded.declarations.extend(nested.declarations);
            } else {
                seen_non_import = true;
                expanded.declarations.push(TopLevelNode {
                    document: Arc::clone(&document),
                    node: child,
                    base_uri: base_uri.clone(),
                    forwards_compatible,
                    simplified_root: false,
                    module,
                });
            }
        }
        Ok(expanded)
    }

    fn resolve_external(&self, base_uri: Option<&str>, href: &str) -> Result<String, XsltError> {
        if !self.config.allow_external_resources {
            return Err(XsltError::ExternalResourceDisabled(href.to_owned()));
        }
        let resolved = self.loader.resolve(base_uri, href)?;
        // XSLT 1.0 does not define fragment-selected stylesheet modules.
        // Reject before loading or inspecting the active-URI cycle stack.
        if resolved.contains('#') {
            return Err(XsltError::Compile(format!(
                "xsl:include/xsl:import URI must not contain a fragment: {resolved}"
            )));
        }
        Ok(resolved)
    }

    #[allow(clippy::too_many_arguments)]
    fn push_rule(
        &mut self,
        pattern: Option<Pattern>,
        priority: f64,
        import_precedence: u64,
        mode: Option<ExpandedQName>,
        name: Option<ExpandedQName>,
        body: Vec<TemplateNode>,
        module: usize,
    ) {
        self.template_rules.push(TemplateRule {
            pattern,
            priority,
            import_precedence,
            document_order: self.next_document_order,
            mode,
            name,
            body,
            module,
        });
        self.next_document_order = self.next_document_order.saturating_add(1);
    }
}

#[allow(clippy::too_many_arguments)]
fn compile_top_level_node(
    document: &Document,
    node: NodeId,
    forwards_compatible: bool,
    precedence: u64,
    module: usize,
    next_document_order: &mut u64,
    rules: &mut Vec<TemplateRule>,
    output_declarations: &mut Vec<OutputDeclaration>,
    next_output_order: &mut u64,
    global_declarations: &mut Vec<GlobalDeclaration>,
) -> Result<(), XsltError> {
    if document.kind(node) != NodeKind::Element {
        return Ok(());
    }
    let namespace = document.namespace_uri(node);
    if namespace.is_some_and(|namespace| namespace != XSLT_NAMESPACE_URI) {
        return Ok(());
    }
    if namespace.is_none() {
        return Err(XsltError::Compile(format!(
            "no-namespace top-level element `{}` is not allowed",
            document.local_name(node)
        )));
    }

    let local = document.local_name(node);
    if local == "template" {
        compile_template(
            document,
            node,
            forwards_compatible,
            precedence,
            module,
            next_document_order,
            rules,
        )?;
        return Ok(());
    }
    if !is_known_top_level(local) {
        if forwards_compatible {
            return Ok(());
        }
        return Err(XsltError::Compile(format!(
            "unknown XSLT top-level declaration `{local}`"
        )));
    }

    validate_instruction_attributes(document, node, local, forwards_compatible)?;
    if local == "output" {
        let profile = parse_output_profile(document, node, forwards_compatible)?;
        output_declarations.push(OutputDeclaration {
            import_precedence: precedence,
            document_order: *next_output_order,
            profile,
        });
        *next_output_order = next_output_order.saturating_add(1);
        return Ok(());
    }

    if matches!(local, "variable" | "param") {
        let name = resolve_qname(
            document,
            node,
            &required_attribute(document, node, "name")?,
            "global variable name",
        )?;
        let select = attribute(document, node, "select")
            .map(|source| CompiledExpression::compile(&source, forwards_compatible))
            .transpose()?;
        if select.is_some() && !element_children(document, node).is_empty() {
            return Err(XsltError::Compile(format!(
                "top-level xsl:{local} cannot have both `select` and a template body"
            )));
        }
        let binding = GlobalBinding {
            name,
            namespaces: namespace_bindings(document, node),
            select,
            body: compile_children(document, node, forwards_compatible)?,
            is_param: local == "param",
            module,
        };
        global_declarations.push(GlobalDeclaration {
            import_precedence: precedence,
            document_order: *next_document_order,
            binding,
        });
        *next_document_order = next_document_order.saturating_add(1);
        return Ok(());
    }

    validate_required_attributes(document, node, local)?;
    validate_expression_attributes(document, node, local, forwards_compatible)?;
    for child in element_children(document, node) {
        // Top-level declarations such as attribute-set or variable may contain instructions.
        let _ = compile_element(document, child, forwards_compatible)?;
    }
    Ok(())
}

fn parse_output_profile(
    document: &Document,
    node: NodeId,
    forwards_compatible: bool,
) -> Result<OutputProfile, XsltError> {
    let mut profile = OutputProfile::default();

    if let Some(value) = attribute(document, node, "method") {
        match parse_output_method(document, node, &value) {
            Ok(method) => profile.method = Some(method),
            Err(_error) if forwards_compatible => {}
            Err(error) => return Err(error),
        }
    }

    profile.version = attribute(document, node, "version");
    profile.encoding = attribute(document, node, "encoding");
    profile.doctype_public = attribute(document, node, "doctype-public");
    profile.doctype_system = attribute(document, node, "doctype-system");
    profile.media_type = attribute(document, node, "media-type");
    profile.omit_xml_declaration =
        parse_output_yes_no(document, node, "omit-xml-declaration", forwards_compatible)?;
    profile.standalone = parse_output_yes_no(document, node, "standalone", forwards_compatible)?;
    profile.indent = parse_output_yes_no(document, node, "indent", forwards_compatible)?;

    if let Some(value) = attribute(document, node, "cdata-section-elements") {
        let names = parse_cdata_section_names(document, node, &value);
        match names {
            Ok(names) => profile.cdata_section_elements = names,
            Err(_error) if forwards_compatible => {}
            Err(error) => return Err(error),
        }
    }
    Ok(profile)
}

fn parse_output_method(
    document: &Document,
    node: NodeId,
    value: &str,
) -> Result<OutputMethod, XsltError> {
    let name = resolve_qname(document, node, value, "xsl:output method")?;
    if name.namespace.is_some() {
        return Ok(OutputMethod::Other(name));
    }
    match name.local.as_str() {
        "xml" => Ok(OutputMethod::Xml),
        "html" => Ok(OutputMethod::Html),
        "text" => Ok(OutputMethod::Text),
        _ => Err(XsltError::Compile(format!(
            "unprefixed xsl:output method must be `xml`, `html`, or `text`, found `{value}`"
        ))),
    }
}

fn parse_output_yes_no(
    document: &Document,
    node: NodeId,
    name: &str,
    forwards_compatible: bool,
) -> Result<Option<bool>, XsltError> {
    let Some(value) = attribute(document, node, name) else {
        return Ok(None);
    };
    match value.as_str() {
        "yes" => Ok(Some(true)),
        "no" => Ok(Some(false)),
        _ if forwards_compatible => Ok(None),
        _ => Err(XsltError::Compile(format!(
            "xsl:output `{name}` must be `yes` or `no`, found `{value}`"
        ))),
    }
}

fn parse_cdata_section_names(
    document: &Document,
    node: NodeId,
    value: &str,
) -> Result<Vec<ExpandedQName>, XsltError> {
    let mut names = Vec::new();
    for token in value.split([' ', '\t', '\r', '\n']) {
        if token.is_empty() {
            continue;
        }
        let name = resolve_qname(document, node, token, "xsl:output cdata-section-elements")?;
        let name = if name.namespace.is_none() {
            let mut default_namespace = None;
            for namespace in document.namespaces(node) {
                if document.local_name(namespace).is_empty() {
                    default_namespace = Some(document.value(namespace).to_owned());
                    break;
                }
            }
            match default_namespace {
                Some(namespace) => ExpandedQName::with_namespace(namespace, name.local),
                None => name,
            }
        } else {
            name
        };
        if !names.contains(&name) {
            names.push(name);
        }
    }
    Ok(names)
}

fn merge_output_profile(mut declarations: Vec<OutputDeclaration>) -> OutputProfile {
    declarations
        .sort_by_key(|declaration| (declaration.import_precedence, declaration.document_order));
    let mut merged = OutputProfile::default();
    for declaration in declarations {
        let profile = declaration.profile;
        if profile.method.is_some() {
            merged.method = profile.method;
        }
        if profile.version.is_some() {
            merged.version = profile.version;
        }
        if profile.encoding.is_some() {
            merged.encoding = profile.encoding;
        }
        if profile.omit_xml_declaration.is_some() {
            merged.omit_xml_declaration = profile.omit_xml_declaration;
        }
        if profile.standalone.is_some() {
            merged.standalone = profile.standalone;
        }
        if profile.doctype_public.is_some() {
            merged.doctype_public = profile.doctype_public;
        }
        if profile.doctype_system.is_some() {
            merged.doctype_system = profile.doctype_system;
        }
        if profile.indent.is_some() {
            merged.indent = profile.indent;
        }
        if profile.media_type.is_some() {
            merged.media_type = profile.media_type;
        }
        for name in profile.cdata_section_elements {
            if !merged.cdata_section_elements.contains(&name) {
                merged.cdata_section_elements.push(name);
            }
        }
    }
    merged
}

fn merge_global_variables(mut declarations: Vec<GlobalDeclaration>) -> Vec<GlobalBinding> {
    declarations
        .sort_by_key(|declaration| (declaration.import_precedence, declaration.document_order));
    let mut merged: Vec<GlobalBinding> = Vec::new();
    for declaration in declarations {
        if let Some(binding) = merged
            .iter_mut()
            .find(|binding| binding.name == declaration.binding.name)
        {
            *binding = declaration.binding;
        } else {
            merged.push(declaration.binding);
        }
    }
    merged
}

type Step33Compiled = (
    Vec<KeyDefinition>,
    Vec<SpaceRule>,
    Vec<AttributeSetDefinition>,
    Vec<DecimalFormat>,
    HashMap<Option<String>, NamespaceAlias>,
);

fn compile_step33_declarations(
    declarations: &[Step33Declaration],
) -> Result<Step33Compiled, XsltError> {
    let mut keys = Vec::new();
    let mut space_rules = Vec::new();
    let mut attribute_sets = Vec::new();
    let mut decimal_declarations = Vec::new();
    // Stylesheet namespace -> (import precedence, document order, alias).
    let mut aliases: HashMap<Option<String>, (u64, u64, NamespaceAlias)> = HashMap::new();

    for declaration in declarations {
        let document = &declaration.document;
        let node = declaration.node;
        if !is_xsl(document, node, document.local_name(node)) {
            continue;
        }
        let local = document.local_name(node);
        match local {
            "key" => {
                let namespaces = namespace_bindings(document, node);
                let name = resolve_qname(
                    document,
                    node,
                    &required_attribute(document, node, "name")?,
                    "xsl:key name",
                )?;
                let match_source = required_attribute(document, node, "match")?;
                if contains_variable_reference(&match_source) {
                    return Err(XsltError::Compile(
                        "variable references are not allowed in xsl:key match patterns".to_owned(),
                    ));
                }
                let pattern = parse_pattern(document, node, &match_source)?;
                let use_source = required_attribute(document, node, "use")?;
                if contains_variable_reference(&use_source) {
                    return Err(XsltError::Compile(
                        "variable references are not allowed in xsl:key use expressions".to_owned(),
                    ));
                }
                let use_expression =
                    CompiledExpression::compile(&use_source, declaration.forwards_compatible)?;
                keys.push(KeyDefinition {
                    name,
                    pattern,
                    use_expression,
                    namespaces,
                });
            }
            "strip-space" | "preserve-space" => {
                let namespaces = namespace_bindings(document, node);
                let tokens = required_attribute(document, node, "elements")?;
                for token in xml_whitespace_tokens(&tokens) {
                    let test = if token == "*" {
                        SpaceNameTest::Any
                    } else if let Some(prefix) = token.strip_suffix(":*") {
                        let namespace = namespaces.get(prefix).ok_or_else(|| {
                            XsltError::Compile(format!(
                                "unbound prefix `{prefix}` in xsl:{local} elements"
                            ))
                        })?;
                        SpaceNameTest::Namespace(namespace.clone())
                    } else {
                        SpaceNameTest::Name(resolve_qname(
                            document,
                            node,
                            token,
                            "xsl:strip-space/preserve-space elements",
                        )?)
                    };
                    space_rules.push(SpaceRule {
                        test,
                        preserve: local == "preserve-space",
                        import_precedence: declaration.import_precedence,
                        document_order: declaration.document_order,
                    });
                }
            }
            "attribute-set" => {
                let name = resolve_qname(
                    document,
                    node,
                    &required_attribute(document, node, "name")?,
                    "xsl:attribute-set name",
                )?;
                let uses = attribute(document, node, "use-attribute-sets")
                    .unwrap_or_default()
                    .split([' ', '\t', '\r', '\n'])
                    .filter(|token| !token.is_empty())
                    .map(|token| resolve_qname(document, node, token, "use-attribute-sets"))
                    .collect::<Result<Vec<_>, _>>()?;
                let body = compile_children(document, node, declaration.forwards_compatible)?;
                for child in &body {
                    match child {
                        TemplateNode::Text(text) if text.chars().all(char::is_whitespace) => {}
                        TemplateNode::Instruction { local_name, .. }
                            if local_name == "attribute" => {}
                        _ => {
                            return Err(XsltError::Compile(
                                "xsl:attribute-set may contain only xsl:attribute children"
                                    .to_owned(),
                            ))
                        }
                    }
                }
                attribute_sets.push(AttributeSetDefinition {
                    name,
                    uses,
                    body,
                    module: declaration.module,
                });
            }
            "decimal-format" => decimal_declarations.push(declaration.clone()),
            "namespace-alias" => {
                let namespaces = namespace_bindings(document, node);
                let stylesheet_namespace = alias_prefix_namespace(
                    &namespaces,
                    &required_attribute(document, node, "stylesheet-prefix")?,
                    "stylesheet-prefix",
                )?;
                let result_prefix = required_attribute(document, node, "result-prefix")?;
                let result_namespace =
                    alias_prefix_namespace(&namespaces, &result_prefix, "result-prefix")?;
                let alias = NamespaceAlias {
                    result_namespace,
                    result_prefix: if result_prefix == "#default" {
                        String::new()
                    } else {
                        result_prefix
                    },
                };
                // The highest import precedence wins; at equal precedence the
                // later declaration wins (the recovery XSLT 1.0 §7.1.1 allows).
                let rank = (declaration.import_precedence, declaration.document_order);
                let replace = aliases
                    .get(&stylesheet_namespace)
                    .map_or(true, |(precedence, order, _)| rank >= (*precedence, *order));
                if replace {
                    aliases.insert(stylesheet_namespace, (rank.0, rank.1, alias));
                }
            }
            _ => {}
        }
    }

    validate_attribute_set_cycles(&attribute_sets)?;
    let decimal_formats = merge_decimal_formats(&decimal_declarations)?;
    let namespace_aliases = aliases
        .into_iter()
        .map(|(namespace, (_, _, alias))| (namespace, alias))
        .collect();
    Ok((
        keys,
        space_rules,
        attribute_sets,
        decimal_formats,
        namespace_aliases,
    ))
}

/// The namespace an `xsl:namespace-alias` prefix stands for. `#default` is
/// the default namespace, or the null namespace (`None`) when there is none;
/// any other prefix must be declared on or above the declaration.
fn alias_prefix_namespace(
    namespaces: &HashMap<String, String>,
    prefix: &str,
    attribute_name: &str,
) -> Result<Option<String>, XsltError> {
    if prefix == "#default" {
        return Ok(namespaces.get("").filter(|uri| !uri.is_empty()).cloned());
    }
    namespaces
        .get(prefix)
        .filter(|_| !prefix.is_empty())
        .cloned()
        .map(Some)
        .ok_or_else(|| {
            XsltError::Compile(format!(
                "xsl:namespace-alias {attribute_name} `{prefix}` is not a declared namespace prefix"
            ))
        })
}

fn contains_variable_reference(source: &str) -> bool {
    let mut quote = None;
    for ch in source.chars() {
        if let Some(active) = quote {
            if ch == active {
                quote = None;
            }
        } else if matches!(ch, '\'' | '"') {
            quote = Some(ch);
        } else if ch == '$' {
            return true;
        }
    }
    false
}

fn xml_whitespace_tokens(source: &str) -> impl Iterator<Item = &str> {
    source
        .split([' ', '\t', '\r', '\n'])
        .filter(|token| !token.is_empty())
}

fn validate_attribute_set_cycles(sets: &[AttributeSetDefinition]) -> Result<(), XsltError> {
    fn visit(
        name: &ExpandedQName,
        sets: &[AttributeSetDefinition],
        active: &mut Vec<ExpandedQName>,
        visited: &mut Vec<ExpandedQName>,
    ) -> Result<(), XsltError> {
        if active.contains(name) {
            return Err(XsltError::Compile(format!(
                "circular xsl:attribute-set reference involving `{}`",
                name.local
            )));
        }
        if visited.contains(name) {
            return Ok(());
        }
        active.push(name.clone());
        for set in sets.iter().filter(|set| &set.name == name) {
            for dependency in &set.uses {
                visit(dependency, sets, active, visited)?;
            }
        }
        active.pop();
        visited.push(name.clone());
        Ok(())
    }

    let mut visited = Vec::new();
    for set in sets {
        visit(&set.name, sets, &mut Vec::new(), &mut visited)?;
    }
    Ok(())
}

fn merge_decimal_formats(
    declarations: &[Step33Declaration],
) -> Result<Vec<DecimalFormat>, XsltError> {
    #[derive(Debug, Clone)]
    struct FieldValue<T> {
        precedence: Option<u64>,
        value: T,
    }
    #[derive(Debug, Clone)]
    struct Merged {
        name: Option<ExpandedQName>,
        decimal_separator: FieldValue<char>,
        grouping_separator: FieldValue<char>,
        infinity: FieldValue<String>,
        minus_sign: FieldValue<char>,
        nan: FieldValue<String>,
        percent: FieldValue<char>,
        per_mille: FieldValue<char>,
        zero_digit: FieldValue<char>,
        digit: FieldValue<char>,
        pattern_separator: FieldValue<char>,
    }
    fn initial(name: Option<ExpandedQName>) -> Merged {
        fn field<T>(value: T) -> FieldValue<T> {
            FieldValue {
                precedence: None,
                value,
            }
        }
        Merged {
            name,
            decimal_separator: field('.'),
            grouping_separator: field(','),
            infinity: field("Infinity".to_owned()),
            minus_sign: field('-'),
            nan: field("NaN".to_owned()),
            percent: field('%'),
            per_mille: field('‰'),
            zero_digit: field('0'),
            digit: field('#'),
            pattern_separator: field(';'),
        }
    }
    fn set_field<T: Clone + PartialEq>(
        field: &mut FieldValue<T>,
        precedence: u64,
        value: T,
        attr_name: &str,
    ) -> Result<(), XsltError> {
        if field.precedence == Some(precedence) && field.value != value {
            return Err(XsltError::Compile(format!(
                "conflicting xsl:decimal-format `{attr_name}` values at equal import precedence"
            )));
        }
        if field
            .precedence
            .map_or(true, |existing| precedence >= existing)
        {
            field.precedence = Some(precedence);
            field.value = value;
        }
        Ok(())
    }
    fn parse_char(value: &str, name: &str) -> Result<char, XsltError> {
        let mut chars = value.chars();
        let character = chars.next().ok_or_else(|| {
            XsltError::Compile(format!(
                "xsl:decimal-format `{name}` must contain one character"
            ))
        })?;
        if chars.next().is_some() {
            return Err(XsltError::Compile(format!(
                "xsl:decimal-format `{name}` must contain one character"
            )));
        }
        Ok(character)
    }

    let mut merged: Vec<Merged> = Vec::new();
    let mut sorted = declarations
        .iter()
        .filter(|declaration| is_xsl(&declaration.document, declaration.node, "decimal-format"))
        .collect::<Vec<_>>();
    sorted.sort_by_key(|declaration| (declaration.import_precedence, declaration.document_order));
    for declaration in sorted {
        let document = &declaration.document;
        let node = declaration.node;
        let name = attribute(document, node, "name")
            .map(|value| resolve_qname(document, node, &value, "xsl:decimal-format name"))
            .transpose()?;
        let index = merged
            .iter()
            .position(|entry| entry.name == name)
            .unwrap_or_else(|| {
                merged.push(initial(name.clone()));
                merged.len() - 1
            });
        let entry = &mut merged[index];
        let precedence = declaration.import_precedence;
        macro_rules! char_field {
            ($xml:literal, $field:ident) => {
                if let Some(value) = attribute(document, node, $xml) {
                    set_field(
                        &mut entry.$field,
                        precedence,
                        parse_char(&value, $xml)?,
                        $xml,
                    )?;
                }
            };
        }
        macro_rules! string_field {
            ($xml:literal, $field:ident) => {
                if let Some(value) = attribute(document, node, $xml) {
                    set_field(&mut entry.$field, precedence, value, $xml)?;
                }
            };
        }
        char_field!("decimal-separator", decimal_separator);
        char_field!("grouping-separator", grouping_separator);
        string_field!("infinity", infinity);
        char_field!("minus-sign", minus_sign);
        string_field!("NaN", nan);
        char_field!("percent", percent);
        char_field!("per-mille", per_mille);
        char_field!("zero-digit", zero_digit);
        char_field!("digit", digit);
        char_field!("pattern-separator", pattern_separator);
    }
    if !merged.iter().any(|entry| entry.name.is_none()) {
        merged.push(initial(None));
    }
    Ok(merged
        .into_iter()
        .map(|entry| DecimalFormat {
            name: entry.name,
            decimal_separator: entry.decimal_separator.value,
            grouping_separator: entry.grouping_separator.value,
            infinity: entry.infinity.value,
            minus_sign: entry.minus_sign.value,
            nan: entry.nan.value,
            percent: entry.percent.value,
            per_mille: entry.per_mille.value,
            zero_digit: entry.zero_digit.value,
            digit: entry.digit.value,
            pattern_separator: entry.pattern_separator.value,
        })
        .collect())
}

fn compile_template(
    document: &Document,
    node: NodeId,
    forwards_compatible: bool,
    precedence: u64,
    module: usize,
    next_document_order: &mut u64,
    rules: &mut Vec<TemplateRule>,
) -> Result<(), XsltError> {
    validate_instruction_attributes(document, node, "template", forwards_compatible)?;
    let match_source = attribute(document, node, "match");
    let raw_name = attribute(document, node, "name");
    let raw_mode = attribute(document, node, "mode");
    if match_source.is_none() && raw_name.is_none() {
        return Err(XsltError::Compile(
            "xsl:template requires a match or name attribute".to_owned(),
        ));
    }
    if raw_mode.is_some() && match_source.is_none() {
        return Err(XsltError::Compile(
            "xsl:template cannot specify mode without match".to_owned(),
        ));
    }
    if attribute(document, node, "priority").is_some() && match_source.is_none() {
        return Err(XsltError::Compile(
            "xsl:template cannot specify priority without match".to_owned(),
        ));
    }
    let name = match &raw_name {
        Some(value) => Some(resolve_qname(document, node, value, "xsl:template name")?),
        None => None,
    };
    let mode = match &raw_mode {
        Some(value) => Some(resolve_qname(document, node, value, "xsl:template mode")?),
        None => None,
    };

    let explicit_priority = match attribute(document, node, "priority") {
        Some(value) => Some(
            value
                .parse::<f64>()
                .ok()
                .filter(|number| number.is_finite())
                .ok_or_else(|| {
                    XsltError::Compile(format!("invalid xsl:template priority `{value}`"))
                })?,
        ),
        None => None,
    };
    let body = compile_children(document, node, forwards_compatible)?;
    if let Some(pattern_source) = match_source {
        let pattern = parse_pattern(document, node, &pattern_source)?;
        let priorities = pattern.default_priorities();
        for (index, default_priority) in priorities.into_iter().enumerate() {
            let branch = pattern
                .single_branch(index)
                .expect("branch index came from pattern");
            rules.push(TemplateRule {
                pattern: Some(branch),
                priority: explicit_priority.unwrap_or(default_priority),
                import_precedence: precedence,
                document_order: *next_document_order,
                mode: mode.clone(),
                name: name.clone(),
                body: body.clone(),
                module,
            });
            *next_document_order = next_document_order.saturating_add(1);
        }
    } else {
        rules.push(TemplateRule {
            pattern: None,
            priority: 0.0,
            import_precedence: precedence,
            document_order: *next_document_order,
            mode,
            name,
            body,
            module,
        });
        *next_document_order = next_document_order.saturating_add(1);
    }
    Ok(())
}

fn compile_children(
    document: &Document,
    parent: NodeId,
    forwards_compatible: bool,
) -> Result<Vec<TemplateNode>, XsltError> {
    let mut nodes = Vec::new();
    let preserve_whitespace = stylesheet_preserves_whitespace(document, parent);
    // Comments and processing instructions are dropped from the stylesheet
    // before whitespace stripping, so text on either side of one is a single
    // run, and only a run that is all whitespace is stripped.
    let mut text_run: Option<String> = None;
    for child in document.children(parent) {
        match document.kind(child) {
            NodeKind::Text => text_run
                .get_or_insert_with(String::new)
                .push_str(document.value(child)),
            NodeKind::Element => {
                push_stylesheet_text(&mut nodes, text_run.take(), preserve_whitespace);
                nodes.push(compile_element(document, child, forwards_compatible)?);
            }
            NodeKind::Comment
            | NodeKind::ProcessingInstruction
            | NodeKind::Root
            | NodeKind::Attribute
            | NodeKind::Namespace => {}
        }
    }
    push_stylesheet_text(&mut nodes, text_run.take(), preserve_whitespace);
    Ok(nodes)
}

/// Adds one merged run of stylesheet text, unless it is whitespace only and
/// whitespace is not preserved here (XSLT 1.0 section 3.4).
fn push_stylesheet_text(nodes: &mut Vec<TemplateNode>, text: Option<String>, preserve: bool) {
    let Some(text) = text else {
        return;
    };
    let whitespace_only = text
        .chars()
        .all(|character| matches!(character, ' ' | '\t' | '\r' | '\n'));
    if !whitespace_only || preserve {
        nodes.push(TemplateNode::Text(text));
    }
}

fn stylesheet_preserves_whitespace(document: &Document, parent: NodeId) -> bool {
    if is_xsl(document, parent, "text") {
        return true;
    }

    let mut current = Some(parent);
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

fn compile_element(
    document: &Document,
    node: NodeId,
    inherited_forwards_compatible: bool,
) -> Result<TemplateNode, XsltError> {
    let namespace = document.namespace_uri(node).map(str::to_owned);
    if namespace.as_deref() == Some(XSLT_NAMESPACE_URI) {
        let local = document.local_name(node);
        if !is_known_instruction(local) {
            if !inherited_forwards_compatible {
                return Err(XsltError::Compile(format!(
                    "unknown XSLT instruction `{local}` in a template"
                )));
            }
            let mut fallbacks = Vec::new();
            for child in element_children(document, node) {
                if is_xsl(document, child, "fallback") {
                    fallbacks.push(compile_children(
                        document,
                        child,
                        inherited_forwards_compatible,
                    )?);
                }
            }
            return Ok(TemplateNode::ForwardCompatibleUnknown {
                local_name: local.to_owned(),
                fallbacks,
            });
        }
        validate_instruction_attributes(document, node, local, inherited_forwards_compatible)?;
        validate_required_attributes(document, node, local)?;
        let namespaces = Arc::new(namespace_bindings(document, node));
        let attributes =
            compile_attributes(document, node, local, false, inherited_forwards_compatible)?;
        let children = compile_children(document, node, inherited_forwards_compatible)?;
        validate_empty_content(local, &children, inherited_forwards_compatible)?;
        if matches!(local, "apply-templates" | "for-each") {
            validate_sort_order(local, &children)?;
        }
        return Ok(TemplateNode::Instruction {
            local_name: local.to_owned(),
            namespaces,
            attributes,
            children,
        });
    }

    if namespace
        .as_deref()
        .is_some_and(|uri| is_extension_element(document, node, uri))
    {
        // XSLT 1.0 section 14.1: this engine implements no extension
        // elements, so only the element's `xsl:fallback` children run. With
        // none, instantiating it is an error, as for an unknown instruction.
        let mut fallbacks = Vec::new();
        for child in element_children(document, node) {
            if is_xsl(document, child, "fallback") {
                fallbacks.push(compile_children(
                    document,
                    child,
                    inherited_forwards_compatible,
                )?);
            }
        }
        return Ok(TemplateNode::ForwardCompatibleUnknown {
            local_name: document.local_name(node).to_owned(),
            fallbacks,
        });
    }

    let local_name = document.local_name(node).to_owned();
    let forwards_compatible = literal_result_fcp(document, node, inherited_forwards_compatible);
    validate_literal_result_attributes(document, node, forwards_compatible)?;
    let namespaces = Arc::new(namespace_bindings(document, node));
    let attributes = compile_attributes(document, node, &local_name, true, forwards_compatible)?;
    let attribute_sets = xsl_attribute(document, node, "use-attribute-sets")
        .unwrap_or_default()
        .split([' ', '\t', '\r', '\n'])
        .filter(|token| !token.is_empty())
        .map(|token| resolve_qname(document, node, token, "xsl:use-attribute-sets"))
        .collect::<Result<Vec<_>, _>>()?;
    let children = compile_children(document, node, forwards_compatible)?;
    let result_namespaces = literal_result_namespaces(document, node);
    Ok(TemplateNode::LiteralElement {
        namespace,
        local_name,
        namespaces,
        result_namespaces,
        attribute_sets,
        attributes,
        children,
    })
}

/// XSLT 1.0 gives `xsl:apply-imports` (section 5.6), `xsl:value-of` (7.6.1),
/// `xsl:number` (7.7), `xsl:sort` (10) and `xsl:copy-of` (11.3) empty
/// content, so a child element or text other than whitespace is an error.
///
/// In forwards-compatible mode only `xsl:copy-of` and `xsl:number` are
/// checked, because later XSLT versions let the other three have content and
/// a stylesheet written for them must still compile here.
fn validate_empty_content(
    local: &str,
    children: &[TemplateNode],
    forwards_compatible: bool,
) -> Result<(), XsltError> {
    let must_be_empty = if forwards_compatible {
        matches!(local, "copy-of" | "number")
    } else {
        matches!(
            local,
            "apply-imports" | "value-of" | "copy-of" | "number" | "sort"
        )
    };
    let has_content = children.iter().any(|child| {
        !matches!(child, TemplateNode::Text(text)
            if text.chars().all(|character| matches!(character, ' ' | '\t' | '\r' | '\n')))
    });
    if must_be_empty && has_content {
        return Err(XsltError::Compile(format!("xsl:{local} must be empty")));
    }
    Ok(())
}

fn validate_sort_order(owner: &str, children: &[TemplateNode]) -> Result<(), XsltError> {
    let mut seen_non_sort = false;
    for child in children {
        match child {
            TemplateNode::Text(text)
                if text
                    .chars()
                    .all(|character| matches!(character, ' ' | '\t' | '\r' | '\n')) => {}
            TemplateNode::Instruction { local_name, .. } if local_name == "sort" => {
                if seen_non_sort {
                    return Err(XsltError::Compile(format!(
                        "xsl:sort must precede other children of xsl:{owner}"
                    )));
                }
            }
            _ => seen_non_sort = true,
        }
    }
    Ok(())
}

fn compile_attributes(
    document: &Document,
    element: NodeId,
    element_name: &str,
    literal_result: bool,
    forwards_compatible: bool,
) -> Result<Vec<CompiledAttribute>, XsltError> {
    let mut result = Vec::new();
    for attribute_node in document.attributes(element) {
        let namespace = document.namespace_uri(attribute_node).map(str::to_owned);
        let local_name = document.local_name(attribute_node).to_owned();
        let value = document.value(attribute_node).to_owned();
        if !literal_result
            && namespace.is_none()
            && !allowed_attributes(element_name).contains(&local_name.as_str())
            && forwards_compatible
        {
            continue;
        }
        if namespace.as_deref() == Some(XSLT_NAMESPACE_URI) {
            if literal_result
                && matches!(
                    local_name.as_str(),
                    "version"
                        | "use-attribute-sets"
                        | "extension-element-prefixes"
                        | "exclude-result-prefixes"
                )
            {
                continue;
            }
            if forwards_compatible {
                continue;
            }
            return Err(XsltError::Compile(format!(
                "disallowed XSLT-namespaced attribute `xsl:{local_name}`"
            )));
        }
        if literal_result && namespace.as_deref() != Some(XML_NAMESPACE_URI) {
            result.push(CompiledAttribute {
                namespace,
                local_name,
                value: compile_avt(&value, forwards_compatible)?,
            });
            continue;
        }
        let compiled = if is_expression_attribute(element_name, &local_name) {
            CompiledAttributeValue::Expression(CompiledExpression::compile(
                &value,
                forwards_compatible,
            )?)
        } else if is_pattern_attribute(element_name, &local_name) {
            CompiledAttributeValue::Pattern(parse_pattern(document, element, &value)?)
        } else if is_avt_attribute(element_name, &local_name) {
            compile_avt(&value, forwards_compatible)?
        } else {
            CompiledAttributeValue::Literal(value)
        };
        result.push(CompiledAttribute {
            namespace,
            local_name,
            value: compiled,
        });
    }
    Ok(result)
}

fn compile_avt(
    source: &str,
    forwards_compatible: bool,
) -> Result<CompiledAttributeValue, XsltError> {
    let parts = parse_avt(source).map_err(|error| XsltError::InvalidAvt(error.to_string()))?;
    let compiled = parts
        .into_iter()
        .map(|part| match part {
            AvtPart::Literal(text) => Ok(CompiledAvtPart::Literal(text)),
            AvtPart::Expression(source) => Ok(CompiledAvtPart::Expression(
                CompiledExpression::compile(&source, forwards_compatible)?,
            )),
        })
        .collect::<Result<Vec<_>, XsltError>>()?;
    Ok(CompiledAttributeValue::Avt(compiled))
}

fn validate_expression_attributes(
    document: &Document,
    node: NodeId,
    element_name: &str,
    forwards_compatible: bool,
) -> Result<(), XsltError> {
    for attribute_name in ["select", "test", "use", "value"] {
        if !is_expression_attribute(element_name, attribute_name) {
            continue;
        }
        if let Some(expression) = attribute(document, node, attribute_name) {
            let _ = CompiledExpression::compile(&expression, forwards_compatible)?;
        }
    }
    for attribute_name in ["match", "count", "from"] {
        if is_pattern_attribute(element_name, attribute_name) {
            if let Some(pattern) = attribute(document, node, attribute_name) {
                let _ = parse_pattern(document, node, &pattern)?;
            }
        }
    }
    Ok(())
}

fn parse_pattern(document: &Document, node: NodeId, source: &str) -> Result<Pattern, XsltError> {
    Pattern::parse_with_namespaces(source, &namespace_bindings(document, node))
        .map_err(|error| XsltError::InvalidPattern(error.to_string()))
}

fn namespace_bindings(document: &Document, node: NodeId) -> HashMap<String, String> {
    let mut bindings = HashMap::new();
    for namespace in document.namespaces(node) {
        let prefix = document.local_name(namespace);
        bindings.insert(prefix.to_owned(), document.value(namespace).to_owned());
    }
    bindings
}

fn validate_root_attributes(document: &Document, info: RootInfo) -> Result<(), XsltError> {
    let root = info.root;
    if info.simplified {
        return validate_literal_result_attributes(document, root, info.forwards_compatible);
    }
    let allowed = &[
        "version",
        "id",
        "extension-element-prefixes",
        "exclude-result-prefixes",
    ][..];
    validate_attributes(document, root, allowed, info.forwards_compatible)
}

fn validate_literal_result_attributes(
    document: &Document,
    element: NodeId,
    forwards_compatible: bool,
) -> Result<(), XsltError> {
    for attribute_node in document.attributes(element) {
        if document.namespace_uri(attribute_node) != Some(XSLT_NAMESPACE_URI) {
            continue;
        }
        match document.local_name(attribute_node) {
            "version"
            | "use-attribute-sets"
            | "extension-element-prefixes"
            | "exclude-result-prefixes" => {}
            other if forwards_compatible => {
                let _ = other;
            }
            other => {
                return Err(XsltError::Compile(format!(
                    "disallowed attribute `xsl:{other}` on literal result element"
                )));
            }
        }
    }
    Ok(())
}

fn validate_instruction_attributes(
    document: &Document,
    element: NodeId,
    element_name: &str,
    forwards_compatible: bool,
) -> Result<(), XsltError> {
    let allowed = allowed_attributes(element_name);
    validate_attributes(document, element, allowed, forwards_compatible)
}

fn validate_required_attributes(
    document: &Document,
    element: NodeId,
    name: &str,
) -> Result<(), XsltError> {
    let required: &[&str] = match name {
        "include" | "import" => &["href"],
        "call-template" | "with-param" | "param" | "variable" | "attribute-set" => &["name"],
        "value-of" | "copy-of" | "for-each" => &["select"],
        "if" | "when" => &["test"],
        "element" | "attribute" | "processing-instruction" => &["name"],
        "key" => &["name", "match", "use"],
        "strip-space" | "preserve-space" => &["elements"],
        "namespace-alias" => &["stylesheet-prefix", "result-prefix"],
        _ => &[],
    };
    for attribute_name in required {
        if attribute(document, element, attribute_name).is_none() {
            return Err(XsltError::Compile(format!(
                "xsl:{name} is missing required `{attribute_name}`"
            )));
        }
    }
    Ok(())
}

fn validate_attributes(
    document: &Document,
    element: NodeId,
    allowed: &[&str],
    forwards_compatible: bool,
) -> Result<(), XsltError> {
    for attribute_node in document.attributes(element) {
        let namespace = document.namespace_uri(attribute_node);
        if namespace.is_some_and(|namespace| namespace != XSLT_NAMESPACE_URI) {
            continue;
        }
        let local = document.local_name(attribute_node);
        if namespace == Some(XSLT_NAMESPACE_URI) {
            if forwards_compatible {
                continue;
            }
            return Err(XsltError::Compile(format!(
                "XSLT-namespaced attribute `{local}` is not allowed here"
            )));
        }
        if !allowed.contains(&local) && !forwards_compatible {
            return Err(XsltError::Compile(format!(
                "unknown or disallowed attribute `{local}`"
            )));
        }
    }
    Ok(())
}

fn allowed_attributes(element: &str) -> &'static [&'static str] {
    match element {
        "stylesheet" | "transform" => &[
            "version",
            "id",
            "extension-element-prefixes",
            "exclude-result-prefixes",
        ],
        "import" | "include" => &["href"],
        "template" => &["match", "name", "priority", "mode"],
        "apply-templates" => &["select", "mode"],
        "apply-imports" | "choose" | "otherwise" | "fallback" | "comment" => &[],
        "copy" => &["use-attribute-sets"],
        "call-template" => &["name"],
        "with-param" | "param" | "variable" => &["name", "select"],
        "value-of" => &["select", "disable-output-escaping"],
        "copy-of" | "for-each" => &["select"],
        "if" | "when" => &["test"],
        "sort" => &["select", "lang", "data-type", "order", "case-order"],
        "element" => &["name", "namespace", "use-attribute-sets"],
        "attribute" => &["name", "namespace"],
        "text" => &["disable-output-escaping"],
        "processing-instruction" => &["name"],
        "number" => &[
            "level",
            "count",
            "from",
            "value",
            "format",
            "lang",
            "letter-value",
            "grouping-separator",
            "grouping-size",
        ],
        "message" => &["terminate"],
        "key" => &["name", "match", "use"],
        "strip-space" | "preserve-space" => &["elements"],
        "output" => &[
            "method",
            "version",
            "encoding",
            "omit-xml-declaration",
            "standalone",
            "doctype-public",
            "doctype-system",
            "cdata-section-elements",
            "indent",
            "media-type",
        ],
        "attribute-set" => &["name", "use-attribute-sets"],
        "namespace-alias" => &["stylesheet-prefix", "result-prefix"],
        "decimal-format" => &[
            "name",
            "decimal-separator",
            "grouping-separator",
            "infinity",
            "minus-sign",
            "NaN",
            "percent",
            "per-mille",
            "zero-digit",
            "digit",
            "pattern-separator",
        ],
        _ => &[],
    }
}

fn is_expression_attribute(element: &str, attribute: &str) -> bool {
    match attribute {
        "select" => matches!(
            element,
            "value-of"
                | "copy-of"
                | "apply-templates"
                | "for-each"
                | "variable"
                | "param"
                | "with-param"
                | "sort"
        ),
        "test" => matches!(element, "if" | "when"),
        "use" => element == "key",
        "value" => element == "number",
        _ => false,
    }
}

fn is_pattern_attribute(element: &str, attribute: &str) -> bool {
    matches!(
        (element, attribute),
        ("template", "match") | ("key", "match") | ("number", "count" | "from")
    )
}

fn is_avt_attribute(element: &str, attribute: &str) -> bool {
    matches!(
        (element, attribute),
        ("element", "name" | "namespace")
            | ("attribute", "name" | "namespace")
            | ("processing-instruction", "name")
            | (
                "number",
                "format" | "lang" | "letter-value" | "grouping-separator" | "grouping-size"
            )
            | ("sort", "lang" | "data-type" | "order" | "case-order")
    )
}

fn is_known_instruction(local: &str) -> bool {
    matches!(
        local,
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

fn is_known_top_level(local: &str) -> bool {
    matches!(
        local,
        "template"
            | "attribute-set"
            | "decimal-format"
            | "import"
            | "include"
            | "key"
            | "namespace-alias"
            | "output"
            | "param"
            | "preserve-space"
            | "strip-space"
            | "variable"
    )
}

fn stylesheet_root(document: &Document, root: NodeId) -> Result<RootInfo, XsltError> {
    if document.kind(root) != NodeKind::Element {
        return Err(XsltError::Compile(
            "stylesheet root is not an element".to_owned(),
        ));
    }
    let namespace = document.namespace_uri(root);
    if namespace == Some(XSLT_NAMESPACE_URI)
        && matches!(document.local_name(root), "stylesheet" | "transform")
    {
        let version = attribute(document, root, "version").ok_or_else(|| {
            XsltError::Compile("xsl:stylesheet/xsl:transform is missing version".to_owned())
        })?;
        return Ok(RootInfo {
            root,
            forwards_compatible: version_is_forward_compatible(&version),
            simplified: false,
        });
    }

    if namespace == Some(XSLT_NAMESPACE_URI) {
        return Err(XsltError::Compile(format!(
            "unknown XSLT stylesheet root `{}`",
            document.local_name(root)
        )));
    }
    let version = xsl_attribute(document, root, "version").ok_or_else(|| {
        XsltError::Compile("literal-result stylesheet is missing xsl:version".to_owned())
    })?;
    Ok(RootInfo {
        root,
        forwards_compatible: version_is_forward_compatible(&version),
        simplified: true,
    })
}

fn version_is_forward_compatible(version: &str) -> bool {
    match version.trim().parse::<f64>() {
        Ok(number) => number != 1.0,
        Err(_) => true,
    }
}

/// Returns whether `node`, an element outside the XSLT namespace, is an
/// extension element (XSLT 1.0 section 14.1): its namespace `target_ns` is
/// named by an `extension-element-prefixes` attribute on `node` or on one of
/// its ancestors. The attribute is unprefixed on `xsl:stylesheet` and
/// `xsl:transform`, and `xsl:extension-element-prefixes` on any other
/// element. Each prefix is resolved against the namespaces in scope on the
/// element that carries the attribute, with `#default` naming the default
/// namespace.
fn is_extension_element(document: &Document, node: NodeId, target_ns: &str) -> bool {
    let mut current = Some(node);
    while let Some(element) = current {
        if document.kind(element) == NodeKind::Element {
            let prefixes = if is_xsl(document, element, "stylesheet")
                || is_xsl(document, element, "transform")
            {
                attribute(document, element, "extension-element-prefixes")
            } else {
                xsl_attribute(document, element, "extension-element-prefixes")
            };
            if let Some(prefixes) = prefixes {
                let bindings = namespace_bindings(document, element);
                let declared = prefixes
                    .split([' ', '\t', '\r', '\n'])
                    .filter(|token| !token.is_empty())
                    .map(|token| if token == "#default" { "" } else { token })
                    .any(|prefix| bindings.get(prefix).is_some_and(|uri| uri == target_ns));
                if declared {
                    return true;
                }
            }
        }
        current = document.parent(element);
    }
    false
}

/// XSLT 1.0 section 7.1.1: the namespace nodes a literal result element
/// copies to the result. Every in-scope namespace is copied except the XSLT
/// namespace and the namespaces that `exclude-result-prefixes` or
/// `extension-element-prefixes` name on the `xsl:stylesheet` element, or that
/// `xsl:exclude-result-prefixes` or `xsl:extension-element-prefixes` name on
/// this literal result element or a literal result element around it.
fn literal_result_namespaces(document: &Document, node: NodeId) -> Vec<(String, String)> {
    let mut excluded = HashSet::from([XSLT_NAMESPACE_URI.to_owned()]);
    let mut current = Some(node);
    while let Some(element) = current {
        if document.kind(element) == NodeKind::Element {
            let is_stylesheet =
                is_xsl(document, element, "stylesheet") || is_xsl(document, element, "transform");
            let is_literal = document.namespace_uri(element) != Some(XSLT_NAMESPACE_URI);
            if is_stylesheet || is_literal {
                let bindings = namespace_bindings(document, element);
                for name in ["exclude-result-prefixes", "extension-element-prefixes"] {
                    let prefixes = if is_stylesheet {
                        attribute(document, element, name)
                    } else {
                        xsl_attribute(document, element, name)
                    };
                    let Some(prefixes) = prefixes else {
                        continue;
                    };
                    for token in prefixes
                        .split([' ', '\t', '\r', '\n'])
                        .filter(|token| !token.is_empty())
                    {
                        let prefix = if token == "#default" { "" } else { token };
                        if let Some(uri) = bindings.get(prefix) {
                            excluded.insert(uri.clone());
                        }
                    }
                }
            }
        }
        current = document.parent(element);
    }
    let mut copied: Vec<(String, String)> = namespace_bindings(document, node)
        .into_iter()
        .filter(|(prefix, uri)| prefix != "xml" && !uri.is_empty() && !excluded.contains(uri))
        .collect();
    copied.sort();
    copied
}

fn literal_result_fcp(document: &Document, node: NodeId, inherited: bool) -> bool {
    xsl_attribute(document, node, "version")
        .map(|version| version_is_forward_compatible(&version))
        .unwrap_or(inherited)
}

fn validate_import_order(document: &Document, root: NodeId) -> Result<(), XsltError> {
    let mut seen_non_import = false;
    for child in element_children(document, root) {
        if is_xsl(document, child, "import") {
            if seen_non_import {
                return Err(XsltError::Compile(
                    "xsl:import must precede every other top-level element".to_owned(),
                ));
            }
        } else {
            seen_non_import = true;
        }
    }
    Ok(())
}

fn required_attribute(document: &Document, node: NodeId, name: &str) -> Result<String, XsltError> {
    attribute(document, node, name).ok_or_else(|| {
        XsltError::Compile(format!("{} is missing `{name}`", document.local_name(node)))
    })
}

fn attribute(document: &Document, node: NodeId, name: &str) -> Option<String> {
    document
        .attribute_by_name(node, name)
        .map(|attribute| document.value(attribute).to_owned())
}

fn xsl_attribute(document: &Document, node: NodeId, name: &str) -> Option<String> {
    document.attributes(node).find_map(|attribute| {
        (document.namespace_uri(attribute) == Some(XSLT_NAMESPACE_URI)
            && document.local_name(attribute) == name)
            .then(|| document.value(attribute).to_owned())
    })
}

fn element_children(document: &Document, parent: NodeId) -> Vec<NodeId> {
    document
        .children(parent)
        .filter(|&node| document.kind(node) == NodeKind::Element)
        .collect()
}

fn is_xsl(document: &Document, node: NodeId, local: &str) -> bool {
    document.namespace_uri(node) == Some(XSLT_NAMESPACE_URI) && document.local_name(node) == local
}

fn resolve_qname(
    document: &Document,
    node: NodeId,
    value: &str,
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
    let valid_second = match second {
        None => true,
        Some(part) => valid_name(part),
    };
    if !valid_name(first) || !valid_second || parts.next().is_some() {
        return Err(XsltError::Compile(format!(
            "invalid QName for {description}: `{value}`"
        )));
    }
    match second {
        None => Ok(ExpandedQName::local(first)),
        Some(local) => {
            if first == "xml" {
                return Ok(ExpandedQName::with_namespace(XML_NAMESPACE_URI, local));
            }
            let bindings = namespace_bindings(document, node);
            let uri = bindings.get(first).ok_or_else(|| {
                XsltError::Compile(format!(
                    "unbound namespace prefix `{first}` for {description}: `{value}`"
                ))
            })?;
            Ok(ExpandedQName::with_namespace(uri.clone(), local))
        }
    }
}

fn parse_xml(source: &str) -> Result<Document, XsltError> {
    crate::documents::parse_xml_text(source)
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use super::{
        CompiledAttributeValue, CompiledExpression, ExpandedQName, OutputMethod, OutputProfile,
        Stylesheet, TemplateNode,
    };
    use crate::{EngineConfig, ResourceLoader, XsltError};

    struct MemoryLoader {
        resources: HashMap<String, String>,
    }

    struct FragmentLoader;

    impl ResourceLoader for FragmentLoader {
        fn load(&self, _uri: &str) -> Result<String, XsltError> {
            panic!("fragment rejection must happen before load")
        }

        fn resolve(&self, _base_uri: Option<&str>, _href: &str) -> Result<String, XsltError> {
            Ok("https://example.test/base.xsl#embedded".to_owned())
        }
    }

    impl ResourceLoader for MemoryLoader {
        fn load(&self, uri: &str) -> Result<String, XsltError> {
            self.resources
                .get(uri)
                .cloned()
                .ok_or_else(|| XsltError::Compile(format!("missing test resource `{uri}`")))
        }
    }

    fn config_with_external_resources() -> EngineConfig {
        EngineConfig {
            allow_external_resources: true,
            ..EngineConfig::secure_defaults()
        }
    }

    #[test]
    fn accepts_xsl_roots_and_simplified_literal_result_stylesheets() {
        for root in ["stylesheet", "transform"] {
            let source = format!(
                "<xsl:{root} version='1.0' xmlns:xsl='http://www.w3.org/1999/XSL/Transform'/>"
            );
            assert!(Stylesheet::compile(&source, &EngineConfig::default()).is_ok());
        }
        let simple = "<html xmlns:xsl='http://www.w3.org/1999/XSL/Transform' xsl:version='1.0'><body/></html>";
        let stylesheet = Stylesheet::compile(simple, &EngineConfig::default()).unwrap();
        assert_eq!(stylesheet.template_rules().len(), 1);
        assert_eq!(
            stylesheet.template_rules()[0]
                .pattern
                .as_ref()
                .unwrap()
                .default_priorities(),
            [0.5]
        );
    }

    #[test]
    fn requires_versions_and_valid_template_shape() {
        let missing = "<xsl:stylesheet xmlns:xsl='http://www.w3.org/1999/XSL/Transform'/>";
        assert!(matches!(
            Stylesheet::compile(missing, &EngineConfig::default()),
            Err(XsltError::Compile(_))
        ));
        let no_match_or_name = "<xsl:stylesheet version='1.0' xmlns:xsl='http://www.w3.org/1999/XSL/Transform'><xsl:template/></xsl:stylesheet>";
        assert!(matches!(
            Stylesheet::compile(no_match_or_name, &EngineConfig::default()),
            Err(XsltError::Compile(_))
        ));
        let mode_without_match = "<xsl:stylesheet version='1.0' xmlns:xsl='http://www.w3.org/1999/XSL/Transform'><xsl:template name='named' mode='m'/></xsl:stylesheet>";
        assert!(matches!(
            Stylesheet::compile(mode_without_match, &EngineConfig::default()),
            Err(XsltError::Compile(_))
        ));
    }

    #[test]
    fn rejects_invalid_copy_of_and_message_doe_and_excludes_named_from_ranked_rules() {
        let bad_copy_of = "<xsl:stylesheet version='1.0' xmlns:xsl='http://www.w3.org/1999/XSL/Transform'><xsl:template match='/'><xsl:copy-of select='.' disable-output-escaping='yes'/></xsl:template></xsl:stylesheet>";
        assert!(matches!(
            Stylesheet::compile(bad_copy_of, &EngineConfig::default()),
            Err(XsltError::Compile(_))
        ));
        let bad_message = "<xsl:stylesheet version='1.0' xmlns:xsl='http://www.w3.org/1999/XSL/Transform'><xsl:template match='/'><xsl:message disable-output-escaping='yes'>hi</xsl:message></xsl:template></xsl:stylesheet>";
        assert!(matches!(
            Stylesheet::compile(bad_message, &EngineConfig::default()),
            Err(XsltError::Compile(_))
        ));

        let mixed = "<xsl:stylesheet version='1.0' xmlns:xsl='http://www.w3.org/1999/XSL/Transform'><xsl:template name='helper'/><xsl:template match='/'/></xsl:stylesheet>";
        let stylesheet = Stylesheet::compile(mixed, &EngineConfig::default()).unwrap();
        assert_eq!(stylesheet.template_rules().len(), 2);
        assert_eq!(stylesheet.ranked_rules(None).len(), 1);
    }

    #[test]
    fn resolves_prefixed_modes_by_expanded_qname() {
        let src = "<xsl:stylesheet version='1.0' xmlns:xsl='http://www.w3.org/1999/XSL/Transform' xmlns:a='urn:m' xmlns:b='urn:m'><xsl:template match='x' mode='a:toc'/><xsl:template match='y' mode='b:toc'/></xsl:stylesheet>";
        let stylesheet = Stylesheet::compile(src, &EngineConfig::default()).unwrap();
        let toc = ExpandedQName::with_namespace("urn:m", "toc");
        assert_eq!(stylesheet.ranked_rules(Some(&toc)).len(), 2);
    }

    #[test]
    fn enforces_import_order_external_policy_and_fragments_before_loading() {
        let out_of_order = "<xsl:stylesheet version='1.0' xmlns:xsl='http://www.w3.org/1999/XSL/Transform'><xsl:template match='/'/><xsl:import href='base.xsl'/></xsl:stylesheet>";
        assert!(matches!(
            Stylesheet::compile(out_of_order, &EngineConfig::default()),
            Err(XsltError::Compile(_))
        ));

        let import = "<xsl:stylesheet version='1.0' xmlns:xsl='http://www.w3.org/1999/XSL/Transform'><xsl:import href='base.xsl'/></xsl:stylesheet>";
        assert!(matches!(
            Stylesheet::compile(import, &EngineConfig::default()),
            Err(XsltError::ExternalResourceDisabled(_))
        ));

        let loader = MemoryLoader {
            resources: HashMap::new(),
        };
        let fragment = import.replace("base.xsl", "base.xsl#embedded");
        assert!(matches!(
            Stylesheet::compile_with_loader(
                &fragment,
                &config_with_external_resources(),
                &loader,
                Some("https://example.test/main.xsl")
            ),
            Err(XsltError::Compile(message)) if message.contains("fragment")
        ));

        assert!(matches!(
            Stylesheet::compile_with_loader(
                import,
                &config_with_external_resources(),
                &FragmentLoader,
                Some("https://example.test/main.xsl")
            ),
            Err(XsltError::Compile(message)) if message.contains("fragment")
        ));

        let allowed_loader = MemoryLoader {
            resources: HashMap::from([(
                "base.xsl".to_owned(),
                "<xsl:stylesheet version='1.0' xmlns:xsl='http://www.w3.org/1999/XSL/Transform'/>"
                    .to_owned(),
            )]),
        };
        assert!(matches!(
            Stylesheet::compile_with_loader(
                import,
                &EngineConfig::default(),
                &allowed_loader,
                None
            ),
            Err(XsltError::ExternalResourceDisabled(_))
        ));
    }

    #[test]
    fn imports_get_lower_precedence_and_cycles_are_rejected() {
        let loader = MemoryLoader {
            resources: HashMap::from([(
                "https://example.test/base.xsl".to_owned(),
                "<xsl:stylesheet version='1.0' xmlns:xsl='http://www.w3.org/1999/XSL/Transform'><xsl:template match='item' priority='10.0'/></xsl:stylesheet>".to_owned(),
            )]),
        };
        let main = "<xsl:stylesheet version='1.0' xmlns:xsl='http://www.w3.org/1999/XSL/Transform'><xsl:import href='base.xsl'/><xsl:template match='item'/></xsl:stylesheet>";
        let stylesheet = Stylesheet::compile_with_loader(
            main,
            &config_with_external_resources(),
            &loader,
            Some("https://example.test/main.xsl"),
        )
        .unwrap();
        let parent = stylesheet
            .template_rules()
            .iter()
            .max_by_key(|rule| rule.import_precedence)
            .unwrap();
        assert_eq!(parent.import_precedence, 1);
        assert!(stylesheet
            .template_rules()
            .iter()
            .any(|rule| rule.priority == 10.0 && rule.import_precedence == 0));
        assert_eq!(stylesheet.ranked_rules(None)[0].import_precedence, 1);
        assert!(
            stylesheet.ranked_rules(None)[0].priority < stylesheet.ranked_rules(None)[1].priority
        );

        let cycle_loader = MemoryLoader {
            resources: HashMap::from([(
                "https://example.test/b.xsl".to_owned(),
                "<xsl:stylesheet version='1.0' xmlns:xsl='http://www.w3.org/1999/XSL/Transform'><xsl:import href='a.xsl'/></xsl:stylesheet>".to_owned(),
            )]),
        };
        let cyclic = "<xsl:stylesheet version='1.0' xmlns:xsl='http://www.w3.org/1999/XSL/Transform'><xsl:import href='b.xsl'/></xsl:stylesheet>";
        assert!(matches!(
            Stylesheet::compile_with_loader(
                cyclic,
                &config_with_external_resources(),
                &cycle_loader,
                Some("https://example.test/a.xsl")
            ),
            Err(XsltError::ImportCycle(_))
        ));
    }

    #[test]
    fn forward_compatibility_defers_xpath_errors_and_records_fallbacks() {
        let source = "<xsl:stylesheet version='1.1' xmlns:xsl='http://www.w3.org/1999/XSL/Transform'><xsl:template match='/'><xsl:value-of select='['/><xsl:future><xsl:fallback>one</xsl:fallback><xsl:fallback>two</xsl:fallback></xsl:future></xsl:template></xsl:stylesheet>";
        let stylesheet = Stylesheet::compile(source, &EngineConfig::default()).unwrap();
        let body = &stylesheet.template_rules()[0].body;
        let expression = match &body[0] {
            TemplateNode::Instruction { attributes, .. } => attributes
                .iter()
                .find_map(|attribute| match &attribute.value {
                    CompiledAttributeValue::Expression(expression) => Some(expression),
                    _ => None,
                })
                .unwrap(),
            _ => panic!("expected value-of instruction"),
        };
        assert!(matches!(expression, CompiledExpression::Deferred(_)));
        assert!(matches!(
            &body[1],
            TemplateNode::ForwardCompatibleUnknown { fallbacks, .. } if fallbacks.len() == 2
        ));

        let strict = source.replace("version='1.1'", "version='1.0'");
        assert!(matches!(
            Stylesheet::compile(&strict, &EngineConfig::default()),
            Err(XsltError::XPath(_))
        ));
    }

    #[test]
    fn nested_literal_version_resets_forward_compatible_processing() {
        let source = "<xsl:stylesheet version='1.1' xmlns:xsl='http://www.w3.org/1999/XSL/Transform'><xsl:template match='/'><html xsl:version='1.0'><xsl:future/></html></xsl:template></xsl:stylesheet>";
        assert!(matches!(
            Stylesheet::compile(source, &EngineConfig::default()),
            Err(XsltError::Compile(_))
        ));
    }

    #[test]
    fn numeric_version_and_unknown_top_level_forward_compatibility() {
        let strict_unknown = "<xsl:stylesheet version='1.00' xmlns:xsl='http://www.w3.org/1999/XSL/Transform'><xsl:future/></xsl:stylesheet>";
        assert!(matches!(
            Stylesheet::compile(strict_unknown, &EngineConfig::default()),
            Err(XsltError::Compile(_))
        ));
        let future_unknown = strict_unknown.replace("version='1.00'", "version='1.1'");
        assert!(Stylesheet::compile(&future_unknown, &EngineConfig::default()).is_ok());
        let no_namespace = "<xsl:stylesheet version='1.1' xmlns:xsl='http://www.w3.org/1999/XSL/Transform'><custom/></xsl:stylesheet>";
        assert!(matches!(
            Stylesheet::compile(no_namespace, &EngineConfig::default()),
            Err(XsltError::Compile(_))
        ));
    }

    #[test]
    fn include_shares_precedence_and_rejects_cycles_and_late_imports() {
        let main = "<xsl:stylesheet version='1.0' xmlns:xsl='http://www.w3.org/1999/XSL/Transform'><xsl:include href='fragment.xsl'/><xsl:template match='main'/></xsl:stylesheet>";
        let loader = MemoryLoader {
            resources: HashMap::from([(
                "https://example.test/fragment.xsl".to_owned(),
                "<xsl:stylesheet version='1.0' xmlns:xsl='http://www.w3.org/1999/XSL/Transform'><xsl:template match='fragment'/></xsl:stylesheet>".to_owned(),
            )]),
        };
        let stylesheet = Stylesheet::compile_with_loader(
            main,
            &config_with_external_resources(),
            &loader,
            Some("https://example.test/main.xsl"),
        )
        .unwrap();
        assert_eq!(stylesheet.template_rules().len(), 2);
        assert!(stylesheet
            .template_rules()
            .iter()
            .all(|rule| rule.import_precedence == 0));

        let cycle_loader = MemoryLoader {
            resources: HashMap::from([(
                "https://example.test/fragment.xsl".to_owned(),
                "<xsl:stylesheet version='1.0' xmlns:xsl='http://www.w3.org/1999/XSL/Transform'><xsl:include href='main.xsl'/></xsl:stylesheet>".to_owned(),
            )]),
        };
        let cyclic = "<xsl:stylesheet version='1.0' xmlns:xsl='http://www.w3.org/1999/XSL/Transform'><xsl:include href='fragment.xsl'/></xsl:stylesheet>";
        assert!(matches!(
            Stylesheet::compile_with_loader(
                cyclic,
                &config_with_external_resources(),
                &cycle_loader,
                Some("https://example.test/main.xsl")
            ),
            Err(XsltError::ImportCycle(_))
        ));

        let late_import_loader = MemoryLoader {
            resources: HashMap::from([(
                "https://example.test/inc.xsl".to_owned(),
                "<xsl:stylesheet version='1.0' xmlns:xsl='http://www.w3.org/1999/XSL/Transform'><xsl:import href='base.xsl'/></xsl:stylesheet>".to_owned(),
            )]),
        };
        let late_main = "<xsl:stylesheet version='1.0' xmlns:xsl='http://www.w3.org/1999/XSL/Transform'><xsl:template match='/'/><xsl:include href='inc.xsl'/></xsl:stylesheet>";
        assert!(matches!(
            Stylesheet::compile_with_loader(
                late_main,
                &config_with_external_resources(),
                &late_import_loader,
                Some("https://example.test/main.xsl")
            ),
            Err(XsltError::Compile(_))
        ));
    }

    #[test]
    fn output_profile_defaults_when_no_output_declaration_is_present() {
        let source =
            "<xsl:stylesheet version='1.0' xmlns:xsl='http://www.w3.org/1999/XSL/Transform'/>";
        let stylesheet = Stylesheet::compile(source, &EngineConfig::default()).unwrap();
        let profile = stylesheet.output_profile();
        assert_eq!(profile.method, None);
        assert!(profile.cdata_section_elements.is_empty());
        assert_eq!(profile, &OutputProfile::default());
    }

    #[test]
    fn output_scalars_merge_by_import_precedence_and_document_order() {
        let imported = "<xsl:stylesheet version='1.0' xmlns:xsl='http://www.w3.org/1999/XSL/Transform'><xsl:output method='text' encoding='UTF-8' doctype-system='imported.dtd'/></xsl:stylesheet>";
        let loader = MemoryLoader {
            resources: HashMap::from([(
                "https://example.test/base.xsl".to_owned(),
                imported.to_owned(),
            )]),
        };
        let main = "<xsl:stylesheet version='1.0' xmlns:xsl='http://www.w3.org/1999/XSL/Transform'><xsl:import href='base.xsl'/><xsl:output method='html' encoding='UTF-16' media-type='first/type'/><xsl:output method='xml' media-type='last/type'/></xsl:stylesheet>";
        let stylesheet = Stylesheet::compile_with_loader(
            main,
            &config_with_external_resources(),
            &loader,
            Some("https://example.test/main.xsl"),
        )
        .unwrap();
        let profile = stylesheet.output_profile();
        assert_eq!(profile.method, Some(OutputMethod::Xml));
        assert_eq!(profile.encoding.as_deref(), Some("UTF-16"));
        assert_eq!(profile.media_type.as_deref(), Some("last/type"));
        assert_eq!(profile.doctype_system.as_deref(), Some("imported.dtd"));
    }

    #[test]
    fn output_cdata_names_are_expanded_per_declaration_and_unioned() {
        let imported = "<xsl:stylesheet version='1.0' xmlns:xsl='http://www.w3.org/1999/XSL/Transform' xmlns:old='urn:shared' xmlns:imp='urn:imported' xmlns='urn:import-default'><xsl:output cdata-section-elements='old:shared imp:from-import local'/></xsl:stylesheet>";
        let loader = MemoryLoader {
            resources: HashMap::from([(
                "https://example.test/base.xsl".to_owned(),
                imported.to_owned(),
            )]),
        };
        let main = "<xsl:stylesheet version='1.0' xmlns:xsl='http://www.w3.org/1999/XSL/Transform' xmlns:new='urn:shared' xmlns:app='urn:application'><xsl:import href='base.xsl'/><xsl:output cdata-section-elements='new:shared app:from-main'/></xsl:stylesheet>";
        let stylesheet = Stylesheet::compile_with_loader(
            main,
            &config_with_external_resources(),
            &loader,
            Some("https://example.test/main.xsl"),
        )
        .unwrap();
        let names = &stylesheet.output_profile().cdata_section_elements;
        assert_eq!(names.len(), 4);
        assert!(names.contains(&ExpandedQName::with_namespace("urn:shared", "shared")));
        assert!(names.contains(&ExpandedQName::with_namespace(
            "urn:imported",
            "from-import"
        )));
        assert!(names.contains(&ExpandedQName::with_namespace(
            "urn:import-default",
            "local"
        )));
        assert!(names.contains(&ExpandedQName::with_namespace(
            "urn:application",
            "from-main"
        )));
    }
}
