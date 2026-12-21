use benche::{Engine, Language, ScaffoldSpec};
use std::{fs, path::Path, process::Command};

#[test]
fn built_in_starters_materialize_and_preserve_private_baselines() {
    let temp = tempfile::tempdir().unwrap();
    let engine = Engine::new(Some(temp.path().join("store"))).unwrap();
    let work = temp.path().join("work");
    fs::create_dir(&work).unwrap();
    for (language, expected, source) in [
        (Language::Go, "go.mod", "cmd/app/main.go"),
        (Language::Rust, "Cargo.toml", "src/main.rs"),
        (Language::C, "CMakeLists.txt", "src/main.c"),
        (Language::Cpp, "CMakeLists.txt", "src/main.cpp"),
        (Language::Js, "package.json", "src/main.ts"),
        (Language::Java, "pom.xml", "src/main/java/app/Main.java"),
        (Language::Python, "requirements.txt", "app.py"),
    ] {
        let name = format!("projects:{}", language.name());
        let spec = ScaffoldSpec::new(language);
        assert_eq!(spec.framework, "vanilla");
        let info = engine
            .create_scaffold_many(std::slice::from_ref(&name), &spec, vec![], false, &[])
            .unwrap()
            .remove(0);
        assert_eq!(info.scaffold.as_ref(), Some(&spec));
        assert!(!info.adopted_baseline);
        engine.open(&name, &work).unwrap();
        assert!(work.join(expected).is_file(), "{language:?}");
        assert_eq!(fs::read(work.join(source)).unwrap(), b"", "{language:?}");
        assert!(work.join("README.md").is_file());
        assert!(!work.join("config.benche.yaml").exists());
        let excluded = &spec.exclusions()[0];
        fs::create_dir(work.join(excluded)).unwrap();
        fs::write(work.join(excluded).join("generated"), b"discard").unwrap();
        fs::write(work.join("edit"), b"keep").unwrap();
        engine.close(&work).unwrap();
        engine.open(&name, &work).unwrap();
        assert!(!work.join(excluded).exists());
        assert_eq!(fs::read(work.join("edit")).unwrap(), b"keep");
        engine.close(&work).unwrap();
        engine.remove(&name).unwrap();
    }
    assert_eq!(engine.templates().unwrap().len(), 1);
    assert_eq!(
        fs::read_dir(temp.path().join("store/templates"))
            .unwrap()
            .count(),
        0
    );
}

#[test]
fn javascript_runtime_choices_generate_matching_files() {
    let temp = tempfile::tempdir().unwrap();
    for runtime in ["node", "bun", "deno"] {
        let mut spec = ScaffoldSpec::new(Language::Js);
        spec.set_runtime(runtime);
        for framework in spec.frameworks() {
            spec.framework = (*framework).into();
            for typescript in [false, true] {
                spec.typescript = typescript;
                let root = temp
                    .path()
                    .join(format!("{runtime}-{framework}-{typescript}"));
                fs::create_dir(&root).unwrap();
                spec.generate(&root, "service").unwrap();
                assert!(
                    root.join(if typescript {
                        "src/main.ts"
                    } else {
                        "src/main.js"
                    })
                    .is_file()
                );
                assert_eq!(
                    fs::read(root.join(if typescript {
                        "src/main.ts"
                    } else {
                        "src/main.js"
                    }))
                    .unwrap(),
                    b""
                );
                let config = if runtime == "deno" {
                    "deno.json"
                } else {
                    "package.json"
                };
                let manifest: serde_json::Value =
                    serde_json::from_slice(&fs::read(root.join(config)).unwrap()).unwrap();
                assert!(manifest.is_object());
                assert_eq!(root.join("package.json").exists(), runtime != "deno");
                if runtime == "node" && typescript {
                    assert_eq!(manifest["scripts"]["start"], "tsx src/main.ts");
                    assert!(root.join("tsconfig.json").is_file());
                    assert!(
                        fs::read_to_string(root.join("pnpm-workspace.yaml"))
                            .unwrap()
                            .contains("esbuild: true")
                    );
                }
            }
        }
    }
}

fn cli(data: &Path, work: &Path, args: &[&str]) {
    let output = Command::new(env!("CARGO_BIN_EXE_benche"))
        .arg("--data-dir")
        .arg(data)
        .args(args)
        .current_dir(work)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{args:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
fn captures_and_disposes_scaffold_metadata() {
    let temp = tempfile::tempdir().unwrap();
    let data = temp.path().join("data");
    let work = temp.path().join("work");
    fs::create_dir(&work).unwrap();
    let engine = Engine::new(Some(data.clone())).unwrap();
    let spec = ScaffoldSpec::new(Language::Go);
    cli(
        &data,
        temp.path(),
        &["scaffold", "example", "--language", "go", "--defaults"],
    );
    assert_eq!(
        engine.inspect("example").unwrap().scaffold,
        Some(spec.clone())
    );
    engine.open("example", &work).unwrap();
    engine.template_create("saved", &work).unwrap();
    engine.close(&work).unwrap();
    engine
        .create("copy", Some("saved"), vec![], false, false, &work)
        .unwrap();
    assert_eq!(engine.inspect("copy").unwrap().scaffold, Some(spec.clone()));
    engine
        .create_scaffold_many(
            &["temporary".into()],
            &spec,
            vec![],
            true,
            std::slice::from_ref(&work),
        )
        .unwrap();
    engine.close(&work).unwrap();
    assert!(engine.inspect("temporary").is_err());
    let registry: serde_json::Value =
        serde_json::from_slice(&fs::read(data.join("registry.json")).unwrap()).unwrap();
    assert!(
        registry["templates"]
            .as_array()
            .unwrap()
            .iter()
            .all(|info| info["name"] != "builtin:go"
                || info["owner"] == engine.inspect("example").unwrap().id)
    );
}

#[test]
fn missing_tool_installation_uses_the_host_package_manager() {
    use std::os::unix::fs::PermissionsExt;
    let temp = tempfile::tempdir().unwrap();
    let work = temp.path().join("work");
    let home = temp.path().join("home");
    let bin = home.join("bin");
    fs::create_dir(&work).unwrap();
    fs::create_dir_all(&bin).unwrap();
    // Simulate the package manager installing a missing Go executable, without
    // changing the test runner's machine or downloading anything.
    let scripts = [
        ("sudo", "#!/bin/sh\nexec \"$@\"\n"),
        (
            "apt-get",
            "#!/bin/sh\n[ \"$*\" = 'install -y golang-go' ] || exit 1\nprintf '#!/bin/sh\\n[ \"$*\" = \"mod download\" ]\\n' > \"$HOME/bin/go\"\n/bin/chmod +x \"$HOME/bin/go\"\n",
        ),
    ];
    for (name, source) in scripts {
        fs::write(bin.join(name), source).unwrap();
        fs::set_permissions(bin.join(name), fs::Permissions::from_mode(0o755)).unwrap();
    }
    let out = Command::new(env!("CARGO_BIN_EXE_benche"))
        .env_clear()
        .env("HOME", &home)
        .env("PATH", &bin)
        .arg("--data-dir")
        .arg(temp.path().join("data"))
        .args([
            "create",
            "api",
            "--template",
            "builtin:go",
            "--install-tools",
        ])
        .current_dir(&work)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(bin.join("go").is_file() && work.join("go.mod").is_file());
}

#[test]
fn vanilla_is_the_only_standard_library_choice() {
    for (language, previous) in [
        (Language::Go, "net/http"),
        (Language::Js, "native HTTP"),
        (Language::Python, "stdlib"),
        (Language::Java, "jdk http"),
    ] {
        let mut spec = ScaffoldSpec::new(language);
        assert_eq!(spec.frameworks()[0], "vanilla");
        assert!(!spec.frameworks().contains(&previous));
        spec.framework = previous.into();
        let loaded: ScaffoldSpec =
            serde_json::from_value(serde_json::to_value(spec).unwrap()).unwrap();
        assert_eq!(loaded.framework, "vanilla");
        loaded.validate().unwrap();
    }
}
