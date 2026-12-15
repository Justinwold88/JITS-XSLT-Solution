//! Python bindings (`PyO3`) for `JITS-XSLT-Solution`.
//!
//! Exposes a memory-safe, zero-C XSLT 1.0 + XPath 1.0 engine to Python with
//! secure defaults (external resource loading disabled, bounded recursion and
//! output limits) and GIL release during compilation and transformation.

#![allow(clippy::useless_conversion, unexpected_cfgs)]

use std::collections::HashMap;

use jits_xslt_core::{
    EngineConfig, OutputMethod, ResourceLoader, Stylesheet, TransformOptions,
    XsltError as CoreError,
};
use jits_xslt_tree::{XmlParser, XmlRsParser};
use jits_xslt_xpath::{evaluate, parse as parse_xpath, Context};
use pyo3::create_exception;
use pyo3::exceptions::PyValueError;
use pyo3::prelude::*;
use pyo3::types::PyBytes;

create_exception!(jits_xslt, XsltError, PyValueError);

/// In-memory virtual resource map for `xsl:include`, `xsl:import`, and `document()`.
#[derive(Debug, Default, Clone)]
struct MapResourceLoader {
    entries: HashMap<String, String>,
}

impl MapResourceLoader {
    fn from_opt(entries: Option<HashMap<String, String>>) -> Self {
        Self {
            entries: entries.unwrap_or_default(),
        }
    }
}

impl ResourceLoader for MapResourceLoader {
    fn load(&self, uri: &str) -> Result<String, CoreError> {
        self.entries
            .get(uri)
            .cloned()
            .ok_or_else(|| CoreError::Runtime(format!("resource not found in map: {uri}")))
    }
}

fn build_config(
    allow_external_resources: bool,
    max_output_bytes: Option<usize>,
    max_recursion_depth: Option<usize>,
) -> EngineConfig {
    let mut config = EngineConfig::secure_defaults();
    config.allow_external_resources = allow_external_resources;
    if let Some(limit) = max_output_bytes {
        config.max_output_bytes = limit;
    }
    if let Some(depth) = max_recursion_depth {
        config.max_recursion_depth = depth;
    }
    config
}

fn to_py_err(err: CoreError) -> PyErr {
    XsltError::new_err(err.to_string())
}

/// A compiled XSLT 1.0 stylesheet that can be reused across many XML inputs.
#[pyclass(name = "Stylesheet")]
struct PyStylesheet {
    inner: Stylesheet,
    default_resources: MapResourceLoader,
    default_base_uri: Option<String>,
}

#[pymethods]
impl PyStylesheet {
    /// Compiles an XSLT 1.0 stylesheet string with secure defaults.
    #[staticmethod]
    #[pyo3(signature = (
        xsl,
        *,
        allow_external_resources = false,
        max_output_bytes = None,
        max_recursion_depth = None,
        resources = None,
        base_uri = None,
    ))]
    #[allow(clippy::too_many_arguments)]
    fn compile(
        py: Python<'_>,
        xsl: &str,
        allow_external_resources: bool,
        max_output_bytes: Option<usize>,
        max_recursion_depth: Option<usize>,
        resources: Option<HashMap<String, String>>,
        base_uri: Option<String>,
    ) -> PyResult<Self> {
        let config = build_config(
            allow_external_resources,
            max_output_bytes,
            max_recursion_depth,
        );
        let loader = MapResourceLoader::from_opt(resources);
        let xsl_owned = xsl.to_owned();
        let base_ref = base_uri.clone();
        let inner = py
            .allow_threads(|| {
                Stylesheet::compile_with_loader(&xsl_owned, &config, &loader, base_ref.as_deref())
            })
            .map_err(to_py_err)?;
        Ok(Self {
            inner,
            default_resources: loader,
            default_base_uri: base_uri,
        })
    }

    /// Returns the resolved output method (`"xml"`, `"html"`, `"text"`), or `None`.
    #[getter]
    fn output_method(&self) -> Option<String> {
        self.inner
            .output_profile()
            .method
            .as_ref()
            .map(|method| match method {
                OutputMethod::Xml => "xml".to_owned(),
                OutputMethod::Html => "html".to_owned(),
                OutputMethod::Text => "text".to_owned(),
                OutputMethod::Other(qname) => qname.local.clone(),
            })
    }

    /// Transforms an XML string and returns the serialized UTF-8 string output.
    #[pyo3(signature = (xml, *, params = None, resources = None, base_uri = None))]
    fn transform(
        &self,
        py: Python<'_>,
        xml: &str,
        params: Option<HashMap<String, String>>,
        resources: Option<HashMap<String, String>>,
        base_uri: Option<String>,
    ) -> PyResult<String> {
        let loader = match resources {
            Some(map) => MapResourceLoader::from_opt(Some(map)),
            None => self.default_resources.clone(),
        };
        let effective_base = base_uri.or_else(|| self.default_base_uri.clone());
        let xml_owned = xml.to_owned();
        let params_map = params.unwrap_or_default();
        py.allow_threads(|| {
            let mut options = TransformOptions::new().with_loader(&loader);
            if let Some(ref b) = effective_base {
                options = options.with_base_uri(b);
            }
            for (k, v) in &params_map {
                options = options.with_string_param(k, v);
            }
            self.inner.transform_with_options(&xml_owned, &options)
        })
        .map_err(to_py_err)
    }

    /// Transforms an XML string and returns serialized bytes (honoring output encoding).
    #[pyo3(signature = (xml, *, params = None, resources = None, base_uri = None))]
    fn transform_to_bytes<'py>(
        &self,
        py: Python<'py>,
        xml: &str,
        params: Option<HashMap<String, String>>,
        resources: Option<HashMap<String, String>>,
        base_uri: Option<String>,
    ) -> PyResult<Bound<'py, PyBytes>> {
        let loader = match resources {
            Some(map) => MapResourceLoader::from_opt(Some(map)),
            None => self.default_resources.clone(),
        };
        let effective_base = base_uri.or_else(|| self.default_base_uri.clone());
        let xml_owned = xml.to_owned();
        let params_map = params.unwrap_or_default();
        let bytes = py
            .allow_threads(|| {
                let mut options = TransformOptions::new().with_loader(&loader);
                if let Some(ref b) = effective_base {
                    options = options.with_base_uri(b);
                }
                for (k, v) in &params_map {
                    options = options.with_string_param(k, v);
                }
                self.inner
                    .transform_to_bytes_with_options(&xml_owned, &options)
            })
            .map_err(to_py_err)?;
        Ok(PyBytes::new_bound(py, &bytes))
    }

    fn __repr__(&self) -> String {
        match self.output_method() {
            Some(m) => format!("Stylesheet(output_method={m:?})"),
            None => "Stylesheet(output_method=None)".to_owned(),
        }
    }
}

/// One-shot XSLT 1.0 transform returning a UTF-8 string.
#[pyfunction]
#[pyo3(signature = (
    xsl,
    xml,
    *,
    params = None,
    allow_external_resources = false,
    max_output_bytes = None,
    max_recursion_depth = None,
    resources = None,
    base_uri = None,
))]
#[allow(clippy::too_many_arguments)]
fn transform(
    py: Python<'_>,
    xsl: &str,
    xml: &str,
    params: Option<HashMap<String, String>>,
    allow_external_resources: bool,
    max_output_bytes: Option<usize>,
    max_recursion_depth: Option<usize>,
    resources: Option<HashMap<String, String>>,
    base_uri: Option<String>,
) -> PyResult<String> {
    let sheet = PyStylesheet::compile(
        py,
        xsl,
        allow_external_resources,
        max_output_bytes,
        max_recursion_depth,
        resources,
        base_uri,
    )?;
    sheet.transform(py, xml, params, None, None)
}

/// One-shot XSLT 1.0 transform returning serialized bytes.
#[pyfunction]
#[pyo3(signature = (
    xsl,
    xml,
    *,
    params = None,
    allow_external_resources = false,
    max_output_bytes = None,
    max_recursion_depth = None,
    resources = None,
    base_uri = None,
))]
#[allow(clippy::too_many_arguments)]
fn transform_to_bytes<'py>(
    py: Python<'py>,
    xsl: &str,
    xml: &str,
    params: Option<HashMap<String, String>>,
    allow_external_resources: bool,
    max_output_bytes: Option<usize>,
    max_recursion_depth: Option<usize>,
    resources: Option<HashMap<String, String>>,
    base_uri: Option<String>,
) -> PyResult<Bound<'py, PyBytes>> {
    let sheet = PyStylesheet::compile(
        py,
        xsl,
        allow_external_resources,
        max_output_bytes,
        max_recursion_depth,
        resources,
        base_uri,
    )?;
    sheet.transform_to_bytes(py, xml, params, None, None)
}

/// Evaluates an XPath 1.0 expression against an XML string and returns its string value.
#[pyfunction]
fn eval_xpath(py: Python<'_>, expr: &str, xml: &str) -> PyResult<String> {
    let expr_owned = expr.to_owned();
    let xml_owned = xml.to_owned();
    py.allow_threads(|| {
        let doc = XmlRsParser::with_secure_defaults()
            .parse(&xml_owned)
            .map_err(|e| XsltError::new_err(e.to_string()))?;
        let parsed = parse_xpath(&expr_owned).map_err(|e| XsltError::new_err(e.to_string()))?;
        let value = evaluate(&parsed, &Context::new(&doc))
            .map_err(|e| XsltError::new_err(e.to_string()))?;
        Ok(value.to_string(&doc))
    })
}

/// Memory-safe, zero-C XSLT 1.0 and XPath 1.0 engine for Python.
#[pymodule]
fn jits_xslt(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add("__version__", env!("CARGO_PKG_VERSION"))?;
    m.add("XsltError", m.py().get_type_bound::<XsltError>())?;
    m.add_class::<PyStylesheet>()?;
    m.add_function(wrap_pyfunction!(transform, m)?)?;
    m.add_function(wrap_pyfunction!(transform_to_bytes, m)?)?;
    m.add_function(wrap_pyfunction!(eval_xpath, m)?)?;
    Ok(())
}
