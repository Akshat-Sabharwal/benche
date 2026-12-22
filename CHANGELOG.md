# Changelog

## v0.2.1 - 2026-12-22

- Restore workspace files with concurrent disk flushes and avoid rescanning the verified manifest after opening.
- Speed up filesystem mount checks, buffer JSON metadata I/O, and batch directory flushes during workspace closure.
- Read scaffold requirements directly from metadata in the CLI and dashboard.
- Flush recovered workspace contents before publishing interrupted opening sessions.
- Select incognito mode when configuring a scaffold.

Median release-build timings from three runs with a 2,000-file workspace on Linux x86-64.

| Operation | Before | After | Speedup |
|---|---:|---:|---:|
| Open | 3.62 s | 0.78 s | 4.6× |
| Switch | 7.44 s | 1.28 s | 5.8× |
| Close | 3.72 s | 0.57 s | 6.5× |

Dependency setup, workspace contents, and the storage format are preserved.

## v0.2.0 - 2026-12-21

- Added the interactive dashboard, project scaffolding, and workspace switching.
- Improved workspace and template organization.

## v0.1.0 - 2026-12-21

- Initial Linux x86-64 release for creating, saving, reopening and switching workspaces.
- Added language starters, reusable templates, namespace groups, batch operations and shell completion.
