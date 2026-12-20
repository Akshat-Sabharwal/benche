use serde_json::Value;
use std::{path::Path, process::Command};
use tempfile::TempDir;

fn run(data: &Path, cwd: &Path, args: &[&str]) -> String {
    let output = Command::new(env!("CARGO_BIN_EXE_benche"))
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
        run(&data, root, &["create", name, "--closed"]);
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
            .any(|line| line.split_whitespace().collect::<Vec<_>>()
                == ["q/", "-", "-", "0", "B", "-"])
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
    assert_eq!(
        parent.split_whitespace().collect::<Vec<_>>(),
        ["n/", "-", "-", "0", "B", "-"],
        "{tree}"
    );
    assert!(
        tree.lines()
            .any(|line| line.split_whitespace().collect::<Vec<_>>()
                == ["virtual/", "-", "-", "0", "B", "-"]),
        "{tree}"
    );
    assert_eq!(tree.lines().filter(|line| line.contains(" n/ ")).count(), 1);
    let scoped_tree = run(&data, root, &["ls", "n:m", "--tree"]);
    assert!(scoped_tree.contains("q/") && scoped_tree.contains("r"));
    assert!(!tree.contains('▾') && !tree.contains('▸'));
    assert!(!scoped_tree.contains("virtual") && !scoped_tree.contains("other"));
    assert!(run(&data, root, &["ls", "n:m:q:r"]).contains("No workspaces under"));

    let completions = Command::new(env!("CARGO_BIN_EXE_benche"))
        .env("BENCHE_COMPLETE", "zsh")
        .env("BENCHE_DATA_DIR", &data)
        .env("_CLAP_COMPLETE_INDEX", "2")
        .args(["--", "benche", "ls", "n:"])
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
    let output = Command::new(env!("CARGO_BIN_EXE_benche"))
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
        run(&data, root, &["create", name, "--closed"]);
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
    run(&data, root, &["create", "sample", "--closed"]);
    run(&data, root, &["create", "old-child", "--closed"]);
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
            .any(|line| line.split_whitespace().collect::<Vec<_>>()
                == ["sample/", "-", "-", "0", "B", "-"]),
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

#[test]
fn batch_workspaces_validate_and_aggregate_saved_deltas() {
    let temp = TempDir::new().unwrap();
    let root = temp.path();
    let data = root.join("data");
    let a = root.join("a");
    let b = root.join("b");
    std::fs::create_dir(&a).unwrap();
    std::fs::create_dir(&b).unwrap();
    run(
        &data,
        root,
        &["create", "group:a", "group:nested:b", "other"],
    );
    fails(&data, root, &["create", "new", "group"]);
    assert!(!run(&data, root, &["ls", "--json"]).contains("\"new\""));
    fails(&data, root, &["create", "same", "same:child"]);
    fails(&data, root, &["rm", "other", "missing"]);
    fails(&data, root, &["rename", "other", "new", "group:a", "group"]);
    fails(
        &data,
        root,
        &[
            "open",
            "group:a",
            "group:nested:b",
            "--path",
            a.to_str().unwrap(),
            "--path",
            a.to_str().unwrap(),
        ],
    );
    std::fs::write(b.join("existing"), b"occupied").unwrap();
    fails(
        &data,
        root,
        &[
            "open",
            "group:a",
            "group:nested:b",
            "--path",
            a.to_str().unwrap(),
            "--path",
            b.to_str().unwrap(),
        ],
    );
    assert!(std::fs::read_dir(&a).unwrap().next().is_none());
    std::fs::remove_file(b.join("existing")).unwrap();
    run(
        &data,
        root,
        &[
            "open",
            "group:a",
            "group:nested:b",
            "--path",
            a.to_str().unwrap(),
            "--path",
            b.to_str().unwrap(),
        ],
    );
    std::fs::write(a.join("file"), b"abc").unwrap();
    std::fs::write(b.join("file"), b"12345").unwrap();
    fails(&data, root, &["rm", "other", "group:a"]);
    fails(&data, root, &["close", "group:a", "other"]);
    assert!(a.join("file").exists());
    run(&data, root, &["close", "group:a", "group:nested:b"]);
    assert!(!a.join("file").exists() && !b.join("file").exists());
    let listing = run(&data, root, &["ls", "--tree"]);
    assert!(
        listing
            .lines()
            .any(|line| line.split_whitespace().collect::<Vec<_>>()
                == ["group/", "-", "-", "8", "B", "-"]),
        "{listing}"
    );
    assert!(
        listing
            .lines()
            .any(|line| line.split_whitespace().collect::<Vec<_>>()
                == ["nested/", "-", "-", "5", "B", "-"]),
        "{listing}"
    );
    let inspected: Vec<Value> = serde_json::from_str(&run(
        &data,
        root,
        &["inspect", "group:a", "group:nested:b", "--json"],
    ))
    .unwrap();
    assert_eq!(inspected[0]["stored_size"], 3);
    assert_eq!(inspected[1]["stored_size"], 5);
    let listed: Vec<Value> = serde_json::from_str(&run(
        &data,
        root,
        &["ls", "group", "group:nested", "--json"],
    ))
    .unwrap();
    assert_eq!(listed.len(), 2);
    run(
        &data,
        root,
        &[
            "rename",
            "group:a",
            "group:nested:b",
            "group:nested:b",
            "group:a",
        ],
    );
    let swapped: Vec<Value> = serde_json::from_str(&run(
        &data,
        root,
        &["inspect", "group:a", "group:nested:b", "--json"],
    ))
    .unwrap();
    assert_eq!(swapped[0]["id"], inspected[1]["id"]);
    assert_eq!(swapped[1]["id"], inspected[0]["id"]);
    run(&data, root, &["rm", "group:a", "group:nested:b", "other"]);
    assert_eq!(run(&data, root, &["ls", "--json"]).trim(), "[]");
}

#[test]
fn template_batches_preserve_revision_references() {
    let temp = TempDir::new().unwrap();
    let root = temp.path();
    let data = root.join("data");
    let a = root.join("a");
    let b = root.join("b");
    std::fs::create_dir(&a).unwrap();
    std::fs::create_dir(&b).unwrap();
    std::fs::write(a.join("file"), b"baseline").unwrap();
    run(
        &data,
        root,
        &[
            "template",
            "add",
            "first",
            a.to_str().unwrap(),
            "second",
            b.to_str().unwrap(),
        ],
    );
    run(&data, root, &["create", "a", "b", "--template", "first"]);
    fails(&data, root, &["template", "rm", "second", "first"]);
    assert!(run(&data, root, &["template", "ls"]).contains("second"));
    run(&data, root, &["open", "a", "--path", b.to_str().unwrap()]);
    run(&data, &b, &["template", "create", "third", "fourth"]);
    run(&data, root, &["close", "a"]);
    run(&data, root, &["rm", "a", "b"]);
    run(
        &data,
        root,
        &["template", "rm", "first", "second", "third", "fourth"],
    );
    let templates = run(&data, root, &["template", "ls"]);
    assert!(
        !templates.contains("first")
            && !templates.contains("second")
            && !templates.contains("third")
            && !templates.contains("fourth")
    );
}
