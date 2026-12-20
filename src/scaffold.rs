//! Built-in backend project starters. Source generation is independent of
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
            Self::Js => "JavaScript / TypeScript",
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
    pub framework: String,
    pub runtime: String,
    pub typescript: bool,
    pub package_manager: String,
    pub build_tool: String,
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
            Language::Go => &["net/http", "chi"],
            Language::Rust => &["axum", "actix-web"],
            Language::C | Language::Cpp => &["console", "libmicrohttpd"],
            Language::Js if self.runtime == "deno" => &["native HTTP", "hono"],
            Language::Js => &["native HTTP", "express", "fastify"],
            Language::Java => &["spring boot", "jdk http"],
            Language::Python => &["fastapi", "flask", "stdlib"],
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
            self.frameworks().contains(&self.framework.as_str()),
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
                "# {name}\n\n{} starter ({})\n\n## Run\n\n```sh\n{command}\n```\n",
                self.language.label(),
                self.framework
            ),
        )?;
        Ok(())
    }

    fn go(&self, root: &Path, name: &str) -> Result<String> {
        let chi = self.framework == "chi";
        write(
            root,
            "go.mod",
            &format!(
                "module example.com/{name}\n\ngo 1.22\n{}",
                if chi {
                    "\nrequire github.com/go-chi/chi/v5 v5.2.1\n"
                } else {
                    ""
                }
            ),
        )?;
        let router = if chi {
            "r := chi.NewRouter()\n\tr.Get(\"/health\", health)"
        } else {
            "r := http.NewServeMux()\n\tr.HandleFunc(\"GET /health\", health)"
        };
        write(
            root,
            "cmd/server/main.go",
            &format!(
                r#"package main

import (
    "log"
    "net/http"
    "os"
    "time"
    {}
)

func health(w http.ResponseWriter, r *http.Request) {{
    w.Header().Set("Content-Type", "application/json")
    _, _ = w.Write([]byte("{{\"status\":\"ok\"}}"))
}}

func main() {{
    {router}
    port := os.Getenv("PORT")
    if port == "" {{ port = "8080" }}
    server := &http.Server{{Addr: "127.0.0.1:" + port, Handler: r, ReadHeaderTimeout: 5 * time.Second}}
    log.Fatal(server.ListenAndServe())
}}
"#,
                if chi {
                    "\"github.com/go-chi/chi/v5\""
                } else {
                    ""
                }
            ),
        )?;
        Ok("go run ./cmd/server".into())
    }

    fn rust(&self, root: &Path, name: &str) -> Result<String> {
        let (deps, source) = if self.framework == "actix-web" {
            (
                "actix-web = \"4\"\n",
                r##"use actix_web::{App, HttpResponse, HttpServer, web};

#[actix_web::main]
async fn main() -> std::io::Result<()> {
    let port = std::env::var("PORT").unwrap_or_else(|_| "8080".into());
    HttpServer::new(|| App::new().route("/health", web::get().to(|| async {
        HttpResponse::Ok().content_type("application/json").body(r#"{"status":"ok"}"#)
    })))
    .bind(format!("127.0.0.1:{port}"))?
    .run()
    .await
}
"##,
            )
        } else {
            (
                "axum = \"0.8\"\ntokio = { version = \"1\", features = [\"macros\", \"rt-multi-thread\", \"net\"] }\nserde_json = \"1\"\n",
                r#"use axum::{Json, Router, routing::get};
use serde_json::json;

#[tokio::main]
async fn main() -> std::io::Result<()> {
    let port = std::env::var("PORT").unwrap_or_else(|_| "8080".into());
    let app = Router::new().route("/health", get(|| async { Json(json!({"status": "ok"})) }));
    let listener = tokio::net::TcpListener::bind(format!("127.0.0.1:{port}")).await?;
    axum::serve(listener, app).await
}
"#,
            )
        };
        write(
            root,
            "Cargo.toml",
            &format!(
                "[package]\nname = \"{name}\"\nversion = \"0.1.0\"\nedition = \"2024\"\n\n[dependencies]\n{deps}"
            ),
        )?;
        write(root, "src/main.rs", source)?;
        Ok("cargo run".into())
    }

    fn native(&self, root: &Path, name: &str) -> Result<String> {
        let cpp = self.language == Language::Cpp;
        let (ext, lang, compiler, standard, source) = if cpp {
            (
                "cpp",
                "CXX",
                "CXX",
                "20",
                "#include <iostream>\n\nint main() {\n    std::cout << \"Ready\\n\";\n    return 0;\n}\n",
            )
        } else {
            (
                "c",
                "C",
                "CC",
                "17",
                "#include <stdio.h>\n\nint main(void) {\n    puts(\"Ready\");\n    return 0;\n}\n",
            )
        };
        let http = self.framework == "libmicrohttpd";
        write(
            root,
            &format!("src/main.{ext}"),
            if http { NATIVE_HTTP } else { source },
        )?;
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
        let port = if deno {
            "Number(Deno.env.get(\"PORT\") ?? 8080)"
        } else {
            "Number(process.env.PORT ?? 8080)"
        };
        let mut dependencies = serde_json::Map::new();
        let source = match self.framework.as_str() {
            "express" => {
                dependencies.insert("express".into(), "^5.1.0".into());
                format!(
                    "import express from 'express';\nconst app = express();\napp.get('/health', (_req, res) => res.json({{ status: 'ok' }}));\napp.listen({port}, '127.0.0.1');\n"
                )
            }
            "fastify" => {
                dependencies.insert("fastify".into(), "^5.0.0".into());
                format!(
                    "import Fastify from 'fastify';\nconst app = Fastify({{ logger: true }});\napp.get('/health', async () => ({{ status: 'ok' }}));\nawait app.listen({{ port: {port}, host: '127.0.0.1' }});\n"
                )
            }
            "hono" => format!(
                "import {{ Hono }} from 'npm:hono@^4';\nconst app = new Hono();\napp.get('/health', c => c.json({{ status: 'ok' }}));\nDeno.serve({{ port: {port}, hostname: '127.0.0.1' }}, app.fetch);\n"
            ),
            _ if deno => format!(
                "Deno.serve({{ port: {port}, hostname: '127.0.0.1' }}, request => new URL(request.url).pathname === '/health' ? Response.json({{ status: 'ok' }}) : new Response('Not found', {{ status: 404 }}));\n"
            ),
            _ if bun => format!(
                "Bun.serve({{ port: {port}, hostname: '127.0.0.1', fetch: request => new URL(request.url).pathname === '/health' ? Response.json({{ status: 'ok' }}) : new Response('Not found', {{ status: 404 }}) }});\n"
            ),
            _ => format!(
                "import {{ createServer }} from 'node:http';\ncreateServer((req, res) => {{\n  if (req.url === '/health') {{\n    res.writeHead(200, {{ 'Content-Type': 'application/json' }});\n    res.end(JSON.stringify({{ status: 'ok' }}));\n  }} else {{ res.writeHead(404); res.end(); }}\n}}).listen({port}, '127.0.0.1');\n"
            ),
        };
        write(root, &format!("src/main.{ext}"), &source)?;
        if deno {
            let config = serde_json::json!({"tasks":{"start":format!("deno run --allow-net --allow-env=PORT src/main.{ext}"),"check":format!("deno check src/main.{ext}")}});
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
        let source = if spring {
            r#"package app;

import java.util.Map;
import org.springframework.boot.SpringApplication;
import org.springframework.boot.autoconfigure.SpringBootApplication;
import org.springframework.web.bind.annotation.GetMapping;
import org.springframework.web.bind.annotation.RestController;

@SpringBootApplication
@RestController
public class Main {
    @GetMapping("/health")
    public Map<String, String> health() { return Map.of("status", "ok"); }
    public static void main(String[] args) { SpringApplication.run(Main.class, args); }
}
"#
        } else {
            r#"package app;

import com.sun.net.httpserver.HttpServer;
import java.net.InetSocketAddress;
import java.nio.charset.StandardCharsets;
import java.util.concurrent.Executors;

public class Main {
    public static void main(String[] args) throws Exception {
        int port = Integer.parseInt(System.getenv().getOrDefault("PORT", "8080"));
        HttpServer server = HttpServer.create(new InetSocketAddress("127.0.0.1", port), 0);
        server.createContext("/health", exchange -> {
            byte[] body = "{\"status\":\"ok\"}".getBytes(StandardCharsets.UTF_8);
            exchange.getResponseHeaders().set("Content-Type", "application/json");
            exchange.sendResponseHeaders(200, body.length);
            try (var out = exchange.getResponseBody()) { out.write(body); }
        });
        server.setExecutor(Executors.newFixedThreadPool(8));
        server.start();
    }
}
"#
        };
        write(root, "src/main/java/app/Main.java", source)?;
        if spring {
            write(
                root,
                "src/main/resources/application.properties",
                "server.address=127.0.0.1\nserver.port=${PORT:8080}\n",
            )?;
        }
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
        let (requirements, source, run) = match self.framework.as_str() {
            "flask" => (
                "Flask>=3.1,<4\n",
                "from flask import Flask\n\napp = Flask(__name__)\n\n@app.get('/health')\ndef health():\n    return {'status': 'ok'}\n",
                "python -m flask --app app run --host 127.0.0.1",
            ),
            "fastapi" => (
                "fastapi>=0.115,<1\nuvicorn>=0.34,<1\n",
                "from fastapi import FastAPI\n\napp = FastAPI()\n\n@app.get('/health')\ndef health():\n    return {'status': 'ok'}\n",
                "python -m uvicorn app:app --host 127.0.0.1 --port 8080",
            ),
            _ => (
                "",
                "from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer\n\nclass Handler(BaseHTTPRequestHandler):\n    def do_GET(self):\n        if self.path != '/health':\n            self.send_error(404)\n            return\n        self.send_response(200)\n        self.send_header('Content-Type', 'application/json')\n        self.end_headers()\n        self.wfile.write(b'{\"status\":\"ok\"}')\n\nif __name__ == '__main__':\n    ThreadingHTTPServer(('127.0.0.1', 8080), Handler).serve_forever()\n",
                "python app.py",
            ),
        };
        write(root, "requirements.txt", requirements)?;
        write(root, "app.py", source)?;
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

const NATIVE_HTTP: &str = r#"#include <arpa/inet.h>
#include <microhttpd.h>
#include <signal.h>
#include <stdlib.h>
#include <string.h>
#include <unistd.h>

static volatile sig_atomic_t stopping = 0;
static void stop(int sig) { (void)sig; stopping = 1; }

static enum MHD_Result handle(void *context, struct MHD_Connection *connection,
    const char *url, const char *method, const char *version,
    const char *upload, size_t *size, void **request) {
    (void)context; (void)version; (void)upload;
    static char marker;
    if (*request == NULL) { *request = &marker; return MHD_YES; }
    if (*size != 0) { *size = 0; return MHD_YES; }

    static char healthy[] = "{\"status\":\"ok\"}";
    static char missing[] = "{\"error\":\"not found\"}";
    int ok = strcmp(method, "GET") == 0 && strcmp(url, "/health") == 0;
    char *body = ok ? healthy : missing;
    struct MHD_Response *response = MHD_create_response_from_buffer(
        strlen(body), body, MHD_RESPMEM_PERSISTENT);
    if (response == NULL) return MHD_NO;
    MHD_add_response_header(response, "Content-Type", "application/json");
    enum MHD_Result result = MHD_queue_response(connection,
        ok ? MHD_HTTP_OK : MHD_HTTP_NOT_FOUND, response);
    MHD_destroy_response(response);
    return result;
}

int main(void) {
    const char *value = getenv("PORT");
    long port = value == NULL ? 8080 : strtol(value, NULL, 10);
    if (port < 1 || port > 65535) return EXIT_FAILURE;
    struct sockaddr_in address;
    memset(&address, 0, sizeof(address));
    address.sin_family = AF_INET;
    address.sin_port = htons((unsigned short)port);
    address.sin_addr.s_addr = htonl(INADDR_LOOPBACK);
    signal(SIGINT, stop);
    signal(SIGTERM, stop);
    struct MHD_Daemon *server = MHD_start_daemon(
        MHD_USE_INTERNAL_POLLING_THREAD, (unsigned short)port,
        NULL, NULL, handle, NULL,
        MHD_OPTION_SOCK_ADDR, (struct sockaddr *)&address,
        MHD_OPTION_CONNECTION_TIMEOUT, (unsigned int)10, MHD_OPTION_END);
    if (server == NULL) return EXIT_FAILURE;
    while (!stopping) sleep(1);
    MHD_stop_daemon(server);
    return EXIT_SUCCESS;
}
"#;
