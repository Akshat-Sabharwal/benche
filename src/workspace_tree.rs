use benche::InstanceInfo;
use std::collections::BTreeMap;

pub(crate) struct Namespace<'a> {
    pub label: String,
    pub workspace: Option<&'a InstanceInfo>,
    pub children: BTreeMap<String, Namespace<'a>>,
}

impl Namespace<'_> {
    pub fn descendant_delta(&self) -> u64 {
        self.children.values().fold(0, |total, child| {
            total
                .saturating_add(child.workspace.map_or(0, |info| info.stored_size))
                .saturating_add(child.descendant_delta())
        })
    }
}

pub(crate) struct WorkspaceTree<'a> {
    roots: BTreeMap<String, Namespace<'a>>,
}

pub(crate) struct WorkspaceRow<'a, 'b> {
    pub node: &'a Namespace<'b>,
    pub depth: usize,
    pub path: String,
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
            let mut parts = relative.split(':').peekable();
            while let Some(part) = parts.next() {
                let node = children
                    .entry(part.to_owned())
                    .or_insert_with(|| Namespace {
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

    /// List the immediate contents, or recursively list every namespace level.
    pub fn rows(&self, expand_all: bool) -> Vec<WorkspaceRow<'_, 'a>> {
        fn visit<'a, 'b>(
            nodes: &'a BTreeMap<String, Namespace<'b>>,
            depth: usize,
            parent: &str,
            expand_all: bool,
            rows: &mut Vec<WorkspaceRow<'a, 'b>>,
        ) {
            for node in nodes.values() {
                let path = if parent.is_empty() {
                    node.label.clone()
                } else {
                    format!("{parent}:{}", node.label)
                };
                // Older registries may contain a leaf and namespace of the same
                // name. Keep the actual workspace and inferred group separate
                // until the user resolves the conflict by renaming a workspace.
                if node.workspace.is_some() {
                    rows.push(WorkspaceRow {
                        node,
                        depth,
                        path: path.clone(),
                        is_container: false,
                    });
                }
                if !node.children.is_empty() {
                    rows.push(WorkspaceRow {
                        node,
                        depth,
                        path: path.clone(),
                        is_container: true,
                    });
                    if expand_all {
                        visit(&node.children, depth + 1, &path, expand_all, rows);
                    }
                }
            }
        }
        let mut result = Vec::new();
        visit(&self.roots, 0, "", expand_all, &mut result);
        result
    }
}
