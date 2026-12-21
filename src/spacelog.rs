use crate::{
    GitCommit,
    store::Change,
    tree::{Entry, Manifest},
};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Debug)]
pub enum WorkspaceLog {
    Git(Vec<GitCommit>),
    Spacelog(Vec<SpaceBatch>),
}

#[derive(Debug, Serialize, Deserialize)]
pub struct SpaceBatch {
    /// Pending changes have no save time.
    pub saved_at: Option<u64>,
    pub files: BTreeMap<String, FileChange>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FileChange {
    Created,
    Modified,
    Deleted,
}

impl SpaceBatch {
    pub(crate) fn from_changes(previous: &Manifest, changes: &BTreeMap<String, Change>) -> Self {
        let files = changes
            .iter()
            .filter_map(|(path, change)| {
                if path == ".git" || path.starts_with(".git/") {
                    return None;
                }
                let was_file = previous
                    .get(path)
                    .is_some_and(|entry| !matches!(entry, Entry::Directory { .. }));
                let is_file = match change {
                    Change::Added(entry) | Change::Modified(entry) => {
                        !matches!(entry, Entry::Directory { .. })
                    }
                    Change::Deleted => false,
                };
                let kind = match (was_file, is_file) {
                    (false, false) => return None,
                    (true, false) => FileChange::Deleted,
                    (false, true) => FileChange::Created,
                    (true, true) => FileChange::Modified,
                };
                Some((path.clone(), kind))
            })
            .collect();
        Self {
            saved_at: None,
            files,
        }
    }
}
