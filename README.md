# Devspace

A local, Linux-first development workspace manager. The first milestone provides the Rust workspace engine and CLI.

## Build

```sh
cargo build --release
cargo install --path .
```

Run `devspace --help` to see the available commands. The executable is also available at `target/release/devspace` after building.

Devspace stores its state in `$XDG_DATA_HOME/devspace` or `~/.local/share/devspace`. Set `DEVSPACE_DATA_DIR` or pass `--data-dir <directory>` to use a separate store.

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
devspace create experiments:parser --template rust@1
devspace template rm rust@1
```

Importing a template name again creates a new immutable revision. Existing instances retain their original revision. A revision referenced by an instance cannot be removed. The default template is `empty`.

For Node templates, Devspace records pnpm as the default package manager, respects an existing `packageManager` declaration or lockfile, and accepts an explicit override.

```sh
devspace template add node ~/templates/node-project --exclude node_modules
devspace template add node-npm ~/templates/node-project --package-manager npm
```

The package manager preference appears in template listings and instance inspection. Devspace preserves the imported project files and package-manager configuration. The repository declares pnpm as a dependency for template tooling, and dependency installation in a workspace is an ordinary developer operation.

Exclusions apply to both the baseline and future sessions. Excluded entries are discarded on close and omitted on reopen. A bare name such as `node_modules` matches at any depth, while a relative path such as `frontend/dist` matches that path and its descendants. Repeat `--exclude` to specify several paths.

## Instance management

```sh
devspace ls
devspace ls --tree
devspace ls --json
devspace inspect systems:storage:kv-store
devspace inspect systems:storage:kv-store --json
devspace rename systems:storage:kv-store systems:storage:kv
devspace rm systems:storage:kv --yes
```

Remove only closed instances. The `rm` command asks for confirmation by default.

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

An interrupted open or close leaves a persistent operation record. Recovery can restore a committed snapshot in an empty target, restart a close that was interrupted before publication, or complete verified cleanup. When files changed after snapshotting or opening was interrupted partway through, Devspace preserves those files and reports the pending recovery.

The current milestone supports normal filesystem workspaces. Docker Compose integration and the TUI are deferred.
