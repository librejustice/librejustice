//! What a sync stamped at each visit, by key, in a JSON file under `state_dir`.

use std::collections::BTreeMap;
use std::path::Path;

use anyhow::Result;

pub(super) fn read(path: &Path) -> Result<BTreeMap<String, String>> {
    match std::fs::read(path) {
        Ok(raw) => Ok(serde_json::from_slice(&raw)?),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(BTreeMap::new()),
        Err(e) => Err(e.into()),
    }
}

pub(super) fn write(path: &Path, visited: &BTreeMap<String, String>) -> Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let part = path.with_extension("part");
    std::fs::write(&part, serde_json::to_vec_pretty(visited)?)?;
    std::fs::rename(&part, path)?;
    Ok(())
}
