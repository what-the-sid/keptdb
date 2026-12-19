//! The Node.js package's native module. It exposes one call, the same one the
//! agent tools use: a tool name and JSON arguments in, JSON out. `index.js`
//! gives it ordinary methods.

use keptdb_mcp::Tools;
use keptdb_search::{Embedder, Engine, HashEmbedder, Model2Vec};
use napi::{Error, Result};
use napi_derive::napi;

/// An open memory file.
#[napi]
pub struct Native {
    tools: Tools,
}

#[napi]
impl Native {
    #[napi(constructor)]
    pub fn new(path: String, model: Option<String>) -> Result<Native> {
        let embedder: Box<dyn Embedder> = match model {
            None => Box::new(HashEmbedder::default()),
            Some(m) => Box::new(Model2Vec::load(&m).map_err(Error::from_reason)?),
        };
        let engine = Engine::open(&path, embedder).map_err(|e| Error::from_reason(e.to_string()))?;
        Ok(Native { tools: Tools::new(engine) })
    }

    /// Run one tool. `arguments` and the result are JSON text.
    #[napi]
    pub fn call(&mut self, tool: String, arguments: String) -> Result<String> {
        let args = serde_json::from_str(&arguments).map_err(|e| Error::from_reason(e.to_string()))?;
        self.tools.call_from_code(&tool, &args).map(|v| v.to_string()).map_err(Error::from_reason)
    }
}
