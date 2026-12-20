# Benche — Rust Project Specification

## Product

Benche is a lightweight, local-first development workspace manager. It lets developers materialize a project into an empty working directory, develop normally, then close the project to reclaim the directory while preserving their work.

The primary use case is maintaining dozens of small learning projects and experiments without cluttering the filesystem with dormant project directories or repeatedly storing identical boilerplate.

A workspace is called a **box** or **instance**. A **template** is its reusable, immutable starting point. An instance persists its differences from that template rather than another complete project directory.

Benche is a developer convenience tool, not a container runtime, virtual machine, Git replacement, IDE, or security sandbox.

### Deliverables

- One Rust executable, `benche`, containing the workspace engine, CLI and graphical terminal interface.
- Local delta-based storage and a small persistent registry.
- Built-in backend project starters with interactive configuration and managed toolchain setup.
- Linux-first support; no daemon, database server, mandatory elevated privileges, or custom filesystem.

The product should remain comparable to ordinary developer CLI tools in operational simplicity. Do not promise a particular binary size or latency before measuring it.

## Experience

A developer can use the same empty directory repeatedly:

```sh
mkdir ~/workbench
cd ~/workbench

benche create backend:architecture:di --template express-ts
benche open backend:architecture:di

# Edit files, run tests, install packages, commit to Git.

benche close
# ~/workbench is empty again.

benche open systems:storage:kv-store
```

A box can be opened from a different empty directory later. The files seen by the editor and compiler are real, ordinary files, not a custom mount or virtual editor view. Users can initialize repositories, use branches, commit, and run normal Git commands without Benche modifying their Git history.

To create a temporary experiment:

```sh
benche create scratch:parser --template go --incognito
# Creates and opens the temporary instance.
benche close
# Discards its files and removes the instance.
```

Switch directly between workspaces with benche switch <name>. Create a configured backend project with benche scaffold <name> or benche create <name> --template builtin:js.

## Semantic organization

Names use colon-separated segments, inspired by Redis key names:

```text
systems:networking:router
systems:networking:dns
systems:storage:kv-store
backend:architecture:di
backend:persistence:transactions
```

The CLI and TUI can present the same flat registry as a tree, with expandable namespace groups, or as a flat searchable list. A namespace has no physical storage directory of its own. Workspaces are leaves in this hierarchy. Reject a name that is an ancestor or descendant of an existing workspace. Namespace containers are derived from registry names and have no stored instance identity.

Every instance receives a stable random ID independent of its display name. Names must be unique, composed of non-empty segments (letters, digits, underscores and hyphens). Reject ambiguous separators, path traversal and invalid names. Renaming an instance changes its registry entry, not its stored files or template reference.

## Architecture

```mermaid
flowchart TD
    CLI[CLI] --> E[Benche engine]
    TUI[TUI] --> E
    E --> R[JSON registry]
    E --> S[Template and delta storage]
    E --> W[Working directory]
```

Keep the engine callable directly from Rust, independently of terminal rendering or command parsing. The CLI and TUI invoke the same operations and use the same validations. Neither implements workspace lifecycle rules separately.

Start with one Cargo package containing a library and binary. Organize code by responsibility when necessary, without prematurely creating multiple crates, generic storage interfaces, plugin systems, or a service architecture.

Use ordinary synchronous filesystem operations; the TUI may execute longer operations on a worker so rendering remains responsive.

## Persistent storage

Use a configurable data directory, defaulting on Linux to `$XDG_DATA_HOME/benche` or `~/.local/share/benche`. Persist the global storage location in the user's Benche configuration directory. The CLI can relocate the complete store to an empty destination, verify it before publishing the new location, and safely clean up the previous store. Temporary per-command and environment overrides take precedence over the global setting.

```text
benche/
  registry.json
  templates/
    <template-id>/
      metadata.json
      tree/
      manifest.json
  instances/
    <random-id>/
      metadata.json
      delta/
        blobs/
        <generation>/
          manifest.json
      sessions.jsonl
  recovery/
  lock
```

This is an illustrative layout, not a public API. All IDs, manifests and JSON formats must carry a format version as appropriate. The registry maps semantic names to stable IDs and tracks active sessions. Keep private state accessible only to its owning user. Use the registry for authoritative active-session ownership; per-instance metadata contains its template reference, current delta generation and lifecycle information.

A template is a complete baseline tree, imported once from an existing directory. It may include initialized boilerplate, dependency files, dependencies themselves, or project configuration. An empty template is available for projects starting from scratch.

For Node templates, record pnpm as the default package manager, respecting explicit configuration and existing package manager declarations or lockfiles. The Benche package declares pnpm as a template tooling dependency.

Reusable templates may include a root `config.benche.yaml` configuration with a format version, description, package manager, exclusions and inclusions. Capture the resolved configuration outside the template tree and omit the root YAML file from instances made using these templates. Recognize legacy `benche.yaml` configurations when the canonical filename is absent. An empty inclusion list preserves all supported paths subject to exclusions. A populated inclusion list saves only matching files and directory subtrees along with their ancestors, with exclusions applied afterward. Pin the file policy to the imported revision; explicit import package-manager options override the YAML preference.

Creating a template from an open workspace captures its current saved files as a reusable immutable template revision without closing the session. Use the root template configuration when present; otherwise inherit the current instance's file policy and template package-manager preference. Repeating the command under the same template name creates a new revision.

Templates become immutable after import. Importing an updated tree under the same template name creates a new revision with a different identity. New instances use the latest revision unless an explicit revision is named; existing boxes retain their original revision. Prevent deletion of a template revision while an instance references it. Do not silently rebase an instance.

Creating and opening a normal instance in a non-empty directory without an explicit template captures an immutable, instance-owned baseline from the existing files. Register the original directory as open after the baseline is durable. The source files remain in place during adoption, and the instance-owned baseline is reclaimed when the instance is removed. Explicit exclusions apply to adopted baselines and future snapshots.

### Delta snapshots

The storage mechanism is inspired by Git's content addressing and WAL replay but is not a Git repository or continuously captured write-ahead log.

On close, scan the current working tree and compare it with the last committed effective instance manifest (the template for a newly created instance). Record the session changes relative to that previous state:

| Operation | What to persist |
|---|---|
| Unchanged file | Nothing |
| Added regular file | Path, content hash, file content and metadata |
| Modified regular file | Path, new content hash, full new content and metadata |
| Deleted entry | Relative path and deletion marker |
| Added/changed directory | Path and relevant permissions, including empty directories |
| Added/changed symlink | Path and link target, without following the link |
| Metadata-only change | Path and supported changed metadata |

A file unchanged from the previous instance state requires no new blob. A deletion marker records a path removed since the previous session. Renames can initially be represented as deletion plus addition.

Store added and changed regular-file content as opaque blobs identified by a content hash, optionally compressed. Multiple entries in one instance may reference the same blob. No line-oriented patches, binary-diff algorithm, global deduplication, or Git object database is required in v1.

For example:

```text
Template: package.json, tsconfig.json, src/main.ts
Delta:    replace package.json
          delete src/main.ts
          add src/container.ts
Result:   package.json, tsconfig.json, src/container.ts
```

Reopening materializes the latest effective manifest into the working directory, reading inherited content from the template and changed content from instance blobs. Restore directories, files, symlinks and supported permissions in dependency-safe order. The effective manifest accounts for deletions and type replacements.

Each successful close records changes against the previous instance state and publishes a complete effective manifest referencing existing template files and instance blobs. The effective manifest incorporates earlier changes, so reopening requires only the latest generation and its referenced content. Retain the previous committed generation until the new one is safely published. Reclaim unreferenced instance blobs and abandoned staging data during safe cleanup.

This removes duplicated *persistent* boilerplate across closed instances. Open instances still consume normal filesystem space. Copying large templates and hashing project trees costs time and I/O; measure this before considering reflinks, incremental scans or chunk-level deduplication.

### File fidelity and exclusions

Preserve source files, hidden files, binary data, empty directories, supported Unix permission bits, and symlink targets. Preserve ordinary self-contained user `.git/` directories as project data; Benche never stages or commits changes into the user's repository. Git's ignore rules are not Benche's storage rules.

Do not automatically discard dependencies, environment files, or ignored files. Provide an explicit per-instance/template exclusion policy for reconstructable content (e.g. `node_modules/`, `target/`, caches), with clear disclosure that excluded files will not be saved and will be absent on reopen, even if present in the baseline. Changes to exclusions must be explicit; do not silently reinterpret previously saved data.

For v1, reject unsupported special files, nested mount points, non-UTF-8 relative paths, and Git worktrees with metadata outside the box rather than pretending they can be preserved. Never follow symlinks during scanning, application, or deletion. Exact timestamp, ownership, ACL, extended-attribute and hard-link identity preservation are not initial guarantees.

## Workspace lifecycle and safety

An instance has two normal states: **closed** (a durable baseline plus delta), and **open** (an editable materialization at an assigned directory). Incomplete operations are tracked as recoverable transitional states.

### Open

1. Resolve the instance and exact template revision.
2. Verify the target is genuinely empty, including hidden files, and not already assigned to an instance. Reject unsafe targets and anything inside Benche's data store.
3. Acquire an operation lock and durably register the opening session, canonical target path and directory identity.
4. Materialize and verify the template plus saved delta. Record progress so a partial open is recoverable.
5. Mark open. For scaffolded projects, initialize the selected development environment. A setup failure leaves the workspace open for retry.

Only one location per instance and one instance per location are allowed initially. Different boxes can be open in different empty directories.

### Close

1. Resolve the instance from its registered working directory; reject unknown or replaced directories. The explicit close command authorizes saving and clearing the workspace. Support closing from an editor's integrated terminal while the editor and terminal remain open. Capture the saved files on disk and report concurrent changes detected during snapshotting or cleanup.
2. Scan and calculate the new delta, writing blobs and metadata to staging. Check paths and supported file types.
3. Validate the snapshot, flush durable data and atomically publish the new generation. Record the session result and pending cleanup before removing any working files.
4. Verify working entries have not changed since snapshotting; remove only verified session contents without following symlinks or crossing mount points. Leave the original directory itself intact.
5. Mark closed only after cleanup completes. If cleanup fails or a new/changed file is detected, keep a recoverable state and retain the files rather than deleting unsaved work.

For incognito boxes, skip durable snapshot publication only after verifying the intended session and confirming explicit disposal where appropriate. Clean the working directory and remove instance metadata and history.

File-management commands cannot provide an atomic freeze of applications writing concurrently. Concurrent mutation during close is unsupported; detect it where possible and never report a clean close when recovery is needed. No force-delete fallback for failed persistence.

### Recovery

Use a single process-level advisory file lock to serialize state-changing operations, atomic JSON replacement, and explicit open/close recovery records. No background daemon is necessary. If a process crashes, inspect pending operations at the next invocation and let `recover` finish a verified cleanup, restore a committed snapshot to an empty directory, or preserve partially materialized files for manual recovery. Never blindly erase a directory because its registry entry is stale.

Incognito means disposable, not anonymous or securely erased: application caches, external resources, system logs and filesystem remnants are outside its guarantees.

A closed snapshot is local workspace storage, not an independent backup. There is no remote backup or sync in v1.

## Built-in project scaffolding

Built-in starters cover Go, Rust, C++, C, JavaScript/TypeScript, Java and Python. The inline form selects language-specific frameworks, runtimes, package managers and build tools. A private immutable baseline records the scaffold choices, and environment setup runs in the final working directory. Generated dependencies, caches and build outputs are excluded from snapshots. Python virtual environments are created locally on every open. Missing toolchains can be installed using host package management or official installers.

## CLI contract

```text
benche create <name>... [--template <template>] [--path <dir>] [--closed] [--incognito] [--exclude <path>]...
benche open <name> [--path <empty-dir>]
benche close [<name>...]
benche switch <name>
benche scaffold <name> [--language <language>] [--path <dir>] [--closed] [--defaults] [--install-tools]
benche setup [--install-tools]
benche ls [<spacename>] [--tree] [--json]
benche inspect <name> [--view <overview|files|config|history|summary>] [--depth <n>] [--branch <relative-path>] [--hide-excluded] [--json]
benche rename <name> <new-name>
benche rm <name>
benche recover
benche config storage [<directory>]
benche template add <name> <src-dir> [--exclude <path>]... [--package-manager <name>]
benche template create <name>
benche template ls
benche template rm <name-or-revision>
benche tui
```

Semantics:

- `create` opens a single workspace in CWD or its specified `--path`, adopting existing files as the baseline when no template is selected. Multiple names without paths create closed workspaces, and `--closed` explicitly saves a workspace for later. `--incognito` opens disposable workspaces in empty directories. Built-in templates use default starter settings directly. `scaffold` opens the interactive form for selecting starter options, then opens the workspace in CWD or its specified path.
- `open` defaults to CWD. `close` must be invoked from the registered workspace root (the directory itself remains intact); from a descendant, instruct the user to return to the root first.
- Removing an open instance is refused. The CLI `rm` command immediately removes a closed instance.
- `inspect` exposes an overview, the effective file tree and changes, configuration and recent session history. A compact inline terminal grid provides keyboard and mouse expansion of the file tree. Focused views expose detail without crowding the default CLI output. The file tree supports initial depth and branch selection and can hide known excluded entries. Redirected and JSON output remain non-interactive.
- `ls` prints the immediate namespace level in aligned columns and identifies containers with bold names ending in `/`. Namespace containers are inferred from colon-separated names; only leaves represent workspaces. An optional space name selects the namespace to list, `--tree` renders the complete hierarchy, and `--json` exposes the flat workspace records under that scope.
- Errors go to stderr and return nonzero exit codes. Machine-readable output must be usable without terminal formatting on applicable commands.
- Human-readable listings use minimal aligned columns. Inspection uses structured sections, and lifecycle actions display progress and concise success messages. Shell completion is registered through the shell integration and supports commands, options and names from the local registry.

Creating an instance from an existing project adopts the working directory. Export can follow the core MVP as a non-destructive materialization to a separate empty directory. Template import is included in the MVP.

## Graphical TUI

Design a compact keyboard-first terminal dashboard, not an IDE. Default to the directory from which the TUI was launched as the target, with an explicit path selector when needed.

### Main view

- Left pane: expandable semantic namespace tree, switchable to a flat list, searchable by name or template.
- Right pane: selected instance's details with tabs.
- Status line: active directory, operation progress and errors.
- Actions: create, open, switch, close, rename, delete, refresh and template management. Destructive actions require clear confirmation; all actions use the engine.

### Detail tabs

| Tab | Information |
|---|---|
| Overview | Full semantic name, instance ID, open/closed status, active path, base template revision, timestamps, logical size and stored delta size |
| Files | Effective file tree (baseline plus delta), inherited/added/modified/deleted markers; live scan available when open; filter to changed files |
| Configuration | File policy, package manager and scaffold choices |
| Log | Session timestamps, create/open/close/rename/recovery events, counts of added/modified/deleted files, optionally affected paths and errors |

The modification log records changes at session boundaries. It is informational, with the last session changes for closed instances and effective file information for open instances.

Use keyboard navigation, search and shortcuts; provide a discoverable help view. Avoid hashing large trees continuously. Refresh details on demand and keep terminal rendering responsive during operations.

## Rust implementation

Use Rust stable, Cargo, and the standard library where sufficient. Suggested dependencies (choose compatible versions at implementation time):

| Responsibility | Suggested library |
|---|---|
| CLI argument parsing | clap |
| Terminal UI | ratatui + crossterm |
| Registry and manifests | serde + serde_json |
| Filesystem traversal | walkdir |
| Content hashing | blake3 |
| Optional blob compression | zstd |
| Random instance/template IDs | uuid |
| Data directory discovery | directories |
| Typed errors | thiserror |
| Temporary staging and tests | tempfile |
| Advisory locking | fs2 or platform-native file locks |
| Toolchain setup | std::process::Command |

Keep dependencies deliberately small. Use streaming file I/O, bounded memory, explicit error handling, and no per-file process spawning. Use ordinary Git repositories and language toolchains. No async runtime is required for v1.

## Implementation order

Build working end-to-end increments, not disconnected modules.

1. **Prove the workflow:** immutable template import, registry and stable IDs; create/open/close one box; materialize into an empty CWD; preserve and clear it safely. Initially test with tiny trees. Implement delta comparison and restoration before calling this usable.
2. **Make it dependable:** deletion markers, type changes, symlinks, permissions, binary files, user Git history, exclusions, atomic snapshots, recovery and locking. Add incognito, namespaces, listing, rename and inspection. Verify round trips and failure cases.
3. **Add the TUI:** reuse the proven engine, render tree and details, expose the same commands and progress. Measure startup, open/close time, and real space savings on Go and Node/TypeScript projects.
4. **Add project starters:** generate language-specific files, capture the scaffold configuration and recreate development environments on open.

Do not start with filesystem mounting, overlay engines, event watchers, additional abstractions, a distributed service or a feature-complete TUI.

## Acceptance criteria

- Ten closed instances from the same template require one baseline copy plus their respective deltas, excluding metadata and temporary staging overhead.
- Closing and reopening restores all supported, non-excluded files exactly, including hidden files, binaries, deleted baseline entries, and a normal user Git repository.
- An open box can be closed in one directory and restored in another empty directory.
- An unsuccessful snapshot cannot trigger workspace deletion.
- Non-empty targets, concurrent opening of the same instance, unsafe paths, and symlink traversal attempts are rejected.
- Simulated failures during open, snapshot publication and cleanup leave a detectable, recoverable state without losing the last committed delta.
- Renaming and tree grouping never move instance contents.
- Incognito close discards instance data without affecting normal instances.
- CLI and TUI produce consistent operations and status, including logical versus persisted delta sizes.
- Integration tests use isolated temporary roots, include failure injection.

## Deliberate v1 boundaries

No cloud sync, runtime/container isolation of the developer shell, custom mounts, collaborative editing, automatic template rebasing, continuous file journaling, global object-store garbage collection, full historical rollback, dependency installation automation, or arbitrary-code template hooks.

These may be evaluated later only if daily usage demonstrates a real need. The defining feature is small, reliable, reusable local workspaces.
