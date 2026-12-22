//! Writes the module trees of telos-modules' own tests to files, for tools/parity_link.py.
//!
//!     LINK_HOSTS=DIR cargo test --release --offline --no-fail-fast
//!
//! The tests are compiled unchanged against this crate, which stands in for telos-modules: everything
//! is the original's, except that a `MemoryHost` writes its modules to DIR/HASH/ when it is asked for
//! the entry.
use std::collections::BTreeMap;
use std::hash::{DefaultHasher, Hash, Hasher};

pub use real::*;

#[derive(Clone, Debug, Default)]
pub struct MemoryHost(BTreeMap<String, String>);

impl MemoryHost {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn with(mut self, path: impl Into<String>, text: impl Into<String>) -> Self {
        self.insert(path, text);
        self
    }

    pub fn insert(&mut self, path: impl Into<String>, text: impl Into<String>) {
        self.0.insert(path.into(), text.into());
    }

    fn write(&self) {
        let Some(dir) = std::env::var_os("LINK_HOSTS") else { return };
        let mut hash = DefaultHasher::new();
        self.0.hash(&mut hash);
        let dir = std::path::Path::new(&dir).join(format!("{:016x}", hash.finish()));
        for (id, text) in &self.0 {
            let path = dir.join(format!("{id}.telos"));
            std::fs::create_dir_all(path.parent().expect("a directory")).expect("creates");
            std::fs::write(path, text).expect("writes");
        }
    }
}

impl ModuleHost for MemoryHost {
    fn resolve(&mut self, importer: Option<&ModuleId>, specifier: &str) -> Result<ModuleId, String> {
        if importer.is_none() {
            self.write();
        }
        if self.0.contains_key(specifier) { Ok(ModuleId::new(specifier)) } else { Err("not found".to_owned()) }
    }

    fn load(&mut self, module: &ModuleId) -> Result<Loaded, String> {
        let text = self.0.get(module.as_str()).ok_or("not found")?;
        Ok(Loaded { origin: format!("{module}.telos"), text: text.clone() })
    }
}
