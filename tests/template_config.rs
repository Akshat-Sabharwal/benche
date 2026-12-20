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
fn ok(data: &Path, cwd: &Path, args: &[&str]) -> Output {
    let out = run(data, cwd, args);
    assert!(
        out.status.success(),
        "{args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    out
}
fn inspect(data: &Path, cwd: &Path, name: &str) -> serde_json::Value {
    serde_json::from_slice(&ok(data, cwd, &["inspect", name, "--json"]).stdout).unwrap()
}

#[test]
fn yaml_template_policy_is_private_and_pinned_to_revision() {
    let temp = TempDir::new().unwrap();
    let root = temp.path();
    let data = root.join("data");
    let source = root.join("source");
    let work = root.join("work");
    fs::create_dir_all(source.join("src/deep")).unwrap();
    fs::create_dir_all(source.join("src/shared")).unwrap();
    fs::create_dir(&work).unwrap();
    fs::write(source.join("src/deep/main.rs"), b"initial").unwrap();
    fs::write(source.join("src/deep/extra.rs"), b"outside allowlist").unwrap();
    fs::write(source.join("src/shared/keep"), b"included").unwrap();
    fs::write(source.join("src/shared/ignore"), b"excluded").unwrap();
    fs::write(
        source.join("package.json"),
        br#"{"packageManager":"npm@11"}"#,
    )
    .unwrap();
    let config = r#"version: 1
description: Example starter
package_manager: yarn
inclusions:
  - src/deep/main.rs
  - src/shared
  - package.json
  - config.devspace.yaml
exclusions:
  - src/shared/ignore
"#;
    fs::write(source.join("config.devspace.yaml"), config).unwrap();
    ok(
        &data,
        root,
        &["template", "add", "starter", source.to_str().unwrap()],
    );
    let listed = ok(&data, root, &["template", "ls"]);
    assert!(String::from_utf8_lossy(&listed.stdout).contains("Example starter"));
    assert_eq!(
        fs::read_to_string(source.join("config.devspace.yaml")).unwrap(),
        config
    );
    let imported = fs::read_dir(data.join("templates"))
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path();
    assert!(imported.join("config.devspace.yaml").is_file());
    assert!(!imported.join("tree/config.devspace.yaml").exists());
    ok(
        &data,
        &work,
        &["create", "project", "--template", "starter", "--open"],
    );
    let info = inspect(&data, root, "project");
    assert_eq!(info["package_manager"], "yarn");
    assert_eq!(info["template_config_excluded"], true);
    assert_eq!(info["inclusions"].as_array().unwrap().len(), 4);
    assert_eq!(fs::read(work.join("src/deep/main.rs")).unwrap(), b"initial");
    assert!(work.join("src/shared/keep").exists());
    assert!(!work.join("src/shared/ignore").exists());
    assert!(!work.join("src/deep/extra.rs").exists());
    assert!(!work.join("config.devspace.yaml").exists());
    fs::write(work.join("src/deep/main.rs"), b"edited").unwrap();
    fs::write(work.join("src/shared/new"), b"saved").unwrap();
    fs::write(work.join("unlisted"), b"discarded").unwrap();
    fs::write(work.join("config.devspace.yaml"), b"template only").unwrap();
    ok(&data, &work, &["close"]);

    fs::write(
        source.join("config.devspace.yaml"),
        "package_manager: npm\n",
    )
    .unwrap();
    ok(
        &data,
        root,
        &[
            "template",
            "add",
            "starter",
            source.to_str().unwrap(),
            "--package-manager",
            "pnpm",
        ],
    );
    ok(&data, root, &["create", "latest", "--template", "starter"]);
    assert_eq!(inspect(&data, root, "latest")["package_manager"], "pnpm");
    assert_eq!(inspect(&data, root, "project")["package_manager"], "yarn");
    ok(&data, &work, &["open", "project"]);
    assert_eq!(fs::read(work.join("src/deep/main.rs")).unwrap(), b"edited");
    assert_eq!(fs::read(work.join("src/shared/new")).unwrap(), b"saved");
    assert!(!work.join("unlisted").exists());
    assert!(!work.join("config.devspace.yaml").exists());
    ok(&data, &work, &["close"]);
}

#[test]
fn empty_inclusions_preserve_all_nonexcluded_files_and_invalid_config_fails() {
    let temp = TempDir::new().unwrap();
    let root = temp.path();
    let data = root.join("data");
    let source = root.join("source");
    let work = root.join("work");
    fs::create_dir_all(source.join("nested")).unwrap();
    fs::create_dir(&work).unwrap();
    fs::write(
        source.join("nested/config.devspace.yaml"),
        b"ordinary project data",
    )
    .unwrap();
    fs::write(source.join("plain"), b"keep").unwrap();
    fs::write(source.join("skip"), b"discard").unwrap();
    fs::write(source.join("config.devspace.yaml"), "exclusions: [skip]\n").unwrap();
    ok(
        &data,
        root,
        &["template", "add", "all", source.to_str().unwrap()],
    );
    ok(
        &data,
        &work,
        &["create", "box", "--template", "all", "--open"],
    );
    assert!(work.join("plain").exists());
    assert!(work.join("nested/config.devspace.yaml").exists());
    assert!(!work.join("skip").exists());
    assert!(!work.join("config.devspace.yaml").exists());
    ok(&data, &work, &["close"]);
    fs::write(source.join("config.devspace.yaml"), "exclusions: [\n").unwrap();
    let out = run(
        &data,
        root,
        &["template", "add", "invalid", source.to_str().unwrap()],
    );
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("invalid template configuration"));
    assert!(
        !String::from_utf8_lossy(&ok(&data, root, &["template", "ls"]).stdout).contains("invalid")
    );
    assert_eq!(fs::read(source.join("plain")).unwrap(), b"keep");
    ok(&data, root, &["rm", "box"]);
    assert!(!run(&data, root, &["rm", "box", "--yes"]).status.success());
}

#[test]
fn completion_scripts_and_dynamic_names_are_available_without_initializing_a_store() {
    let temp = TempDir::new().unwrap();
    let root = temp.path();
    let data = root.join("data");
    let script = Command::new(env!("CARGO_BIN_EXE_devspace"))
        .env("DEVSPACE_COMPLETE", "zsh")
        .env("DEVSPACE_DATA_DIR", &data)
        .current_dir(root)
        .output()
        .unwrap();
    assert!(
        script.status.success(),
        "{}",
        String::from_utf8_lossy(&script.stderr)
    );
    assert!(String::from_utf8_lossy(&script.stdout).contains("#compdef devspace"));
    assert!(!data.exists());
    assert!(!String::from_utf8_lossy(&ok(&data, root, &["--help"]).stdout).contains("completions"));
    ok(&data, root, &["create", "projects:alpha"]);
    let out = Command::new(env!("CARGO_BIN_EXE_devspace"))
        .env("DEVSPACE_COMPLETE", "zsh")
        .env("_CLAP_COMPLETE_INDEX", "4")
        .args([
            "--",
            "devspace",
            "--data-dir",
            data.to_str().unwrap(),
            "open",
            "proj",
        ])
        .current_dir(root)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(
        String::from_utf8_lossy(&out.stdout).contains("projects\\:alpha"),
        "{}",
        String::from_utf8_lossy(&out.stdout)
    );
    let list = ok(&data, root, &["ls", "projects"]);
    let text = String::from_utf8_lossy(&list.stdout);
    assert!(
        text.contains("Workspace")
            && text.contains("Delta")
            && text.contains("alpha")
            && !text.contains("projects:alpha")
    );
}
