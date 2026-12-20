use std::{
    fs,
    os::unix::{
        ffi::OsStrExt,
        fs::{PermissionsExt, symlink},
    },
    path::Path,
    process::{Command, Output},
};
use tempfile::TempDir;

fn run(data: &Path, cwd: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_benche"))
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

fn fail(data: &Path, cwd: &Path, args: &[&str]) {
    let out = run(data, cwd, args);
    assert!(!out.status.success(), "{args:?} unexpectedly succeeded");
}

fn info(data: &Path, cwd: &Path, name: &str) -> serde_json::Value {
    serde_json::from_slice(&ok(data, cwd, &["inspect", name, "--json"]).stdout).unwrap()
}

#[test]
fn adopts_existing_tree_as_private_immutable_baseline() {
    let temp = TempDir::new().unwrap();
    let root = temp.path();
    let data = root.join("data");
    let a = root.join("a");
    let b = root.join("b");
    fs::create_dir(&a).unwrap();
    fs::create_dir(&b).unwrap();
    fs::write(a.join("original"), b"saved").unwrap();
    fs::write(a.join(".hidden"), [0, 255, 1]).unwrap();
    fs::set_permissions(a.join(".hidden"), fs::Permissions::from_mode(0o751)).unwrap();
    symlink(".hidden", a.join("link")).unwrap();
    fs::create_dir(a.join("node_modules")).unwrap();
    fs::write(a.join("node_modules/cache"), b"reconstructable").unwrap();
    benche::Engine::new(Some(data.clone()))
        .unwrap()
        .create(
            "adopted",
            None,
            vec!["node_modules".into()],
            true,
            false,
            &a,
        )
        .unwrap();
    let initial = info(&data, root, "adopted");
    assert_eq!(initial["adopted_baseline"], true);
    assert_eq!(initial["stored_size"], 0);
    assert_eq!(initial["state"], "open");
    assert_eq!(fs::read(a.join("original")).unwrap(), b"saved");
    assert!(a.join("node_modules/cache").exists());
    let templates = ok(&data, root, &["template", "ls"]);
    assert!(!String::from_utf8_lossy(&templates.stdout).contains("adopted"));
    fail(&data, root, &["create", "other", "--template", "adopted"]);
    fail(&data, root, &["template", "rm", "adopted"]);
    fail(&data, &a, &["rm", "adopted"]);

    fs::write(a.join("added"), b"one").unwrap();
    fs::remove_file(a.join("original")).unwrap();
    ok(&data, &a, &["close"]);
    assert_eq!(fs::read_dir(&a).unwrap().count(), 0);
    assert_eq!(info(&data, root, "adopted")["stored_size"], 3);
    ok(
        &data,
        root,
        &["open", "adopted", "--path", b.to_str().unwrap()],
    );
    assert_eq!(fs::read(b.join("added")).unwrap(), b"one");
    assert!(!b.join("original").exists());
    assert!(!b.join("node_modules").exists());
    assert_eq!(fs::read(b.join(".hidden")).unwrap(), [0, 255, 1]);
    assert_eq!(
        fs::metadata(b.join(".hidden"))
            .unwrap()
            .permissions()
            .mode()
            & 0o777,
        0o751
    );
    assert_eq!(fs::read_link(b.join("link")).unwrap(), Path::new(".hidden"));

    fs::write(b.join("added"), b"two").unwrap();
    ok(&data, &b, &["close"]);
    ok(&data, root, &["rename", "adopted", "renamed"]);
    assert_eq!(info(&data, root, "renamed")["id"], initial["id"]);
    ok(
        &data,
        root,
        &["open", "renamed", "--path", a.to_str().unwrap()],
    );
    assert_eq!(fs::read(a.join("added")).unwrap(), b"two");
    assert!(!a.join("original").exists());
    ok(&data, &a, &["close"]);
    ok(&data, root, &["rm", "renamed"]);
    assert_eq!(fs::read_dir(data.join("templates")).unwrap().count(), 0);
    assert_eq!(fs::read_dir(data.join("instances")).unwrap().count(), 0);
}

#[test]
fn adoption_preserves_existing_files_on_failure_and_rejects_conflicts() {
    let temp = TempDir::new().unwrap();
    let root = temp.path();
    let data = root.join("data");
    let existing = root.join("existing");
    let empty = root.join("empty");
    fs::create_dir(&existing).unwrap();
    fs::create_dir(&empty).unwrap();
    fs::write(existing.join("keep"), b"safe").unwrap();
    ok(&data, &existing, &["create", "closed"]);
    assert_eq!(info(&data, root, "closed")["state"], "closed");
    fail(&data, &existing, &["open", "closed"]);
    assert_eq!(info(&data, root, "closed")["state"], "closed");
    ok(
        &data,
        root,
        &["template", "add", "reusable", empty.to_str().unwrap()],
    );
    ok(
        &data,
        &existing,
        &["create", "saved-template", "--template", "reusable"],
    );
    assert_eq!(info(&data, root, "saved-template")["state"], "closed");
    assert_eq!(info(&data, root, "closed")["logical_size"], 0);
    assert_eq!(info(&data, root, "closed")["adopted_baseline"], false);
    fail(&data, &existing, &["create", "disposable", "--incognito"]);
    let fifo = existing.join("fifo");
    let c = std::ffi::CString::new(fifo.as_os_str().as_bytes()).unwrap();
    assert_eq!(unsafe { libc::mkfifo(c.as_ptr(), 0o600) }, 0);
    let engine = benche::Engine::new(Some(data.clone())).unwrap();
    assert!(
        engine
            .create("unsupported", None, vec![], true, false, &existing)
            .is_err()
    );
    fail(&data, root, &["inspect", "unsupported"]);
    ok(&data, &existing, &["create", "untouched"]);
    assert_eq!(info(&data, root, "untouched")["state"], "closed");
    assert_eq!(fs::read(existing.join("keep")).unwrap(), b"safe");
    assert!(fifo.exists());
    fs::remove_file(fifo).unwrap();
    engine
        .create("adopted", None, vec![], true, false, &existing)
        .unwrap();
    ok(&data, &existing, &["create", "duplicate"]);
    assert_eq!(info(&data, root, "duplicate")["state"], "closed");
    fs::create_dir(existing.join("child")).unwrap();
    ok(&data, &existing.join("child"), &["create", "nested"]);
    assert_eq!(info(&data, root, "nested")["state"], "closed");
    assert_eq!(fs::read(existing.join("keep")).unwrap(), b"safe");
    ok(&data, &existing, &["close"]);
    ok(&data, root, &["rm", "adopted"]);
    // Removing a private baseline leaves the reusable template available.
    ok(
        &data,
        &empty,
        &["create", "fresh", "--template", "reusable"],
    );
    ok(&data, &empty, &["close"]);
}
