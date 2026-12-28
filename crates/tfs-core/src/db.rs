//! Named feature structures (e.g. lexical templates).

use rustc_hash::FxHashMap;

use crate::store::FsPtr;

/// A table from names to feature structures stored in one [`crate::Store`].
#[derive(Clone, Default, Debug)]
pub struct FsDb {
    names: Vec<String>,
    roots: Vec<FsPtr>,
    index: FxHashMap<String, u32>,
}

impl FsDb {
    pub fn new() -> Self {
        Self::default()
    }

    /// Adds an entry; false (and no change) if the name exists.
    pub fn insert(&mut self, name: &str, fs: FsPtr) -> bool {
        if self.index.contains_key(name) {
            return false;
        }
        self.index.insert(name.to_string(), self.names.len() as u32);
        self.names.push(name.to_string());
        self.roots.push(fs);
        true
    }

    pub fn get(&self, name: &str) -> Option<FsPtr> {
        self.index.get(name).map(|&i| self.roots[i as usize])
    }

    pub fn len(&self) -> usize {
        self.names.len()
    }

    pub fn is_empty(&self) -> bool {
        self.names.is_empty()
    }

    /// Entries in insertion order.
    pub fn iter(&self) -> impl Iterator<Item = (&str, FsPtr)> + '_ {
        self.names
            .iter()
            .map(String::as_str)
            .zip(self.roots.iter().copied())
    }
}
