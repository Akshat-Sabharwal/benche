use serde_json::{Value, json};
use std::{fs, path::Path, process::Command};
use tempfile::TempDir;
fn run(data: &Path, cwd: &Path, args: &[&str]) -> String {
    let o = Command::new(env!("CARGO_BIN_EXE_devbox"))
        .arg("--data-dir")
        .arg(data)
        .args(args)
        .current_dir(cwd)
        .output()
        .unwrap();
    assert!(
        o.status.success(),
        "{args:?}: {}",
        String::from_utf8_lossy(&o.stderr)
    );
    String::from_utf8(o.stdout).unwrap()
}
fn read(p: &Path) -> Value {
    serde_json::from_slice(&fs::read(p).unwrap()).unwrap()
}
fn write(p: &Path, v: &Value) {
    fs::write(p, serde_json::to_vec_pretty(v).unwrap()).unwrap();
}
fn phase(data: &Path, id: &str, value: Value) {
    let p = data.join("registry.json");
    let mut r = read(&p);
    r["sessions"][id]["phase"] = value;
    write(&p, &r);
}
fn state(data: &Path, id: &str) -> Value {
    read(&data.join("registry.json"))["sessions"][id]["phase"].clone()
}
fn fail(data: &Path, cwd: &Path, args: &[&str]) -> String {
    let o = Command::new(env!("CARGO_BIN_EXE_devbox"))
        .arg("--data-dir")
        .arg(data)
        .args(args)
        .current_dir(cwd)
        .output()
        .unwrap();
    assert!(!o.status.success());
    String::from_utf8_lossy(&o.stderr).into_owned()
}
fn git(cwd: &Path, args: &[&str]) {
    let o = Command::new("git")
        .args(["-c", "user.name=Test", "-c", "user.email=test@example.com"])
        .args(args)
        .current_dir(cwd)
        .output()
        .unwrap();
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
}
#[test]
fn recovery_and_git_history() {
    let t = TempDir::new().unwrap();
    let root = t.path();
    let data = root.join("data");
    let work = root.join("work");
    fs::create_dir(&work).unwrap();
    run(&data, root, &["create", "project"]);
    run(
        &data,
        root,
        &["open", "project", "--path", work.to_str().unwrap()],
    );
    git(&work, &["init"]);
    fs::write(work.join("file"), b"one").unwrap();
    git(&work, &["add", "."]);
    git(&work, &["commit", "-m", "initial"]);
    run(&data, &work, &["close"]);
    let info: Value =
        serde_json::from_str(&run(&data, root, &["inspect", "project", "--json"])).unwrap();
    let id = info["id"].as_str().unwrap();
    let metadata = read(&data.join("instances").join(id).join("metadata.json"));
    let generation = metadata["generation"].as_str().unwrap();
    let manifest = read(
        &data
            .join("instances")
            .join(id)
            .join("delta")
            .join(generation)
            .join("manifest.json"),
    );
    let expected = manifest["effective"].clone();
    run(
        &data,
        root,
        &["open", "project", "--path", work.to_str().unwrap()],
    );
    phase(&data, id, json!({"state":"saving"}));
    fs::write(work.join("extra"), b"keep").unwrap();
    run(&data, root, &["recover"]);
    assert_eq!(state(&data, id)["state"], "open");
    assert_eq!(fs::read(work.join("extra")).unwrap(), b"keep");
    fs::remove_file(work.join("extra")).unwrap();
    phase(&data, id, json!({"state":"opening"}));
    fs::write(work.join("extra"), b"keep").unwrap();
    let out = fail(&data, root, &["recover"]);
    assert!(out.contains("recovery still required"));
    assert!(work.join("extra").exists());
    fs::remove_file(work.join("extra")).unwrap();
    // Empty an interrupted opening, then let recovery restore the committed generation.
    for entry in fs::read_dir(&work).unwrap() {
        let p = entry.unwrap().path();
        if p.is_dir() {
            fs::remove_dir_all(p).unwrap();
        } else {
            fs::remove_file(p).unwrap();
        }
    }
    run(&data, root, &["recover"]);
    assert_eq!(fs::read(work.join("file")).unwrap(), b"one");
    git(&work, &["log", "-1", "--oneline"]);
    phase(&data, id, json!({"state":"cleaning","expected":expected}));
    fs::write(work.join("file"), b"changed").unwrap();
    let out = fail(&data, root, &["recover"]);
    assert!(out.contains("recovery still required"));
    assert_eq!(fs::read(work.join("file")).unwrap(), b"changed");
    fs::write(work.join("file"), b"one").unwrap();
    fs::remove_file(work.join("file")).unwrap();
    run(&data, root, &["recover"]);
    assert_eq!(fs::read_dir(&work).unwrap().count(), 0);
    run(
        &data,
        root,
        &["open", "project", "--path", work.to_str().unwrap()],
    );
    assert_eq!(fs::read(work.join("file")).unwrap(), b"one");
    fs::remove_file(work.join("file")).unwrap();
    fs::create_dir(work.join("file")).unwrap();
    fs::write(work.join("file/child"), b"two").unwrap();
    run(&data, &work, &["close"]);
    let meta2 = read(&data.join("instances").join(id).join("metadata.json"));
    let g2 = meta2["generation"].as_str().unwrap();
    let m2 = read(
        &data
            .join("instances")
            .join(id)
            .join("delta")
            .join(g2)
            .join("manifest.json"),
    );
    assert_eq!(m2["previous"], generation);
    assert!(m2["changes"]["file"].is_object());
    run(
        &data,
        root,
        &["open", "project", "--path", work.to_str().unwrap()],
    );
    assert_eq!(fs::read(work.join("file/child")).unwrap(), b"two");
}
