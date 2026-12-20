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
        source.join("config.devspace.yaml"),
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

    let listing = run(&data, root, &["ls", "backend"]);
    for fragment in ["Workspace", "Status", "Template", "api", "api@1"] {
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
    assert!(!summary.contains('┌'));
    let files = run(&data, root, &["inspect", "backend:api", "--view", "files"]);
    assert!(
        files.contains("+ new.txt")
            && files.contains("src/")
            && files.contains("~ main.ts")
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

#[test]
fn file_tree_expands_branches_and_can_hide_excluded_entries() {
    let tmp = TempDir::new().unwrap();
    let root = tmp.path();
    let data = root.join("data");
    let work = root.join("work");
    fs::create_dir_all(work.join("src/components/deep")).unwrap();
    fs::create_dir_all(work.join("node_modules/pkg")).unwrap();
    fs::write(work.join("src/components/deep/main.ts"), "main").unwrap();
    fs::write(work.join("node_modules/pkg/index.js"), "dependency").unwrap();
    fs::write(work.join("README.md"), "readme").unwrap();
    run(
        &data,
        &work,
        &["create", "tree", "--open", "--exclude", "node_modules"],
    );

    let shallow = run(
        &data,
        root,
        &["inspect", "tree", "--view", "files", "--depth", "1"],
    );
    assert!(
        shallow.contains("▸ src/") && shallow.contains("▸ node_modules/"),
        "{shallow}"
    );
    assert!(
        !shallow.contains("main.ts") && !shallow.contains("index.js"),
        "{shallow}"
    );
    let tree = run(
        &data,
        root,
        &["inspect", "tree", "--view", "files", "--depth", "0"],
    );
    for fragment in [
        "├──",
        "└──",
        "src/",
        "components/",
        "deep/",
        "main.ts",
        "node_modules/",
        "index.js",
        "excluded",
    ] {
        assert!(tree.contains(fragment), "missing {fragment}: {tree}");
    }
    let branch = run(
        &data,
        root,
        &[
            "inspect",
            "tree",
            "--view",
            "files",
            "--branch",
            "./src/components/",
        ],
    );
    assert!(
        branch.contains("components/") && branch.contains("main.ts"),
        "{branch}"
    );
    assert!(
        !branch.contains("README.md") && !branch.contains("node_modules/"),
        "{branch}"
    );
    let hidden = run(
        &data,
        root,
        &[
            "inspect",
            "tree",
            "--view",
            "files",
            "--depth",
            "0",
            "--hide-excluded",
        ],
    );
    assert!(hidden.contains("main.ts"));
    assert!(
        !hidden.contains("node_modules/") && !hidden.contains("index.js"),
        "{hidden}"
    );
    let json: Value = serde_json::from_str(&run(
        &data,
        root,
        &["inspect", "tree", "--view", "files", "--json"],
    ))
    .unwrap();
    assert!(
        json.as_array()
            .unwrap()
            .iter()
            .any(|file| file["path"] == "node_modules/pkg/index.js" && file["state"] == "excluded")
    );
    let json: Value = serde_json::from_str(&run(
        &data,
        root,
        &[
            "inspect",
            "tree",
            "--view",
            "files",
            "--json",
            "--hide-excluded",
        ],
    ))
    .unwrap();
    assert!(
        json.as_array()
            .unwrap()
            .iter()
            .all(|file| file["state"] != "excluded")
    );
    let listing = run(&data, root, &["ls"]);
    let header = listing.lines().next().unwrap();
    assert!(
        header.find("Status").unwrap() - header.find("Workspace").unwrap() - "Workspace".len() >= 4,
        "{listing}"
    );
    run(&data, &work, &["close"]);
    let closed = run(
        &data,
        root,
        &["inspect", "tree", "--view", "files", "--depth", "0"],
    );
    assert!(!closed.contains("node_modules/"), "{closed}");
    assert!(closed.contains("main.ts"));
}
