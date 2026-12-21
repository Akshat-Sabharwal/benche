# Benche

Benche lets you create, save and switch between development projects in the same directory. It includes configurable language starters and reusable templates.

## Install

Download the first release [Linux x86-64 executable](https://github.com/Akshat-Sabharwal/benche/releases/latest/download/benche-linux-x86_64).

```sh
curl -fL https://github.com/Akshat-Sabharwal/benche/releases/latest/download/benche-linux-x86_64 -o benche-linux-x86_64
mkdir -p ~/.local/bin
install -m 755 benche-linux-x86_64 ~/.local/bin/benche
benche --version
```

Ensure `~/.local/bin` is on your PATH. The dashboard is available on the `tui` branch. Install that version from source with `cargo install --path .`.

## Dashboard

Run `benche` to open the dashboard. Use `1`, `2` and `3` for Workspaces, Templates and Settings.

- Move between tiles with the arrow keys or click a tile. Groups appear above workspace tiles. Enter opens a group or inspects a workspace. Backspace goes up one level.
- In the inspector, use ← and → to switch between Overview, Files and the workspace log. Esc returns to the same tile.
- Press `i` for the current file tree. Click a folder or press Enter to expand it. Grey entries are excluded. Backspace jumps to the parent folder. Press `x` to hide or show excluded entries.
- Press `l` for the latest 100 Git commits. Without a repository, Spacelog shows files created, modified or deleted since the previous save. Closing or switching records pending changes. Excluded files and unchanged saves are skipped. Use F5 to refresh pending changes.
- Use `/` to search, `f` to filter by state, and `v` to toggle a flat view. Space selects multiple workspaces or an entire group.
- In Templates, `b` switches between saved templates and built-in starters. A name like `team:web:starter` creates two nested groups.
- `Ctrl+P` opens actions. Switch categories with Tab or type to search across them. `?` shows shortcuts and `q` quits.

## Create and switch workspaces

```sh
mkdir -p ~/workbench
cd ~/workbench

benche create project
benche create experiment
benche switch experiment
benche close
benche open project
```

- `create` opens a new workspace if the current directory is empty and available. Otherwise, it saves the workspace as closed and leaves existing files untouched.
- `switch` saves the current workspace and opens another in the same directory.
- `close` saves changes and clears the working files. The directory stays in place.
- `open` restores a saved workspace into an empty directory.

Use `--path <directory>` to specify an existing directory with `create`, `scaffold` or `open`. Use `create <name> --incognito` for a disposable workspace that is discarded on close.

## Generate a project

```sh
benche create api --template builtin:go
benche scaffold web --language js
```

`create --template` uses the starter's default settings (vanilla). `scaffold` opens a form to choose the language, framework and tools.

| Language | Options |
|---|---|
| Go | Vanilla, Chi |
| Rust | Vanilla, Axum, Actix Web |
| C / C++ | Vanilla, libmicrohttpd, Make, CMake |
| JS | Vanilla, Node.js, Bun, Deno, JavaScript or TypeScript, optional frameworks |
| Java | Vanilla, Spring Boot, Maven, Gradle |
| Python | Vanilla, FastAPI, Flask |

The default framework is vanilla. Starters generate structure, manifests and empty source files. Navigate the form with Tab or arrow keys, use Enter to create the workspace, and Esc to cancel. It offers installation of missing tools. Node.js defaults to pnpm, and Python uses a local virtual environment.

Use `--install-tools` to install missing tools outside the form. Dependency directories and build caches are excluded from saved snapshots. Benche prepares the environment on open. Retry a failed setup with `benche setup --install-tools`.

## Reuse templates

```sh
benche template ls
benche template add team:web:starter ~/projects/starter
benche template ls team:web
benche template add starter ~/projects/starter
benche create service --template starter
benche template create custom
benche template rm unused@1
```

`template add` imports an existing directory. `template create` saves the currently open workspace as a reusable template. Reusing a template name creates a new revision. Use `starter@1` to select an exact revision. Remove unused revisions with `template rm`.

### Template config

Place `config.benche.yaml` in the source directory before importing or capturing a template.

```yaml
version: 1
package_manager: pnpm
exclusions:
  - node_modules
  - dist
inclusions: []
```

Exclusions are omitted from the saved workspace. A populated inclusion list keeps only the specified paths. Omitted files are cleared on close, and the config file is excluded from generated projects.

## Manage workspaces

```sh
benche ls
benche ls backend
benche ls --tree
benche inspect backend:api
benche inspect backend:api --view files --hide-excluded
benche rename backend:api backend:server
benche rm backend:server
```

Use `:` to group workspace names, for example `backend:api`. Use `ls backend` to see that group's contents. Inspect supports an interactive file tree and `--json` output. Close a workspace before removing it.

### Batch commands

```sh
benche create w1 w2 w3
benche open w1 w2 --path ~/work/w1 --path ~/work/w2
benche close w1 w2
benche rm w1 w2 w3
```

Batch creation without paths saves closed workspaces. Supply one directory per name to open them together.

## Settings

```sh
benche config storage
benche config storage ~/benche-data
benche recover
```

Storage defaults to `~/.local/share/benche` (or `$XDG_DATA_HOME/benche`). Changing it moves the existing store. `recover` resumes interrupted operations and preserves unsaved files.

Enable Zsh tab completion in your shell configuration.

```sh
eval "$(BENCHE_COMPLETE=zsh benche)"
```

Run `benche --help` or `benche <command> --help` for all options.
