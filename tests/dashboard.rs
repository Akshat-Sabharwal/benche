use benche::Engine;
use std::{fs, path::Path, process::Command};

fn git(root: &Path, args: &[&str]) {
    let output = Command::new("git")
        .current_dir(root)
        .args([
            "-c",
            "user.name=Tester",
            "-c",
            "user.email=test@example.org",
            "-c",
            "commit.gpgSign=false",
        ])
        .args(args)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
fn saved_git_log_combines_template_and_workspace_without_opening() -> anyhow::Result<()> {
    let temp = tempfile::tempdir()?;
    let engine = Engine::new(Some(temp.path().join("data")))?;
    let source = temp.path().join("starter");
    let target = temp.path().join("project");
    fs::create_dir(&source)?;
    fs::create_dir(&target)?;
    git(&source, &["init", "-q"]);
    git(&source, &["commit", "--allow-empty", "-m", "First"]);
    engine.template_add("git", &source, vec![], None)?;
    engine.create("demo", Some("git"), vec![], true, false, &target)?;
    git(&target, &["commit", "--allow-empty", "-m", "Second"]);
    let live = engine.git_log("demo")?.unwrap();
    assert_eq!(live[0].subject, "Second");
    engine.close(&target)?;
    let saved = engine.git_log("demo")?.unwrap();
    assert_eq!(saved.len(), 2);
    assert_eq!(saved[0].hash, live[0].hash);
    assert_eq!(saved[1].subject, "First");
    assert_eq!(engine.inspect("demo")?.state, "closed");
    assert!(fs::read_dir(target)?.next().is_none());
    Ok(())
}

#[test]
fn snapshot_only_lists_present_entries_and_effective_policy() -> anyhow::Result<()> {
    let temp = tempfile::tempdir()?;
    let engine = Engine::new(Some(temp.path().join("data")))?;
    let source = temp.path().join("starter");
    let target = temp.path().join("project");
    fs::create_dir_all(source.join("src"))?;
    fs::create_dir(&target)?;
    fs::write(
        source.join("config.benche.yaml"),
        "inclusions: [src]\nexclusions: [cache]\n",
    )?;
    fs::write(source.join("src/removed"), "old")?;
    fs::write(source.join("src/edited"), "old")?;
    fs::write(source.join("omitted"), "never opened")?;
    engine.template_add("starter", &source, vec![], None)?;
    engine.create("demo", Some("starter"), vec![], true, false, &target)?;
    fs::remove_file(target.join("src/removed"))?;
    fs::write(target.join("src/edited"), "new contents")?;
    fs::write(target.join("src/cache"), "ignored")?;
    fs::write(target.join("extra"), "ignored")?;
    fs::write(target.join("src/new"), "included")?;
    let files = engine.snapshot_files("demo")?;
    assert_eq!(
        files
            .iter()
            .map(|f| (f.path.as_str(), f.state.as_str()))
            .collect::<Vec<_>>(),
        [
            ("extra", "excluded"),
            ("src", "included"),
            ("src/cache", "excluded"),
            ("src/edited", "included"),
            ("src/new", "included")
        ]
    );
    assert!(engine.git_log("demo")?.is_none());
    engine.close(&target)?;
    let saved = engine.snapshot_files("demo")?;
    assert_eq!(saved.len(), 3);
    assert!(saved.iter().all(|file| file.state == "included"));
    assert!(engine.git_log("demo")?.is_none());
    Ok(())
}

#[test]
fn spacelog_tracks_only_saved_and_pending_file_changes_across_switches() -> anyhow::Result<()> {
    use benche::{FileChange::*, WorkspaceLog};
    let temp = tempfile::tempdir()?;
    let engine = Engine::new(Some(temp.path().join("data")))?;
    let target = temp.path().join("work");
    fs::create_dir(&target)?;
    engine.create("demo", None, vec!["ignore".into()], true, false, &target)?;
    engine.create("other", None, vec![], false, false, &target)?;
    let batches = || {
        let WorkspaceLog::Spacelog(log) = engine.workspace_log("demo").unwrap() else {
            panic!("expected Spacelog")
        };
        log
    };
    assert!(batches().is_empty());
    fs::create_dir(target.join("src"))?;
    fs::write(target.join("src/main"), "one")?;
    fs::write(target.join("ignore"), "ignore")?;
    let pending = batches();
    assert_eq!(pending[0].saved_at, None);
    assert_eq!(pending[0].files.len(), 1);
    assert_eq!(pending[0].files["src/main"], Created);
    engine.switch("other", &target)?;
    assert!(batches()[0].saved_at.is_some());
    engine.switch("demo", &target)?;
    fs::write(target.join("src/main"), "two")?;
    assert_eq!(batches()[0].files["src/main"], Modified);
    engine.close(&target)?;
    engine.open("demo", &target)?;
    fs::remove_file(target.join("src/main"))?;
    engine.close(&target)?;
    engine.open("demo", &target)?;
    engine.close(&target)?;
    let saved = batches();
    assert_eq!(saved.len(), 3);
    assert_eq!(saved[0].files["src/main"], Deleted);
    assert_eq!(saved[1].files["src/main"], Modified);
    assert_eq!(saved[2].files["src/main"], Created);
    engine.open("demo", &target)?;
    git(&target, &["init", "-q"]);
    assert!(
        matches!(engine.workspace_log("demo")?, WorkspaceLog::Git(ref entries) if entries.is_empty())
    );
    engine.close(&target)?;
    assert!(
        matches!(engine.workspace_log("demo")?, WorkspaceLog::Git(ref entries) if entries.is_empty())
    );
    Ok(())
}

#[test]
fn template_namespaces_scope_revisions_and_reject_leaf_conflicts() -> anyhow::Result<()> {
    let temp = tempfile::tempdir()?;
    let data = temp.path().join("store");
    let engine = Engine::new(Some(data.clone()))?;
    let source = temp.path().join("src");
    fs::create_dir(&source)?;
    for name in ["team:web:app", "team:web:app", "team:docs", "shared"] {
        engine.template_add(name, &source, vec![], None)?;
    }
    for name in [
        "team",
        "team:web",
        "team:docs:one",
        "builtin",
        "empty:nested",
    ] {
        assert!(engine.template_add(name, &source, vec![], None).is_err());
    }
    let list = |args: &[&str]| {
        let result = Command::new(env!("CARGO_BIN_EXE_benche"))
            .arg("--data-dir")
            .arg(&data)
            .args(["template", "ls"])
            .args(args)
            .output()
            .unwrap();
        assert!(result.status.success());
        String::from_utf8(result.stdout).unwrap()
    };
    let root = list(&[]);
    assert!(root.contains("team/") && root.contains("shared") && root.contains("builtin:rust"));
    assert!(!root.contains("docs"));
    let team = list(&["team"]);
    assert!(
        team.contains("web/")
            && team.contains("docs")
            && !team.contains("builtin:rust")
            && !team.contains("shared")
    );
    assert_eq!(list(&["team:web"]).matches("app").count(), 2);
    assert_eq!(
        engine
            .create(
                "demo",
                Some("team:web:app@1"),
                vec![],
                false,
                false,
                &source
            )?
            .template,
        "team:web:app@1"
    );
    Ok(())
}
