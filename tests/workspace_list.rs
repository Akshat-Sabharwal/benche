use serde_json::Value;
use std::{path::Path, process::Command};
use tempfile::TempDir;

fn run(data: &Path, cwd: &Path, args: &[&str]) -> String {
    let output = Command::new(env!("CARGO_BIN_EXE_devspace"))
        .arg("--data-dir")
        .arg(data)
        .args(args)
        .current_dir(cwd)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{args:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).unwrap()
}

#[test]
fn scoped_listing_preserves_leaf_names_and_virtual_namespaces() {
    let temp = TempDir::new().unwrap();
    let root = temp.path();
    let data = root.join("data");
    for name in ["n:m:q:leaf", "n:m:q:r", "n:mm", "n:virtual:leaf", "other"] {
        run(&data, root, &["create", name]);
    }
    let scoped: Vec<Value> =
        serde_json::from_str(&run(&data, root, &["ls", "n:m", "--json"])).unwrap();
    assert_eq!(
        scoped
            .iter()
            .map(|item| item["name"].as_str().unwrap())
            .collect::<Vec<_>>(),
        ["n:m:q:leaf", "n:m:q:r"]
    );
    let top = run(&data, root, &["ls"]);
    assert!(top.contains("n/") && top.contains("other"));
    assert!(!top.contains("n:m") && !top.contains("virtual") && !top.contains("leaf"));
    let scoped = run(&data, root, &["ls", "n:m"]);
    assert!(
        scoped
            .lines()
            .any(|line| line.contains("q/") && line.contains("Namespace"))
    );
    assert!(
        !scoped.contains("n:m:q")
            && !scoped.contains("other")
            && !scoped.contains("virtual")
            && !scoped.contains("leaf")
    );
    let leaves = run(&data, root, &["ls", "n:m:q"]);
    assert!(
        leaves
            .lines()
            .any(|line| line.contains(" leaf ") && line.contains("Closed"))
    );
    assert!(
        leaves
            .lines()
            .any(|line| line.contains(" r ") && line.contains("Closed"))
    );
    assert!(!leaves.contains("n:m:q") && !leaves.contains("other"));
    let tree = run(&data, root, &["ls", "--tree"]);
    let parent = tree.lines().find(|line| line.contains(" n/ ")).unwrap();
    assert!(parent.contains("Namespace"), "{tree}");
    assert!(
        tree.lines()
            .any(|line| line.contains("virtual/") && line.contains("Namespace")),
        "{tree}"
    );
    assert_eq!(tree.lines().filter(|line| line.contains(" n/ ")).count(), 1);
    let scoped_tree = run(&data, root, &["ls", "n:m", "--tree"]);
    assert!(scoped_tree.contains("q/") && scoped_tree.contains("r"));
    assert!(!tree.contains('▾') && !tree.contains('▸'));
    assert!(!scoped_tree.contains("virtual") && !scoped_tree.contains("other"));
    assert!(run(&data, root, &["ls", "n:m:q:r"]).contains("No workspaces under"));

    let completions = Command::new(env!("CARGO_BIN_EXE_devspace"))
        .env("DEVSPACE_COMPLETE", "zsh")
        .env("DEVSPACE_DATA_DIR", &data)
        .env("_CLAP_COMPLETE_INDEX", "2")
        .args(["--", "devspace", "ls", "n:"])
        .current_dir(root)
        .output()
        .unwrap();
    assert!(completions.status.success());
    let completions = String::from_utf8_lossy(&completions.stdout);
    assert!(
        completions.contains("n\\:m") && completions.contains("n\\:virtual"),
        "{completions}"
    );
    assert!(!completions.contains("n\\:mm"), "{completions}");
}

fn fails(data: &Path, cwd: &Path, args: &[&str]) -> String {
    let output = Command::new(env!("CARGO_BIN_EXE_devspace"))
        .arg("--data-dir")
        .arg(data)
        .args(args)
        .current_dir(cwd)
        .output()
        .unwrap();
    assert!(!output.status.success(), "{args:?} unexpectedly succeeded");
    String::from_utf8_lossy(&output.stderr).into_owned()
}

#[test]
fn creation_and_rename_reject_workspace_namespace_conflicts() {
    let temp = TempDir::new().unwrap();
    let root = temp.path();
    let data = root.join("data");
    for name in [
        "first",
        "sample",
        "group1:first",
        "group3:sample",
        "sample-other:leaf",
    ] {
        run(&data, root, &["create", name]);
    }
    assert!(fails(&data, root, &["create", "sample:first"]).contains("workspace sample occupies"));
    assert!(fails(&data, root, &["create", "first:sample"]).contains("workspace first occupies"));
    assert!(
        fails(&data, root, &["create", "group1"]).contains("namespace group1 already contains")
    );
    assert!(
        fails(&data, root, &["rename", "sample", "group1"])
            .contains("namespace group1 already contains")
    );
    assert!(
        fails(&data, root, &["rename", "sample", "group1:first:nested"])
            .contains("workspace group1:first occupies")
    );
    let before: Value =
        serde_json::from_str(&run(&data, root, &["inspect", "first", "--json"])).unwrap();
    run(&data, root, &["rename", "first", "first:leaf"]);
    let after: Value =
        serde_json::from_str(&run(&data, root, &["inspect", "first:leaf", "--json"])).unwrap();
    assert_eq!(before["id"], after["id"]);
    run(&data, root, &["rename", "first:leaf", "first"]);
    assert!(fails(&data, root, &["create", "first:nested"]).contains("workspace first occupies"));
}

#[test]
fn existing_conflicts_remain_accessible_as_separate_workspace_and_container_rows() {
    let temp = TempDir::new().unwrap();
    let root = temp.path();
    let data = root.join("data");
    run(&data, root, &["create", "sample"]);
    run(&data, root, &["create", "old-child"]);
    let registry_path = data.join("registry.json");
    let mut registry: Value =
        serde_json::from_slice(&std::fs::read(&registry_path).unwrap()).unwrap();
    let instances = registry["instances"].as_object_mut().unwrap();
    let id = instances.remove("old-child").unwrap();
    instances.insert("sample:nested".into(), id.clone());
    std::fs::write(&registry_path, serde_json::to_vec(&registry).unwrap()).unwrap();
    let tree = run(&data, root, &["ls", "--tree"]);
    assert!(
        tree.lines()
            .any(|line| line.contains(" sample ") && line.contains("Closed")),
        "{tree}"
    );
    assert!(
        tree.lines()
            .any(|line| line.contains("sample/") && line.contains("Namespace")),
        "{tree}"
    );
    assert!(
        fails(&data, root, &["create", "sample:another"]).contains("workspace sample occupies")
    );
    run(&data, root, &["rename", "sample:nested", "group:child"]);
    let after: Value =
        serde_json::from_str(&run(&data, root, &["inspect", "group:child", "--json"])).unwrap();
    assert_eq!(after["id"], id);
}
