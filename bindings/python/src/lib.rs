//! The Python package's native module. It exposes one call, the same one the
//! agent tools use: a tool name and JSON arguments in, JSON out. The Python
//! side (`python/keptdb/__init__.py`) gives it ordinary methods.

use keptdb_mcp::Tools;
use keptdb_search::{Embedder, Engine, HashEmbedder, Model2Vec};
use pyo3::exceptions::{PyRuntimeError, PyValueError};
use pyo3::prelude::*;

/// An open memory file. Use it from the thread that opened it.
#[pyclass(unsendable)]
struct Native {
    tools: Tools,
}

#[pymethods]
impl Native {
    #[new]
    #[pyo3(signature = (path, model=None))]
    fn new(path: &str, model: Option<&str>) -> PyResult<Native> {
        let embedder: Box<dyn Embedder> = match model {
            None => Box::new(HashEmbedder::default()),
            Some(m) => Box::new(Model2Vec::load(m).map_err(PyRuntimeError::new_err)?),
        };
        let engine = Engine::open(path, embedder).map_err(|e| PyRuntimeError::new_err(e.to_string()))?;
        Ok(Native { tools: Tools::new(engine) })
    }

    /// Run one tool. `arguments` and the result are JSON text.
    fn call(&mut self, tool: &str, arguments: &str) -> PyResult<String> {
        let args = serde_json::from_str(arguments).map_err(|e| PyValueError::new_err(e.to_string()))?;
        self.tools.call_from_code(tool, &args).map(|v| v.to_string()).map_err(PyValueError::new_err)
    }
}

#[pymodule]
fn _keptdb(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add_class::<Native>()?;
    m.add("__version__", env!("CARGO_PKG_VERSION"))?;
    Ok(())
}
