# Devspace

A local, Linux-first development workspace manager. The first milestone provides the Rust workspace engine and CLI.

## Build

```sh
cargo build --release
cargo install --path .
```

Run `devspace --help` to see the available commands. The executable is also available at `target/release/devspace` after building.

Devspace stores its state in `$XDG_DATA_HOME/devspace` or `~/.local/share/devspace` by default. Configure the global location through the CLI.

```sh
devspace config storage
devspace config storage ~/devspace-data
```

Changing the global location moves the existing store, including templates, snapshots, registry and session records. The destination must be empty for a new migration. Devspace verifies the destination before activating it and clearing the previous store. The setting is persisted in `$XDG_CONFIG_HOME/devspace/config.json` or `~/.config/devspace/config.json`. Temporary overrides take precedence in this order: `--data-dir`, `DEVSPACE_DATA_DIR`, the configured global location, then the default.

Human-readable location fields use `~` for paths inside the home directory. Paths outside home, and paths in JSON output, retain their full form.

## Everyday workflow

Import a reusable project tree and optionally exclude reconstructable content.

```sh
devspace template add rust ~/templates/rust-project --exclude target
```

Create and open an instance in an empty working directory.

```sh
mkdir -p ~/workbench
cd ~/workbench
devspace create systems:storage:kv-store --template rust --open
```

Work normally, including with Git, then close the box. You can keep VS Code open and run these commands directly from its integrated terminal. Save your editor changes before closing. Devspace preserves the working directory itself, so the same terminal can open the next box.

```sh
cargo run
devspace close
```

Your saved workspace can be reopened in any empty directory.

```sh
devspace open systems:storage:kv-store --path ~/workbench
```

Every close compares against the previous committed instance state. The latest effective manifest references template files and content-addressed instance blobs, preserving accumulated edits and deletions. Delta computation happens internally.

## Adopt an existing project

Open a terminal in an existing project directory and create an instance directly from its contents.

```sh
cd ~/projects/my-app
devspace create projects:my-app --open --exclude node_modules
```

Devspace captures an immutable, instance-owned baseline and registers the existing directory as open. The files in the directory stay in place. Subsequent sessions preserve edits, new files and deletions, and `devspace close` saves the project before clearing the directory. Reopen it from any empty directory.

The adopted baseline belongs to this instance and is removed when the closed instance is deleted. `devspace inspect` identifies adopted baselines. Omit `--template` and `--incognito` when adopting an existing directory.

## Templates

```sh
devspace template ls
devspace template add rust ~/templates/rust-project
devspace template create rust
devspace create experiments:parser --template rust@1
devspace template rm rust@1
```

Importing a template name again creates a new immutable revision. Existing instances retain their original revision. A revision referenced by an instance cannot be removed. The default template is `empty`.

### Create a template from an open workspace

From the root of your currently open workspace, save your editor changes and capture a reusable template revision.

```sh
devspace template create my-starter
```

The new template captures the current files, including changes from earlier sessions, and keeps the workspace open. Create another instance with `devspace create new-project --template my-starter`. Repeating the command under the same name creates a new immutable revision, and explicit revision selectors such as `my-starter@1` remain available.

If the working directory contains `config.devspace.yaml`, the new template uses that configuration. Otherwise it inherits the current workspace's inclusion and exclusion policy and template package-manager preference. The configuration file stays in the source directory and is stored separately from the new template's project files.

For Node templates, Devspace records pnpm as the default package manager, respects an existing `packageManager` declaration or lockfile, and accepts an explicit override.

```sh
devspace template add node ~/templates/node-project --exclude node_modules
devspace template add node-npm ~/templates/node-project --package-manager npm
```

The package manager preference appears in the configuration section of instance inspection. Devspace preserves the imported project files and package-manager configuration. The repository declares pnpm as a dependency for template tooling, and dependency installation in a workspace is an ordinary developer operation.

### Template configuration

Place an optional `config.devspace.yaml` file at the root of the template source directory. Existing `devspace.yaml` configurations are also supported for compatibility, with `config.devspace.yaml` taking precedence.

```yaml
version: 1
description: TypeScript project starter
package_manager: pnpm
exclusions:
  - node_modules
  - dist
inclusions: []
```

Import the source using `devspace template add <name> <src-dir>`. Devspace stores the resolved YAML configuration alongside the immutable template metadata and omits the root configuration file from the template's instances. The source directory remains intact. Import a new revision to change the configuration for future instances.

An empty `inclusions` list keeps all supported paths except exclusions. A populated list keeps **only** its matching files and directory subtrees, with their parent directories. Exclusions remove matching paths from that set. For example, a restricted template might use:

```yaml
inclusions:
  - src
  - package.json
  - pnpm-lock.yaml
  - .git
```

These rules apply to the original baseline and all subsequent sessions. Files outside the inclusion list or matching an exclusion are discarded on close and absent on reopen. A bare name such as `node_modules` matches at any depth, while a relative path such as `frontend/dist` matches that path and its descendants.

Repeat `--exclude` on the import or create command to add exclusions. `--package-manager` on template import overrides the YAML preference, and the YAML preference takes priority over package manifests or lockfiles.

## Instance management

```sh
devspace ls
devspace ls systems:storage
devspace ls --tree
devspace ls --json
devspace inspect systems:storage:kv-store
devspace inspect systems:storage:kv-store --view files
devspace inspect systems:storage:kv-store --view files --depth 0
devspace inspect systems:storage:kv-store --view files --branch src --hide-excluded
devspace inspect systems:storage:kv-store --view services
devspace inspect systems:storage:kv-store --view config
devspace inspect systems:storage:kv-store --view history
devspace inspect systems:storage:kv-store --json
devspace rename systems:storage:kv-store systems:storage:kv
devspace rm systems:storage:kv
```

The `rm` command removes a closed instance immediately. An open instance must be closed first.

`ls` shows the first level of namespace containers and workspaces in borderless columns. Containers are bold and end in `/`, and workspaces show their status, template, stored delta and location. Namespace containers are inferred from colon-separated names. Their status is a hyphen and their delta is the sum of all descendant workspaces’ stored deltas. Use `devspace ls <spacename>` to navigate into a group and list its immediate contents. `--tree` prints the full hierarchy, and `--json` returns the actual workspace records under the selected scope. Tab completion includes namespace names.

`inspect` displays a compact overview, file changes, declared services, template configuration and recent session history. Use `--view overview|files|services|config|history` to see a focused section without the other details. Services are read from the effective Compose file declarations. Live Docker state will be available with the infrastructure integration. `close` displays progress in an interactive terminal and reports success once the workspace is safely saved and cleared.

In an interactive terminal, `inspect` presents a compact inline grid with a navigable file tree. Use the up/down arrows to select a row, Enter or a mouse click to toggle a directory, and left/right to collapse or expand. Press `q` or Esc to return to the shell. The focused `--view files` command gives the tree the full available width.

The tree starts collapsed after two directory levels. Use `--depth <n>` to set the initial expansion, `--depth 0` for all levels, or `--branch <relative-path>` to focus on a subtree. Known excluded entries are marked and collapsed by default. Pass `--hide-excluded` to omit them from the tree and its JSON file listing. Excluded files that have already been discarded are represented only when their paths are still known from the saved template baseline. Redirected output remains suitable for scripts.

### Batch operations

Pass several workspace names to create, inspect, open, close or remove them together. Creation flags apply to every workspace in the batch.

```sh
devspace create group:w1 group:w2 group:w3 --template rust
devspace ls group other-group
devspace inspect group:w1 group:w2
devspace open group:w1 group:w2 --path ~/work/w1 --path ~/work/w2
devspace close group:w1 group:w2
devspace rename group:w1 group:alpha group:w2 group:beta
devspace rm group:alpha group:beta group:w3
```

For batch opens, the existing target directories correspond to the workspace names in order. The same repeated `--path` option works with `create --open` and `create --incognito`. Running `close` without arguments still closes the current workspace. Batch inspection prints each workspace's details and returns an array in JSON mode. Scoped JSON listings include each matching workspace once. Names and conflicts are checked before registry changes, and each open or close is a recoverable session operation.

Templates also accept batches. Import uses alternating template names and source directories, and capture uses the current open workspace as the source for every name.

```sh
devspace template add rust ~/templates/rust node ~/templates/node
devspace template create starter starter-copy
devspace template rm rust@1 node@1
```

Switch directly from an open workspace root to a saved, closed workspace with `devspace switch <name>`. The current workspace is saved and closed (or discarded if incognito), and the destination opens in the same directory.

## Shell completion

Shell completion supports command names, flags, inspection views, workspaces and template revisions. Use Tab after the command or partial argument.

```sh
devspace open <TAB>
```

For Zsh, enable completion in your shell initialization with the shell registration protocol.

```sh
eval "$(DEVSPACE_COMPLETE=zsh devspace)"
```

If an `_devspace` function is already installed in your Zsh completion path, it continues to work with the current command definitions. The registration protocol also supports Bash, Fish, Elvish and PowerShell.

## Temporary projects

```sh
cd ~/workbench
devspace create scratch:parser --template rust --incognito
devspace close
```

Incognito creation opens the box immediately. Closing discards the working files and instance records. An incognito box is disposable workspace storage.

## Recovery

```sh
devspace recover
```

Devspace records an operation before opening or closing a workspace. If it is interrupted, `devspace recover` checks the saved operation record and resumes from the last durable step.

| Interrupted state | Recovery action |
|---|---|
| Opening | Restore the saved snapshot in an empty directory, or verify a complete materialization. |
| Saving | Preserve the working files and return the instance to open so a fresh close can save them. |
| Snapshot ready | Publish the validated snapshot and finish close, or preserve newer files and return to open. |
| Cleanup pending | Finish deletion of entries verified against the committed snapshot. |

If recovery encounters partial or changed working files that require manual attention, it preserves them and reports the problem. `devspace ls` and `devspace inspect` expose the pending state. Recovery operates on interrupted lifecycle operations across the store.

The current milestone supports normal filesystem workspaces. Docker Compose integration and the TUI are deferred.
