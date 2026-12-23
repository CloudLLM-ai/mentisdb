# MentisDB 0.13.0.61 (See your memory in 3D, multi-hop recall, private skills)

**Date:** December 23, 2026

**Upgrade recommended**, above all if anyone but you can reach the daemon: this release closes
several security gaps. 0.12.3.60 was written up in November but never published, so its fixes
reach you here too; read [its notes](mentisdb-0.12.3.60-release-notes.md) if you ever saved
settings from the dashboard.

There is no data migration. Some requests that used to be accepted are now refused, and memory
scopes filter more strictly: see [Upgrading](#upgrading).

## New

- **3D memory view.** *3D view* on a chain's dashboard page draws the chain as blocks from
  oldest to newest, one lane in depth per thought type, with height by importance. The hash
  chain joins the blocks; arcs show refs and relations. Select a thought to light up everything
  it links back to and to read it. Filter, search, or space the blocks by time. *Above* (`V`)
  looks straight down with every lane on screen, and dragging moves around like a map. Up to
  50,000 thoughts load at once, longer chains by range. It needs WebGL 2; everything is embedded
  in the binary and nothing is fetched from elsewhere.
- **Multi-hop recall.** Some questions no single memory answers: "what did the agent who fixed
  the WAL bug recommend for retries?" `mentisdb_probe` (REST `POST /v1/probe`, CLI
  `mentisdb search probe -p CLUE -p CLUE`, library `MentisDb::query_probes`) runs 1 to 8 short
  sub-questions as ranked searches and returns the hits several of them reached and the
  entities they share, which is what to ask about next.
- **Skills private to a chain.** The skill registry was readable by every chain on the server.
  A skill can now belong to one chain (`scope: chain`, `--scope chain`): only callers acting on
  that chain see it, and everyone else gets a 404. A token limited to chains can publish and
  manage its own chain's skills; it publishes private ones by default.
- **MCP errors say what was wrong.** A missing skill, an unregistered uploader or a malformed
  argument used to reach the agent as `Internal server error`. The message is now passed on.
  Real server faults stay hidden.
- `mentisdb setup grok` works.

## Security

- **A short dashboard PIN can no longer be guessed by patience.** The rate limit slowed
  guessing down but never stopped it. With a PIN under 12 characters, browsers that never
  signed in now have 100 wrong guesses in total, across restarts; after that only browsers that
  signed in before may try. Changing the PIN starts both over. New PINs need 6 characters, and
  wrong ones are logged.
- **Search text could crash a request.** A word such as "caféing" panicked ranked search.
- **A search clue costs the same however large the memories are.** Probe reads the first
  16 KiB of each hit for names.
- **Private chains and skills stay private.** With bearer tokens off, the private skills of a
  chain with private segments need the same read proof as its thoughts. A dashboard without a PIN listed, revoked and
  deleted skills private to a chain, and a chain just made private could still be listed with
  its counts and storage path after a crash. A quarantined chain no longer tells clients which
  server file failed to migrate.
- **Requests are bounded.** One address can hold 256 connections
  (`MENTISDB_MAX_CONNECTIONS_PER_PEER`, loopback exempt), search filter arrays take 100 entries,
  and graph search has a maximum depth (32) and number of visited thoughts (4,096).
- **Dependencies with published advisories updated:** serde_json, url, curve25519-dalek, cookie
  and rustix. `cargo audit` now runs in CI on every push and daily.
- **From 0.12.3.60:** settings saved from the dashboard can no longer leave a `.env` file the
  daemon half-loads, which could restart it without its PIN or with bearer tokens off; the
  daemon refuses to start instead of running with settings missing; security settings need a
  PIN; a revoked token loses its MCP event stream within 15 seconds.

## Fixes

- **A memory scope narrows a search.** `scope=user` together with `tags_any=[ops]` also returned
  session thoughts tagged `ops`. The scope is now required on top of every other filter, and
  of a newer version found on another chain.
- **`source_episode` and `entity_type` filters work next to other filters** (from 0.12.3.60).
- **Opening a chain while its vector index is being compacted** no longer reports the index as
  corrupt.
- Synonym lookup stems "hoped" to "hope" and "seeking" to "seek".
- The dashboard answers `404` or `400` for client mistakes instead of `500`, and a mistyped
  agent id no longer creates an agent.

## Upgrading

```bash
cargo install mentisdb --locked --force
```

Or download a release binary, or `docker pull ghcr.io/cloudllm-ai/mentisdb:0.13.0.61`. Restart
the daemon afterwards.

- **Dashboard PIN:** yours keeps working, even a short one. Sign in once from every browser you
  use so it is remembered. If a new browser is ever locked out, set a PIN of 12 or more
  characters, or delete `dashboard-pin-guard.json` from the data directory, and restart.
- **If the daemon exits with code 2,** its `.env` has a line it cannot read, and settings after
  that line were already being dropped. Fix the line it names.
- **Reverse proxy on another machine:** all its clients count as one address. Raise
  `MENTISDB_MAX_CONNECTIONS_PER_PEER` if you expect more than 256 connections.
- **API clients:** an unknown scope name, a filter array over 100 entries, or a graph depth or
  visit budget over the limits is now an error (`422` for arrays, `400` for the others).
- **Skill uploads:** an id may contain `/` only as `<chain>/<name>` of the chain you upload to.
  Others used to be turned into `-` and are now refused (`400`).
- **Library:** `with_scope` no longer adds the scope to `filter.tags_any`.
  `MentisDbServiceConfig::connection_cap` and `SkillSummary::chain_scope` are new public fields,
  so code that builds those structs field by field has to set them.

### Known limits

- There is no limit on connections from all addresses together, and no idle timeout.
- **Set a dashboard PIN if anyone else can reach the dashboard.** Without one, anyone who can
  reach it can change global skills, and can set the first PIN, which gives them the security
  settings and locks you out until you edit `.env`.
- Strangers can use up the 100 guesses of a short PIN on purpose. New browsers then stay out
  until you act; a PIN of 12 or more characters has no such budget.
- Two daemons on the same host name share the device cookie, so signing in to one makes the
  browser unknown to the other.
- Skills stay when their chain is deleted. If the chain was private, delete its skills first:
  someone who creates a chain with the same name could read and change them. Once the chain is
  gone, only a global token or a dashboard with a PIN can still delete them.
- When a newer version on another chain is outside the asked scope, the old version is returned
  without a note that it was replaced.
- A chain-limited token can upload any number of private skills.
- The 3D view was tested in Chrome only.

## Benchmarks

Existing searches are unchanged. On the same ingested chains, 0.12.2.59 and this release return
the same top-5 with bit-identical scores for all 500 LongMemEval questions, and identical LoCoMo
results. Median append latency is the same (0.15 ms without embeddings). Multi-hop recall with
`mentisdb_probe` is not measured. Details:
[`results/benchmarks/2026-12-23-0.13.0.61`](https://github.com/CloudLLM-ai/mentisdb/tree/master/results/benchmarks/2026-12-23-0.13.0.61).

| Benchmark | Metric | 0.12.2.59 | 0.13.0.61 |
|---|---|---|---|
| LoCoMo-10P | default R@10 | 76.7 | 76.7 |
| LoCoMo-10P | rerank R@10 | 76.9 | 76.9 |
| LoCoMo-10P | default R@5 | 67.9 | 67.9 |
| LongMemEval | default R@5 | 69.6 | 69.6 |
| LongMemEval | rerank R@5 | 70.4 | 70.4 |

Full changelog: [`changelog.txt`](https://github.com/CloudLLM-ai/mentisdb/blob/0.13.0.61/changelog.txt)
