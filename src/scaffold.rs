//! Built-in language project starters. Source generation is independent of
//! toolchain installation and workspace storage.
use anyhow::{Result, ensure};
use serde::{Deserialize, Serialize};
use std::{fs, path::Path};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Language {
    Go,
    Rust,
    Cpp,
    C,
    Js,
    Java,
    Python,
}

impl Language {
    pub const ALL: [Self; 7] = [
        Self::Go,
        Self::Rust,
        Self::Cpp,
        Self::C,
        Self::Js,
        Self::Java,
        Self::Python,
    ];
    pub fn name(self) -> &'static str {
        match self {
            Self::Go => "go",
            Self::Rust => "rust",
            Self::Cpp => "cpp",
            Self::C => "c",
            Self::Js => "js",
            Self::Java => "java",
            Self::Python => "python",
        }
    }

    pub fn from_name(name: &str) -> Option<Self> {
        let name = name.strip_prefix("builtin:").unwrap_or(name);
        Self::ALL
            .into_iter()
            .find(|language| language.name() == name)
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Go => "Go",
            Self::Rust => "Rust",
            Self::Cpp => "C++",
            Self::C => "C",
            Self::Js => "JS",
            Self::Java => "Java",
            Self::Python => "Python",
        }
    }
}

/// Each option set is constrained by the language and runtime. The selected
/// values are saved with a private template so environments can be recreated.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScaffoldSpec {
    pub language: Language,
    #[serde(deserialize_with = "read_framework")]
    pub framework: String,
    pub runtime: String,
    pub typescript: bool,
    pub package_manager: String,
    pub build_tool: String,
}

// Old stores used the language's standard library as a separate option.
fn read_framework<'de, D: serde::Deserializer<'de>>(de: D) -> Result<String, D::Error> {
    let value = String::deserialize(de)?;
    Ok(match value.as_str() {
        "net/http" | "native HTTP" | "jdk http" | "stdlib" | "console" => "vanilla".into(),
        _ => value,
    })
}

impl ScaffoldSpec {
    pub fn new(language: Language) -> Self {
        let mut spec = Self {
            language,
            framework: String::new(),
            runtime: String::new(),
            typescript: true,
            package_manager: String::new(),
            build_tool: String::new(),
        };
        spec.reset_options();
        spec
    }

    pub fn reset_options(&mut self) {
        self.runtime = if self.language == Language::Js {
            "node".into()
        } else {
            String::new()
        };
        self.framework = self.frameworks()[0].into();
        self.package_manager = if self.language == Language::Js {
            "pnpm".into()
        } else {
            String::new()
        };
        self.build_tool = self.build_tools().first().copied().unwrap_or("").into();
    }

    pub fn frameworks(&self) -> &'static [&'static str] {
        match self.language {
            Language::Go => &["vanilla", "chi"],
            Language::Rust => &["vanilla", "axum", "actix-web"],
            Language::C | Language::Cpp => &["vanilla", "libmicrohttpd"],
            Language::Js if self.runtime == "deno" => &["vanilla", "hono"],
            Language::Js => &["vanilla", "express", "fastify"],
            Language::Java => &["vanilla", "spring boot"],
            Language::Python => &["vanilla", "fastapi", "flask"],
        }
    }

    pub fn build_tools(&self) -> &'static [&'static str] {
        match self.language {
            Language::C | Language::Cpp => &["cmake", "make"],
            Language::Java => &["maven", "gradle"],
            _ => &[],
        }
    }

    pub fn managers(&self) -> &'static [&'static str] {
        match self.runtime.as_str() {
            "node" => &["pnpm", "npm", "yarn"],
            "bun" => &["bun"],
            "deno" => &["deno"],
            _ => &[],
        }
    }

    pub fn set_runtime(&mut self, runtime: &str) {
        self.runtime = runtime.into();
        if !self.frameworks().contains(&self.framework.as_str()) {
            self.framework = self.frameworks()[0].into();
        }
        self.package_manager = self.managers().first().copied().unwrap_or("").into();
    }

    pub fn validate(&self) -> Result<()> {
        ensure!(
            self.frameworks().contains(&self.framework.as_str())
                || (matches!(self.language, Language::C | Language::Cpp)
                    && self.framework == "console"),
            "unsupported framework"
        );
        if self.language == Language::Js {
            ensure!(
                ["node", "bun", "deno"].contains(&self.runtime.as_str()),
                "unsupported JavaScript runtime"
            );
            ensure!(
                self.managers().contains(&self.package_manager.as_str()),
                "unsupported package manager"
            );
        }
        ensure!(
            self.build_tools().is_empty() || self.build_tools().contains(&self.build_tool.as_str()),
            "unsupported build tool"
        );
        Ok(())
    }

    pub fn exclusions(&self) -> Vec<String> {
        let paths = match self.language {
            Language::Rust => &["target"][..],
            Language::Go => &["bin"][..],
            Language::C | Language::Cpp => &["build", "bin"][..],
            Language::Js => &["node_modules", "dist", ".deno"][..],
            Language::Java => &["target", "build", ".gradle"][..],
            Language::Python => &[".venv", "__pycache__", ".pytest_cache"][..],
        };
        paths.iter().map(|path| (*path).to_owned()).collect()
    }

    pub fn manager(&self) -> Option<String> {
        Some(
            match self.language {
                Language::Go => "go",
                Language::Rust => "cargo",
                Language::Python => "pip",
                Language::Java | Language::C | Language::Cpp => &self.build_tool,
                Language::Js => &self.package_manager,
            }
            .into(),
        )
    }

    pub fn generate(&self, root: &Path, name: &str) -> Result<()> {
        self.validate()?;
        let mut name = name
            .rsplit(':')
            .next()
            .unwrap_or(name)
            .to_ascii_lowercase()
            .replace('_', "-");
        if !name.starts_with(|ch: char| ch.is_ascii_alphabetic()) {
            name = format!("app-{name}");
        }
        ensure!(
            name.bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-'),
            "invalid project name"
        );
        let command = match self.language {
            Language::Go => self.go(root, &name)?,
            Language::Rust => self.rust(root, &name)?,
            Language::C | Language::Cpp => self.native(root, &name)?,
            Language::Js => self.javascript(root, &name)?,
            Language::Java => self.java(root, &name)?,
            Language::Python => self.python(root)?,
        };
        let gitignore = self
            .exclusions()
            .into_iter()
            .map(|path| format!("{path}/\n"))
            .collect::<String>();
        write(root, ".gitignore", &gitignore)?;
        write(
            root,
            "README.md",
            &format!(
                "# {name}\n\n{} starter ({})\n\nAdd your application code to the source files, then run:\n\n```sh\n{command}\n```\n",
                self.language.label(),
                self.framework
            ),
        )?;
        Ok(())
    }

    fn go(&self, root: &Path, name: &str) -> Result<String> {
        let deps = if self.framework == "chi" {
            "\nrequire github.com/go-chi/chi/v5 v5.2.1\n"
        } else {
            ""
        };
        write(
            root,
            "go.mod",
            &format!("module example.com/{name}\n\ngo 1.22\n{deps}"),
        )?;
        write(root, "cmd/app/main.go", "")?;
        Ok("go run ./cmd/app".into())
    }

    fn rust(&self, root: &Path, name: &str) -> Result<String> {
        let deps = match self.framework.as_str() {
            "actix-web" => "actix-web = \"4\"\n",
            "axum" => {
                "axum = \"0.8\"\ntokio = { version = \"1\", features = [\"macros\", \"rt-multi-thread\", \"net\"] }\nserde_json = \"1\"\n"
            }
            _ => "",
        };
        write(
            root,
            "Cargo.toml",
            &format!(
                "[package]\nname = \"{name}\"\nversion = \"0.1.0\"\nedition = \"2024\"\n\n[dependencies]\n{deps}"
            ),
        )?;
        write(root, "src/main.rs", "")?;
        Ok("cargo run".into())
    }

    fn native(&self, root: &Path, name: &str) -> Result<String> {
        let cpp = self.language == Language::Cpp;
        let (ext, lang, compiler, standard) = if cpp {
            ("cpp", "CXX", "CXX", "20")
        } else {
            ("c", "C", "CC", "17")
        };
        let http = self.framework == "libmicrohttpd";
        write(root, &format!("src/main.{ext}"), "")?;
        if self.build_tool == "cmake" {
            let library = if http {
                format!(
                    "find_package(PkgConfig REQUIRED)\npkg_check_modules(MHD REQUIRED IMPORTED_TARGET libmicrohttpd)\ntarget_link_libraries({name} PRIVATE PkgConfig::MHD)\n"
                )
            } else {
                String::new()
            };
            write(
                root,
                "CMakeLists.txt",
                &format!(
                    "cmake_minimum_required(VERSION 3.16)\nproject({name} LANGUAGES {lang})\nset(CMAKE_{lang}_STANDARD {standard})\nset(CMAKE_{lang}_STANDARD_REQUIRED ON)\nadd_executable({name} src/main.{ext})\ntarget_compile_options({name} PRIVATE -Wall -Wextra -Wpedantic)\n{library}"
                ),
            )?;
            Ok(format!(
                "cmake -S . -B build\ncmake --build build\n./build/{name}"
            ))
        } else {
            let flag = if cpp { "c++20" } else { "c17" };
            let cflags = if http {
                "$(shell pkg-config --cflags libmicrohttpd)"
            } else {
                ""
            };
            let libs = if http {
                "$(shell pkg-config --libs libmicrohttpd)"
            } else {
                ""
            };
            write(
                root,
                "Makefile",
                &format!(
                    ".PHONY: all clean\nall: bin/{name}\n\nbin/{name}: src/main.{ext}\n\tmkdir -p bin\n\t$({compiler}) -std={flag} -Wall -Wextra -Wpedantic -O2 {cflags} $< -o $@ {libs}\n\nclean:\n\trm -f bin/{name}\n"
                ),
            )?;
            Ok(format!("make\n./bin/{name}"))
        }
    }

    fn javascript(&self, root: &Path, name: &str) -> Result<String> {
        let ext = if self.typescript { "ts" } else { "js" };
        let deno = self.runtime == "deno";
        let bun = self.runtime == "bun";
        let mut dependencies = serde_json::Map::new();
        match self.framework.as_str() {
            "express" => {
                dependencies.insert("express".into(), "^5.1.0".into());
            }
            "fastify" => {
                dependencies.insert("fastify".into(), "^5.0.0".into());
            }
            _ => {}
        }
        write(root, &format!("src/main.{ext}"), "")?;
        if deno {
            let mut config = serde_json::json!({"tasks":{"start":format!("deno run src/main.{ext}"),"check":format!("deno check src/main.{ext}")}});
            if self.framework == "hono" {
                config["imports"] = serde_json::json!({"hono":"npm:hono@^4"});
            }
            write(root, "deno.json", &serde_json::to_string_pretty(&config)?)?;
            return Ok("deno task start".into());
        }
        let mut dev = serde_json::Map::new();
        let start = if bun {
            format!("bun src/main.{ext}")
        } else if self.typescript {
            dev.insert("tsx".into(), "^4.19.0".into());
            "tsx src/main.ts".into()
        } else {
            "node src/main.js".into()
        };
        let scripts = if self.typescript {
            dev.insert("typescript".into(), "^5.8.0".into());
            dev.insert("@types/node".into(), "^22.0.0".into());
            if bun {
                dev.insert("@types/bun".into(), "^1.2.0".into());
            }
            if self.framework == "express" {
                dev.insert("@types/express".into(), "^5.0.0".into());
            }
            write(
                root,
                "tsconfig.json",
                &serde_json::to_string_pretty(
                    &serde_json::json!({"compilerOptions":{"target":"ES2022","module":"NodeNext","moduleResolution":"NodeNext","strict":true,"skipLibCheck":true,"noEmit":true},"include":["src"]}),
                )?,
            )?;
            serde_json::json!({"start":start,"check":"tsc --noEmit"})
        } else {
            serde_json::json!({"start":start})
        };
        let mut package = serde_json::json!({"name":name,"version":"0.1.0","private":true,"type":"module","scripts":scripts,"dependencies":dependencies,"devDependencies":dev});
        if self.package_manager == "pnpm" {
            package["packageManager"] = "pnpm@12.18.0".into();
            if self.typescript {
                // tsx uses esbuild's platform-specific binary. Permit only the
                // known starter dependency's build script.
                write(
                    root,
                    "pnpm-workspace.yaml",
                    "allowBuilds:\n  esbuild: true\n  fsevents: false\n",
                )?;
            }
        }
        write(
            root,
            "package.json",
            &serde_json::to_string_pretty(&package)?,
        )?;
        Ok(format!(
            "{} install\n{} run start",
            self.package_manager, self.package_manager
        ))
    }

    fn java(&self, root: &Path, name: &str) -> Result<String> {
        let spring = self.framework == "spring boot";
        write(root, "src/main/java/app/Main.java", "")?;
        if self.build_tool == "maven" {
            let parent = if spring {
                "<parent><groupId>org.springframework.boot</groupId><artifactId>spring-boot-starter-parent</artifactId><version>4.2.0</version><relativePath/></parent>"
            } else {
                ""
            };
            let deps = if spring {
                "<dependencies><dependency><groupId>org.springframework.boot</groupId><artifactId>spring-boot-starter-webmvc</artifactId></dependency></dependencies>"
            } else {
                ""
            };
            let plug = if spring {
                "<plugin><groupId>org.springframework.boot</groupId><artifactId>spring-boot-maven-plugin</artifactId></plugin>"
            } else {
                "<plugin><groupId>org.codehaus.mojo</groupId><artifactId>exec-maven-plugin</artifactId><version>3.5.0</version><configuration><mainClass>app.Main</mainClass></configuration></plugin>"
            };
            write(
                root,
                "pom.xml",
                &format!(
                    "<project xmlns=\"http://maven.apache.org/POM/4.0.0\"><modelVersion>4.0.0</modelVersion>{parent}<groupId>example</groupId><artifactId>{name}</artifactId><version>0.1.0</version><properties><maven.compiler.release>17</maven.compiler.release><project.build.sourceEncoding>UTF-8</project.build.sourceEncoding></properties>{deps}<build><plugins><plugin><groupId>org.apache.maven.plugins</groupId><artifactId>maven-compiler-plugin</artifactId><version>3.14.0</version></plugin>{plug}</plugins></build></project>\n"
                ),
            )?;
            Ok(if spring {
                "mvn spring-boot:run".into()
            } else {
                "mvn compile exec:java".into()
            })
        } else {
            write(
                root,
                "settings.gradle",
                &format!("rootProject.name = '{name}'\n"),
            )?;
            write(
                root,
                "build.gradle",
                if spring {
                    "plugins { id 'java'; id 'org.springframework.boot' version '4.2.0'; id 'io.spring.dependency-management' version '1.1.7' }\nrepositories { mavenCentral() }\ntasks.withType(JavaCompile).configureEach { options.release = 17 }\ndependencies { implementation 'org.springframework.boot:spring-boot-starter-webmvc' }\n"
                } else {
                    "plugins { id 'application' }\nrepositories { mavenCentral() }\ntasks.withType(JavaCompile).configureEach { options.release = 17 }\napplication { mainClass = 'app.Main' }\n"
                },
            )?;
            Ok(if spring {
                "./gradlew bootRun".into()
            } else {
                "./gradlew run".into()
            })
        }
    }

    fn python(&self, root: &Path) -> Result<String> {
        let (requirements, run) = match self.framework.as_str() {
            "flask" => ("Flask>=3.1,<4\n", "python -m flask --app app run"),
            "fastapi" => (
                "fastapi>=0.115,<1\nuvicorn>=0.34,<1\n",
                "python -m uvicorn app:app",
            ),
            _ => ("", "python app.py"),
        };
        write(root, "requirements.txt", requirements)?;
        write(root, "app.py", "")?;
        write(root, "pyproject.toml", "[tool.ruff]\nline-length = 100\n")?;
        Ok(format!("source .venv/bin/activate\n{run}"))
    }
}

fn write(root: &Path, relative: &str, contents: &str) -> Result<()> {
    let path = root.join(relative);
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    fs::write(path, contents)?;
    Ok(())
}
