# Local Index with Single Startup Refresh

To achieve minimum search and cold-start latency, Glare persists a two-layer Local Index on disk—a Boot Snapshot of all fast sources (apps, settings/Control Panel, recent files, browser bookmarks/history, installed programs, terminal profiles) plus a bounded file-name index of main user folders and configured extra folders—loaded immediately at startup and refreshed once per launch on EcoQoS rather than continuously watched or crawled. This supersedes Decision #13 ("no own index") because relying solely on on-demand shell enumeration and debounced Windows Search / Everything IPC adds noticeable latency on cold launch and file typing; Windows Search still handles inside-file content search and Everything still augments whole-PC file queries when running.

## Considered Options

- **No own index (Decision #13, dropped)**: Zero extra RAM or disk storage, but cold boot waited on COM/registry scans and every file lookup waited on the 110 ms debounce plus external IPC/WinRT latency.
- **Continuous filesystem watcher + periodic crawler**: Keeps new files updated automatically mid-session, but violates Glare's zero-idle-CPU preference and adds watcher complexity when Everything and Windows Search already cover newly created files.
- **Whole-drive crawler**: Duplicates Everything's role, uses significantly more RAM/disk I/O, and conflicts with ADR 0003 on low-RAM machines.

## Consequences

- File-name indexing is bounded in memory and automatically disabled on Lite / ≤ 4 GB RAM machines to preserve ADR 0003's flat-memory and low-end hardware guarantees.
- Files created after Glare starts won't enter the Local File Index until the next launch or a manual rebuild in Settings, though Everything (if running) and Windows Search still find them in the slow pass.
