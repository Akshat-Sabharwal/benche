# Devbox development plan

## Architecture

Use one Cargo package with a reusable library and the `devbox` executable. The library owns the workspace lifecycle and persistent state. The CLI and TUI are two entry points into the same engine.

```mermaid
flowchart TD
    CLI --> Engine
    TUI --> Engine
    Engine --> Store[Registry and storage]
    Engine --> Tree[Filesystem and deltas]
    Engine --> Compose[Compose adapter]
    Store --> Data[Private data directory]
    Tree --> Workspace[Working directory]
```

| Component | Responsibility |
|---|---|
| Engine | Instance and template operations, lifecycle transitions, validation and recovery |
| Registry and storage | Versioned JSON, stable IDs, immutable template revisions, delta generations, session history and locking |
| Filesystem and deltas | Scan, hash, compare and materialize trees, preserve supported metadata and verify cleanup |
| Compose adapter | Optional infrastructure startup, inspection, teardown and resource ownership |
| CLI | Command parsing, confirmation, human-readable and JSON output |
| TUI | Namespace navigation, instance details, actions and responsive operation feedback |

Keep storage implementations concrete and use synchronous Rust filesystem operations. Introduce a worker for longer TUI operations when the interface is built.

## Development milestones

### 1. Working workspace engine

Establish the Cargo project, persistent registry and template import, including the empty template. Implement the complete `create`, `open`, `close` and reopen workflow for small project trees. Compare each close against the previous effective instance state, storing session changes and publishing a complete effective manifest. Reuse content-addressed blobs and the immutable template across generations.

Establish safe lifecycle transitions from the first implementation. Record session ownership and directory identity before materialization, stage and validate snapshots before durable publication, and verify files before cleanup. Use locking and atomic state updates, and retain recoverable operation state upon interruption.

**Milestone outcome:** A box can be edited, safely closed and reopened in a different empty directory with its changes intact.

### 2. Reliable storage and complete CLI

Extend the engine to cover deletion markers, file type changes, binary and hidden files, empty directories, symlinks, Unix permissions, self-contained Git repositories and explicit exclusions. Enforce path and mount safety, reject unsupported entries and complete recovery for interrupted opens, snapshot publication and cleanup. Keep previous generations available until publication succeeds.

Complete the CLI contract, including template revision management, namespace listing, rename, inspection, removal, incognito sessions and recovery. Use stable IDs and exact template references throughout.

**Milestone outcome:** The filesystem-only CLI meets its acceptance criteria, including concurrent access rejection, failed snapshot safety and recovery after simulated interruptions.

### Deferred. Docker Compose integration

Add an optional adapter around the Compose CLI. Derive project identity from the stable instance ID, persist the actual startup configuration privately, and integrate infrastructure lifecycle with open and close. Provide declared and live infrastructure inspection, preserve named volumes on normal close and support confirmed removal of owned volumes and incognito resources.

**Milestone outcome:** Compose-backed boxes can be opened, inspected and closed safely, and ordinary workspace operations work independently of Docker availability.

### 3. Terminal interface

Begin after the core CLI has been validated with the user. Build the Ratatui dashboard over the established library. Provide searchable namespace and flat views, overview, files, infrastructure and log tabs, template management and lifecycle actions with confirmations. Use on-demand refresh and background workers for expensive operations.

**Milestone outcome:** CLI and TUI expose consistent operations, validation, status and size measurements through the same engine.

### 4. Release validation

Run the full acceptance suite against isolated temporary data stores and working directories, including real Git repositories and optional Compose integration tests. Measure startup, materialization and close times, and persistent space savings across representative Go and Node/TypeScript projects. Resolve issues found through daily use before considering further optimization.

**Milestone outcome:** A single Linux-first executable whose supported workflows, recovery behavior and storage efficiency have been verified.

## Engineering and Git workflow

- Track the specification and plan from the initial repository commits. Commit the Cargo scaffold and ignore generated build artifacts when implementation begins.
- Build in end-to-end increments with integration tests alongside lifecycle changes. Cover failure injection as the persistence and recovery mechanisms mature.
- Keep commits small, coherent and independently verifiable. Use plain messages such as `Set up Rust project`, `Add template import`, `Save workspace deltas`, `Add recovery` and `Add terminal interface`.
- Run formatting, linting and relevant tests before committing implementation changes. Keep the main branch in a working state.
- Preserve user project Git repositories as ordinary workspace data.

The v1 scope and acceptance criteria remain those of [the project specification](devbox-rust-project-spec.md).
