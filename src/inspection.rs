use crate::tree::{Entry, Manifest};
use anyhow::ensure;
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeSet,
    fs::OpenOptions,
    io::{BufRead, BufReader},
    os::unix::fs::OpenOptionsExt,
    path::Path,
};

#[derive(Debug, Serialize)]
pub struct WorkspaceDetails {
    #[serde(flatten)]
    pub info: crate::store::InstanceInfo,
    pub files: Vec<FileInfo>,
    pub history: Vec<SessionEvent>,
    pub description: Option<String>,
}
#[derive(Debug, Serialize)]
pub struct FileInfo {
    pub path: String,
    pub kind: String,
    pub state: String,
    pub size: Option<u64>,
    pub target: Option<String>,
}
#[derive(Debug, Serialize, Deserialize)]
pub struct SessionEvent {
    pub timestamp: u64,
    pub event: String,
    pub detail: String,
}

pub(crate) fn file_details(
    baseline: &Manifest,
    effective: &Manifest,
    source_baseline: &Manifest,
    observed: Option<&Manifest>,
) -> Vec<FileInfo> {
    source_baseline
        .keys()
        .chain(effective.keys())
        .chain(observed.into_iter().flat_map(|manifest| manifest.keys()))
        .collect::<BTreeSet<_>>()
        .into_iter()
        .map(|path| {
            let old = baseline.get(path);
            let new = effective.get(path);
            let excluded = if new.is_none() && old.is_none() {
                observed
                    .and_then(|manifest| manifest.get(path))
                    .or_else(|| source_baseline.get(path))
            } else {
                None
            };
            let state = match (old, new, excluded) {
                (_, _, Some(_)) => "excluded",
                (None, Some(_), None) => "added",
                (Some(_), None, None) => "deleted",
                (Some(a), Some(b), None) if a == b => "inherited",
                _ => "modified",
            };
            let (kind, size, target) = match new.or(excluded).or(old).unwrap() {
                Entry::Directory { .. } => ("directory", None, None),
                Entry::File { size, .. } => ("file", Some(*size), None),
                Entry::Symlink { target } => (
                    "symlink",
                    None,
                    Some(String::from_utf8_lossy(target).into_owned()),
                ),
            };
            FileInfo {
                path: path.clone(),
                kind: kind.into(),
                state: state.into(),
                size,
                target,
            }
        })
        .collect()
}
pub(crate) fn history(path: &Path) -> anyhow::Result<Vec<SessionEvent>> {
    let file = match OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)
    {
        Ok(f) => f,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(vec![]),
        Err(e) => return Err(e.into()),
    };
    ensure!(
        file.metadata()?.is_file(),
        "session history must be a regular file"
    );
    let mut reader = BufReader::new(file);
    let mut line = Vec::new();
    let mut events = Vec::new();
    loop {
        line.clear();
        if reader.read_until(b'\n', &mut line)? == 0 {
            break;
        }
        if line.last() != Some(&b'\n') {
            break;
        }
        // A crash may leave an incomplete record before later valid events.
        // History is informational and must not block inspection of saved files.
        let Ok(event) = serde_json::from_slice::<SessionEvent>(&line) else {
            continue;
        };
        events.push(event);
    }
    Ok(events)
}
