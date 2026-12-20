use serde_json::Value;
use std::{
    fs,
    path::{Path, PathBuf},
    process::{Command, Output},
};
use tempfile::TempDir;

struct Fixture {
    _temp: TempDir,
    root: PathBuf,
    home: PathBuf,
    config: PathBuf,
    data: PathBuf,
}
impl Fixture {
    fn new() -> Self {
        let temp = TempDir::new().unwrap();
        let root = temp.path().to_owned();
        let home = root.join("home");
        fs::create_dir(&home).unwrap();
        Self {
            _temp: temp,
            config: home.join("config"),
            data: home.join("share"),
            root,
            home,
        }
    }
    fn command(&self, cwd: &Path) -> Command {
        let mut command = Command::new(env!("CARGO_BIN_EXE_benche"));
        command
            .env("HOME", &self.home)
            .env("XDG_CONFIG_HOME", &self.config)
            .env("XDG_DATA_HOME", &self.data)
            .env_remove("BENCHE_DATA_DIR")
            .current_dir(cwd);
        command
    }
    fn run(&self, cwd: &Path, args: &[&str]) -> Output {
        self.command(cwd).args(args).output().unwrap()
    }
    fn ok(&self, cwd: &Path, args: &[&str]) -> String {
        let out = self.run(cwd, args);
        assert!(
            out.status.success(),
            "{args:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8(out.stdout).unwrap()
    }
}

#[test]
fn global_storage_moves_templates_snapshots_and_open_sessions() {
    let fixture = Fixture::new();
    let root = &fixture.root;
    let source = fixture.home.join("template");
    let work = fixture.home.join("work");
    let other = root.join("other");
    for path in [&source, &work, &other] {
        fs::create_dir(path).unwrap();
    }
    fs::write(source.join("main"), "baseline").unwrap();
    fixture.ok(
        root,
        &["template", "add", "starter", source.to_str().unwrap()],
    );
    fixture.ok(
        &other,
        &["create", "saved", "--template", "starter", "--open"],
    );
    fs::write(other.join("main"), "saved edit").unwrap();
    fixture.ok(&other, &["close"]);
    fixture.ok(
        &work,
        &["create", "active", "--template", "starter", "--open"],
    );
    fs::write(work.join("live"), "active edit").unwrap();
    let before: Vec<Value> = serde_json::from_str(&fixture.ok(root, &["ls", "--json"])).unwrap();
    assert_eq!(
        fixture.ok(root, &["config", "storage"]).trim(),
        "~/share/benche"
    );
    assert!(fixture.ok(root, &["ls"]).contains("~/work"));
    assert!(
        fixture
            .ok(root, &["inspect", "active", "--view", "overview"])
            .contains("~/work")
    );
    assert!(
        !fixture
            .run(
                root,
                &["config", "storage", work.join("state").to_str().unwrap()]
            )
            .status
            .success()
    );
    let blocked = fixture.root.join("blocked");
    fs::create_dir(&blocked).unwrap();
    fs::write(blocked.join("unrelated"), "keep").unwrap();
    assert!(
        !fixture
            .run(root, &["config", "storage", blocked.to_str().unwrap()])
            .status
            .success()
    );
    assert_eq!(
        fs::read_to_string(blocked.join("unrelated")).unwrap(),
        "keep"
    );
    assert_eq!(
        fixture.ok(root, &["config", "storage"]).trim(),
        "~/share/benche"
    );

    fixture.ok(root, &["config", "storage", "~/vault"]);
    assert!(!fixture.data.join("benche").exists());
    assert!(fixture.home.join("vault/registry.json").is_file());
    assert_eq!(fixture.ok(root, &["config", "storage"]).trim(), "~/vault");
    let after: Vec<Value> = serde_json::from_str(&fixture.ok(root, &["ls", "--json"])).unwrap();
    assert_eq!(before, after);
    assert!(fixture.ok(root, &["template", "ls"]).contains("starter"));
    assert_eq!(
        fs::read_to_string(work.join("live")).unwrap(),
        "active edit"
    );
    fixture.ok(&work, &["close"]);
    fixture.ok(&other, &["open", "saved"]);
    assert_eq!(
        fs::read_to_string(other.join("main")).unwrap(),
        "saved edit"
    );
    assert!(fixture.ok(root, &["ls"]).contains(other.to_str().unwrap()));
    fixture.ok(&other, &["close"]);
    fixture.ok(&work, &["open", "active"]);
    assert_eq!(
        fs::read_to_string(work.join("live")).unwrap(),
        "active edit"
    );
    let no_home = fixture
        .command(root)
        .env_remove("HOME")
        .args(["ls"])
        .output()
        .unwrap();
    assert!(no_home.status.success());
    assert!(String::from_utf8_lossy(&no_home.stdout).contains(work.to_str().unwrap()));
    fixture.ok(&work, &["close"]);

    let override_dir = root.join("override");
    let out = fixture
        .command(root)
        .env("BENCHE_DATA_DIR", &override_dir)
        .args(["create", "temporary-override"])
        .output()
        .unwrap();
    assert!(out.status.success());
    assert!(override_dir.join("registry.json").exists());
    assert!(!fixture.ok(root, &["ls"]).contains("temporary-override"));
    let explicit_dir = root.join("explicit");
    let out = fixture
        .command(root)
        .env("BENCHE_DATA_DIR", &override_dir)
        .arg("--data-dir")
        .arg(&explicit_dir)
        .args(["create", "explicit"])
        .output()
        .unwrap();
    assert!(out.status.success() && explicit_dir.join("registry.json").exists());
}

#[test]
fn configuring_empty_store_creates_new_global_location_and_completions_use_it() {
    let fixture = Fixture::new();
    let desired = fixture.root.join("external-store");
    fixture.ok(
        &fixture.root,
        &["config", "storage", desired.to_str().unwrap()],
    );
    assert!(!fixture.data.join("benche").exists());
    assert_eq!(
        fixture.ok(&fixture.root, &["config", "storage"]).trim(),
        desired.to_str().unwrap()
    );
    fixture.ok(&fixture.root, &["create", "group:project"]);
    let completed = fixture
        .command(&fixture.root)
        .env("BENCHE_COMPLETE", "zsh")
        .env("_CLAP_COMPLETE_INDEX", "2")
        .args(["--", "benche", "open", "group"])
        .output()
        .unwrap();
    assert!(completed.status.success());
    assert!(String::from_utf8_lossy(&completed.stdout).contains("group\\:project"));
}

#[test]
fn benche_recognizes_and_relocates_legacy_storage() {
    let fixture = Fixture::new();
    fixture.ok(&fixture.root, &["create", "existing"]);
    std::fs::rename(fixture.data.join("benche"), fixture.data.join("devspace")).unwrap();
    assert!(fixture.ok(&fixture.root, &["ls"]).contains("existing"));
    assert_eq!(
        fixture.ok(&fixture.root, &["config", "storage"]).trim(),
        "~/share/devspace"
    );
    fixture.ok(&fixture.root, &["config", "storage", "~/share/benche"]);
    assert!(!fixture.data.join("devspace").exists());
    assert!(fixture.ok(&fixture.root, &["ls"]).contains("existing"));
}
