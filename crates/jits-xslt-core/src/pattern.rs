//! XSLT 1.0 match-pattern parser and matcher (XSLT 1.0 §§5.2, 5.5).

use std::collections::HashMap;
use std::fmt;

use jits_xslt_tree::{Document, NodeId, NodeKind, NodeRef, XML_NAMESPACE_URI};
use jits_xslt_xpath::{CompiledExpr, Context, Namespaces, Value, XPathError};

/// A syntax or namespace error in an XSLT match pattern.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PatternError(pub String);

impl fmt::Display for PatternError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for PatternError {}

/// Supplies the key index used by `key()`-anchored patterns at runtime.
pub trait KeyPatternResolver {
    /// Returns whether `node` belongs to the named key's result for `value`.
    fn contains(&self, name: &str, value: &str, node: NodeId) -> bool;
}

/// A compiled union of independent XSLT pattern branches.
#[derive(Debug, Clone, PartialEq)]
pub struct Pattern {
    branches: Vec<PatternBranch>,
    namespaces: HashMap<String, String>,
}

/// One branch of a union pattern. Its priority is calculated independently.
#[derive(Debug, Clone, PartialEq)]
pub struct PatternBranch {
    rooted: bool,
    anchor: Option<Anchor>,
    anchor_relation: Relation,
    steps: Vec<StepPattern>,
    relations: Vec<Relation>,
    default_priority: f64,
}

#[derive(Debug, Clone, PartialEq)]
enum Anchor {
    Id(String),
    Key(String, String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Relation {
    Child,
    Descendant,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum AxisKind {
    Child,
    Attribute,
}

#[derive(Debug, Clone, PartialEq)]
struct StepPattern {
    axis: AxisKind,
    test: NodeTest,
    predicates: Vec<CompiledExpr>,
}

#[derive(Debug, Clone, PartialEq)]
enum NodeTest {
    AnyElement,
    AnyAttribute,
    Node,
    Text,
    Comment,
    ProcessingInstruction(Option<String>),
    Name {
        prefix: Option<String>,
        namespace: Option<String>,
        local: String,
    },
}

impl Pattern {
    /// Parses a pattern without namespace bindings. Use
    /// [`parse_with_namespaces`](Self::parse_with_namespaces) for prefixed
    /// names that must match a stylesheet namespace URI.
    pub fn parse(source: &str) -> Result<Self, PatternError> {
        Self::parse_internal(source, &HashMap::new(), false)
    }

    /// Parses a pattern using the namespace bindings in scope on its
    /// `match`-bearing stylesheet element.
    pub fn parse_with_namespaces(
        source: &str,
        namespaces: &HashMap<String, String>,
    ) -> Result<Self, PatternError> {
        Self::parse_internal(source, namespaces, true)
    }

    fn parse_internal(
        source: &str,
        namespaces: &HashMap<String, String>,
        require_prefix_bindings: bool,
    ) -> Result<Self, PatternError> {
        let branches = split_top_level(source, '|')?
            .into_iter()
            .map(|branch| parse_branch(branch.trim(), namespaces, require_prefix_bindings))
            .collect::<Result<Vec<_>, _>>()?;
        if branches.is_empty() {
            return Err(PatternError("empty match pattern".to_owned()));
        }
        Ok(Self {
            branches,
            namespaces: namespaces.clone(),
        })
    }

    /// The namespace bindings in scope where the pattern was written. A
    /// [`KeyPatternResolver`] uses them to expand a `key()` name.
    #[must_use]
    pub fn namespaces(&self) -> &HashMap<String, String> {
        &self.namespaces
    }

    /// Whether any branch is anchored by `key()`, so matching it needs a
    /// [`KeyPatternResolver`].
    #[must_use]
    pub fn has_key_anchor(&self) -> bool {
        self.branches
            .iter()
            .any(|branch| matches!(branch.anchor, Some(Anchor::Key(..))))
    }

    /// Returns every branch's default priority in source order.
    #[must_use]
    pub fn default_priorities(&self) -> Vec<f64> {
        self.branches
            .iter()
            .map(|branch| branch.default_priority)
            .collect()
    }

    /// Returns the independent union branches.
    #[must_use]
    pub fn branches(&self) -> &[PatternBranch] {
        &self.branches
    }

    /// Returns a one-branch pattern for a template-rule IR entry.
    #[must_use]
    pub fn single_branch(&self, index: usize) -> Option<Self> {
        Some(Self {
            branches: vec![self.branches.get(index)?.clone()],
            namespaces: self.namespaces.clone(),
        })
    }

    /// Matches `node` against any branch. A key-anchored branch needs a key
    /// index and therefore returns false here; use [`Self::matches_with_keys`]
    /// for patterns containing `key()`.
    pub fn matches(&self, doc: &Document, node: NodeId) -> Result<bool, XPathError> {
        self.matches_with_keys(doc, node, None)
    }

    /// Matches `node`, consulting `keys` for any `key()` root anchors.
    pub fn matches_with_keys(
        &self,
        doc: &Document,
        node: NodeId,
        keys: Option<&dyn KeyPatternResolver>,
    ) -> Result<bool, XPathError> {
        self.matches_branches(doc, node, keys, None)
    }

    /// Matches `node`, a node of the document that `context` is focused on,
    /// evaluating predicates in a copy of `context`. The copy keeps the
    /// context's documents, variables, functions and limits; only the node,
    /// position, size and namespaces change. `xsl:number` uses this so its
    /// `count` and `from` patterns can refer to variables in scope; template
    /// and key patterns keep using [`Self::matches_with_keys`], where XSLT 1.0
    /// sections 5.3 and 12.2 forbid variable references.
    pub fn matches_in_context(
        &self,
        context: &Context<'_>,
        node: NodeId,
        keys: Option<&dyn KeyPatternResolver>,
    ) -> Result<bool, XPathError> {
        self.matches_branches(context.document(), node, keys, Some(context))
    }

    fn matches_branches(
        &self,
        doc: &Document,
        node: NodeId,
        keys: Option<&dyn KeyPatternResolver>,
        base: Option<&Context<'_>>,
    ) -> Result<bool, XPathError> {
        let mut namespaces = Namespaces::new();
        for (prefix, uri) in &self.namespaces {
            namespaces.insert(prefix, uri);
        }
        let env = MatchEnv {
            namespaces: &namespaces,
            keys,
            base,
        };
        for branch in &self.branches {
            if branch_matches(branch, doc, node, &env)? {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// The source text of every step predicate, so a caller can prepare the
    /// variables they refer to before matching.
    pub fn predicate_sources(&self) -> impl Iterator<Item = &str> {
        self.branches.iter().flat_map(|branch| {
            branch
                .steps
                .iter()
                .flat_map(|step| step.predicates.iter().map(CompiledExpr::source))
        })
    }
}

impl PatternBranch {
    /// The branch's XSLT 1.0 default priority.
    #[must_use]
    pub fn default_priority(&self) -> f64 {
        self.default_priority
    }
}

fn parse_branch(
    source: &str,
    namespaces: &HashMap<String, String>,
    require_prefix_bindings: bool,
) -> Result<PatternBranch, PatternError> {
    if source.is_empty() {
        return Err(PatternError("empty branch in union pattern".to_owned()));
    }

    let (anchor, anchor_relation, path_source) = if source.starts_with("id(") {
        let (call, rest) = take_function_call(source)?;
        let args = parse_string_arguments(call, "id", 1)?;
        let relation = parse_anchor_relation(rest)?;
        let path = anchor_path(rest)?;
        (Some(Anchor::Id(args[0].clone())), relation, path)
    } else if source.starts_with("key(") {
        let (call, rest) = take_function_call(source)?;
        let args = parse_string_arguments(call, "key", 2)?;
        let relation = parse_anchor_relation(rest)?;
        let path = anchor_path(rest)?;
        (
            Some(Anchor::Key(args[0].clone(), args[1].clone())),
            relation,
            path,
        )
    } else {
        (None, Relation::Child, source)
    };

    if anchor.is_some() && path_source.is_empty() {
        return Ok(PatternBranch {
            rooted: false,
            anchor,
            anchor_relation,
            steps: Vec::new(),
            relations: Vec::new(),
            default_priority: 0.5,
        });
    }

    let (rooted, leading_double_slash, path_source) = if anchor.is_some() {
        (false, false, path_source)
    } else if path_source == "/" {
        return Ok(PatternBranch {
            rooted: true,
            anchor: None,
            anchor_relation: Relation::Child,
            steps: Vec::new(),
            relations: Vec::new(),
            default_priority: 0.5,
        });
    } else if let Some(rest) = path_source.strip_prefix("//") {
        // `//name` matches any descendant of root, with default priority 0.5.
        (false, true, rest)
    } else if let Some(rest) = path_source.strip_prefix('/') {
        (true, false, rest)
    } else {
        (false, false, path_source)
    };

    let (step_sources, relations) = split_path(path_source)?;
    if step_sources.is_empty() {
        return Err(PatternError("pattern has no step".to_owned()));
    }
    let steps = step_sources
        .into_iter()
        .map(|step| parse_step(step, namespaces, require_prefix_bindings))
        .collect::<Result<Vec<_>, _>>()?;
    let default_priority =
        branch_default_priority(&steps, rooted, leading_double_slash, anchor.is_some());

    Ok(PatternBranch {
        rooted,
        anchor,
        anchor_relation,
        steps,
        relations,
        default_priority,
    })
}

fn parse_anchor_relation(rest: &str) -> Result<Relation, PatternError> {
    if rest.is_empty() {
        return Ok(Relation::Child);
    }
    if rest.starts_with("//") {
        Ok(Relation::Descendant)
    } else if rest.starts_with('/') {
        Ok(Relation::Child)
    } else {
        Err(PatternError(
            "expected `/` after id()/key() anchor".to_owned(),
        ))
    }
}

fn anchor_path(rest: &str) -> Result<&str, PatternError> {
    if rest == "/" || rest == "//" {
        return Err(PatternError(
            "expected a step after id()/key() anchor".to_owned(),
        ));
    }
    Ok(rest
        .strip_prefix("//")
        .or_else(|| rest.strip_prefix('/'))
        .unwrap_or(rest))
}

fn take_function_call(source: &str) -> Result<(&str, &str), PatternError> {
    let open = source
        .find('(')
        .ok_or_else(|| PatternError("expected function call".to_owned()))?;
    let mut depth = 0usize;
    let mut quote = None;
    for (index, ch) in source.char_indices().skip_while(|(index, _)| *index < open) {
        if let Some(open_quote) = quote {
            if ch == open_quote {
                quote = None;
            }
            continue;
        }
        match ch {
            '\'' | '"' => quote = Some(ch),
            '(' => depth += 1,
            ')' => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    return Ok((&source[..=index], &source[index + 1..]));
                }
            }
            _ => {}
        }
    }
    Err(PatternError("unclosed id()/key() anchor".to_owned()))
}

fn parse_string_arguments(
    call: &str,
    name: &str,
    count: usize,
) -> Result<Vec<String>, PatternError> {
    let open = call
        .find('(')
        .ok_or_else(|| PatternError("expected function arguments".to_owned()))?;
    let close = call
        .rfind(')')
        .ok_or_else(|| PatternError("unclosed function arguments".to_owned()))?;
    if call[..open].trim() != name {
        return Err(PatternError(format!("expected {name}() anchor")));
    }
    let raw_args = split_top_level(&call[open + 1..close], ',')?;
    if raw_args.len() != count {
        return Err(PatternError(format!(
            "{name}() anchor expects {count} argument(s)"
        )));
    }
    raw_args
        .into_iter()
        .map(|arg| {
            let arg = arg.trim();
            if arg.len() < 2 {
                return Err(PatternError(format!(
                    "{name}() arguments must be string literals"
                )));
            }
            let quote = arg.chars().next().unwrap_or(' ');
            if !matches!(quote, '\'' | '"') || !arg.ends_with(quote) {
                return Err(PatternError(format!(
                    "{name}() arguments must be string literals"
                )));
            }
            Ok(arg[1..arg.len() - 1].to_owned())
        })
        .collect()
}

fn split_path(source: &str) -> Result<(Vec<&str>, Vec<Relation>), PatternError> {
    let mut steps = Vec::new();
    let mut relations = Vec::new();
    let mut start = 0;
    let mut depth = 0usize;
    let mut quote = None;
    let mut cursor = 0;
    let bytes = source.as_bytes();

    while cursor < bytes.len() {
        let ch = source[cursor..]
            .chars()
            .next()
            .expect("valid UTF-8 boundary");
        if let Some(open_quote) = quote {
            if ch == open_quote {
                quote = None;
            }
            cursor += ch.len_utf8();
            continue;
        }
        match ch {
            '\'' | '"' => quote = Some(ch),
            '[' | '(' => depth += 1,
            ']' | ')' => depth = depth.saturating_sub(1),
            '/' if depth == 0 => {
                let step = source[start..cursor].trim();
                if step.is_empty() {
                    return Err(PatternError("empty step in match pattern".to_owned()));
                }
                steps.push(step);
                let double = bytes.get(cursor + 1) == Some(&b'/');
                relations.push(if double {
                    Relation::Descendant
                } else {
                    Relation::Child
                });
                cursor += if double { 2 } else { 1 };
                start = cursor;
                continue;
            }
            _ => {}
        }
        cursor += ch.len_utf8();
    }
    let final_step = source[start..].trim();
    if final_step.is_empty() {
        return Err(PatternError("empty step in match pattern".to_owned()));
    }
    steps.push(final_step);
    if relations.len() + 1 != steps.len() {
        return Err(PatternError("invalid path pattern".to_owned()));
    }
    Ok((steps, relations))
}

fn parse_step(
    source: &str,
    namespaces: &HashMap<String, String>,
    require_prefix_bindings: bool,
) -> Result<StepPattern, PatternError> {
    let mut quote = None;
    let mut first_predicate = None;
    for (index, ch) in source.char_indices() {
        if let Some(open_quote) = quote {
            if ch == open_quote {
                quote = None;
            }
            continue;
        }
        match ch {
            '\'' | '"' => quote = Some(ch),
            '[' => {
                first_predicate = Some(index);
                break;
            }
            _ => {}
        }
    }
    let test_source = source[..first_predicate.unwrap_or(source.len())].trim();
    let predicates_source = &source[first_predicate.unwrap_or(source.len())..];
    let (axis, test_source) = if let Some(test) = test_source.strip_prefix('@') {
        (AxisKind::Attribute, test.trim())
    } else if let Some((axis, test)) = test_source.split_once("::") {
        let axis = match axis.trim() {
            "child" => AxisKind::Child,
            "attribute" => AxisKind::Attribute,
            other => {
                return Err(PatternError(format!(
                    "axis `{other}::` is not allowed in an XSLT pattern"
                )));
            }
        };
        (axis, test.trim())
    } else {
        (AxisKind::Child, test_source)
    };

    let test = parse_node_test(test_source, axis, namespaces, require_prefix_bindings)?;
    let predicate_sources = parse_predicates(predicates_source)?;
    let predicates = predicate_sources
        .into_iter()
        .map(|predicate| {
            CompiledExpr::compile(predicate)
                .map_err(|error| PatternError(format!("invalid pattern predicate: {error}")))
        })
        .collect::<Result<Vec<_>, _>>()?;

    Ok(StepPattern {
        axis,
        test,
        predicates,
    })
}

fn parse_predicates(source: &str) -> Result<Vec<&str>, PatternError> {
    let bytes = source.as_bytes();
    let mut predicates = Vec::new();
    let mut cursor = 0;
    while cursor < bytes.len() {
        if bytes[cursor] != b'[' {
            if bytes[cursor].is_ascii_whitespace() {
                cursor += 1;
                continue;
            }
            return Err(PatternError(
                "unexpected text after pattern step".to_owned(),
            ));
        }
        let start = cursor + 1;
        let mut depth = 1usize;
        let mut quote = None;
        cursor += 1;
        while cursor < bytes.len() && depth > 0 {
            let ch = source[cursor..]
                .chars()
                .next()
                .expect("valid UTF-8 boundary");
            if let Some(open_quote) = quote {
                if ch == open_quote {
                    quote = None;
                }
            } else {
                match ch {
                    '\'' | '"' => quote = Some(ch),
                    '[' => depth += 1,
                    ']' => depth -= 1,
                    _ => {}
                }
            }
            cursor += ch.len_utf8();
        }
        if depth != 0 {
            return Err(PatternError(
                "unclosed predicate in match pattern".to_owned(),
            ));
        }
        let end = cursor - 1;
        let predicate = source[start..end].trim();
        if predicate.is_empty() {
            return Err(PatternError("empty predicate in match pattern".to_owned()));
        }
        predicates.push(predicate);
    }
    Ok(predicates)
}

fn parse_node_test(
    source: &str,
    axis: AxisKind,
    namespaces: &HashMap<String, String>,
    require_prefix_bindings: bool,
) -> Result<NodeTest, PatternError> {
    if source == "*" {
        return Ok(if axis == AxisKind::Attribute {
            NodeTest::AnyAttribute
        } else {
            NodeTest::AnyElement
        });
    }
    if let Some((kind_name, arg_raw)) = parse_node_type_test(source) {
        return match kind_name {
            "node" if arg_raw.is_empty() => Ok(NodeTest::Node),
            "text" if arg_raw.is_empty() => Ok(NodeTest::Text),
            "comment" if arg_raw.is_empty() => Ok(NodeTest::Comment),
            "processing-instruction" => {
                let target = if arg_raw.is_empty() {
                    None
                } else {
                    Some(parse_single_string(arg_raw)?)
                };
                Ok(NodeTest::ProcessingInstruction(target))
            }
            _ => Err(PatternError(format!("invalid node test `{source}`"))),
        };
    }

    if !valid_name_test(source) {
        return Err(PatternError(format!("invalid node test `{source}`")));
    }
    let (prefix, local) = match source.split_once(':') {
        Some((prefix, local)) => (Some(prefix.to_owned()), local.to_owned()),
        None => (None, source.to_owned()),
    };
    let namespace = prefix.as_deref().and_then(|prefix| {
        if prefix == "xml" {
            Some(XML_NAMESPACE_URI.to_owned())
        } else {
            namespaces.get(prefix).cloned()
        }
    });
    if require_prefix_bindings && prefix.is_some() && namespace.is_none() {
        return Err(PatternError(format!(
            "unbound namespace prefix in pattern name `{source}`"
        )));
    }
    Ok(NodeTest::Name {
        prefix,
        namespace,
        local,
    })
}

fn parse_node_type_test(source: &str) -> Option<(&str, &str)> {
    let open = source.find('(')?;
    if !source.ends_with(')') {
        return None;
    }
    let name = source[..open].trim();
    let arg = source[open + 1..source.len() - 1].trim();
    Some((name, arg))
}

fn parse_single_string(source: &str) -> Result<String, PatternError> {
    if source.len() < 2 {
        return Err(PatternError("expected a string literal".to_owned()));
    }
    let quote = source.chars().next().unwrap_or(' ');
    if !matches!(quote, '\'' | '"') || !source.ends_with(quote) {
        return Err(PatternError("expected a string literal".to_owned()));
    }
    Ok(source[1..source.len() - 1].to_owned())
}

fn valid_name_test(source: &str) -> bool {
    let parts: Vec<_> = source.split(':').collect();
    if parts.len() == 1 {
        valid_ncname(parts[0]) || parts[0] == "*"
    } else if parts.len() == 2 {
        valid_ncname(parts[0]) && (valid_ncname(parts[1]) || parts[1] == "*")
    } else {
        false
    }
}

fn valid_ncname(source: &str) -> bool {
    let mut chars = source.chars();
    matches!(chars.next(), Some(first) if first == '_' || first.is_alphabetic())
        && chars.all(|ch| ch == '_' || ch == '-' || ch == '.' || ch.is_alphanumeric())
}

/// Computes W3C XSLT 1.0 §5.5 default priority directly from the parsed AST.
fn branch_default_priority(
    steps: &[StepPattern],
    rooted: bool,
    leading_double_slash: bool,
    anchored: bool,
) -> f64 {
    if rooted
        || leading_double_slash
        || anchored
        || steps.len() != 1
        || !steps[0].predicates.is_empty()
    {
        return 0.5;
    }
    match &steps[0].test {
        NodeTest::AnyElement
        | NodeTest::AnyAttribute
        | NodeTest::Node
        | NodeTest::Text
        | NodeTest::Comment
        | NodeTest::ProcessingInstruction(None) => -0.5,
        NodeTest::ProcessingInstruction(Some(_)) => 0.0,
        NodeTest::Name { local, .. } if local == "*" => -0.25,
        NodeTest::Name { .. } => 0.0,
    }
}

fn split_top_level(source: &str, delimiter: char) -> Result<Vec<&str>, PatternError> {
    let mut parts = Vec::new();
    let mut start = 0;
    let mut square = 0usize;
    let mut round = 0usize;
    let mut quote = None;
    for (index, ch) in source.char_indices() {
        if let Some(open_quote) = quote {
            if ch == open_quote {
                quote = None;
            }
            continue;
        }
        match ch {
            '\'' | '"' => quote = Some(ch),
            '[' => square += 1,
            ']' => square = square.saturating_sub(1),
            '(' => round += 1,
            ')' => round = round.saturating_sub(1),
            _ if ch == delimiter && square == 0 && round == 0 => {
                parts.push(source[start..index].trim());
                start = index + ch.len_utf8();
            }
            _ => {}
        }
    }
    if quote.is_some() || square != 0 || round != 0 {
        return Err(PatternError(
            "unclosed quote, bracket, or parenthesis in pattern".into(),
        ));
    }
    parts.push(source[start..].trim());
    if parts.iter().any(|part| part.is_empty()) {
        return Err(PatternError("empty branch in union pattern".to_owned()));
    }
    Ok(parts)
}

/// What one match needs besides the branch and the node: the pattern's
/// namespaces, the key index for `key()` anchors, and an optional context
/// whose variables and documents step predicates may use.
struct MatchEnv<'e> {
    namespaces: &'e Namespaces,
    keys: Option<&'e dyn KeyPatternResolver>,
    base: Option<&'e Context<'e>>,
}

fn branch_matches(
    branch: &PatternBranch,
    doc: &Document,
    node: NodeId,
    env: &MatchEnv<'_>,
) -> Result<bool, XPathError> {
    if branch.steps.is_empty() {
        return anchor_matches(branch.anchor.as_ref(), doc, node, env.keys);
    }
    match_step(branch, branch.steps.len() - 1, doc, node, env)
}

fn match_step(
    branch: &PatternBranch,
    index: usize,
    doc: &Document,
    node: NodeId,
    env: &MatchEnv<'_>,
) -> Result<bool, XPathError> {
    if !step_matches_at_node(&branch.steps[index], doc, node, env)? {
        return Ok(false);
    }
    let Some(previous_index) = index.checked_sub(1) else {
        if branch.anchor.is_some() {
            return relation_to_anchor(branch, doc, node, env.keys);
        }
        return Ok(!branch.rooted || doc.parent(node) == Some(doc.root()));
    };

    let relation = branch.relations[previous_index];
    let mut candidate = doc.parent(node);
    while let Some(parent) = candidate {
        if match_step(branch, previous_index, doc, parent, env)? {
            return Ok(true);
        }
        if relation == Relation::Child {
            break;
        }
        candidate = doc.parent(parent);
    }
    Ok(false)
}

fn relation_to_anchor(
    branch: &PatternBranch,
    doc: &Document,
    node: NodeId,
    keys: Option<&dyn KeyPatternResolver>,
) -> Result<bool, XPathError> {
    let mut candidate = doc.parent(node);
    while let Some(parent) = candidate {
        if anchor_matches(branch.anchor.as_ref(), doc, parent, keys)? {
            return Ok(true);
        }
        if branch.anchor_relation == Relation::Child {
            break;
        }
        candidate = doc.parent(parent);
    }
    Ok(false)
}

fn anchor_matches(
    anchor: Option<&Anchor>,
    doc: &Document,
    node: NodeId,
    keys: Option<&dyn KeyPatternResolver>,
) -> Result<bool, XPathError> {
    Ok(match anchor {
        None => doc.kind(node) == NodeKind::Root,
        Some(Anchor::Id(value)) => value
            .split([' ', '\t', '\r', '\n'])
            .filter(|token| !token.is_empty())
            .any(|token| doc.element_by_id(token) == Some(node)),
        Some(Anchor::Key(name, value)) => {
            keys.is_some_and(|index| index.contains(name, value, node))
        }
    })
}

fn step_matches_at_node(
    step: &StepPattern,
    doc: &Document,
    node: NodeId,
    env: &MatchEnv<'_>,
) -> Result<bool, XPathError> {
    let Some(parent) = doc.parent(node) else {
        return Ok(false);
    };
    if !node_test_matches(&step.test, doc, node, step.axis) {
        return Ok(false);
    }
    if step.predicates.is_empty() {
        return Ok(true);
    }

    let candidates: Vec<_> = match step.axis {
        AxisKind::Child => doc.children(parent).collect(),
        AxisKind::Attribute => doc.attributes(parent).collect(),
    };
    let mut filtered: Vec<_> = candidates
        .into_iter()
        .filter(|&candidate| node_test_matches(&step.test, doc, candidate, step.axis))
        .collect();

    for predicate in &step.predicates {
        let size = filtered.len();
        let mut kept = Vec::with_capacity(size);
        for (position, &candidate) in filtered.iter().enumerate() {
            let context = match env.base {
                Some(base) => base.with_node(NodeRef::new(base.node().doc, candidate)),
                None => Context::new(doc).with_node(NodeRef::primary(candidate)),
            }
            .with_position(position + 1, size)
            .with_namespaces(env.namespaces);
            let matched = match predicate.evaluate(&context)? {
                Value::Number(n) => n == (position + 1) as f64,
                other => other.to_boolean(),
            };
            if matched {
                kept.push(candidate);
            }
        }
        filtered = kept;
    }
    Ok(filtered.contains(&node))
}

fn node_test_matches(test: &NodeTest, doc: &Document, node: NodeId, axis: AxisKind) -> bool {
    let kind = doc.kind(node);
    match test {
        NodeTest::AnyElement => axis == AxisKind::Child && kind == NodeKind::Element,
        NodeTest::AnyAttribute => axis == AxisKind::Attribute && kind == NodeKind::Attribute,
        NodeTest::Node => match axis {
            AxisKind::Child => kind != NodeKind::Attribute && kind != NodeKind::Namespace,
            AxisKind::Attribute => kind == NodeKind::Attribute,
        },
        NodeTest::Text => kind == NodeKind::Text,
        NodeTest::Comment => kind == NodeKind::Comment,
        NodeTest::ProcessingInstruction(target) => {
            kind == NodeKind::ProcessingInstruction
                && match target {
                    None => true,
                    Some(target) => doc.local_name(node) == target,
                }
        }
        NodeTest::Name {
            prefix,
            namespace,
            local,
        } => {
            let expected_kind = match axis {
                AxisKind::Child => NodeKind::Element,
                AxisKind::Attribute => NodeKind::Attribute,
            };
            kind == expected_kind
                && local == "*"
                && namespace.is_some()
                && prefix.is_some()
                && namespace.as_deref() == doc.namespace_uri(node)
                || kind == expected_kind
                    && local != "*"
                    && (prefix.is_none() || namespace.is_some())
                    && local == doc.local_name(node)
                    && namespace.as_deref() == doc.namespace_uri(node)
        }
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use jits_xslt_tree::{XmlParser, XmlRsParser};

    use super::Pattern;

    #[test]
    fn assigns_default_priorities_per_union_branch() {
        assert_eq!(Pattern::parse("*").unwrap().default_priorities(), [-0.5]);
        assert_eq!(
            Pattern::parse("child::*").unwrap().default_priorities(),
            [-0.5]
        );
        assert_eq!(
            Pattern::parse("attribute::*").unwrap().default_priorities(),
            [-0.5]
        );
        assert_eq!(
            Pattern::parse("ns:*").unwrap().default_priorities(),
            [-0.25]
        );
        assert_eq!(
            Pattern::parse("child::ns:*").unwrap().default_priorities(),
            [-0.25]
        );
        assert_eq!(Pattern::parse("book").unwrap().default_priorities(), [0.0]);
        assert_eq!(
            Pattern::parse("child::book").unwrap().default_priorities(),
            [0.0]
        );
        assert_eq!(
            Pattern::parse("attribute::id")
                .unwrap()
                .default_priorities(),
            [0.0]
        );
        assert_eq!(Pattern::parse("@id").unwrap().default_priorities(), [0.0]);
        assert_eq!(
            Pattern::parse("processing-instruction('xml-stylesheet')")
                .unwrap()
                .default_priorities(),
            [0.0]
        );
        assert_eq!(
            Pattern::parse("processing-instruction()")
                .unwrap()
                .default_priorities(),
            [-0.5]
        );
        assert_eq!(Pattern::parse("/").unwrap().default_priorities(), [0.5]);
        assert_eq!(
            Pattern::parse("//book").unwrap().default_priorities(),
            [0.5]
        );
        assert_eq!(
            Pattern::parse("catalog/book | catalog//title | @*")
                .unwrap()
                .default_priorities(),
            [0.5, 0.5, -0.5]
        );
    }

    #[test]
    fn matches_names_paths_descendants_and_proximity_positions() {
        let parser = XmlRsParser::with_secure_defaults();
        let doc = parser
            .parse("<catalog><book/><book/><section><title/></section></catalog>")
            .unwrap();
        let pattern = Pattern::parse("catalog/book[1]").unwrap();
        let books: Vec<_> = doc
            .all_nodes()
            .filter(|&node| doc.local_name(node) == "book")
            .collect();
        assert!(pattern.matches(&doc, books[0]).unwrap());
        assert!(!pattern.matches(&doc, books[1]).unwrap());

        let second = Pattern::parse("catalog/book[2]").unwrap();
        assert!(!second.matches(&doc, books[0]).unwrap());
        assert!(second.matches(&doc, books[1]).unwrap());

        let title = doc
            .all_nodes()
            .find(|&node| doc.local_name(node) == "title")
            .unwrap();
        assert!(Pattern::parse("catalog//title")
            .unwrap()
            .matches(&doc, title)
            .unwrap());
        assert!(!Pattern::parse("catalog/title")
            .unwrap()
            .matches(&doc, title)
            .unwrap());
    }

    #[test]
    fn prefixed_name_patterns_and_implicit_xml_prefix() {
        let parser = XmlRsParser::with_secure_defaults();
        let doc = parser
            .parse("<root xmlns='urn:books' xml:lang='en'><book/></root>")
            .unwrap();
        let book = doc
            .all_nodes()
            .find(|&node| doc.local_name(node) == "book")
            .unwrap();
        let mut namespaces = HashMap::new();
        namespaces.insert("b".to_owned(), "urn:books".to_owned());
        assert!(Pattern::parse_with_namespaces("b:book", &namespaces)
            .unwrap()
            .matches(&doc, book)
            .unwrap());
        assert!(!Pattern::parse("book").unwrap().matches(&doc, book).unwrap());

        let root = doc.document_element().unwrap();
        let lang_attr = doc.attributes(root).next().unwrap();
        assert!(Pattern::parse_with_namespaces("@xml:lang", &HashMap::new())
            .unwrap()
            .matches(&doc, lang_attr)
            .unwrap());
    }

    #[test]
    fn id_anchor_matches_whitespace_separated_tokens() {
        let parser = XmlRsParser::with_secure_defaults();
        let xml = "<!DOCTYPE doc [<!ATTLIST item id ID #IMPLIED>]><doc><item id='a'/><item id='b'/><item id='c'/></doc>";
        let doc = parser.parse(xml).unwrap();
        let items: Vec<_> = doc
            .all_nodes()
            .filter(|&node| doc.local_name(node) == "item")
            .collect();
        let pat = Pattern::parse("id('a c')").unwrap();
        assert!(pat.matches(&doc, items[0]).unwrap());
        assert!(!pat.matches(&doc, items[1]).unwrap());
        assert!(pat.matches(&doc, items[2]).unwrap());
    }

    #[test]
    fn rejects_non_pattern_axes_but_allows_them_inside_xpath_predicates() {
        assert!(Pattern::parse("parent::foo").is_err());
        assert!(Pattern::parse("item[parent::section]").is_ok());
    }
}
