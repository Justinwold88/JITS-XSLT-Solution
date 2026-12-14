//! Reading the suite: `suite.json`, the section files it lists and the XML
//! documents the cases run against.
//!
//! The loader is strict. An unknown key, a value of the wrong type, a
//! duplicate case id or a document that does not parse is an error that
//! names the file and the case, because a typo in a case would otherwise
//! quietly test something else.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::fs;
use std::path::{Path, PathBuf};

use jits_xslt_tree::{Document, XmlParser, XmlRsParser};
use jits_xslt_xpath::{EvalLimits, XPathLimits};
use serde_json::{Map, Value as Json};

/// The whole suite, loaded and checked.
#[derive(Debug)]
pub struct Suite {
    /// The suite's name, for the report.
    pub name: String,
    /// The version of the case format. The runner reads version 1.
    pub version: u64,
    /// The specification the cases are mapped to.
    pub spec: String,
    /// The sections, in the order `suite.json` lists them.
    pub sections: Vec<Section>,
    /// Every document a case uses, parsed, by file name.
    pub documents: BTreeMap<String, Document>,
}

/// One section file: the cases for one part of the specification.
#[derive(Debug)]
pub struct Section {
    /// The section's title, such as `§2 Location Paths`. The report groups
    /// its counts by this title.
    pub title: String,
    /// The section file, relative to the suite directory.
    pub file: String,
    /// The cases, in file order.
    pub cases: Vec<Case>,
}

/// One case: an expression, where to evaluate it, and its expected result.
#[derive(Debug, Clone)]
pub struct Case {
    /// Unique across the suite.
    pub id: String,
    /// The section of the specification that defines the expected result,
    /// such as `2.2` or `4.2`.
    pub spec: String,
    /// The expression and where to evaluate it.
    pub query: Query,
    /// The expected result.
    pub expect: Expected,
    /// Why the case is skipped, if it is.
    pub skip: Option<String>,
}

/// An expression and where to evaluate it: everything about a case except
/// the result it expects.
#[derive(Debug, Clone)]
pub struct Query {
    /// The XPath expression.
    pub expr: String,
    /// The primary document, `DocId(0)`.
    pub doc: String,
    /// More documents, `DocId(1)` onwards, for multi-document cases. An
    /// expression reaches them through variables.
    pub more_docs: Vec<String>,
    /// An expression that selects the context node in the primary document.
    pub context: String,
    /// The context position.
    pub position: usize,
    /// The context size.
    pub size: usize,
    /// Prefix bindings for the expression, the context expression and the
    /// variables' expressions.
    pub namespaces: BTreeMap<String, String>,
    /// Variable bindings.
    pub variables: BTreeMap<String, Binding>,
    /// Limits for evaluating `expr`. The context and variables are always
    /// evaluated with the default limits.
    pub limits: EvalLimits,
    /// Limits for parsing `expr`.
    pub parse_limits: XPathLimits,
}

/// The value bound to a variable.
#[derive(Debug, Clone, PartialEq)]
pub enum Binding {
    /// A string.
    String(String),
    /// A number.
    Number(f64),
    /// A boolean.
    Boolean(bool),
    /// The nodes an expression selects from the root of `doc` (the primary
    /// document when `doc` is `None`).
    Nodes {
        /// The expression.
        select: String,
        /// The document, by file name.
        doc: Option<String>,
    },
}

/// The result a case expects.
#[derive(Debug, Clone, PartialEq)]
pub enum Expected {
    /// A node-set, as canonical paths (see [`crate::paths`]) in document
    /// order.
    Nodes(Vec<String>),
    /// A string.
    String(String),
    /// A number, compared exactly: `NaN` equals `NaN`, and `0` and `-0`
    /// differ.
    Number(f64),
    /// A boolean.
    Boolean(bool),
    /// An error of this kind.
    Error(ErrorKind),
}

/// The kinds of error a case can expect. Each [`jits_xslt_xpath::XPathError`]
/// falls in exactly one; see [`crate::run::error_kind`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum ErrorKind {
    /// The expression is not XPath 1.0 (§3.7 and the grammar).
    Syntax,
    /// The expression is longer or nests deeper than `XPathLimits` allow.
    ParseLimit,
    /// A variable with no binding (§3.1).
    UndefinedVariable,
    /// A function the context does not know (§3.2).
    UnknownFunction,
    /// A function called with the wrong number of arguments (§3.2).
    Arity,
    /// An argument or operand that cannot be converted to what is needed,
    /// such as a number where a node-set is needed (§3.2, §3.3).
    Type,
    /// A prefix with no namespace binding (§2.3).
    UndeclaredPrefix,
    /// `EvalLimits::max_steps` was exceeded.
    StepLimit,
    /// `EvalLimits::max_node_set_size` was exceeded.
    NodeSetLimit,
    /// `EvalLimits::max_depth` was exceeded.
    DepthLimit,
}

impl ErrorKind {
    const ALL: [Self; 10] = [
        Self::Syntax,
        Self::ParseLimit,
        Self::UndefinedVariable,
        Self::UnknownFunction,
        Self::Arity,
        Self::Type,
        Self::UndeclaredPrefix,
        Self::StepLimit,
        Self::NodeSetLimit,
        Self::DepthLimit,
    ];

    /// The name the case files use.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Syntax => "syntax",
            Self::ParseLimit => "parse-limit",
            Self::UndefinedVariable => "undefined-variable",
            Self::UnknownFunction => "unknown-function",
            Self::Arity => "arity",
            Self::Type => "type",
            Self::UndeclaredPrefix => "undeclared-prefix",
            Self::StepLimit => "step-limit",
            Self::NodeSetLimit => "node-set-limit",
            Self::DepthLimit => "depth-limit",
        }
    }

    fn from_name(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|kind| kind.name() == name)
    }
}

/// What went wrong while loading the suite.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SuiteError {
    /// The file, relative to the suite directory.
    pub file: String,
    /// The case, if the problem is in one.
    pub case: Option<String>,
    /// What is wrong.
    pub message: String,
}

impl fmt::Display for SuiteError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match &self.case {
            Some(case) => write!(f, "{}: case {case}: {}", self.file, self.message),
            None => write!(f, "{}: {}", self.file, self.message),
        }
    }
}

impl std::error::Error for SuiteError {}

/// The case format version this runner reads.
pub const FORMAT_VERSION: u64 = 1;

/// Loads the suite in `dir`: `suite.json`, the section files it lists and
/// every document their cases use.
///
/// # Errors
///
/// Returns a [`SuiteError`] for a file that cannot be read, JSON that does
/// not parse or does not follow the format, a duplicate case id, or a
/// document that does not parse.
pub fn load(dir: &Path) -> Result<Suite, SuiteError> {
    let manifest = read_json(dir, "suite.json")?;
    let mut fields = Fields::new(&manifest, "suite.json", None)?;
    let name = fields.string("name")?.unwrap_or_default();
    let version = fields.integer("version")?.unwrap_or(0);
    let spec = fields.string("spec")?.unwrap_or_default();
    let files = fields.strings("sections")?.unwrap_or_default();
    fields.finish()?;
    if version != FORMAT_VERSION {
        return Err(fields.error(format!(
            "format version {version}; this runner reads version {FORMAT_VERSION}"
        )));
    }

    let mut sections = Vec::new();
    let mut ids = BTreeSet::new();
    for file in files {
        let section = load_section(dir, &file)?;
        for case in &section.cases {
            if !ids.insert(case.id.clone()) {
                return Err(SuiteError {
                    file: file.clone(),
                    case: Some(case.id.clone()),
                    message: "the id is used more than once in the suite".to_owned(),
                });
            }
        }
        sections.push(section);
    }

    let queries = sections
        .iter()
        .flat_map(|section| &section.cases)
        .map(|case| &case.query);
    let documents = load_documents(dir, "documents", queries)?;

    Ok(Suite {
        name,
        version,
        spec,
        sections,
        documents,
    })
}

/// Expressions to evaluate with no expected result: the real-world corpus
/// queries that `scripts/diff_xpath_libxml2.py` compares with libxml2.
#[derive(Debug)]
pub struct Queries {
    /// Every document a query uses, parsed, by file name.
    pub documents: BTreeMap<String, Document>,
    /// The queries and their ids, in file order.
    pub queries: Vec<(String, Query)>,
}

/// Loads a query file: `{"documents": "DIR", "queries": [...]}`, where `DIR`
/// is relative to the query file's directory and each query has an `id` and
/// the keys of a case that say what to evaluate and where (`expr`, `doc`,
/// `context`, `namespaces` and the others of [`Query`]).
///
/// # Errors
///
/// Returns a [`SuiteError`] for a file that cannot be read or does not
/// follow the format, a duplicate id, or a document that does not parse.
pub fn load_queries(file: &Path) -> Result<Queries, SuiteError> {
    let dir = file.parent().unwrap_or_else(|| Path::new(""));
    let name = file
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default();
    let json = read_json(dir, &name)?;
    let mut fields = Fields::new(&json, &name, None)?;
    let folder = fields
        .string("documents")?
        .ok_or_else(|| fields.error("a query file needs \"documents\"".to_owned()))?;
    let items = fields
        .array("queries")?
        .ok_or_else(|| fields.error("a query file needs a \"queries\" array".to_owned()))?;
    fields.finish()?;

    let mut queries = Vec::new();
    let mut ids = BTreeSet::new();
    for item in items {
        let id = item
            .get("id")
            .and_then(Json::as_str)
            .map(str::to_owned)
            .ok_or_else(|| SuiteError {
                file: name.clone(),
                case: None,
                message: format!("a query needs a string \"id\": {item}"),
            })?;
        let mut fields = Fields::new(item, &name, Some(&id))?;
        fields.string("id")?;
        let query = query(&mut fields, &Defaults::default())?;
        fields.finish()?;
        if !ids.insert(id.clone()) {
            return Err(fields.error("the id is used more than once".to_owned()));
        }
        queries.push((id, query));
    }
    let documents = load_documents(dir, &folder, queries.iter().map(|(_, query)| query))?;
    Ok(Queries { documents, queries })
}

/// Parses every document `queries` name, from `dir/folder`, once each.
fn load_documents<'q>(
    dir: &Path,
    folder: &str,
    queries: impl Iterator<Item = &'q Query>,
) -> Result<BTreeMap<String, Document>, SuiteError> {
    let mut documents = BTreeMap::new();
    let parser = XmlRsParser::with_secure_defaults();
    for query in queries {
        let named = query
            .variables
            .values()
            .filter_map(|binding| match binding {
                Binding::Nodes { doc, .. } => doc.as_ref(),
                _ => None,
            });
        for name in std::iter::once(&query.doc)
            .chain(&query.more_docs)
            .chain(named)
        {
            if documents.contains_key(name) {
                continue;
            }
            let file = format!("{folder}/{name}");
            let error = |message: String| SuiteError {
                file: file.clone(),
                case: None,
                message,
            };
            let text = fs::read_to_string(dir.join(&file))
                .map_err(|e| error(format!("cannot read it: {e}")))?;
            let document = parser
                .parse(&text)
                .map_err(|e| error(format!("does not parse: {e}")))?;
            documents.insert(name.clone(), document);
        }
    }
    Ok(documents)
}

/// The section defaults that cases inherit.
#[derive(Debug, Default)]
struct Defaults {
    doc: Option<String>,
    context: Option<String>,
    namespaces: BTreeMap<String, String>,
}

fn load_section(dir: &Path, file: &str) -> Result<Section, SuiteError> {
    let json = read_json(dir, file)?;
    let mut fields = Fields::new(&json, file, None)?;
    let title = fields
        .string("section")?
        .ok_or_else(|| fields.error("a section file needs a \"section\" title".to_owned()))?;
    fields.string("spec")?;
    fields.string("note")?;
    let defaults = match fields.object("defaults")? {
        Some(object) => {
            let mut d = Fields::new(object, file, None)?;
            let defaults = Defaults {
                doc: d.string("doc")?,
                context: d.string("context")?,
                namespaces: d.string_map("namespaces")?.unwrap_or_default(),
            };
            d.finish()?;
            defaults
        }
        None => Defaults::default(),
    };
    let cases = fields
        .array("cases")?
        .ok_or_else(|| fields.error("a section file needs a \"cases\" array".to_owned()))?;
    fields.finish()?;

    let cases = cases
        .iter()
        .map(|case| load_case(case, file, &defaults))
        .collect::<Result<Vec<_>, _>>()?;
    Ok(Section {
        title,
        file: file.to_owned(),
        cases,
    })
}

fn load_case(json: &Json, file: &str, defaults: &Defaults) -> Result<Case, SuiteError> {
    let id = json
        .get("id")
        .and_then(Json::as_str)
        .map(str::to_owned)
        .ok_or_else(|| SuiteError {
            file: file.to_owned(),
            case: None,
            message: format!("a case needs a string \"id\": {json}"),
        })?;
    let mut fields = Fields::new(json, file, Some(&id))?;
    fields.string("id")?;
    let spec = fields.required_string("spec")?;
    let query = query(&mut fields, defaults)?;
    let expect = match fields.take("expect") {
        Some(value) => expected(value, &fields)?,
        None => return Err(fields.error("a case needs \"expect\"".to_owned())),
    };
    let skip = fields.string("skip")?;
    // Read by the libxml2 comparison only (scripts/diff_xpath_libxml2.py).
    fields.string("libxml2")?;
    fields.string("note")?;
    fields.finish()?;

    Ok(Case {
        id,
        spec,
        query,
        expect,
        skip,
    })
}

/// Reads the keys that say what to evaluate and where (see [`Query`]).
fn query(fields: &mut Fields<'_>, defaults: &Defaults) -> Result<Query, SuiteError> {
    let expr = fields.required_string("expr")?;
    let doc = fields
        .string("doc")?
        .or_else(|| defaults.doc.clone())
        .ok_or_else(|| fields.error("no \"doc\", and the section has no default".to_owned()))?;
    let more_docs = fields.strings("more_docs")?.unwrap_or_default();
    let context = fields
        .string("context")?
        .or_else(|| defaults.context.clone())
        .unwrap_or_else(|| "/".to_owned());
    let position = fields.usize("position")?.unwrap_or(1);
    let size = fields.usize("size")?.unwrap_or(1);
    if position == 0 || position > size {
        return Err(fields.error(format!("position {position} is not in 1..={size}")));
    }
    let mut namespaces = defaults.namespaces.clone();
    namespaces.extend(fields.string_map("namespaces")?.unwrap_or_default());
    let variables = match fields.object("variables")? {
        Some(object) => object
            .as_object()
            .expect("object() checked it")
            .iter()
            .map(|(name, value)| Ok((name.clone(), binding(value, fields)?)))
            .collect::<Result<_, SuiteError>>()?,
        None => BTreeMap::new(),
    };
    let limits = match fields.object("limits")? {
        Some(object) => {
            let mut l = Fields::new(object, fields.file, fields.case)?;
            let default = EvalLimits::secure_defaults();
            let limits = EvalLimits {
                max_steps: l.integer("max_steps")?.unwrap_or(default.max_steps),
                max_node_set_size: l
                    .usize("max_node_set_size")?
                    .unwrap_or(default.max_node_set_size),
                max_depth: l.usize("max_depth")?.unwrap_or(default.max_depth),
            };
            l.finish()?;
            limits
        }
        None => EvalLimits::secure_defaults(),
    };
    let parse_limits = match fields.object("parse_limits")? {
        Some(object) => {
            let mut l = Fields::new(object, fields.file, fields.case)?;
            let default = XPathLimits::secure_defaults();
            let limits = XPathLimits {
                max_input_bytes: l
                    .usize("max_input_bytes")?
                    .unwrap_or(default.max_input_bytes),
                max_depth: l.usize("max_depth")?.unwrap_or(default.max_depth),
            };
            l.finish()?;
            limits
        }
        None => XPathLimits::secure_defaults(),
    };
    Ok(Query {
        expr,
        doc,
        more_docs,
        context,
        position,
        size,
        namespaces,
        variables,
        limits,
        parse_limits,
    })
}

fn binding(json: &Json, at: &Fields<'_>) -> Result<Binding, SuiteError> {
    let mut fields = Fields::new(json, at.file, at.case)?;
    let binding = if let Some(select) = fields.string("nodes")? {
        Binding::Nodes {
            select,
            doc: fields.string("doc")?,
        }
    } else if let Some(text) = fields.string("string")? {
        Binding::String(text)
    } else if let Some(value) = fields.take("number") {
        Binding::Number(number(value, at)?)
    } else if let Some(value) = fields.take("boolean") {
        Binding::Boolean(value.as_bool().ok_or_else(|| {
            at.error(format!(
                "a boolean variable needs true or false, not {value}"
            ))
        })?)
    } else {
        return Err(at.error(format!(
            "a variable needs one of \"nodes\", \"string\", \"number\" or \"boolean\": {json}"
        )));
    };
    fields.finish()?;
    Ok(binding)
}

fn expected(json: &Json, at: &Fields<'_>) -> Result<Expected, SuiteError> {
    let object = json
        .as_object()
        .filter(|object| object.len() == 1)
        .ok_or_else(|| at.error(format!("\"expect\" needs exactly one key: {json}")))?;
    let (key, value) = object.iter().next().expect("the object has one key");
    let wrong = || at.error(format!("\"expect\": {json} is not a valid {key} result"));
    Ok(match key.as_str() {
        "nodes" => Expected::Nodes(
            value
                .as_array()
                .ok_or_else(wrong)?
                .iter()
                .map(|path| path.as_str().map(str::to_owned).ok_or_else(wrong))
                .collect::<Result<_, _>>()?,
        ),
        "string" => Expected::String(value.as_str().ok_or_else(wrong)?.to_owned()),
        "number" => Expected::Number(number(value, at)?),
        "boolean" => Expected::Boolean(value.as_bool().ok_or_else(wrong)?),
        "error" => Expected::Error(
            value
                .as_str()
                .and_then(ErrorKind::from_name)
                .ok_or_else(wrong)?,
        ),
        _ => return Err(wrong()),
    })
}

/// A JSON number, or one of the strings `NaN`, `Infinity`, `-Infinity` and
/// `-0`, which JSON numbers cannot write.
fn number(json: &Json, at: &Fields<'_>) -> Result<f64, SuiteError> {
    match json {
        Json::Number(n) => n
            .as_f64()
            .ok_or_else(|| at.error(format!("{n} is not a double"))),
        Json::String(s) => match s.as_str() {
            "NaN" => Ok(f64::NAN),
            "Infinity" => Ok(f64::INFINITY),
            "-Infinity" => Ok(f64::NEG_INFINITY),
            "-0" => Ok(-0.0),
            _ => Err(at.error(format!("{s:?} is not NaN, Infinity, -Infinity or -0"))),
        },
        _ => Err(at.error(format!("{json} is not a number"))),
    }
}

fn read_json(dir: &Path, file: &str) -> Result<Json, SuiteError> {
    let path: PathBuf = dir.join(file);
    let error = |message: String| SuiteError {
        file: file.to_owned(),
        case: None,
        message,
    };
    let text = fs::read_to_string(&path)
        .map_err(|e| error(format!("cannot read {}: {e}", path.display())))?;
    serde_json::from_str(&text).map_err(|e| error(format!("invalid JSON: {e}")))
}

fn to_usize(value: u64, at: &Fields<'_>) -> Result<usize, SuiteError> {
    usize::try_from(value).map_err(|_| at.error(format!("{value} is too large")))
}

/// The keys of one JSON object, taken one by one so that [`Fields::finish`]
/// can reject the keys nobody asked for.
struct Fields<'a> {
    object: &'a Map<String, Json>,
    taken: BTreeSet<&'a str>,
    file: &'a str,
    case: Option<&'a str>,
}

impl<'a> Fields<'a> {
    fn new(json: &'a Json, file: &'a str, case: Option<&'a str>) -> Result<Self, SuiteError> {
        let object = json.as_object().ok_or_else(|| SuiteError {
            file: file.to_owned(),
            case: case.map(str::to_owned),
            message: format!("expected a JSON object, found {json}"),
        })?;
        Ok(Self {
            object,
            taken: BTreeSet::new(),
            file,
            case,
        })
    }

    fn error(&self, message: String) -> SuiteError {
        SuiteError {
            file: self.file.to_owned(),
            case: self.case.map(str::to_owned),
            message,
        }
    }

    fn take(&mut self, key: &'a str) -> Option<&'a Json> {
        self.taken.insert(key);
        self.object.get(key)
    }

    fn string(&mut self, key: &'a str) -> Result<Option<String>, SuiteError> {
        match self.take(key) {
            None => Ok(None),
            Some(Json::String(s)) => Ok(Some(s.clone())),
            Some(other) => Err(self.error(format!("\"{key}\" must be a string, not {other}"))),
        }
    }

    fn required_string(&mut self, key: &'a str) -> Result<String, SuiteError> {
        self.string(key)?
            .ok_or_else(|| self.error(format!("a case needs a string \"{key}\"")))
    }

    fn integer(&mut self, key: &'a str) -> Result<Option<u64>, SuiteError> {
        match self.take(key) {
            None => Ok(None),
            Some(value) => value.as_u64().map(Some).ok_or_else(|| {
                self.error(format!(
                    "\"{key}\" must be a non-negative integer, not {value}"
                ))
            }),
        }
    }

    fn usize(&mut self, key: &'a str) -> Result<Option<usize>, SuiteError> {
        match self.integer(key)? {
            None => Ok(None),
            Some(value) => to_usize(value, self).map(Some),
        }
    }

    fn strings(&mut self, key: &'a str) -> Result<Option<Vec<String>>, SuiteError> {
        let Some(value) = self.take(key) else {
            return Ok(None);
        };
        value
            .as_array()
            .and_then(|items| {
                items
                    .iter()
                    .map(|item| item.as_str().map(str::to_owned))
                    .collect::<Option<Vec<_>>>()
            })
            .map(Some)
            .ok_or_else(|| self.error(format!("\"{key}\" must be an array of strings")))
    }

    fn object(&mut self, key: &'a str) -> Result<Option<&'a Json>, SuiteError> {
        match self.take(key) {
            None => Ok(None),
            Some(value) if value.is_object() => Ok(Some(value)),
            Some(other) => Err(self.error(format!("\"{key}\" must be an object, not {other}"))),
        }
    }

    fn array(&mut self, key: &'a str) -> Result<Option<&'a Vec<Json>>, SuiteError> {
        match self.take(key) {
            None => Ok(None),
            Some(Json::Array(items)) => Ok(Some(items)),
            Some(other) => Err(self.error(format!("\"{key}\" must be an array, not {other}"))),
        }
    }

    fn string_map(&mut self, key: &'a str) -> Result<Option<BTreeMap<String, String>>, SuiteError> {
        let Some(value) = self.object(key)? else {
            return Ok(None);
        };
        let object = value.as_object().expect("object() checked it");
        object
            .iter()
            .map(|(k, v)| match v {
                Json::String(s) => Ok((k.clone(), s.clone())),
                _ => Err(self.error(format!("\"{key}\".\"{k}\" must be a string"))),
            })
            .collect::<Result<_, _>>()
            .map(Some)
    }

    /// Rejects any key that was not taken.
    fn finish(&self) -> Result<(), SuiteError> {
        match self
            .object
            .keys()
            .find(|key| !self.taken.contains(key.as_str()))
        {
            Some(key) => Err(self.error(format!("unknown key \"{key}\""))),
            None => Ok(()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn defaults() -> Defaults {
        Defaults {
            doc: Some("doc.xml".to_owned()),
            ..Defaults::default()
        }
    }

    fn case(json: &Json) -> Result<Case, SuiteError> {
        load_case(json, "cases/test.json", &defaults())
    }

    #[test]
    fn a_case_takes_the_section_defaults() {
        let case = case(&json!({
            "id": "x", "spec": "2.1", "expr": "/", "expect": { "nodes": ["/"] }
        }))
        .unwrap();
        assert_eq!(case.query.doc, "doc.xml");
        assert_eq!(case.query.context, "/");
        assert_eq!((case.query.position, case.query.size), (1, 1));
        assert_eq!(case.expect, Expected::Nodes(vec!["/".to_owned()]));
    }

    #[test]
    fn an_unknown_key_is_an_error_that_names_the_case() {
        let err = case(&json!({
            "id": "x", "spec": "2.1", "expr": "1", "exprr": "2", "expect": { "number": 1 }
        }))
        .unwrap_err();
        assert_eq!(err.case.as_deref(), Some("x"));
        assert_eq!(
            err.to_string(),
            "cases/test.json: case x: unknown key \"exprr\""
        );
    }

    #[test]
    fn expect_needs_exactly_one_known_key() {
        for expect in [
            json!({}),
            json!({ "number": 1, "string": "1" }),
            json!({ "text": "1" }),
            json!({ "error": "no-such-kind" }),
            json!({ "number": "1" }),
        ] {
            let json = json!({ "id": "x", "spec": "4.4", "expr": "1", "expect": expect });
            assert!(case(&json).is_err(), "{json}");
        }
    }

    #[test]
    fn numbers_json_cannot_write_are_strings() {
        let number = |value: Json| {
            let json =
                json!({ "id": "x", "spec": "4.4", "expr": "1", "expect": { "number": value } });
            match case(&json).unwrap().expect {
                Expected::Number(n) => n,
                other => panic!("{other:?}"),
            }
        };
        assert!(number(json!("NaN")).is_nan());
        assert_eq!(number(json!("Infinity")), f64::INFINITY);
        assert_eq!(number(json!("-Infinity")), f64::NEG_INFINITY);
        assert!(number(json!("-0")).is_sign_negative());
        assert_eq!(number(json!(0.5)), 0.5);
    }

    #[test]
    fn the_context_position_must_be_within_the_size() {
        let json = json!({
            "id": "x", "spec": "4.1", "expr": "last()", "position": 3, "size": 2,
            "expect": { "number": 2 }
        });
        assert!(case(&json).is_err());
    }

    #[test]
    fn limits_override_only_what_they_name() {
        let case = case(&json!({
            "id": "x", "spec": "limits", "expr": "1", "limits": { "max_steps": 5 },
            "expect": { "number": 1 }
        }))
        .unwrap();
        let defaults = EvalLimits::secure_defaults();
        assert_eq!(case.query.limits.max_steps, 5);
        assert_eq!(case.query.limits.max_depth, defaults.max_depth);
        assert_eq!(
            case.query.limits.max_node_set_size,
            defaults.max_node_set_size
        );
    }
}
