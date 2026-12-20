use std::{
    fs,
    os::unix::{
        ffi::OsStrExt,
        fs::{MetadataExt, PermissionsExt, symlink},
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

#[test]
fn close_and_reopen_from_same_integrated_terminal() {
    let temp = TempDir::new().unwrap();
    let work = temp.path().join("workbench");
    fs::create_dir(&work).unwrap();
    let inode = fs::metadata(&work).unwrap().ino();

    let out = Command::new("sh")
        .env("TERM_PROGRAM", "vscode")
        .env("BENCHE_DATA_DIR", temp.path().join("data"))
        .env("BENCHE_BIN", env!("CARGO_BIN_EXE_benche"))
        .current_dir(&work)
        .args([
            "-eu",
            "-c",
            r#"
            original_directory=$(pwd -P)
            "$BENCHE_BIN" create editor:project
            printf 'saved changes\n' > note.txt
            exec 3<note.txt
            "$BENCHE_BIN" close
            test "$(pwd -P)" = "$original_directory"
            test ! -e note.txt
            test "$(cat <&3)" = 'saved changes'
            "$BENCHE_BIN" open editor:project
            test "$(cat note.txt)" = 'saved changes'
            "$BENCHE_BIN" close
            test "$(pwd -P)" = "$original_directory"
            "#,
        ])
        .output()
        .unwrap();

    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(
        out.stderr.is_empty(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert_eq!(fs::metadata(&work).unwrap().ino(), inode);
    assert_eq!(fs::read_dir(&work).unwrap().count(), 0);
}

#[test]
fn round_trip_and_revisions() {
    let temp = TempDir::new().unwrap();
    let root = temp.path();
    let data = root.join("data");
    let template = root.join("template");
    let a = root.join("a");
    let b = root.join("b");
    for p in [&template, &a, &b] {
        fs::create_dir(p).unwrap();
    }
    fs::write(template.join("base"), b"first").unwrap();
    fs::write(template.join("skip"), b"excluded").unwrap();
    ok(
        &data,
        root,
        &[
            "template",
            "add",
            "sample",
            template.to_str().unwrap(),
            "--exclude",
            "skip",
        ],
    );
    ok(&data, root, &["create", "old", "--template", "sample"]);
    fs::write(template.join("base"), b"second").unwrap();
    ok(
        &data,
        root,
        &[
            "template",
            "add",
            "sample",
            template.to_str().unwrap(),
            "--exclude",
            "skip",
        ],
    );
    ok(&data, root, &["create", "new", "--template", "sample"]);
    ok(&data, root, &["open", "old", "--path", a.to_str().unwrap()]);
    assert_eq!(fs::read(a.join("base")).unwrap(), b"first");
    assert!(!a.join("skip").exists());
    fs::write(a.join("skip"), b"discard").unwrap();
    fs::write(a.join("binary"), [0, 255, 1]).unwrap();
    fs::set_permissions(a.join("binary"), fs::Permissions::from_mode(0o751)).unwrap();
    symlink("binary", a.join("link")).unwrap();
    fs::create_dir(a.join(".git")).unwrap();
    fs::write(a.join(".git/config"), b"config").unwrap();
    ok(&data, &a, &["close"]);
    assert_eq!(fs::read_dir(&a).unwrap().count(), 0);
    ok(&data, root, &["open", "old", "--path", b.to_str().unwrap()]);
    assert_eq!(fs::read(b.join("binary")).unwrap(), [0, 255, 1]);
    assert_eq!(
        fs::metadata(b.join("binary")).unwrap().permissions().mode() & 0o777,
        0o751
    );
    assert_eq!(fs::read_link(b.join("link")).unwrap(), Path::new("binary"));
    assert_eq!(fs::read(b.join(".git/config")).unwrap(), b"config");
    assert!(!b.join("skip").exists());
    fs::remove_file(b.join("base")).unwrap();
    ok(&data, &b, &["close"]);
    ok(&data, root, &["open", "old", "--path", a.to_str().unwrap()]);
    assert!(!a.join("base").exists());
    ok(&data, &a, &["close"]);
    ok(&data, root, &["open", "new", "--path", b.to_str().unwrap()]);
    assert_eq!(fs::read(b.join("base")).unwrap(), b"second");
}

#[test]
fn safety_and_lifecycle() {
    let temp = TempDir::new().unwrap();
    let root = temp.path();
    let data = root.join("data");
    let a = root.join("a");
    let b = root.join("b");
    fs::create_dir(&a).unwrap();
    fs::create_dir(&b).unwrap();
    ok(&data, root, &["create", "box"]);
    let before = ok(&data, root, &["inspect", "box", "--json"]);
    let before: serde_json::Value = serde_json::from_slice(&before.stdout).unwrap();
    ok(&data, root, &["rename", "box", "renamed"]);
    let after = ok(&data, root, &["inspect", "renamed", "--json"]);
    let after: serde_json::Value = serde_json::from_slice(&after.stdout).unwrap();
    assert_eq!(before["id"], after["id"]);
    fs::write(b.join("existing"), b"keep").unwrap();
    fail(
        &data,
        root,
        &["open", "renamed", "--path", b.to_str().unwrap()],
    );
    ok(
        &data,
        root,
        &["open", "renamed", "--path", a.to_str().unwrap()],
    );
    fail(
        &data,
        root,
        &["open", "renamed", "--path", b.to_str().unwrap()],
    );
    fs::write(a.join("keep"), b"safe").unwrap();
    let fifo = a.join("fifo");
    let c = std::ffi::CString::new(fifo.as_os_str().as_bytes()).unwrap();
    assert_eq!(unsafe { libc::mkfifo(c.as_ptr(), 0o600) }, 0);
    fail(&data, &a, &["close"]);
    assert_eq!(fs::read(a.join("keep")).unwrap(), b"safe");
    fs::remove_file(fifo).unwrap();
    ok(&data, &a, &["close"]);
    ok(&data, root, &["rm", "renamed"]);
    fail(&data, root, &["inspect", "renamed"]);
    fail(&data, root, &["diff"]);
    ok(&data, &a, &["create", "scratch", "--incognito"]);
    fs::write(a.join("temporary"), b"discard").unwrap();
    ok(&data, &a, &["close"]);
    assert!(!a.join("temporary").exists());
    fail(&data, root, &["inspect", "scratch"]);
}

#[test]
fn node_template_preferences_and_storage_reuse() {
    let temp = TempDir::new().unwrap();
    let root = temp.path();
    let data = root.join("data");
    let template = root.join("template");
    let work = root.join("work");
    fs::create_dir(&template).unwrap();
    fs::create_dir(&work).unwrap();
    fs::write(template.join("package.json"), b"{}\n").unwrap();
    fs::write(template.join("baseline"), vec![42; 4096]).unwrap();
    ok(
        &data,
        root,
        &["template", "add", "node", template.to_str().unwrap()],
    );
    for i in 0..10 {
        let name = format!("node:box-{i}");
        ok(&data, root, &["create", &name, "--template", "node"]);
        ok(
            &data,
            root,
            &["open", &name, "--path", work.to_str().unwrap()],
        );
        fs::write(work.join("unique"), name.as_bytes()).unwrap();
        ok(&data, &work, &["close"]);
        let info: serde_json::Value =
            serde_json::from_slice(&ok(&data, root, &["inspect", &name, "--json"]).stdout).unwrap();
        assert_eq!(info["stored_size"], name.len());
        assert_eq!(info["package_manager"], "pnpm");
    }
    fs::write(
        template.join("package.json"),
        br#"{"packageManager":"npm@11"}"#,
    )
    .unwrap();
    ok(
        &data,
        root,
        &["template", "add", "node", template.to_str().unwrap()],
    );
    ok(&data, root, &["create", "npm", "--template", "node"]);
    let npm: serde_json::Value =
        serde_json::from_slice(&ok(&data, root, &["inspect", "npm", "--json"]).stdout).unwrap();
    assert_eq!(npm["package_manager"], "npm@11");
    ok(&data, root, &["rm", "npm"]);
    ok(&data, root, &["template", "rm", "node@2"]);
    ok(
        &data,
        root,
        &[
            "template",
            "add",
            "node",
            template.to_str().unwrap(),
            "--package-manager",
            "pnpm",
        ],
    );
    ok(&data, root, &["create", "override", "--template", "node@3"]);
    let info: serde_json::Value =
        serde_json::from_slice(&ok(&data, root, &["inspect", "override", "--json"]).stdout)
            .unwrap();
    assert_eq!(info["package_manager"], "pnpm");
}

#[test]
fn read_only_directories_round_trip() {
    let temp = TempDir::new().unwrap();
    let root = temp.path();
    let data = root.join("data");
    let template = root.join("template");
    let work = root.join("work");
    fs::create_dir_all(template.join("readonly")).unwrap();
    fs::create_dir(&work).unwrap();
    fs::write(template.join("readonly/file"), b"preserved").unwrap();
    fs::set_permissions(template.join("readonly"), fs::Permissions::from_mode(0o555)).unwrap();
    ok(
        &data,
        root,
        &["template", "add", "readonly", template.to_str().unwrap()],
    );
    fs::set_permissions(template.join("readonly"), fs::Permissions::from_mode(0o755)).unwrap();
    ok(&data, &work, &["create", "box", "--template", "readonly"]);
    assert_eq!(
        fs::metadata(work.join("readonly"))
            .unwrap()
            .permissions()
            .mode()
            & 0o777,
        0o555
    );
    ok(&data, &work, &["close"]);
    ok(&data, &work, &["open", "box"]);
    assert_eq!(fs::read(work.join("readonly/file")).unwrap(), b"preserved");
    assert_eq!(
        fs::metadata(work.join("readonly"))
            .unwrap()
            .permissions()
            .mode()
            & 0o777,
        0o555
    );
    ok(&data, &work, &["close"]);
    ok(&data, root, &["rm", "box"]);
    ok(&data, root, &["template", "rm", "readonly"]);
}

#[test]
fn switch_saves_current_workspace_and_validates_destination() {
    let temp = TempDir::new().unwrap();
    let data = temp.path().join("data");
    let work = temp.path().join("work");
    let other = temp.path().join("other");
    fs::create_dir(&work).unwrap();
    fs::create_dir(&other).unwrap();
    ok(&data, &work, &["create", "first"]);
    fs::write(work.join("first.txt"), "saved").unwrap();
    ok(&data, &other, &["create", "second"]);
    fs::write(other.join("second.txt"), "destination").unwrap();
    fail(&data, &work, &["switch", "missing"]);
    fail(&data, &work, &["switch", "second"]);
    assert_eq!(fs::read_to_string(work.join("first.txt")).unwrap(), "saved");
    ok(&data, &other, &["close"]);
    ok(&data, &work, &["switch", "second"]);
    assert_eq!(
        fs::read_to_string(work.join("second.txt")).unwrap(),
        "destination"
    );
    ok(&data, &work, &["switch", "first"]);
    assert_eq!(fs::read_to_string(work.join("first.txt")).unwrap(), "saved");
}

#[test]
fn creation_opens_single_workspaces_and_preserves_closed_batches() {
    let temp = TempDir::new().unwrap();
    let root = temp.path();
    let data = root.join("data");
    let source = root.join("starter");
    let a = root.join("a");
    let b = root.join("b");
    for directory in [&source, &a, &b] {
        fs::create_dir(directory).unwrap();
    }
    fs::write(source.join("main"), b"baseline").unwrap();
    ok(
        &data,
        root,
        &["template", "add", "starter", source.to_str().unwrap()],
    );
    ok(
        &data,
        root,
        &[
            "create",
            "first",
            "--template",
            "starter",
            "--path",
            a.to_str().unwrap(),
        ],
    );
    assert_eq!(fs::read(a.join("main")).unwrap(), b"baseline");
    ok(&data, root, &["close", "first"]);
    ok(
        &data,
        root,
        &["create", "second", "third", "--template", "starter"],
    );
    assert_eq!(fs::read_dir(&a).unwrap().count(), 0);
    let listed: Vec<serde_json::Value> =
        serde_json::from_slice(&ok(&data, root, &["ls", "--json"]).stdout).unwrap();
    assert!(
        listed
            .iter()
            .all(|workspace| workspace["state"] == "closed")
    );
    ok(
        &data,
        root,
        &[
            "create",
            "fourth",
            "fifth",
            "--template",
            "starter",
            "--path",
            a.to_str().unwrap(),
            "--path",
            b.to_str().unwrap(),
        ],
    );
    assert_eq!(fs::read(a.join("main")).unwrap(), b"baseline");
    assert_eq!(fs::read(b.join("main")).unwrap(), b"baseline");
    ok(&data, root, &["close", "fourth", "fifth"]);
    fs::write(a.join("unrelated"), b"keep me").unwrap();
    ok(&data, &a, &["create", "sixth"]);
    ok(&data, &a, &["create", "seventh", "--template", "starter"]);
    let details: serde_json::Value =
        serde_json::from_slice(&ok(&data, root, &["inspect", "sixth", "--json"]).stdout).unwrap();
    assert_eq!(details["state"], "closed");
    assert_eq!(details["logical_size"], 0);
    let details: serde_json::Value =
        serde_json::from_slice(&ok(&data, root, &["inspect", "seventh", "--json"]).stdout).unwrap();
    assert_eq!(details["state"], "closed");
    assert_eq!(fs::read(a.join("unrelated")).unwrap(), b"keep me");
    assert!(!a.join("main").exists());
    // The empty second directory is opened even when the first one is occupied.
    ok(
        &data,
        root,
        &[
            "create",
            "eighth",
            "ninth",
            "--template",
            "starter",
            "--path",
            a.to_str().unwrap(),
            "--path",
            b.to_str().unwrap(),
        ],
    );
    assert_eq!(fs::read(a.join("unrelated")).unwrap(), b"keep me");
    assert_eq!(fs::read(b.join("main")).unwrap(), b"baseline");
    ok(&data, &b, &["close"]);
    ok(&data, &b, &["create", "empty-active"]);
    ok(&data, &b, &["create", "waiting"]);
    let details: serde_json::Value =
        serde_json::from_slice(&ok(&data, root, &["inspect", "waiting", "--json"]).stdout).unwrap();
    assert_eq!(details["state"], "closed");
    ok(&data, &b, &["close"]);
    ok(&data, &b, &["open", "seventh"]);
    assert_eq!(fs::read(b.join("main")).unwrap(), b"baseline");
    ok(&data, &b, &["close"]);
    fail(&data, &a, &["create", "invalid", "--closed"]);
    fail(&data, &a, &["create", "invalid", "--open"]);
}
