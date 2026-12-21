//! Tool detection, installation and per-directory dependency setup.
use anyhow::{Context, Result, bail, ensure};
use benche::{Language, ScaffoldSpec};
use std::{
    env,
    ffi::OsStr,
    fs,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    process::Command,
};

const GRADLE_VERSION: &str = "9.9.4";
const GRADLE_SHA256: &str = "b2e9488498a2495d12f499d55c9a16fc48b1961ef051d384e13276e333de9f9b";

fn nvm_directory() -> Option<PathBuf> {
    env::var_os("NVM_DIR")
        .map(PathBuf::from)
        .or_else(|| {
            env::var_os("XDG_CONFIG_HOME")
                .map(PathBuf::from)
                .map(|path| path.join("nvm"))
        })
        .or_else(|| {
            env::var_os("HOME")
                .map(PathBuf::from)
                .map(|home| home.join(".nvm"))
        })
}

fn local_gradle() -> Option<PathBuf> {
    env::var_os("HOME").map(PathBuf::from).map(|home| {
        home.join(".local/share/benche-toolchains")
            .join(format!("gradle-{GRADLE_VERSION}"))
    })
}

fn paths() -> Vec<PathBuf> {
    let mut paths: Vec<_> = env::split_paths(&env::var_os("PATH").unwrap_or_default()).collect();
    if let Some(home) = env::var_os("HOME").map(PathBuf::from) {
        paths.extend(
            [
                ".local/bin",
                ".cargo/bin",
                ".bun/bin",
                ".deno/bin",
                ".local/share/pnpm",
            ]
            .map(|path| home.join(path)),
        );
    }
    for (variable, bin) in [
        ("CARGO_HOME", true),
        ("BUN_INSTALL", true),
        ("DENO_INSTALL", true),
        ("PNPM_HOME", false),
    ] {
        if let Some(path) = env::var_os(variable).map(PathBuf::from) {
            paths.push(if bin { path.join("bin") } else { path });
        }
    }
    if let Some(nvm) = nvm_directory()
        && let Ok(versions) = fs::read_dir(nvm.join("versions/node"))
        && let Some((_, path)) = versions
            .flatten()
            .filter_map(|entry| {
                let name = entry.file_name();
                let version = name
                    .to_str()?
                    .strip_prefix('v')?
                    .split('.')
                    .map(str::parse::<u32>)
                    .collect::<std::result::Result<Vec<_>, _>>()
                    .ok()?;
                Some((version, entry.path().join("bin")))
            })
            .max_by(|a, b| a.0.cmp(&b.0))
    {
        paths.push(path);
    }
    if let Some(gradle) = local_gradle() {
        paths.push(gradle.join("bin"));
    }
    paths
}

fn available(program: &str) -> bool {
    if program == "libmicrohttpd" {
        return Command::new("pkg-config")
            .args(["--exists", program])
            .env("PATH", env::join_paths(paths()).unwrap_or_default())
            .status()
            .is_ok_and(|status| status.success());
    }
    paths().iter().any(|directory| {
        fs::metadata(directory.join(program))
            .is_ok_and(|metadata| metadata.is_file() && metadata.permissions().mode() & 0o111 != 0)
    })
}

fn execute(program: impl AsRef<OsStr>, args: &[&str], cwd: &Path) -> Result<()> {
    let program = program.as_ref();
    let status = Command::new(program)
        .args(args)
        .env("PATH", env::join_paths(paths())?)
        .current_dir(cwd)
        .status()
        .with_context(|| format!("run {}", program.to_string_lossy()))?;
    ensure!(
        status.success(),
        "{} exited with {status}",
        program.to_string_lossy()
    );
    Ok(())
}

fn required(spec: &ScaffoldSpec) -> Vec<&str> {
    let mut tools = match spec.language {
        Language::Go => vec!["go"],
        Language::Rust => vec!["cargo", "rustc", "cc"],
        Language::C => vec!["cc", &spec.build_tool, "make"],
        Language::Cpp => vec!["c++", &spec.build_tool, "make"],
        Language::Js => match spec.runtime.as_str() {
            "node" => vec!["node", "npm", &spec.package_manager],
            "bun" => vec!["bun"],
            _ => vec!["deno"],
        },
        Language::Java => vec![
            "java",
            "javac",
            if spec.build_tool == "maven" {
                "mvn"
            } else {
                "gradle"
            },
        ],
        Language::Python => vec!["python3"],
    };
    if matches!(spec.language, Language::C | Language::Cpp) && spec.framework == "libmicrohttpd" {
        tools.extend(["pkg-config", "libmicrohttpd"]);
    }
    tools
}

pub(crate) fn missing(spec: &ScaffoldSpec) -> Vec<&str> {
    let mut missing = required(spec);
    missing.dedup();
    missing.retain(|program| !available(program));
    missing
}

fn system_install(tool: &str, cwd: &Path) -> Result<()> {
    // Use the host's package manager. sudo asks for credentials through the
    // user's terminal when required; package-manager output stays visible.
    let (manager, mut args, package) = if available("apt-get") {
        (
            "apt-get",
            vec!["install", "-y"],
            match tool {
                "go" => "golang-go",
                "libmicrohttpd" => "libmicrohttpd-dev",
                "cc" | "c++" => "build-essential",
                "java" | "javac" => "default-jdk",
                "mvn" => "maven",
                "python-venv" => "python3-venv",
                "node" => "nodejs",
                other => other,
            },
        )
    } else if available("dnf") {
        (
            "dnf",
            vec!["install", "-y"],
            match tool {
                "go" => "golang",
                "libmicrohttpd" => "libmicrohttpd-devel",
                "pkg-config" => "pkgconf-pkg-config",
                "cc" => "gcc",
                "c++" => "gcc-c++",
                "java" | "javac" => "java-17-openjdk-devel",
                "mvn" => "maven",
                "python-venv" => "python3",
                "node" => "nodejs",
                other => other,
            },
        )
    } else if available("pacman") {
        (
            "pacman",
            vec!["-S", "--needed", "--noconfirm"],
            match tool {
                "go" => "go",
                "pkg-config" => "pkgconf",
                "cc" | "c++" => "base-devel",
                "java" | "javac" => "jdk17-openjdk",
                "mvn" => "maven",
                "python3" | "python-venv" => "python",
                "node" => "nodejs",
                other => other,
            },
        )
    } else if available("brew") {
        (
            "brew",
            vec!["install"],
            match tool {
                "cc" | "c++" => "llvm",
                "java" | "javac" => "openjdk@17",
                "mvn" => "maven",
                "python3" | "python-venv" => "python",
                "npm" => "node",
                other => other,
            },
        )
    } else {
        bail!("no supported package manager found; install {tool} and retry");
    };
    args.push(package);
    if manager != "brew" && unsafe { libc::geteuid() } != 0 {
        ensure!(
            available("sudo"),
            "install {package} as an administrator and retry"
        );
        args.insert(0, manager);
        eprintln!("Installing {tool}: sudo {}", args.join(" "));
        execute("sudo", &args, cwd)
    } else {
        eprintln!("Installing {tool}: {manager} {}", args.join(" "));
        execute(manager, &args, cwd)
    }
}

fn official_script(url: &str, shell: &str, args: &[&str], cwd: &Path) -> Result<()> {
    if !available("curl") {
        system_install("curl", cwd)?;
    }
    if !available("unzip") && (url.contains("bun.com") || url.contains("deno.land")) {
        system_install("unzip", cwd)?;
    }
    let script = tempfile::NamedTempFile::new()?;
    let path = script.path().to_str().context("invalid installer path")?;
    eprintln!("Installing from {url}");
    execute(
        "curl",
        &["--proto", "=https", "-fsSL", url, "-o", path],
        cwd,
    )?;
    let mut arguments = vec![path];
    arguments.extend_from_slice(args);
    execute(shell, &arguments, cwd)
}

fn install_node(cwd: &Path) -> Result<()> {
    let directory = nvm_directory().context("HOME is required for Node installation")?;
    if !directory.join("nvm.sh").is_file() {
        official_script(
            "https://raw.githubusercontent.com/nvm-sh/nvm/v0.42.0/install.sh",
            "bash",
            &[],
            cwd,
        )?;
    }
    let script = directory.join("nvm.sh");
    let script = script.to_str().context("invalid NVM path")?;
    eprintln!("Installing Node.js LTS via nvm");
    execute(
        "bash",
        &["-c", ". \"$1\" && nvm install --lts", "benche", script],
        cwd,
    )
}

fn install_gradle(cwd: &Path) -> Result<()> {
    for tool in ["curl", "unzip", "sha256sum"] {
        if !available(tool) {
            system_install(
                if tool == "sha256sum" {
                    "coreutils"
                } else {
                    tool
                },
                cwd,
            )?;
        }
    }
    let destination = local_gradle().context("HOME is required for Gradle installation")?;
    let parent = destination.parent().context("invalid Gradle destination")?;
    fs::create_dir_all(parent)?;
    if destination.join("bin/gradle").is_file() {
        return Ok(());
    }
    let stage = tempfile::tempdir_in(parent)?;
    let archive = stage.path().join("gradle.zip");
    let archive_path = archive.to_str().context("invalid Gradle download path")?;
    let url = format!("https://services.gradle.org/distributions/gradle-{GRADLE_VERSION}-bin.zip");
    eprintln!("Installing Gradle {GRADLE_VERSION} from {url}");
    execute(
        "curl",
        &["--proto", "=https", "-fsSL", &url, "-o", archive_path],
        cwd,
    )?;
    let checksum = Command::new("sha256sum")
        .arg(&archive)
        .env("PATH", env::join_paths(paths())?)
        .output()?;
    ensure!(
        checksum.status.success()
            && String::from_utf8_lossy(&checksum.stdout)
                .split_whitespace()
                .next()
                == Some(GRADLE_SHA256),
        "Gradle archive checksum mismatch"
    );
    execute(
        "unzip",
        &[
            "-q",
            archive_path,
            "-d",
            stage.path().to_str().context("invalid staging path")?,
        ],
        cwd,
    )?;
    fs::rename(
        stage.path().join(format!("gradle-{GRADLE_VERSION}")),
        destination,
    )?;
    Ok(())
}

fn install(tool: &str, cwd: &Path) -> Result<()> {
    match tool {
        "node" => install_node(cwd),
        "gradle" => install_gradle(cwd),
        "cargo" | "rustc" => official_script(
            "https://sh.rustup.rs",
            "sh",
            &["-y", "--no-modify-path"],
            cwd,
        ),
        "bun" => official_script("https://bun.com/install", "bash", &[], cwd),
        "deno" => official_script("https://deno.land/install.sh", "sh", &[], cwd),
        "pnpm" | "yarn" => {
            let prefix = PathBuf::from(
                env::var_os("HOME").context("HOME is required for user-local package managers")?,
            )
            .join(".local");
            let prefix = prefix
                .to_str()
                .context("invalid user-local install directory")?;
            let package = if tool == "pnpm" {
                "pnpm@12.18.0"
            } else {
                "yarn@1.22.22"
            };
            eprintln!("Installing {package} under {prefix}");
            execute(
                "npm",
                &["install", "--global", "--prefix", prefix, package],
                cwd,
            )
        }
        other => system_install(other, cwd),
    }
}

pub(crate) fn ensure_tools(spec: &ScaffoldSpec, install_missing: bool) -> Result<()> {
    spec.validate()?;
    let cwd = env::current_dir()?;
    let missing = missing(spec);
    if !install_missing && !missing.is_empty() {
        bail!(
            "missing tools: {}; use --install-tools to install them",
            missing.join(", ")
        );
    }
    for tool in required(spec) {
        if !available(tool) {
            install(tool, &cwd)?;
            ensure!(
                available(tool),
                "{tool} is still unavailable after installation"
            );
        }
    }
    Ok(())
}

pub(crate) fn setup(spec: &ScaffoldSpec, path: &Path, install_missing: bool) -> Result<()> {
    ensure_tools(spec, install_missing)?;
    match spec.language {
        Language::Python => {
            let venv = path.join(".venv");
            let python = venv.join("bin/python");
            if !python.is_file() || !venv.join("bin/pip").is_file() {
                let result = execute("python3", &["-m", "venv", ".venv"], path);
                if result.is_err() && install_missing {
                    system_install("python-venv", path)?;
                    execute("python3", &["-m", "venv", ".venv"], path)?;
                } else {
                    result?;
                }
            }
            if path.join("requirements.txt").is_file() {
                execute(
                    python,
                    &["-m", "pip", "install", "-r", "requirements.txt"],
                    path,
                )?;
            }
        }
        Language::Js if spec.runtime == "deno" => {
            if path.join("deno.json").is_file() {
                execute("deno", &["install"], path)?;
                // Preserve dependency resolution for older starters that
                // declared their imports in source rather than the manifest.
                execute("deno", &["task", "check"], path)?;
            }
        }
        Language::Js => {
            if path.join("package.json").is_file() {
                execute(&spec.package_manager, &["install"], path)?;
            }
        }
        Language::Go => {
            if path.join("go.mod").is_file() {
                execute("go", &["mod", "download"], path)?;
            }
        }
        Language::Rust => {
            if path.join("Cargo.toml").is_file() {
                execute("cargo", &["fetch"], path)?;
            }
        }
        Language::Java if spec.build_tool == "maven" => {
            if path.join("pom.xml").is_file() {
                execute("mvn", &["dependency:go-offline"], path)?;
            }
        }
        Language::Java => {
            if path.join("build.gradle").is_file() {
                if !path.join("gradlew").is_file() {
                    execute(
                        "gradle",
                        &[
                            "wrapper",
                            "--gradle-version",
                            GRADLE_VERSION,
                            "--gradle-distribution-sha256-sum",
                            GRADLE_SHA256,
                        ],
                        path,
                    )?;
                }
                execute(path.join("gradlew"), &["dependencies"], path)?;
            }
        }
        Language::C | Language::Cpp => {}
    }
    Ok(())
}
