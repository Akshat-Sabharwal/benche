use serde_json::Value;
use std::{fs, path::Path, process::Command};
use tempfile::TempDir;

fn run(data: &Path, cwd: &Path, args: &[&str]) -> String {
    let result = Command::new(env!("CARGO_BIN_EXE_devspace"))
        .arg("--data-dir")
        .arg(data)
        .args(args)
        .current_dir(cwd)
        .output()
        .unwrap();
    assert!(
        result.status.success(),
        "{args:?}: {}",
        String::from_utf8_lossy(&result.stderr)
    );
    assert!(
        result.stderr.is_empty(),
        "{args:?}: {}",
        String::from_utf8_lossy(&result.stderr)
    );
    String::from_utf8(result.stdout).unwrap()
}

#[test]
fn inspection_exposes_actual_files_services_config_and_history() {
    let tmp = TempDir::new().unwrap();
    let root = tmp.path();
    let data = root.join("data");
    let source = root.join("source");
    let work = root.join("work");
    fs::create_dir_all(source.join("src")).unwrap();
    fs::create_dir(&work).unwrap();
    fs::write(
        source.join("devspace.yaml"),
        "description: API starter\npackage_manager: pnpm\nexclusions: [node_modules]\n",
    )
    .unwrap();
    fs::write(source.join("src/main.ts"), "before").unwrap();
    fs::write(source.join("old.txt"), "remove me").unwrap();
    fs::write(
        source.join("compose.yaml"),
        r#"services:
  api:
    build:
      context: .
    ports:
      - target: 80
        published: 8080
    depends_on:
      db:
        condition: service_started
    networks: [appnet]
  db:
    image: postgres:16
    volumes:
      - type: volume
        source: dbdata
        target: /data
volumes:
  dbdata:
networks:
  appnet:
"#,
    )
    .unwrap();
    run(
        &data,
        root,
        &["template", "add", "api", source.to_str().unwrap()],
    );
    let created = run(
        &data,
        &work,
        &["create", "backend:api", "--template", "api", "--open"],
    );
    assert_eq!(created.lines().count(), 1);
    assert!(!created.contains("pnpm"));
    fs::write(work.join("src/main.ts"), "after").unwrap();
    fs::write(work.join("new.txt"), "added").unwrap();
    fs::remove_file(work.join("old.txt")).unwrap();

    let listing = run(&data, root, &["ls"]);
    for fragment in ["Workspace", "Status", "Template", "backend:api", "api@1"] {
        assert!(listing.contains(fragment), "{listing}");
    }
    for fragment in ["┌", "│", "pnpm", "Property"] {
        assert!(!listing.contains(fragment), "{listing}");
    }
    let summary = run(&data, root, &["inspect", "backend:api"]);
    for fragment in [
        "Files",
        "Services",
        "Config",
        "History",
        "postgres:16",
        "pnpm",
        "1 added",
        "1 modified",
        "1 deleted",
    ] {
        assert!(summary.contains(fragment), "{summary}");
    }
    assert!(!summary.contains('│'));
    let files = run(&data, root, &["inspect", "backend:api", "--view", "files"]);
    assert!(
        files.contains("+ new.txt")
            && files.contains("~ src/main.ts")
            && files.contains("- old.txt")
    );
    assert!(!files.contains("Package manager"));
    let services = run(
        &data,
        root,
        &["inspect", "backend:api", "--view", "services"],
    );
    for fragment in [
        "8080:80",
        "Depends on",
        "dbdata:/data",
        "postgres:16",
        "appnet",
    ] {
        assert!(services.contains(fragment), "{services}");
    }
    let config = run(&data, root, &["inspect", "backend:api", "--view", "config"]);
    assert!(
        config.contains("Package manager")
            && config.contains("pnpm")
            && config.contains("node_modules")
    );
    let overview = run(
        &data,
        root,
        &["inspect", "backend:api", "--view", "overview"],
    );
    assert!(!overview.contains("pnpm"));
    let details: Value =
        serde_json::from_str(&run(&data, root, &["inspect", "backend:api", "--json"])).unwrap();
    assert_eq!(details["package_manager"], "pnpm");
    assert_eq!(
        details["infrastructure"]["services"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
    assert!(
        details["files"]
            .as_array()
            .unwrap()
            .iter()
            .any(|f| f["path"] == "old.txt" && f["state"] == "deleted")
    );
    let closed = run(&data, &work, &["close"]);
    assert_eq!(closed.lines().count(), 1);
    assert!(closed.contains("Saved and closed") && closed.contains("backend:api"));
    assert!(!closed.contains('│'));
    let saved = run(
        &data,
        root,
        &["inspect", "backend:api", "--view", "services"],
    );
    assert!(saved.contains("postgres:16"));
    let history = run(
        &data,
        root,
        &["inspect", "backend:api", "--view", "history"],
    );
    assert!(history.contains("create") && history.contains("close"));
}

#[test]
fn adopted_workspace_lists_hyphen_and_summary_survives_unscannable_live_files() {
    let tmp = TempDir::new().unwrap();
    let root = tmp.path();
    let data = root.join("data");
    let work = root.join("work");
    fs::create_dir(&work).unwrap();
    fs::write(work.join("existing"), "adopt me").unwrap();
    run(&data, &work, &["create", "adopted", "--open"]);
    let fifo = work.join("fifo");
    use std::os::unix::ffi::OsStrExt;
    let filename = std::ffi::CString::new(fifo.as_os_str().as_bytes()).unwrap();
    assert_eq!(unsafe { libc::mkfifo(filename.as_ptr(), 0o600) }, 0);
    let listing = run(&data, root, &["ls"]);
    let row = listing
        .lines()
        .find(|line| line.contains("adopted"))
        .unwrap();
    assert!(row.split_whitespace().any(|field| field == "-"));
    assert!(!listing.contains("Adopted directory"));
    fs::remove_file(fifo).unwrap();
    run(&data, &work, &["close"]);
}
