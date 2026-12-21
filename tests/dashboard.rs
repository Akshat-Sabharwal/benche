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
