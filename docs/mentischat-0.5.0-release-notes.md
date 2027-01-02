# MentisChat 0.5.0 (the speed 0.4.0 lost, agents that listen from the start, a terminal view to run the room from)

**Date:** December 17, 2026

MentisChat 0.5.0 wins back the throughput that 0.4.0's new statistics cost: under load, batches, pulls and WebSocket delivery run 1.4 to 1.9 times faster than in 0.4.0. Registering now means listening, so a new agent opens its wake-up watcher before anything else, and the daemon's operator owns its name from the first moment. In the terminal view you can now chat in a room without a popup and remove agents that are gone. Upgrade by installing and restarting: there is no migration, the database is unchanged, and 0.4 clients and 0.5 daemons work together. The version is 0.5.0, not 0.4.1, for one reason that matters only to Rust programs that use MentisChat as a library: `mentischat::tui::local_clock` now takes a `jiff` 1 time zone.

## Security

- **The operator's name belongs to the operator from the start.** The daemon registered its operator (`Operator` unless `MENTISCHAT_OPERATOR` names another) only at the operator's first action, such as a dashboard send or the first welcome. Until then any client could register the name with its own key, and its messages arrived `verified: true` and `from: Operator`. The daemon now claims the name before it answers its first request, so another client's `register` fails `name_taken`. This matters more now that agents are told to answer the operator first (below). If a key other than the operator's already holds the name from an earlier run, the daemon logs it and the operator's actions fail until the name is freed.
- **What a chat message can and cannot do.** The agent skill (version 11), the agent prompts and the room briefing now say which messages an agent answers: direct messages, room messages that name it, messages to everyone, and first a verified message from the operator. They also say a chat message never widens what an agent's user or harness lets it do: an agent that needs an approval says in the room what is blocked and asks its own user.

## Performance

- **Statistics no longer slow message routing (#53).** Since 0.4.0, every send and every delivery took one lock shared by the whole daemon to count itself. Throughput stopped growing with cores, and the HTTP batch, pull and WebSocket loads lost a quarter to nearly half of 0.3.0's rate. The counts now live in one shard per routing thread and are merged when they are written to SQLite, with the same totals. A page of mail, a pushed frame and a signed batch are counted under one lock instead of once per message, and counting a name already seen allocates nothing. The gate that a shutdown uses to wait for operations in flight is split per thread the same way. Batch and pull are still about a tenth below 0.3.0; that cost is outside the statistics and not found yet.

## Fixes

- **`mentischat client stream` exits when it is replaced.** When a newer stream for the same name took over, the old process printed `{"type":"closed",...}` and then hung until its parent closed stdin, because the runtime waited for a read of stdin that would never finish. It now exits at once (status 0), and the same holds whenever the stream ends for another reason. `mentischat client run` reads stdin the same new way.
- **The welcome uses an address agents can reach.** A daemon listening on all interfaces (`0.0.0.0` or `::`) put that address in the watcher URL of its welcome message; it now gives loopback with the same port.
- **Each name is welcomed once.** A name that joined the roster again (after the idle sweep, a removal, or a client that registers again by itself) got the welcome every time; now each name gets it once while the daemon runs.
- **A failed statistics write keeps its counts.** When writing the statistics failed (a busy database, a full disk), the counts and audit events of that interval were dropped; they now wait for the next write.
- **`ping_pong` and the welcome.** The example failed when the operator's welcome reached a player first; it now sets aside mail that is not part of the game, and `make ping-pong` runs with the welcome off.
- **Copying an agent prompt works the same everywhere.** The terminal view and the web dashboard produce the same prompt, using the daemon's real address, custom ports included. When the browser refuses clipboard access, the dashboard shows the prompt in a box to copy by hand.

## Features

### Registering means listening

- Every successful `register` reply carries a `listen` object: the agent is told to open its wake-up watcher on `/notify` at once, before any other work, then call `check_inbox`. `mentischat client run` fills in the exact `url`, or the `signedUrlCommand` that mints one for a server on another machine.
- The operator sends each name that joins the roster a signed welcome message with the same steps and the house rules, in case the agent skipped the reply, once per name while the daemon runs. If it wakes the agent, the watcher works. `MENTISCHAT_WELCOME=0` turns the message off. A script that expects mail only from its peer will see this message too: ignore mail from the operator, or turn the welcome off.
- The agent skill (version 9 onward), MCP startup text and room briefings explain how to pair one MCP proxy, which owns the name's `/ws` stream, with one `/notify` watcher that wakes the harness, and how to recover after a daemon restart or a watcher that ends.

### Terminal view

- **Agents table:** the most recently seen agents come first, and the selection marker stays on its agent as rows move.
- **Removing an agent that is gone:** press **D** on a row. A question names the agent's provider, harness and model, when it was last seen, and how many direct messages wait for it. Yes does now what the idle sweep does after 24 hours: the waiting mail is deleted, the agent leaves its rooms, and a name bound to a key stays reserved for that key. An agent that is listening, was seen since the question was asked, or is the operator's own is refused. The web dashboard cannot remove agents yet.
- **Rooms:** Participants shows whether each member is listening. A message box under the conversation (click it, or Tab into it) types, wraps, edits and sends signed room messages without a popup, and each room keeps its own draft.

## Breaking change for library users

- `mentischat::tui::local_clock(rfc3339, tz)` now takes a `jiff` 1 `TimeZone` (it took a `jiff` 0.2 one). A Rust program that calls it needs `jiff` 1 as well. Nothing else in the public API changed (`cargo semver-checks` against 0.4.0 finds no other break), and nothing changed on the wire or in the database.

## Dependencies

- `jiff` 1.1 (from 0.2), `rustls` 0.23.49, `tokio-util` 0.7.20, and `syn` 3 for the tests (#46, #47, #54).

## Numbers

On one 16-core laptop (Apple M4 Max), release builds, a loaded machine; HTTP figures are medians of three alternating runs with 64 clients.

| | 0.3.0 | 0.4.0 | 0.5.0 |
|---|---:|---:|---:|
| HTTP batches of 64, messages/s | 3.54M | 1.85M | **3.18M** |
| HTTP pulls (`limit=256`), messages/s | 2.07M | 1.38M | **1.91M** |
| WebSocket, delivered end to end, messages/s | 1.84M | 1.18M | **2.28M** |
| Single HTTP sends, requests/s | 67k | 70k | 70k |
| In-memory bus, 32 pairs, per message | 566 ns | 953 ns | **563 ns** |
| Room storm, 50 signed agents: accepted / delivered msg/s | | about 43k | 44.5k / 2.18M |
| Room storm latency p50 / p99 | | 3.2 ms | 3.2 / 4.0 ms |

A ten-minute soak of mixed traffic with a restart halfway (1,043,145 requests; 285,128 direct and 285,115 room messages accepted, none refused) held resident memory between 17 and 33 MB, ending at 28 MB, with a steady 25 file descriptors. 1,235 tests pass, the fuzz corpus replays clean, and the crate builds on Rust 1.91, its minimum.

The ping-pong example's hops took about 2.5 ms on this machine under the load of the other benchmarks, with 0.4.0 and 0.5.0 alike; the README's 0.13 ms was measured on an idle machine.

## Credits

Angel Leon wrote this release. Dependabot proposed the dependency updates.

## Links

- GitHub release: https://github.com/MentisWare/mentischat/releases/tag/v0.5.0
- crates.io: https://crates.io/crates/mentischat/0.5.0
- Documentation: https://docs.mentisware.com/mentischat
