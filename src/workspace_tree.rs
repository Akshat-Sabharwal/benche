use devspace::InstanceInfo;
use std::collections::{BTreeMap, HashSet};

pub(crate) struct Namespace<'a> {
    pub name: String,
    pub label: String,
    pub workspace: Option<&'a InstanceInfo>,
    pub children: BTreeMap<String, Namespace<'a>>,
}

pub(crate) struct WorkspaceTree<'a> {
    roots: BTreeMap<String, Namespace<'a>>,
}

pub(crate) struct WorkspaceRow<'a, 'b> {
    pub node: &'a Namespace<'b>,
    pub depth: usize,
    pub is_container: bool,
}

impl<'a, 'b> WorkspaceRow<'a, 'b> {
    pub fn workspace(&self) -> Option<&'b InstanceInfo> {
        if self.is_container {
            None
        } else {
            self.node.workspace
        }
    }
}

impl<'a> WorkspaceTree<'a> {
    pub fn new(instances: &'a [InstanceInfo], scope: Option<&str>) -> Self {
        let mut roots = BTreeMap::new();
        for workspace in instances {
            let relative = if let Some(scope) = scope {
                let Some(relative) = workspace
                    .name
                    .strip_prefix(scope)
                    .and_then(|rest| rest.strip_prefix(':'))
                else {
                    continue;
                };
                relative
            } else {
                &workspace.name
            };
            let mut children = &mut roots;
            let mut full_name = scope.unwrap_or("").to_owned();
            let mut parts = relative.split(':').peekable();
            while let Some(part) = parts.next() {
                if !full_name.is_empty() {
                    full_name.push(':');
                }
                full_name.push_str(part);
                let node = children
                    .entry(part.to_owned())
                    .or_insert_with(|| Namespace {
                        name: full_name.clone(),
                        label: part.to_owned(),
                        workspace: None,
                        children: BTreeMap::new(),
                    });
                if parts.peek().is_none() {
                    node.workspace = Some(workspace);
                }
                children = &mut node.children;
            }
        }
        Self { roots }
    }

    pub fn has_nested(&self) -> bool {
        self.roots.values().any(|node| !node.children.is_empty())
    }

    /// With no expansion set, return the complete hierarchy for static output.
    pub fn rows(&self, expanded: Option<&HashSet<&str>>) -> Vec<WorkspaceRow<'_, 'a>> {
        fn visit<'a, 'b>(
            nodes: &'a BTreeMap<String, Namespace<'b>>,
            depth: usize,
            expanded: Option<&HashSet<&str>>,
            rows: &mut Vec<WorkspaceRow<'a, 'b>>,
        ) {
            for node in nodes.values() {
                // Older registries may contain a leaf and namespace of the same
                // name. Keep the actual workspace and inferred group separate
                // until the user resolves the conflict by renaming a workspace.
                if node.workspace.is_some() {
                    rows.push(WorkspaceRow {
                        node,
                        depth,
                        is_container: false,
                    });
                }
                if !node.children.is_empty() {
                    rows.push(WorkspaceRow {
                        node,
                        depth,
                        is_container: true,
                    });
                    if expanded.is_none_or(|expanded| expanded.contains(node.name.as_str())) {
                        visit(&node.children, depth + 1, expanded, rows);
                    }
                }
            }
        }
        let mut result = Vec::new();
        visit(&self.roots, 0, expanded, &mut result);
        result
    }
}
