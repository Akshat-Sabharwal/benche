use serde_json::Value;
use std::{
    fs,
    path::Path,
    process::{Command, Output},
};
use tempfile::TempDir;

fn run(data: &Path, cwd: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_devspace"))
        .arg("--data-dir")
        .arg(data)
        .args(args)
        .current_dir(cwd)
        .output()
        .unwrap()
}
fn ok(data: &Path, cwd: &Path, args: &[&str]) -> String {
    let out = run(data, cwd, args);
    assert!(
        out.status.success(),
        "{args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8(out.stdout).unwrap()
}
fn inspect(data: &Path, cwd: &Path, name: &str) -> Value {
    serde_json::from_str(&ok(data, cwd, &["inspect", name, "--json"])).unwrap()
}

#[test]
fn checkpoint_captures_live_files_and_keeps_independent_revisions() {
    let temp = TempDir::new().unwrap();
    let root = temp.path();
    let data = root.join("data");
    let source = root.join("source");
    let work = root.join("work");
    let first = root.join("first");
    let latest = root.join("latest");
    fs::create_dir_all(source.join("src")).unwrap();
    for dir in [&work, &first, &latest] {
        fs::create_dir(dir).unwrap();
    }
    fs::write(source.join("src/main.js"), "initial").unwrap();
    fs::write(source.join("src/remove.js"), "old").unwrap();
    fs::write(source.join("package.json"), "{}\n").unwrap();
    fs::write(
        source.join("config.devspace.yaml"),
        "package_manager: pnpm\ninclusions: [src, package.json]\nexclusions: [cache]\n",
    )
    .unwrap();
    ok(
        &data,
        root,
        &["template", "add", "starter", source.to_str().unwrap()],
    );
    ok(
        &data,
        &work,
        &["create", "project", "--template", "starter", "--open"],
    );
    fs::write(work.join("src/main.js"), "first checkpoint").unwrap();
    fs::create_dir(work.join("src/cache")).unwrap();
    fs::write(work.join("src/cache/temp"), "discarded").unwrap();
    fs::write(work.join("outside"), "unlisted").unwrap();
    let before = inspect(&data, root, "project");
    assert!(ok(&data, &work, &["template", "checkpoint", "checkpoint"]).contains("checkpoint@1"));
    assert_eq!(
        fs::read_to_string(work.join("src/main.js")).unwrap(),
        "first checkpoint"
    );
    assert!(work.join("src/cache/temp").exists() && work.join("outside").exists());
    let after = inspect(&data, root, "project");
    assert_eq!(after["id"], before["id"]);
    assert_eq!(after["template"], "starter@1");
    assert_eq!(after["state"], "open");
    assert!(
        after["history"]
            .as_array()
            .unwrap()
            .iter()
            .any(|event| event["event"] == "checkpoint" && event["detail"] == "checkpoint@1")
    );

    // A root configuration specifies the policy for the new revision.
    let config = "package_manager: yarn\ninclusions: [src, outside]\nexclusions: [cache]\n";
    fs::write(work.join("config.devspace.yaml"), config).unwrap();
    fs::write(work.join("src/main.js"), "second checkpoint").unwrap();
    fs::remove_file(work.join("src/remove.js")).unwrap();
    assert!(ok(&data, &work, &["template", "checkpoint", "checkpoint"]).contains("checkpoint@2"));
    assert_eq!(
        fs::read_to_string(work.join("config.devspace.yaml")).unwrap(),
        config
    );
    fs::write(work.join("src/main.js"), "later changes").unwrap();
    ok(
        &data,
        &first,
        &["create", "first", "--template", "checkpoint@1", "--open"],
    );
    assert_eq!(
        fs::read_to_string(first.join("src/main.js")).unwrap(),
        "first checkpoint"
    );
    assert!(first.join("src/remove.js").exists());
    assert!(first.join("package.json").exists());
    assert!(!first.join("outside").exists() && !first.join("src/cache").exists());
    assert_eq!(inspect(&data, root, "first")["package_manager"], "pnpm");
    ok(
        &data,
        &latest,
        &["create", "latest", "--template", "checkpoint", "--open"],
    );
    assert_eq!(
        fs::read_to_string(latest.join("src/main.js")).unwrap(),
        "second checkpoint"
    );
    assert!(!latest.join("src/remove.js").exists());
    assert!(!latest.join("package.json").exists());
    assert!(latest.join("outside").exists());
    assert!(!latest.join("config.devspace.yaml").exists() && !latest.join("src/cache").exists());
    assert_eq!(inspect(&data, root, "latest")["package_manager"], "yarn");
    assert_eq!(
        fs::read_to_string(work.join("src/main.js")).unwrap(),
        "later changes"
    );
    fs::write(work.join("config.devspace.yaml"), "exclusions: [\n").unwrap();
    let invalid = run(&data, &work, &["template", "checkpoint", "checkpoint"]);
    assert!(!invalid.status.success());
    assert!(
        !run(
            &data,
            root,
            &["create", "invalid-revision", "--template", "checkpoint@3"]
        )
        .status
        .success()
    );
    assert_eq!(inspect(&data, root, "project")["state"], "open");
    assert!(
        !run(&data, root, &["template", "checkpoint", "outside"])
            .status
            .success()
    );
}

#[test]
fn legacy_config_is_read_but_new_templates_use_canonical_filename() {
    let temp = TempDir::new().unwrap();
    let root = temp.path();
    let data = root.join("data");
    let source = root.join("source");
    let work = root.join("work");
    fs::create_dir(&source).unwrap();
    fs::create_dir(&work).unwrap();
    fs::write(
        source.join("devspace.yaml"),
        "package_manager: yarn\nexclusions: [skip]\n",
    )
    .unwrap();
    fs::write(source.join("keep"), "saved").unwrap();
    fs::write(source.join("skip"), "ignored").unwrap();
    ok(
        &data,
        root,
        &["template", "add", "legacy", source.to_str().unwrap()],
    );
    let stored = fs::read_dir(data.join("templates"))
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path();
    assert!(stored.join("config.devspace.yaml").is_file());
    ok(
        &data,
        &work,
        &["create", "legacy-box", "--template", "legacy", "--open"],
    );
    assert_eq!(
        inspect(&data, root, "legacy-box")["package_manager"],
        "yarn"
    );
    assert!(work.join("keep").exists());
    assert!(
        !work.join("skip").exists()
            && !work.join("devspace.yaml").exists()
            && !work.join("config.devspace.yaml").exists()
    );
}
