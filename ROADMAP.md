# MentisDB Roadmap

## Planned

- **Bind the read proof to the `Host`.** The proof signs method, path and query but not the host it
  was sent to, so a proof captured in flight is valid against another daemon that trusts the same key
  within its 60 second window (the nonce cache is per daemon). Binding `Host` changes the signed preimage,
  which is a wire-format change for every client (CLI, pymentisdb, other implementations), so it needs a
  versioned `v2` proof that clients opt into and servers accept alongside `v1`. Not in 0.12.0.
- **Do not blame the client for a slow server.** The minimum body rate
  (`MENTISDB_MIN_BODY_BYTES_PER_SEC`) is measured from when the server reads the body, so a server
  that polls a body late (under heavy load) can answer `408` to a client that sent its bytes in time.
  Count only the time the body waits on the client: stop the clock from a received frame to the next
  poll, and from a wake (recorded by a wrapping waker) to the poll it caused. A late IO driver stays
  unmeasured. Until then, lower the floor or set it to `0` on a busy server.
- **Total connection limit and idle timeout.** `MENTISDB_MAX_CONNECTIONS_PER_PEER` is per peer: many
  addresses together can still use up file descriptors, and an idle connection is never timed out.
- **Test coverage to 90%.** CI reports functions, branches, regions and lines in every job summary
  (about 76/67/75/77% on 2026-12-23) and gates on floors that only ratchet up. The biggest gaps
  (uncovered regions, README Coverage section): `src/dashboard.rs` (2,524, 9.5% covered),
  `src/bin/mentisdb.rs` (2,083, 14.7%), `src/lib.rs` (1,878, 78.8%), `src/tui.rs` (1,165, 2.2%),
  `src/server.rs` (1,070, 85.0%), `src/search/lemmas.rs` (291, 52.2%), and `src/cli/{mod,wizard,setup,args}.rs`
  (912 together). The first four hold about 59% of the uncovered regions: test the dashboard handlers,
  the daemon's `main` path as a process, and the terminal views against a test buffer.

## Shipped (0.8.2 -> 0.15.0.64)

### 0.15.0.64 - Deletes that finish, backups you can restore, a new terminal view
- **Deletes and merges** — every file of the chain goes, nothing outside its data directory does, and a deleted chain cannot come back (issue #35)
- **Backup and restore** — backups of a running daemon restore, failures are reported, files over 4 GiB fit
- **Terminal view** — tabs for chains, agents, skills and logs that follow the running daemon

### 0.14.0.63 - Chain-limited tokens hold, and tokens that can only read
- **Security** — a bearer token limited to some chains cannot leave them through the shape of a request; write paths check the token again
- **Read-only chains per token** — `bearertoken create NAME --read SHARED --chain OWN`, also on the dashboard (issue #28)

### 0.13.1.62 - Dashboard makeover, and a dashboard without a PIN stops changing skills
- **Dashboard makeover** — screens in the style of 32-bit role-playing games, matching mentisdb.com, with CRT and Motion switches; the 3D view follows
- **Dashboard without a PIN** — skills are read only, and the first PIN is accepted only from the daemon's own machine
- **Sign-in fix** — every `Cookie` header is read, so a right PIN stays signed in over HTTP/2

### 0.13.0.61 - 3D memory view, multi-hop recall, private skills
- **3D memory view** — `#graph/<chain>` in the dashboard, own shaders on an embedded three.js r185, up to 50,000 thoughts at once, view from above (b826bae, 5890eef, 7793057, fdeb951).
- **Multi-hop recall** — `mentisdb_probe`, `POST /v1/probe`, `mentisdb search probe`, `MentisDb::query_probes`.
- **Chain-private skills** — `scope: chain`, stored as `<chain>/<name>`, 404 for every other chain; chain-scoped tokens manage their own.
- **Security** — lifetime guess budget for short dashboard PINs (c7fbb54), non-ASCII search panic (01ae29b), private chains flagged in the registry at once (d76eca2), private skills hidden on a PIN-less dashboard, caps on filter arrays, graph budgets and connections per peer, advisories cleared and `cargo audit` in CI.
- **Scopes narrow** — `with_scope` is required on top of the other filters instead of joining `tags_any`.
- **MCP errors carry their reason** for request mistakes; server faults stay hidden.
- Includes 0.12.3.60, which was never tagged or published.

### 0.12.3.60 - Hotfix: settings that survive a restart, filters that filter (released as part of 0.13.0.61)
- **Security: dashboard settings no longer half-load** — values were written raw into `<MENTISDB_DIR>/.env` and load errors ignored, so a value with a space, `"` or ` #` dropped every later key (PIN, bearer switch) on restart; `$` changed a PIN; a PIN of spaces loaded as none. Values now round-trip exactly (escaped quoting, fuzzed), each save is read back before an atomic 0600 rename, a broken file is refused, `export` lines are matched (0122b46, 119a434, 7cf8367, 0d68708).
- **Fail-closed startup** — the daemon exits 2 naming file and line when a `.env` it loads would drop a `MENTISDB_` setting; another tool's bad `.env` in a parent only warns (8c886c9). Library `load_dotenv_files` keeps its signature; `try_load_dotenv_files` returns the error (69d9698).
- **Settings validated like startup parses them** — kind, ranges, ports, body limits, CIDRs, IP for bind host, choice settings; whole request validated first; empty value unsets (46b2c28, 4de14c7). PIN never shown in the TUI (978c66b, d3b376f).
- **Combined filters** — `source_episode`/`entity_type` were dropped next to any indexed filter; now in `matches_post_index_filters` for every route and traversal (7cbecb0); both trimmed (4427d46, a771e40).
- **Early oversized-thought reject** — O(1) lower bound before signature/hash work under the write lock (55f6dc6, b52c8b6).
- **Security settings need a PIN** — webhook CIDRs, allowed hosts, bearer switch, bind host, TLS cert/key, data dir, log file and update repo are refused (403, whole request) on a PIN-less dashboard regardless of private chains; flag in the settings catalog, shown locked in the UI; setting the PIN itself still allowed (6557dee, 50df4f5).
- **Revoked tokens lose the MCP event stream** — `GET /` re-checks its token every 15 s and closes on failure, via `cloudllm_mcp` 0.4.2 (446ae56, a74cfbc).
- Benchmarks: same chains, identical top-k and scores against 0.12.2.59.


### 0.12.2.59 - Steady MCP stream, safe appends, source episodes
- **MCP event stream keepalive** — the streamable-HTTP `GET /` stream wrote nothing until a tool call was broadcast, so clients with an idle-body timeout (Claude Code's HTTP MCP client) dropped and reconnected in a loop (cloudllm#57). Built on `cloudllm_mcp` 0.4.1, which sends `: keepalive` after 15 s idle; MentisDB test opens its own stream on a paused clock (78f80ff).
- **Oversized thoughts refused at append** — the 10 MiB record cap was enforced only at open, so one oversized append made the chain unreadable; the append now fails with `InvalidInput` (400) before writing (59c4198).
- **`source_episode` stored and filterable** — REST and MCP appends dropped it; now stored, returned and an exact-match filter on search, ranked, federated and context-bundle search (PR #27, cgcardona, 55a11c0); CLI `--source-episode` on append and the search commands, refused where the route cannot apply it (d8baf3a).
- **Settings screen parity** — one `DAEMON_SETTINGS` catalog drives the dashboard's Settings screen, accepted names and hot-reload vs restart; 18 missing variables added, HTTPS ports saveable, five startup-only settings relabelled; a test fails when the crate reads an unlisted `MENTISDB_*` variable (776d26d, 9222567).
- **YAML frontmatter in skill import** — block scalars and block lists for `triggers`, `tags`, `warnings`; header-like one-line values kept; multi-line descriptions round-trip (PR #26, Austin Faulkner-Pearce, 948c7e0).
- **Packaging and toolchain** — `promo/` and editor backups excluded from the crate (11cfa4e); clean on Rust 1.100 clippy (acd5358, 6cbf268).


### 0.12.1.58 - Lean search, live memories, agent key pairs
- **Security: agent key ids are never rebound** — the proof-based registration path (dashboard key route, library `add_agent_key`) could replace an existing key id or revive a revoked one; ids are now never reused or overwritten (6438e00), and the dashboard's agent-key add and delete routes need a PIN (d78eb7e). Operators whose dashboard was reachable by untrusted local processes or users should review registered keys.
- **Superseded versions no longer starve live results** — `query_ranked` ranked a fixed `2 * limit` window that included superseded thoughts, so one decision rewritten 30 times made a `limit = 5` search return 1 hit; now only live memories compete, superseded matches nominate their live successor, and the walk stops at `limit` distinct live memories (acd3a1f). Same walk for context-bundle seeds and duplicate-collapse refill.
- **Lean MCP output** — streamable-HTTP MCP (and stdio, which proxies to it) returns minified JSON with no `structuredContent` copy; ranked, federated and lexical search and context bundles compact by default (`compact: false` opts out, non-boolean refused with `-32602`); defaults elided with one `default_provenance` per response, provenance fails closed (`{"unknown": true}`), `chain_key` elided only for the searched chain, `successor_kind` kept, full-precision timestamps; `mentisdb_standing_context` sends `prompt` once (`include_entries: true` for `entries`). REST and the CLI unchanged; REST lexical search now honours `compact`. Builds on compact search (PR #25, Austin Faulkner-Pearce).
- **`token_diet` example** — 3,500-thought chain, 10 hits: ranked 23,657 -> 5,948 chars, lexical 18,743 -> 6,341, federated 23,511 -> 6,025, context bundles 9,993 -> 3,562, standing context 36,191 -> 13,050.
- **Paging fixes** — REST pages tile the ranking around contested thoughts (scores non-increasing in page order, df61e58); cross-chain redirection no longer shrinks a REST page (fetch doubles up to `max(16 * (offset + limit), 4096)` per chain, c775ae8).
- **Bounded collapse refill** — incremental walk, lazy partial sort, memoized lineage lookups, window capped at `max(16 * limit, 4096)`: 7.8 -> 1.2 ms at 20k, 32.5 -> 3.5 ms at 100k (067452f, f25b66c).
- **`mentisdb agent key generate`** — one operator command (PIN or `--offline`) creates an Ed25519 pair, saves the seed `0600` (`--out`, else `$MENTISDB_KEY_DIR`, default `~/.mentisdb/keys`; `--force` to overwrite) and registers the public key; never prints the seed; PIN, daemon and key id checked before writing; on a late registration failure the file is kept and the `agent key add --public-key-hex` recovery command printed (649d9af).
- **Dashboard "Generate key pair"** — WebCrypto Ed25519 in the browser, proof of possession signed there, only the public key registered; the seed is shown once (Download key file, Copy, "I have saved this key" gate); no server-side fallback (cde0f23).
- **Dashboard Add Key fixed** — registers through the operator route like `agent key add`; hex, `0x` hex or 32 comma-separated bytes (469babe).
- **Key file hardening** — `--force` refuses a symlink at `--out` (535c469); on Windows the key file inherits the folder's permissions and is not called owner-only (b95f8ce); the dashboard's download link lives 10 s (3f995d5) and the key dialog shows a `chmod 600` hint (d85c585). Dashboard key generation and Add Key need a PIN.
- **CI coverage table** — functions, branches, regions and lines in every job summary, floors at today's values that only ratchet up toward 90% (e6f87ff, 6c5b233).
- **`full_bench.sh`** no longer runs `pkill -f mentisdb`; refuses when a daemon is up and stops only its own (56e8f48).

### 0.12.0.57 - One copy of every vector, derived-state backlog, large signed requests
- **One copy of every vector** — sidecar, exact index, HNSW graph and implicit-edge scanner share one flat, 64-byte-aligned store (84313b5, e7a1c46); heap growth over the append phase 46.4 -> 11.9 MiB at 20k and 239.2 -> 56.3 MiB at 100k (scanner copy, 5b6ccc7), live heap at 100k x 384 475.2 -> 332.4 MiB (exact-index copy). BREAKING (library): `VectorSidecarEntry::vector` is a `VectorRow`, `VectorSidecar` needs `VectorSidecar::build`; files, digests and HNSW graphs byte-identical.
- **Bounded edge queue** — the scan queue holds positions, never blocks an append or drops an edge; sustains ~155 appends/s at 100k, ~720/s at 20k. Resolves both trade-offs documented in 0.11.0.56.
- **`derived_backlog`** per chain in `GET /v1/chains` and the MCP chain listing (embeddings in flight, parked, missing; implicit-edge backlog).
- **Large signed requests** — optional `X-Mentis-Content-Sha256` (the digest the read proof already signs) lets the daemon verify the proof before reading the body and hash it as it streams; without it, 1 MiB as before. The CLI and pymentisdb 0.10.1 send the header, so large `memory import` with a read key works; proof format unchanged.
- **Body admission** — token checked from the headers before any body is read; ordinary routes and all MCP bodies capped at 2 MiB, only `/v1/import-markdown`, `/v1/skills/upload` and `/v1/extract-memories` take up to `MENTISDB_MAX_BODY_BYTES` (64 MiB) from an authenticated caller; three budgets: import (`MENTISDB_MAX_INFLIGHT_BODY_BYTES`, 2x cap and 4 bodies per peer), small (64 MiB, 32 MiB per peer) and anonymous (16 MiB, 8 MiB per peer); idle timeout (`MENTISDB_BODY_IDLE_TIMEOUT_SECS`), a 60 s total deadline for small and anonymous bodies and a per-window rate floor for every body after a 60 s grace (`MENTISDB_MIN_BODY_BYTES_PER_SEC`, default 64 KiB/s, 0 = off) give `408`, over budget `503` + `Retry-After`, on every route; read proofs never follow redirects (CLI, pymentisdb). BREAKING (library): `MentisDbServiceConfig` is `#[non_exhaustive]`.
- **Faster exact search** — lane-parallel dot product over the flat store (NEON/SSE2 from portable Rust, same bits everywhere): exact top-10 p50 at 100k 65.6/64.2 -> 14.2 ms (4.3x), at 20k 11.5/12.3 -> 2.7 ms; scores within 1e-5 of the old cosine.
- **Verification** — recall identical to 0.11.0.56 on all five benchmark runs (LoCoMo JSON byte-identical).
- **`mentisdb --help`** says any agent works over MCP, REST or the CLI instead of listing supported agents.
- **Benchmark harness** — `--rebuild-timeout` / `--request-timeout`, `PHASE FAILED` with exit 2.

### 0.11.0.56 - Valid-version retrieval, public and private chains, background migrations
- **Security** — browser-driven access to REST/MCP with bearer tokens off (DNS rebinding, cross-site; one `Host` policy for dashboard, REST and MCP on `cloudllm_mcp` 0.4.0); chain-scoped tokens reaching other chains (alternative chain fields, blank federated keys, fail-open MCP tool list, branch ancestors); open agent-key registration, unverified thought signatures; dashboard PIN guessing via bearer path, security headers; `0600` token registry; bounded decode of forged length prefixes; capped traverse reservation. Upgrade recommended.
- **Valid-version retrieval** — superseded hits replaced by their live successor (`successor_of`), weakly linked corrections mark the old thought `contested` and rank above it, `version_status`/`successors`/`current_version` on every thought JSON, append `warnings` for corrections without a typed link, cross-chain and branch lineage, bundles/standing context/MEMORY.md export follow suit. Root cause: on a real chain 0 of 14 corrections and 0 of ~90 decisions carried a typed link.
- **Ranking** — relative vector fusion, result-time duplicate collapse (Jaccard 0.9), ranking knobs on REST/MCP/CLI, library/server default parity (thesaurus 0.3); `llm_rerank` and `ppr` deprecated. Full protocol: LoCoMo-10P R@10 73.5 -> 76.7, LongMemEval R@5 68.0 -> 69.8.
- **Public and private chains** — mode transitions as signed on-chain records opening segments; Ed25519 read proofs (`X-Mentis-Auth`); operator-only key/mode administration (dashboard PIN or CLI `--offline`); open-time signature verification with quarantine and operator-signed checkpoint; per-hit `provenance` with `trust: untrusted_data`; private data refused by merge/copy and governed-chain restores imported as a new chain.
- **Storage** — journaled, backed-up, resumable background migrations (`mentisdb migrate ...`, `GET /v1/migrations`, `mentisdb_migration_status`, 503 + `Retry-After`); embedding outside the write lock (lock hold ~9.5 ms -> ~0.5 ms); one daemon per data directory; schema-4 alias for March/April 2026 chains; HNSW content digest; torn-tail and group-commit fixes; empty signatures count as unsigned.
- **Compact search results** (Austin Faulkner-Pearce, #25) — ~24% smaller on real chains, 34% on a generated corpus; provenance and version fields kept; pymentisdb support.
- **Recall and tooling** — standing context at startup (`mentisdb_standing_context`), RECALL TRIGGERS in the skill; CLI parity with every MCP tool, REST route and dashboard action; dashboard PIN login fix; whitepaper rewritten; `rust-version = "1.90"`.

### 0.10.10.55 - Docker image, private webhook targets, Linux compat binaries
- **`MENTISDB_WEBHOOK_ALLOWED_CIDRS` (issue #22)** — operator-listed CIDRs/addresses that webhooks may target despite the SSRF guard (WireGuard, Tailscale, LAN consumers). Applied at registration, reload, delivery-time DNS resolution and literal-IP re-check; IPv4-mapped IPv6 matches v4 ranges; localhost names still rejected; entries broader than `/8` and malformed lists fail startup; loopback/metadata coverage is warned about.
- **Official Docker image** — multi-arch `ghcr.io/cloudllm-ai/mentisdb` (amd64/arm64) on every release tag, tagged `<release>`, `<crate version>`, `latest`; Debian trixie base, non-root, `/var/lib/mentisdb` volume, `HEALTHCHECK`, `mentisdb --headless` under `tini`; publishing refuses tags that do not match `Cargo.toml`. Contributed by @nycterent in #16, finished in #24.
- **Graceful SIGTERM** — headless mode drains servers and exits 0; TUI mode also stops cleanly on SIGTERM.
- **Linux compat binaries (issue #21)** — `mentisdb-linux-{x86_64,arm64}-compat` built on Ubuntu 22.04 without local embeddings or startup sound, glibc 2.34+ (Ubuntu 22.04, Debian 12, RHEL 9), with a CI glibc floor guard; full binaries keep local embeddings and need glibc 2.39 (prebuilt ONNX Runtime needs 2.38+).
- Benchmarks not re-run (owner exception): no retrieval or scoring changes since 0.10.9.54.

### 0.10.9.54 - Security, reliability and retrieval
- **Security: legacy MCP `/tools/execute` authorization bypass** — chain-scoped tokens could invoke tools on other chains, call global-only tools, and merge/delete other chains (0.10.8.53 and earlier, when bearer-token access is enabled). Authorization now inspects exactly the request fields that are executed. Upgrade recommended.
- **Security hardening** — shared REST/MCP operation authorization table (global-only ops for chain listing, webhooks, cross-chain agents, skill mutations, admin flush); merge/branch key normalization before authorization; webhook SSRF hardening (IPv4-translated, local NAT64, Teredo, DNS re-check at delivery, no redirects, circuit breaker); dashboard stored XSS, CSRF, DNS-rebinding `Host` allowlist (`MENTISDB_DASHBOARD_ALLOWED_HOSTS`), per-IP login limiter; backup restore bounds; `0600` secrets files.
- **Issue #23 memory blow-up** — one shared FastEmbed model per process, bounded inference chunks, single background sidecar rebuild worker, model cache under `<MENTISDB_DIR>`, `MENTISDB_EMBEDDINGS` opt-out. 13 chains / 2,704 thoughts: previously >6 GB (reporter OOM at 28.8 GiB), now ~1.7 GB peak.
- **Retrieval** — RRF rerank is a scaled consensus bonus (LoCoMo rerank R@10 5.9% -> 74.1%, LongMemEval rerank R@5 2.8% -> 68.6%); stemmed thesaurus damped to weight 0.3 / cap 3; federated RRF keyed by (chain, id); filtered HNSW recall. Default LoCoMo R@10 72.7 -> 73.5, LongMemEval R@5 66.8 -> 68.0; query throughput ~206/159 -> ~384/385 q/s.
- **Durability** — torn-tail repair limited to a strict partial final record (mid-file corruption fails open); atomic registries; overlay coverage metadata with crash catch-up; opt-in `MENTISDB_FSYNC`; lone durable appends skip the group-commit wait. Per-append cost 6.3-7.8 ms -> 1.4 ms.
- **Server behaviour** — unknown-chain reads return 404; accurate error statuses; 413 over 1 MiB; single-flight off-thread chain open; `<MENTISDB_DIR>/.env` loaded.
- **CI and deps** — Intel macOS binary returns without `local-embeddings`; ureq 3, sha2 0.11, ed25519-dalek 3, zip 9, crossterm 0.29 and more; fastembed kept on 5.x (fastembed 7 / ort rc.15 auto-registers CoreML on macOS, ~2.5x slower queries).
- Audit run as parallel agent workstreams coordinated through MentisDB. Full LoCoMo/LongMemEval re-run.

### 0.10.8.53 - Technical Debt: Sidecar WAL Self-Consistency, CLI Thought Types
- **Vector sidecar WAL brick (issue #20)** — compaction wrote the full-corpus snapshot digest but never rebased the live in-memory WAL head, so the first append past the 32-record threshold made the next chain open fail with `vector sidecar WAL digest chain mismatch`. Because the chain could not be opened, every write and most reads failed until `.wal` was deleted by hand. Compaction now rebases the WAL head, the managed append path rebases at schedule time, and a full snapshot clears any sibling `.wal` before the atomic rename. Unreadable sidecars rebuild from the canonical log instead of aborting the open.
- **CLI `mentisdb add` `thought_type` (issue #17)** — the required `thought_type` was omitted when `--type` was absent, so a plain `mentisdb add "text"` failed with HTTP 422 `missing field thought_type`; `--type note` produced an opaque 400. `add` now defaults to `fact-learned` as documented and validates `--type` locally, listing the valid types. Payload builders extracted and covered by tests.
- **One canonical `ThoughtType` parser** — removed three drifting copies in `server.rs`, `llm.rs`, and `lib.rs`; REST/MCP now accept the previously rejected `Goal` and `LLMExtracted` variants.
- **Fully addressed open issues #17 and #20**; #18 required no code change (standalone `--headless` was fixed in 0.10.1.46).

### 0.10.7.52 - Hotfix: Load 0.10.5 skill registries
- **Skill registry boot crash** — 0.10.6 inserted `SkillVersion.schema_version` in the middle of the bincode record. Existing `mentisdb-skills.bin` files failed to deserialize (`integer N, expected variant index 0 <= i < 2`) and `MentisDbService::new` panicked. 0.10.7 decodes the 0.10.5 V2 layout and rewrites the file on open/migrate.

### 0.10.6.51 - Permanent Skill Delete, Skills Summary, Retrieval Persist/Lock Wins
- **Permanent skill delete** — `SkillRegistry::delete_skill` removes a skill and every version so the same `skill_id` can be re-uploaded as Active. Revoke still keeps an audit row. REST `POST /v1/skills/delete`, MCP `mentisdb_delete_skill`, dashboard `DELETE /dashboard/api/skills/{id}`.
- **Dashboard Skills UX** — summary bar (total / active / revoked / deprecated); Revoke on active/deprecated; Delete / Delete Permanently on revoked list rows and skill detail (type-to-confirm).
- **Vector sidecar WAL** — append writes one integrity-chained `*.json.wal` record (`MDBVWAL1`) instead of rewriting the full JSON snapshot; load replays the WAL; compact every 32 records. Older JSON-only binaries see a stale sidecar and rebuild.
- **Server append lock split** — MCP/REST drop the chain write lock before sidecar WAL and overlay I/O so ranked search can proceed during derived persist. Crate `append_thought` still flushes before return.
- **Implicit-edge first build** — pairwise for N ≤ 128 (exact unit tests); temporary HNSW top-k above that.
- **Hot-path caches** — dashboard reopens a cached chain only when on-disk thought count is ahead; `query_ranked` uses `search_filtered` on the live Exact/HNSW backend; exact cosine uses `select_nth` top-k; adjacency index cached by thought count; stemmer/thesaurus/`ef_search`/webhook client/`bearer-tokens.json` mtime caches; skill persist-by-ref + stored `schema_version`.
- **Docs** — README lifecycle table, rustdoc WAL contract, docs.mentisdb.com user/developer/agent skill-delete + sidecar WAL, cookbook 2.3/3.2, blog + release notes.

### 0.10.5.50 - Search Invalidation Filtering, Bearer Token Write Fix, Token Delete
- **Default search excludes invalidated thoughts** — thoughts targeted by later `Supersedes`, `Corrects`, or `Invalidates` relations are hidden from `query`, ranked search, context bundles, recent context, and related REST/MCP surfaces. Opt in with `include_invalidated=true` for audit; `as_of` still returns what was valid at that timestamp.
- **Bearer single-chain write fix** — chain-scoped tokens authorize and execute append/import when `chain_key` is omitted by binding the request to the token's only chain (read+write within scope).
- **Permanent bearer-token delete** — dashboard Delete for revoked tokens; CLI `revoke` vs `remove`/`delete`; `POST .../revoke` and `DELETE` permanent.
- **Rust engineer project skills** — house style, concurrency, and Criterion companions under `skills/`.
- **Docs** — invalidation/dedup guidance in README, CLI help, docs.mentisdb.com; Claude second-brain blog post verified against current CLI.
- **Prior items in this cycle** — dashboard chain explorer column alignment; startup migration without full chain loads; `--mode` transport docs.
- Phase 2 gates green (fmt, clippy -D warnings, full test suite). Criterion `search_ranked` smoke + release build; full LoCoMo/LongMemEval not re-run (exclusion filter, not score fusion change).

### 0.10.4.49 - Dashboard Login Fix, Session Lifetime Fix, HNSW Unconditional
- **Dashboard login fix** — the session cookie's `Secure` attribute is now conditional on `X-Forwarded-Proto`, fixing login behind TLS-terminating reverse proxies that talk plain HTTP to the daemon.
- **Session lifetime fix** — replaced `RATE_LIMIT_WINDOW_SECS * 60` (5 hours, due to a unit mismatch) with an explicit `SESSION_TIMEOUT_SECS` (8 hours), independent of the brute-force rate-limit window.
- **HNSW unconditional** — the `hnsw-backend` Cargo feature has been removed; HNSW is always compiled in. The `HnswBackendNotEnabled` error variant and its test have been deleted.
- **`local-embeddings` is now a default feature** — `cargo install` and the self-updater no longer need `--features local-embeddings`. The Makefile install target, `build_cargo_install_args`, and the non-interactive update messages have been simplified.

### 0.10.3.48 - HNSW Approximate Vector Search, Background Builds, and HNSW Runtime Tuning
- **HNSW approximate-nearest-neighbor vector backend** — unconditionally compiled since 0.10.4.49. The exact f32 cosine scan remains the fallback for small sidecars; once a managed sidecar exceeds `MENTISDB_HNSW_THRESHOLD` (default 50,000 vectors) MentisDB switches to a pure-Rust HNSW graph automatically. The public API and hybrid/ranked search semantics are unchanged.
- **HNSW graph persistence** — built graphs are serialized to disk and reloaded on startup when the vector count matches; stale graphs are deleted during a from-scratch rebuild. Writes are atomic (temp file + rename) so readers never see partial state.
- **Background HNSW construction** — `MENTISDB_HNSW_BACKGROUND_BUILD` (default true) starts an Exact placeholder immediately and builds the graph off-thread, then swaps it into the cached sidecar when ready. Dashboard `backend_kind` and `backend_building` expose the current state.
- **HNSW runtime knobs** — `MENTISDB_HNSW_THRESHOLD`, `MENTISDB_HNSW_EF_CONSTRUCTION`, `MENTISDB_HNSW_EF_SEARCH`, and `MENTISDB_HNSW_BACKGROUND_BUILD` are surfaced in Dashboard Settings and read on demand.
- **Scale benchmark** — `benches/hnsw_scale.rs` measures build time, recall@10, and per-query latency at 50k/100k/1M vectors (100k/1M opt-in via env var).
- **Removed experimental quantized HNSW** — raw f32 HNSW outperformed the quantized prototype on both recall and latency, so the quantized path was deleted.

### 0.10.1.46 - Built-in Bearer Token Auth, TLS Cert CLI, and Search-First Discipline
- **Built-in bearer-token authentication** — `MENTISDB_BEARER_TOKEN_ACCESS=true` protects Streamable HTTP MCP and legacy HTTP MCP routes with `Authorization: Bearer ...`; tokens stored as SHA-256 hashes only. Prerequisite for any non-loopback HTTPS MCP/REST deployment.
- **Scoped bearer-token registry and CLI** — operators issue global tokens (`mentisdb bearertoken create --global <alias>`) or chain-scoped tokens (`--chain <chain>...`); chain-scoped tokens restricted to their chain set; server-wide tools require global token.
- **Dashboard Bearer Tokens page** — dedicated nav page with feature toggle, alias input, Global/Chains radio controls, multi-chain selector, one-time token display with copy-to-clipboard, token table, and revoke action.
- **Settings page enhancements** — edits `MENTISDB_BEARER_TOKEN_ACCESS` and adds Restart Daemon button for environment changes requiring restart.
- **`mentisdb cert` CLI** — mints self-signed TLS certificates with custom SAN sets, writes `MENTISDB_TLS_CERT`/`MENTISDB_TLS_KEY` to `.env`, supports `--force`, `--reset`, `--out-dir`, `--env-file`, `--no-env-update`; prints SAN list and SHA-256 fingerprint for `openssl` cross-check.
- **Comprehensive `--help`** — `mentisdb --help` prints daemon + all subcommand help in one view; subcommand-specific help works as expected.
- **Search-first discipline in MENTISDB_SKILL.md** — prominent "🔎 SEARCH BEFORE YOU WRITE" section with routine (`recent_context` → `ranked_search` → tighten with filters) and three decisions per append; "Blind appends" anti-pattern documented.
- **Library TLS cert API** — `ensure_tls_cert_with_sans(cert, key, extra_sans, overwrite) -> TlsCertArtifacts` exposed for library consumers and CLI; `ensure_tls_cert` is now a one-line wrapper.
- **`--headless` top-level flag** — `mentisdb --headless` starts HTTP/MCP/REST servers without TUI; listed in `--help`.
- **TUI auto-headless fix** — daemon auto-promotes to headless HTTP mode when stdin/stdout not a TTY, eliminating 100% CPU spin on `docker run` without `-t`, `nohup`, `systemd` without `StandardInput=tty`, `cron`, and SSH disconnect.
- **Restore idempotency** — local registries preserved during cross-instance restores; verified same-chain suffixes appended; divergent same-name chains imported under renamed keys; `--overwrite` only for same-path chain file replacement when safe suffix merge not possible.
- **Token prefix cleanup** — generated token secrets use `mentisdb_` prefix instead of `mdb_live_`.
- **Refactored cert CLI** — collapsed duplicated `writeln!` blocks into named helpers; help text single source of truth consumed by both `mentisdb cert --help` and `mentisdb --help`.
- **Docs: TLS Certificates section** — new README section with six worked examples, options table, restart note, `openssl s_client` cross-check; docs.mentisdb.com user_docs.rs and agent_docs.rs updated.
- **Full release engineering pipeline followed** — Phases 1–5 with benchmarks skipped per operator request, Phase 4 code review, granular docs commits.

### 0.9.9 - Automatic Thesaurus + Validated Retrieval Quality
- **Thesaurus now applies automatically by default** to all ranked search (REST, MCP, dashboard, CLI, benchmarks) — no client changes required
- Static thesaurus (~900 headwords + 300+ lemmas) + irregular verb lemmatization now fires transparently on every text query via `apply_thesaurus_if_text` in the server
- Real benchmark validation with full embeddings: LoCoMo-10P R@10 reached the target **72.6%**; LongMemEval R@5 at 66.8% (thesaurus delivered clear gains on vocabulary-mismatch and multi-hop cases)
- WHITEPAPER, README, skill file, blog post, and docs.mentisdb.com all updated for the new default behavior
- Full release engineering pipeline followed (Phases 1–5): benchmarks via sub-agents, Phase 4 code review, granular docs commits

### 0.9.8.44 - Binary Rename, Dashboard Settings, and Dotenvy
- **Binary rename** — `mentisdbd` → `mentisdb`; all docs, tests, CI, install scripts, and TUI references updated
- **Dashboard chain sizes** — chains table shows human-readable on-disk size per chain; summary bar shows total size, thoughts, agents, and per-index totals
- **Dashboard Settings tab** — edit all 18 `MENTISDB_*` env vars with type-aware controls, reset-to-default per row, apply with `.env` persistence and hot-reload for `auto_flush`; restart-required flag for network/storage changes
- **Dotenvy support** — loads environment variables from `.env` in the working directory at startup; shell env takes precedence; silently ignored when absent
- **TUI improvements** — Storage Location column shows chain file size in brackets; running status includes daemon PID

### 0.9.7.43 - Dashboard Skill Editing and Stdio Reliability
- **Dashboard skill editing** - operators can edit skills from the Skills table or a skill detail page; saving creates a new immutable version through the existing upload path and preserves uploader identity/source format
- **Version-correct detail edits** - the skill detail page defaults to the latest version and edits the version currently being viewed; missing version UUIDs return 404 instead of 500
- **Rendered skill Markdown hardening** - dashboard link rendering escapes labels/hrefs, allowlists http/https/mailto, and renders unsafe links as plain text
- **Stdio reliability** - strict MCP clients no longer receive synthetic notification acknowledgements, and background daemon launch uses headless HTTP mode
- **Primer consistency** - the agent primer now uses `use mentisdb as your memory system` across TUI, mentisdb.com, and docs.mentisdb.com

### 0.9.6.42 — SSE, bind_host, Agent-Scoped Context
- **SSE on MCP servers** — `start_mcp_server` and `start_https_mcp_server` return `(ServerHandle, SseBroadcaster)`; GET endpoint serves `text/event-stream` with live MCP events; POST auto-broadcasts JSON-RPC results/errors as SSE events; cloudllm_mcp 0.3.0
- **bind_host parameter** — `standard_mcp_router` accepts `bind_host` (via `MENTISDB_BIND_HOST` env var, default `127.0.0.1`); binds to `0.0.0.0` for Docker containers and multi-homed machines
- **Agent-scoped recent context** — `mentisdb_recent_context` accepts optional `agent_id` parameter; when set, returns the last N thoughts from that agent, not the chain's last N overall

### 0.9.5.41 — MCP 2025-11-25 + Hermes Native Integration
- **MCP 2025-11-25 protocol support** — cloudllm_mcp upgraded to 0.2.1; initialize handshake negotiates "2025-11-25"; conditional Origin validation on streamable HTTP servers
- **Hermes native MentisDB MemoryProvider** — Nous Research's Hermes agent ships a direct memory plugin against the MentisDB MCP tools; first third-party agent integration without an MCP bridge
- **Dashboard fix** — "+Bootstrap New Chain" and "↺ Refresh" buttons restored after a one-shot guard bug dropped their click handlers during page transitions

### 0.9.4.40 — Search Speed-Up, Dashboard Perf, Read Sounds
- **Incremental LexicalIndex** — ranked search queries no longer rebuild the full BM25 index on every call; index is built once at chain open and updated incrementally on append. `query_ranked_lexical_content` drops from ~35 ms to ~237 µs (99.3% faster) on a 5K-thought chain.
- **Per-read-operation audio feedback** — when `MENTISDB_THOUGHT_SOUNDS=true`, every logged read command (search, list_chains, get_thought, etc.) plays a unique 60–150 ms sine-wave chime in the 2.5–4.5 kHz range. Write sounds remain square-wave at 250 Hz–1 kHz. You can tell read from write by ear.
- **Dashboard Agents page loads instantly** — two-phase loading: skeleton renders from the fast chain registry, then parallel per-chain agent fetches populate each section independently. Eliminates the serial O(chains × thoughts) blocking that made the page unusable with many chains.
- **Dashboard table alignment fix** — Recent Thoughts table on the agent detail page had misaligned columns (date under Content, Branch button under Date). Fixed.

### 0.9.3.39 — Ratatui TUI + Clipboard + Streamable HTTP Passthrough
- ratatui 0.30.0 TUI — live three-pane dashboard (server info, endpoints & TLS, tabbed tables for Chains/Agents/Skills, scrollable event log) with Tab/Shift+Tab pane cycling, vim-style contextual hint bar, and RAII terminal cleanup
- drag-to-select copies any text — drag the mouse across any content in any pane; on mouse release the selected rectangle is read directly from ratatui's render buffer and written to clipboard via arboard + OSC 52 (enables native Cmd+C in iTerm2, Terminal.app, kitty, WezTerm); real-time selection highlight via REVERSED cell style overlay
- 'c' key explicit copy — copies the focused item (chain key, agent ID, skill name, primer paste line, visible log lines) with a 2-second green toast confirmation
- seamless single-TUI lifecycle — one TUI for the entire daemon lifetime; no flash between startup progress overlay and running state
- startup crash overlay — startup failures shown as a red full-screen overlay with scrollable log, keeping TUI alive until the user quits
- agent primer panel — "Prime your agent" panel with single paste line for AI chat clients
- Streamable HTTP passthrough — stdio proxy forwards all JSON-RPC to `POST /` on the daemon's Streamable HTTP endpoint; full MCP protocol transparent to all MCP clients
- log panel newest-first display — most recent entries always visible at top; correct auto-scroll pinned to newest, not oldest
- chain key and skill name columns auto-sized to longest entry — no truncated names
- update dialog — centered modal when a newer GitHub release is available

### 0.9.2.38 — Smart Stdio Mode
- stdio smart daemon detection — `mentisdb --mode stdio` auto-detects a running daemon and proxies to it, or launches one in the background when none is found; falls back to local mode only if launch fails
- smart stdio mode — Claude Desktop / Cursor users no longer need to pre-start `mentisdb &` before launching the MCP client; the stdio subprocess handles daemon lifecycle transparently
- MCP-REST split brain fix — stdio proxy forwards `tools/list` and `tools/call` to the daemon's HTTP MCP endpoints so all clients share the same live in-memory chain cache
- `start_servers` shared service — single `MentisDbService` instance is shared across REST, HTTP-MCP, and stdio surfaces instead of each transport instantiating its own

### 0.9.1 — The Full-Feature Release
- Federated cross-chain search — `BranchesFrom` walks ancestor chains; ranked search transparently queries branch + ancestors
- Opt-in LLM extraction — GPT-4o (or any OpenAI-compatible endpoint) extracts structured `ThoughtInput` from raw text; review-before-append workflow
- pymentisdb Python client — full `MentisDbClient` on PyPI; LangChain `MentisDbMemory`; typed enums and relations
- Webhooks — HTTP POST callbacks on thought append with exponential backoff retries
- Wizard brew-first setup — interactive setup detects Homebrew `mcp-remote` and writes Claude Desktop config automatically

### 0.8.9 — Webhooks + Benchmark Stability
- Webhook delivery for thought append events (async HTTP callbacks with retry)
- Irregular verb lemma expansion in lexical search

### 0.8.8 — Episode Provenance + LLM Reranking
- `source_episode` field — full lineage from derived fact to source
- `DerivedFrom` relation kind
- Optional LLM reranking — pluggable cross-encoder reranker interface

### 0.8.7 — Custom Ontology
- `entity_type` field on thoughts (e.g. "bug_report", "architecture_decision")
- Per-chain entity type registry persisted in a sidecar
- Dashboard entity_type display and filter

### 0.8.6 — Search Quality + Branching
- Reciprocal Rank Fusion (RRF) — opt-in reranking merging lexical + vector + graph signals
- Memory branching — `BranchesFrom` relation; `POST /v1/chains/branch`
- Per-field BM25 DF cutoffs — document-frequency-based field weighting
- Irregular verb lemma expansion (~170 mappings, query-time only)

### 0.8.2 — Temporal, Dedup, Scopes, CLI
- Temporal facts — `valid_at`/`invalid_at` on thoughts; `as_of` query parameter
- Memory deduplication — Jaccard similarity threshold; auto-`Supersedes` relation
- Multi-level memory scopes — `MemoryScope` enum (`User`, `Session`, `Agent`)
- CLI tool — `mentisdb add`, `search`, `list`, `agents`, `chain` subcommands

---

## Benchmarks (0.9.1)

| Benchmark | Score |
|-----------|-------|
| **LoCoMo 10-persona R@10** | **74.0%** (1462/1977) |
| LoCoMo 10-persona R@20 | 80.8% |
| LoCoMo 10-persona R@50 | 88.5% |
| Single-hop | 78.0% |
| Multi-hop | 59.1% |
| Evaluation time | 94s (20.9 q/s) |

**Near-miss analysis:** 44.3% of misses don't appear in top-50 — lexical coverage gap, not ranking. Vector scores on misses near zero. Multi-hop is 19pp behind single-hop.

Reference scores (MemPalace BENCHMARKS.md):
- Hybrid v5, top-10, no rerank: 88.9% R@10
- Hybrid + Sonnet rerank, top-50: 100.0% R@5

---

## Competitive Position (April 2026)

| Feature | MentisDB | Hindsight | Cognee | LangMem | Mem0 | Graphiti |
|---------|----------|-----------|--------|---------|------|----------|
| Language | **Rust** | Python | Python | Python | Python | Python |
| Storage | **Embedded (sled)** | External (PG) | External | External | External | External |
| LLM Required | **No (opt-in)** | Yes | Yes | Yes | Yes | Yes |
| Local-First | **Yes** | No | No | No | Partial | No |
| Crypto Integrity | **Hash chain** | No | No | No | No | No |
| Hybrid Retrieval | **BM25+vec+graph** | 4-signal RRF | vec+graph | vec only | vec+kw | sem+kw+graph |
| Federated Search | **Yes** | No | No | No | No | No |
| Skills/Extensions | **Yes** | No | No | No | No | No |
| Webhooks | **Yes** | No | No | No | No | No |
| Benchmark | 74.0% (self) | SOTA (indep. verified) | N/A | N/A | N/A | N/A |

**MentisDB is the only local-first, zero-dependency, cryptographically-integrity-verified semantic memory with built-in hybrid retrieval — in Rust.**

---

## 1.0.0 — Production Stability

The next phase closes the remaining competitive gaps and ships what enterprise users need:

### Retrieval Quality (High Priority)
- **Multi-hop recall** — 17.5pp gap on LoCoMo-10P R@10 (62.9% multi-hop vs 80.4% single-hop, 0.11.0.56); entity coreference, deeper graph traversal, query expansion
- **Vector sidecar debugging** — near-zero vector scores on misses; FastEmbed loading issues
- **Auto-capture hooks** — agentmemory-style hooks for automatic memory capture (Hindsight retain pattern)

### Ecosystem Distribution
- **Native LangChain store** — `langchain-mentisdb` pip package with `BaseStore` implementation
- **LlamaIndex connector** — complete Python ecosystem coverage
- **Claude Code / Cursor plugins** — explicit integrations for major agent platforms

### Academic Benchmark Verification
- **Partner with an academic group** — Virginia Tech Sanghani Center or similar; independently verify LoCoMo and LongMemEval scores like Hindsight did

### Enterprise (Dual-Track Strategy)

**Track A: World-Class Library (Primary — Now)**
- **Crates.io excellence** — complete rustdoc, examples, cookbook, migration guides
- **Agent Memory Cookbook** — 10+ runnable patterns for RAG, multi-agent handoff, long-running tasks, episodic memory, semantic compression
- **Ecosystem connectors** — native LangChain store, LlamaIndex connector, Claude Code/Cursor plugins
- **Academic benchmark verification** — independent LoCoMo/LongMemEval validation (target: ≥85% R@10)
- **Zero-dep local-first** — no LLM required, embedded sled storage, hash-chain integrity

**Track B: Managed Cloud Service (Secondary — After Library Maturity)**
- **Multi-tenancy** — org/workspace/chains isolation, per-tenant API keys, RBAC
- **Managed embeddings** — pre-warmed FastEmbed/OpenAI-compatible model server, no cold starts
- **Managed HNSW and cloud optimizations** — hosted HNSW with persistence sharding, horizontal replication, and optional quantization for sub-100ms p95 at 10M+ vectors in the managed service
- **Usage metering & billing** — per-request, per-GB, per-seat tiers
- **SLA/observability** — health endpoints, latency percentiles, backup/restore API, audit logs
- **Import/Export UX** — one-click JSONL/CSV/Parquet, schema migration
- **Compliance** — SOC2, GDPR audit trails, VPC deployment option

**Pricing Target (When Track B Ships)**
| Tier | Monthly | Includes |
|------|---------|----------|
| Hobby | $0 | 10k vectors, 100 MB, 1k req/day, shared CPU |
| Starter | $49 | 1M vectors, 2 GB, 100k req/day, dedicated CPU, API keys |
| Pro | $199 | 10M vectors, 20 GB, 1M req/day, HNSW, custom embeddings, SSO |
| Enterprise | Custom | Unlimited, VPC, SLA, dedicated infra, audit logs, support |

**Go/No-Go Gate for Track B**: Library reaches ≥85% LoCoMo R@10, 3+ design partners committed, cookbook published, crates.io downloads >1k/mo.

### Carried over from 0.11.0.56 (still open after 0.13.0.61)
- **Faster open of governed chains** — persist the verified prefix so open-time verification is not O(n)
- **Checkpoint re-issue** after a hash-changing migration (today the signed checkpoint is dropped)
- **Thought schema 5** — hash `entity_type` and `source_episode` (schema 4 is a taken historical alias)
- **General request rate limiting** (only the dashboard PIN is rate limited)
- **Migration fixtures from real old releases**
- **Compact context bundles over REST** (MCP returns lean bundles since 0.12.1.58; REST accepts `compact` and ignores it)
- **Remove `llm_rerank` and `ppr`** at a breaking release (0.12.0 kept them)

### Opened by 0.12.1.58
- **Deep pages come back short** — the collapse refill window (`max(16 * limit, 4096)`) and the cross-chain fetch (`max(16 * (offset + limit), 4096)` per chain) are capped
- **`MentisDb::query_federated`** (library) still cuts each chain at its query's `limit` before redirection and de-duplication
- **onnxruntime segfault at exit** in the vector sidecar's rebuild thread, seen in tests

### Opened by 0.12.2.59
- **`source_episode` on the remaining routes** — `/v1/lexical-search`, thought traversal, summary candidates and the MEMORY.md export do not take the filter
- **Relation `valid_at` / `invalid_at`** on append are accepted but not applied

### Opened by 0.12.3.60
- **MCP event streams per token/IP** are not capped (cloudllm_mcp)
- **PIN bootstrap needs a restart** — a PIN saved from a PIN-less dashboard is not hot-reloaded, so security settings stay locked until restart
- **Blank `source_episode` / `entity_type` filter** matches nothing instead of meaning no filter; no length cap on `source_episode`
- **Tags and concepts** are not in the early size reject (dedup makes a raw-size bound unsafe)

### Opened by 0.13.1.62
- **REST and MCP skill changes on an open daemon** — with `MENTISDB_BEARER_TOKEN_ACCESS` off, a peer that can reach the port can upload, deprecate, revoke and delete global skills (tests/open_daemon_skills_tests.rs); only the dashboard asks for a PIN
- **First PIN behind a same-machine proxy** — a proxy that forwards to loopback with a loopback `Host` and no forwarding header looks local

### Opened by 0.13.0.61
- **PIN guard** — strangers can spend a short PIN's budget on purpose; two daemons on one host name share the device cookie; a success from a shared proxy address refunds other clients' recent failures
- **Skills of a deleted chain** — delete them with it; today they stay, and a new chain of the same name gets them
- **Out-of-scope successors** — annotate a hit whose replacement on another chain is outside the asked scope
- **Quota for chain-private skills** — a chain-limited token can upload any number
- **Chain registry left mislabelled by an older release** — a private chain stays listed as public until it is first opened
- **Lemmas** — "making" stems to "mak", "developed" to "develope", "looped" to "loope"
- **3D view** — tested in Chrome only; a deep link opened before signing in lands on the main dashboard

### Developer Experience
- **Browser extension** — read/write memories from any webpage
- **Self-improving agent primitives** — agents that update their own skill files
- **Agent Memory Cookbook** — deployed at docs.mentisdb.com/cookbook; 10+ patterns with runnable code

---

## What Is HNSW? (And Why MentisDB Needs It)

**HNSW = Hierarchical Navigable Small World graphs**

It is the dominant algorithm for *approximate nearest neighbor search* (ANNS) at scale. Pinecone, Qdrant, Weaviate, Milvus, Vespa, and OpenSearch all use HNSW or variants.

### The Problem
Exact cosine search over 10M vectors of dimension 1536 requires ~60 GB RAM and scans take seconds. Linear scan doesn't scale.

### The HNSW Idea
Build a multi-layer graph where:
- **Layer 0** = all vectors, connected to ~16-64 nearest neighbors (dense connectivity)
- **Layer 1** = subset (~1/4), longer-range connections
- **Layer 2** = subset of layer 1, even longer range
- ...
- **Top layer** = few entry points, global navigation

Search starts at the top layer, greedily walks toward the query vector, drops down a layer, repeats. Typical hops: 50-200 total distance computations vs 10M for brute force.

### Key Parameters
- `M` = max connections per node (default 16-48). Higher = better recall, more memory.
- `efConstruction` = search width during index build (default 100-400). Higher = better graph quality, slower build.
- `efSearch` = search width at query time (default 50-200). Higher = better recall, slower query.

### Why MentisDB Needs It
| Current | With HNSW |
|---------|-----------|
| Linear scan, exact cosine | Sublinear graph search, ~95-99% recall |
| ~50k vectors practical | 10M+ vectors practical |
| p95 ~200ms at 50k | p95 ~10-50ms at 1M+ |
| Memory: 4 bytes × dim × N | Memory: ~1.1× vectors + graph edges |

### Integration Path for MentisDB
1. **Keep exact f32 as reference** — never lose deterministic, auditable search
2. **HNSW as a `VectorSearchBackend` implementation** — same trait, swapped implementation; shipped in 0.10.3.48 and enabled by default
3. **Quantized HNSW** — deferred; raw f32 HNSW outperformed the quantized prototype on both recall and latency
4. **Filter-aware search** — HNSW with bitmap/pre-filter support (MentisDB's filter-first model maps well)
5. **Incremental build** — HNSW supports online inserts; deletes via tombstone + periodic rebuild

### Rust Crates Evaluated
- `hnsw` — selected for the 0.10.3.48 backend; pure Rust, no BLAS, no_std-friendly core, serde support for persistence
- `arroy` — used by Meilisearch, supports mmap, incremental
- `vectorsearch` — newer, SIMD-optimized
- Or wrap `faiss`/`hnswlib` via FFI (heavier deps)

**Decision**: Prototype `hnsw` crate behind feature flag after cookbook v1. Benchmark against exact f32 at 100k, 1M, 10M. Target: ≥95% recall@10 with <50ms p95 at 1M vectors.

---

## Agent Memory Cookbook (docs.mentisdb.com/cookbook)

**Status**: In progress — see `/docs/cookbook/` for source files.

### Table of Contents

#### Part 0: Foundations
0.1  **Why Agent Memory Matters** — the problem space, LLM context limits, hallucination reduction
0.2  **MentisDB Mental Model** — chains, thoughts, agents, embeddings, retrieval modes
0.3  **Quickstart: Your First Memory** — 5-minute tutorial from `cargo add mentisdb` to first search
0.4  **Search-First Discipline** — the `recent_context → ranked_search → append` loop

#### Part 1: Core Patterns (Library Users)
1.1  **Episodic Task Memory** — remember what you did, why, and what failed across sessions
1.2  **Semantic Fact Extraction** — LLM-extracted `Decision`, `Constraint`, `Insight` with review workflow
1.3  **Multi-Agent Handoff** — `Summary` + `role: Checkpoint` + `BranchesFrom` for seamless context transfer
1.4  **Long-Running Project Memory** — entity types, temporal validity, dedup, cross-chain federation
1.5  **RAG Over Agent History** — hybrid lexical + vector + graph retrieval for "what did we decide about X?"
1.6  **Preference Learning** — `PreferenceUpdate` thoughts, confidence decay, conflict resolution
1.7  **Error/Mistake Memory** — `Mistake` + `Correction` pairs, automatic `LessonLearned` synthesis

#### Part 2: Advanced Patterns
2.1  **Semantic Compression** — `Summary` checkpoints, sliding window, importance-weighted retention
2.2  **Cross-Session Continuity** — agent-scoped context, session scopes, identity persistence
2.3  **Dynamic Skill Loading** — upload skill → version → `mentisdb_read_skill` → execute
2.4  **Federated Team Memory** — branch per feature/tenant, merge with `BranchesFrom` provenance
2.5  **Webhook-Driven Workflows** — append → HTTP callback → downstream processing → write back

#### Part 3: Production Hardening
3.1  **Embedding Provider Selection** — local (256d) vs FastEmbed (384d) vs OpenAI (1536d/3072d) tradeoffs
3.2  **Vector Sidecar Management** — rebuild strategies, freshness, incremental sync, corruption recovery
3.3  **Retrieval Tuning** — BM25 weights, RRF parameters, vector thresholds, graph expansion depth
3.4  **Benchmarking Your Memory** — LoCoMo/LongMemEval methodology, custom eval sets, CI integration
3.5  **Deployment Patterns** — stdio MCP, HTTP MCP, REST, library-only, systemd, Docker, Railway

#### Part 4: Using MentisDB with Agentic Harnesses (User On-Ramp)
4.1  **OpenCode** — current harness, local MCP + skill store primer
4.2  **Claude Code (CLI)** — `claude mcp add` setup, skill priming, working session
4.3  **Claude Desktop** — stdio MCP config, one-click memory for desktop Claude
4.4  **Codex (OpenAI CLI)** — `~/.codex/config.toml` MCP setup
4.5  **Hermes (Nous Research)** — native `MemoryProvider` integration
4.6  **Cursor** — IDE MCP server config, `.cursorrules` priming
4.7  **Continue.dev** — open-source IDE assistant with MentisDB provider
4.8  **Cline & Aider** — VS Code extension and CLI tool integrations
4.9  **Zed, Windsurf, Other MCP Clients** — generic config patterns

#### Part 5: Custom Agent Recipes (Copy-Paste Code)
5.1  **Rust: Minimal Agent with Memory** — 50-line complete example
5.2  **Python: LangChain + MentisDB** — `MentisDbMemory` conversation buffer
5.3  **Python: Custom Agent with pymentisdb** — direct client, no framework
5.4  **TypeScript: MCP Client Integration** — stdio + HTTP transport patterns
5.5  **CLI: Daily Standup Memory** — `mentisdb add --type Decision --tags standup`
5.6  **Dashboard: Memory Archaeology** — search, filter, graph traverse, export

---

## Next Actions (This Week)
1. Create `/docs/cookbook/` directory structure
2. Write 0.1–0.4 (Foundations) as markdown → HTML pipeline
3. Write 1.1 (Episodic Task Memory) as first complete pattern
4. Add cookbook nav to docs.mentisdb.com index.html
5. Publish to GitHub Pages / Railway static site

---

## What's Changed Since April 10

MentisDB closed 15+ feature gaps in 11 releases (0.8.2 → 0.9.1). The original competitive analysis identified temporal facts, memory dedup, multi-level scopes, CLI, and episode provenance as major gaps. All shipped.

New unique advantages since April 10:
- Federated cross-chain search (no competitor has this)
- Skill registry with versioning and revocation
- Webhooks
- Opt-in LLM extraction (keeps no-LLM core as differentiator)

New competitive threats:
- **Hindsight** — independently verified SOTA benchmarks; managed service
- **Cognee v1.0** — 15k stars, graph-based memory
- **Hermes** — open-source agent by Nous Research; now natively integrated with MentisDB via MemoryProvider
- **LangMem** — default in LangGraph Platform deployments; massive distribution advantage

The next battle is ecosystem and distribution, not features.
