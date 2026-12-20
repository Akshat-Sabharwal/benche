# Benche

A local development workspace manager and backend project scaffolder. Generate new projects, reuse existing ones, and switch between them from the same working directory.

## Install

```sh
cargo install --path .
```

Run `benche --help` for command options. Benche is Linux-first.

## Quick start

In an empty directory such as `~/workbench`:

```sh
benche scaffold api --language js
# Choose a runtime, JavaScript or TypeScript, and a framework.
# Work on the project normally.

benche close
benche open api
```

Closing saves your changes and clears the working directory while keeping the directory itself intact. This works in an IDE's integrated terminal, including VS Code.

## Scaffolds and templates

| Command | Purpose |
|---|---|
| `benche scaffold <name>` | Generate a new workspace from a configurable built-in language starter. |
| `benche template add <name> <src-dir>` | Register an existing project as a reusable template. |
| `benche template create <name>` | Capture the current open workspace as a reusable template. |
| `benche create <name> --template <template>` | Create a workspace using a saved template or a built-in starter with default settings. |

A scaffold generates project files and records the selected development tools. A saved template is an immutable copy of a project that can be reused by multiple workspaces. You can turn a scaffolded project into a saved template after customizing it.

### Scaffold a new project

```sh
benche scaffold api                        # Choose a language in the form
benche scaffold worker --language python   # Choose Python options
benche scaffold experiment --language go --defaults
```

| Language | Options |
|---|---|
| Go | net/http, Chi |
| Rust | Axum, Actix Web |
| C / C++ | Console or libmicrohttpd, CMake or Make |
| JavaScript / TypeScript | Node.js or Bun (native HTTP, Express, Fastify), Deno (native HTTP, Hono) |
| Java | Spring Boot or JDK HTTP, Maven or Gradle |
| Python | FastAPI, Flask or standard library HTTP |

Use Tab or ↑/↓ to navigate the form, ←/→ to change options, Enter to submit and Esc to cancel.

Scaffolding opens the workspace in the current directory when it is empty and available. If the directory is populated or already assigned to a workspace, the new workspace is saved as closed. Use `--path <directory>` to choose another location or `--defaults` to bypass the form.

Use `create` to generate a starter immediately with its default settings, bypassing the form:

```sh
benche create api --template builtin:js
```

The form offers installation of missing tools. Node.js starters default to pnpm. Python starters create a project-local virtual environment. Dependency directories and build caches are excluded from saved snapshots. Opening a scaffolded workspace prepares its recorded development environment.

Use `--install-tools` to install missing tools when running without the form or opening an existing scaffolded workspace. If environment setup fails, the workspace stays open and you can retry from its root with `benche setup --install-tools`. The generated project README contains run instructions.

### Save and reuse a template

```sh
benche template add my-starter ~/projects/starter
benche create first --template my-starter

# Customize the project, then capture another reusable template.
benche template create customized
benche close

benche create second --template customized
```

Use `benche template ls` to see built-in starters and saved templates. Importing or capturing an existing template name creates a new revision. Select a specific revision with `--template my-starter@1` and remove unused revisions with `benche template rm my-starter@1`.

Built-in starters use the `builtin:<language>` selector. A plain language name also works when no saved template has that name.

### Template configuration

Add an optional `config.benche.yaml` to the root of the template source or open workspace before capturing it. Capturing an existing workspace without this file inherits its current file policy.

```yaml
version: 1
description: TypeScript backend starter
package_manager: pnpm
exclusions:
  - node_modules
  - dist
inclusions: []
```

- An empty inclusion list keeps all supported files. A populated list keeps only the specified files and directory subtrees.
- Exclusions omit matching paths from the baseline and future snapshots. A bare name matches at any depth, while a relative path such as `frontend/dist` matches that subtree. Omitted files are cleared on close and absent when reopened.
- Repeat `--exclude` on import or workspace creation to add exclusions. `--package-manager` on import overrides the YAML preference.
- Benche stores this configuration with the template and excludes the configuration file from generated workspaces. Existing Devspace configuration filenames are supported for compatibility.

## Workspace management

| Command | Action |
|---|---|
| `benche create <name>` | Create an empty workspace and open it if the current directory is available and empty. |
| `benche open <name>` | Restore a saved workspace into the current empty directory. Use `--path` for another directory. |
| `benche close [name...]` | Save and close the current or named workspaces. |
| `benche switch <name>` | Save the current workspace and open another closed workspace in the same directory. |
| `benche ls [group]` | List workspaces and namespace containers. |
| `benche inspect <name>` | Show the file tree, configuration and session history. |
| `benche rename <old> <new>` | Rename a workspace. |
| `benche rm <name>` | Remove a closed workspace. |
| `benche recover` | Resume interrupted open or close operations. |

Creating in a populated directory saves a closed workspace from the chosen template (or an empty workspace when no template is specified). Existing files stay in place. To reuse those files, import the project with `benche template add <name> <src-dir>`. To create a disposable workspace in an available empty directory, use `benche create scratch --incognito`. Closing it discards its files and removes the workspace.

Benche preserves accumulated edits and deletions by saving changes relative to the previous saved version. If an open or close is interrupted, `recover` resumes verified operations or preserves working files for another save. Check pending states with `ls` or `inspect`.

### Namespaces and inspection

Use colon-separated names such as `backend:api` and `backend:worker`. Namespaces are virtual containers, identified with a trailing `/`. Their stored delta is the combined size of descendant workspace deltas.

```sh
benche ls backend
benche ls --tree
benche inspect backend:api --view files --hide-excluded
benche inspect backend:api --view config
```

Inspection supports keyboard and mouse expansion of the file tree. Enter toggles a directory and Esc returns to the shell. Use `--depth 0` to expand all levels or `--branch <path>` to focus on a subtree. Both `ls` and `inspect` support `--json`.

### Batch operations

```sh
benche create w1 w2 w3
benche open w1 w2 --path ~/work/w1 --path ~/work/w2
benche close w1 w2
benche rename w1 alpha w2 beta
benche rm alpha beta w3
```

Batch creation without paths saves closed workspaces. Supply one `--path <directory>` per workspace to open those with available empty target directories. Populated targets yield closed workspaces. For batch opens, provide one existing empty directory per workspace in name order. Creation flags apply to all named workspaces. Listing, inspection and template import, capture and removal also accept multiple names. Template import takes alternating names and source directories.

## Storage and shell completion

Benche stores its state in `$XDG_DATA_HOME/benche` or `~/.local/share/benche`.

```sh
benche config storage
benche config storage ~/benche-data
```

Changing storage moves templates, snapshots and session records to the specified empty destination. Override the location temporarily with `--data-dir` or `BENCHE_DATA_DIR`.

For Zsh tab completion, add the following to your shell initialization if completion is not already installed:

```sh
eval "$(BENCHE_COMPLETE=zsh benche)"
```

Bash, Fish, Elvish and PowerShell are also supported.
