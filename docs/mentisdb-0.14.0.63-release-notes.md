# MentisDB 0.14.0.63 (Chain-limited tokens hold, and tokens that can only read)

**Date:** December 26, 2026

**Upgrade now if you give chain-limited bearer tokens to people or agents you do not fully
trust.** A release on top of [0.13.1.62](mentisdb-0.13.1.62-release-notes.md). There is no data
migration.

## Security

- **A token limited to some chains now stays in them.** The holder of such a token could reach
  chains outside its limit, up to changing or deleting them, because the token check and the
  operation could read the same request differently. Now a request the check cannot read is
  refused, and creating, merging, branching, appending, linking and skill changes check the
  token's chains again right before they change anything.
- **Who is affected:** daemons with `MENTISDB_BEARER_TOKEN_ACCESS=true` that have chain-limited
  tokens, in 0.13.1.62 and earlier. The caller needs a valid token. Daemons without bearer tokens,
  and global tokens, had no chain limit to get around.

**What to do.** Upgrade and restart the daemon. If you cannot upgrade yet, revoke chain-limited
tokens held by callers you do not fully trust (`mentisdb bearertoken list`, then
`mentisdb bearertoken revoke`). If you suspect misuse, check that your chains are all there and
look for thoughts you do not recognize.

## New

- **Tokens that can only read some of their chains**
  ([#28](https://github.com/CloudLLM-ai/mentisdb/issues/28), asked for by
  [@nicoledraw](https://github.com/nicoledraw)). Agents can follow a shared parent chain that only
  a coordinator writes to:

  ```bash
  mentisdb bearertoken create project-agent --read shared-rules --chain project-a
  ```

  The dashboard's Bearer Tokens screen offers the same choice for each chain: no access, read only,
  or read and write.
  - The token can read and search `shared-rules`, also as the parent of a branch it searches.
  - Every other operation on it is refused with an error that names the chain: `403` over REST, a
    tool error over MCP. That includes superseding, correcting or invalidating one of its thoughts
    from another chain. Other links to its thoughts are allowed.
  - A request that names no chain goes to the token's only writable chain.
  - It needs `MENTISDB_BEARER_TOKEN_ACCESS=true`, like all token limits.

## Fixes

- The tiled floor of the 3D memory view scrolls smoothly instead of in half-second steps.

## Upgrading

No data migration. Existing tokens keep working and are stored as before. Restart the daemon after
upgrading.

```bash
cargo install mentisdb --locked --force
```

Or download a release binary.

**Docker:** pulling an image does not change a running container; recreate it.

- Compose: change `image:` to `ghcr.io/cloudllm-ai/mentisdb:0.14.0.63` (a file pinned to an
  older tag stays on it), then `docker compose pull && docker compose up -d`.
- Otherwise: `docker pull ghcr.io/cloudllm-ai/mentisdb:0.14.0.63`, `docker stop` the container
  (a graceful stop, so the daemon drains), `docker rm` it, and `docker run` the new image with
  the same volume, environment and ports.

Check the running version afterwards: the dashboard shows `v0.14.0`, and
`GET /dashboard/api/version` reports `0.14.0`.

What can need a change on your side:

- **Clients:** while bearer tokens are on, a request body that is not a JSON object, or MCP tool
  arguments that are not one, gets `400` for every token. The CLI, `pymentisdb` and ordinary MCP
  clients already send objects.
- **Going back to an older release:** it gives a token with read-only chains no access to those
  chains, and may drop them from the token file when it saves it. Create the token again after
  upgrading.
- **Library (breaking):** the public enum `BearerTokenScope` has a new variant, `ChainAccess`, so
  an exhaustive `match` on it needs a new arm; that is why this is 0.14.0. `allows_chain` and
  `chain_keys` mean full access, and `chain_keys` returns an empty list for a token that can only
  read; use `allows_read` and `read_only_chain_keys` for the rest.
  `server_lens::scope_allows_chain` answers for reading only. A `mentisdb = "0.13"` dependency does
  not move to 0.14 by itself: change it to get the security fix.

## Benchmarks

No search, storage or vector code changed since
[0.13.0.61](mentisdb-0.13.0.61-release-notes.md), so that release's LoCoMo, LongMemEval and
latency results apply unchanged and were not re-run.

Full changelog: [`changelog.txt`](https://github.com/CloudLLM-ai/mentisdb/blob/0.14.0.63/changelog.txt)
