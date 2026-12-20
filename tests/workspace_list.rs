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
fn scoped_listing_preserves_names_and_distinguishes_real_parents_from_namespaces() {
    let temp = TempDir::new().unwrap();
    let root = temp.path();
    let data = root.join("data");
    for name in [
        "n",
        "n:m",
        "n:m:q",
        "n:m:q:r",
        "n:mm",
        "n:virtual:leaf",
        "other",
    ] {
        run(&data, root, &["create", name]);
    }
    let scoped: Vec<Value> =
        serde_json::from_str(&run(&data, root, &["ls", "n:m", "--json"])).unwrap();
    assert_eq!(
        scoped
            .iter()
            .map(|item| item["name"].as_str().unwrap())
            .collect::<Vec<_>>(),
        ["n:m:q", "n:m:q:r"]
    );
    let scoped = run(&data, root, &["ls", "n:m"]);
    assert!(scoped.contains("n:m:q") && scoped.contains("n:m:q:r"));
    assert!(!scoped.contains("n:mm") && !scoped.contains("other") && !scoped.contains("virtual"));
    let tree = run(&data, root, &["ls", "--tree"]);
    let parent = tree.lines().find(|line| line.contains(" n/ ")).unwrap();
    assert!(parent.contains("Closed"), "{tree}");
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
