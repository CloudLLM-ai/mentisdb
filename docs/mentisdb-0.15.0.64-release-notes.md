# MentisDB 0.15.0.64 (Deletes that finish, backups you can restore, a new terminal view)

**Date:** January 1, 2027

A release on top of [0.14.0.63](mentisdb-0.14.0.63-release-notes.md). There is no data migration.
Programs that use the `mentisdb::tui` module as a library need changes, see *Upgrading*.

## Security

- **Deleting a chain never removes files outside its own data directory.** The registry records a
  full path, so a copied or restored directory could still name the original's file. If you have
  copied a data directory, upgrade before you delete or merge chains in the copy.
- **The terminal view shows of a private chain only its name and public thought count**, as the
  dashboard does without a PIN. The console log no longer names the agents, tags and concepts of a
  private chain. The file set with `MENTISDB_LOG_FILE` keeps the whole entry.

## Deleting and merging chains

- A delete or merge also removes the chain's vector log, search graph and signed checkpoint. A
  checkpoint left behind locked a private chain made again under the same name
  ([#35](https://github.com/MentisWare/mentisdb/issues/35), reported by
  [@faulknerpearce](https://github.com/faulknerpearce)). Files left by earlier deletes stay: to
  unlock such a chain, check it and delete its `.verified.json`.
- A deleted or merged chain cannot come back through a request that was under way.
- The dashboard opens chains under the same lock as REST and MCP, so one chain file never has two
  writers in the daemon.

## Backups

- A backup taken while the daemon writes can be restored.
- A backup that fails keeps the archive it was replacing, and a folder that cannot be read, or a data
  directory that does not exist, fails it.
- Files over 4 GiB can be backed up.
- Backup and restore find the daemon on any port, and the bearer token goes only to an address of
  this machine. `mentisdb backup --flush` now does what it says, and fails when the daemon cannot
  flush.
- Restoring into a directory in use leaves old migration copies as copies.

## New terminal view

Tabs for chains, agents, skills and logs that follow the running daemon, with search, sorting,
scrolling, the latest thoughts of a chain, and click to copy. `q` asks before it stops the daemon,
Esc no longer stops it, and Ctrl+C does. Press `?` for the keys.

## Also

- A thought without content is refused. It was saved, and could hide the thought it superseded.
- Saving without `agent_name` keeps the agent's name.
- Chains opened or branched from the dashboard deliver webhooks and skip duplicates as others do.
- `POST /v1/admin/flush` answers 500 and names the chains it could not flush. It answered 200.
- The dashboard fits every width from 520 to 1500 pixels, and its sign-in page shows the version.

## Upgrading

Make a backup, upgrade, and restart the daemon.

- **Scripts:** an empty thought now gets `400`, and a failed flush `500`.
- **Library users (breaking):** this is why it is 0.15.0. `tui::TuiState`, `tui::ChainInfo`, `tui::FocusedPane`, `TuiLogger::new`,
  `init_tui_logger` and `run_tui` changed. The changelog lists every field and method.

```bash
cargo install mentisdb --locked --force
```

Or download a release binary.

**New address:** the project is now at [MentisWare/mentisdb](https://github.com/MentisWare/mentisdb). Old GitHub
links redirect, but the old Docker address no longer answers: use `ghcr.io/mentisware/mentisdb`.

**Docker:** pulling an image does not change a running container; recreate it. With Compose, change
`image:` to `ghcr.io/mentisware/mentisdb:0.15.0.64`, then run
`docker compose pull && docker compose up -d`.

Check the running version afterwards: the dashboard's sign-in page shows `v0.15.0`.

## Benchmarks

On the same chains, 0.15.0 and 0.14.0 return identical results on LoCoMo (R@5 68.3%, R@10 76.3%) and
LongMemEval (R@5 69.8%).

Chains written by 0.15.0 can rank a little differently, because an agent saved without a name is now
called by its id, and search reads the name. On a fresh LoCoMo ingest R@5 went from 67.9% to 68.3% and
R@10 from 76.7% to 76.3%. Latency was not measured for this release.
[Details](https://github.com/MentisWare/mentisdb/tree/0.15.0.64/results/benchmarks/2026-12-31-0.15.0.64).

Full changelog: [`changelog.txt`](https://github.com/MentisWare/mentisdb/blob/0.15.0.64/changelog.txt)
