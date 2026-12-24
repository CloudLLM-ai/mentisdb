# MentisDB 0.13.1.62 (A dashboard in the style of 32-bit RPGs, and a safer dashboard without a PIN)

**Date:** December 24, 2026

**Upgrade recommended**, above all if your dashboard has no PIN and anyone but you can reach
its port. A release on top of [0.13.0.61](mentisdb-0.13.0.61-release-notes.md).

There is no data migration. The dashboard's own HTTP API changes, listed under
[Upgrading](#upgrading); REST, MCP, the CLI and the library are unchanged.

## Security

- **A dashboard without a PIN no longer changes skills.** Agents load global skills as
  instructions, and until now anyone who could reach the dashboard's port could upload,
  deprecate, revoke or delete them when no `MENTISDB_DASHBOARD_PIN` was set. Those dashboard
  routes now answer `403` until a PIN is set. Reading global skills works as before, and the
  Skills screen says it is read only.
- **This closes the dashboard only.** The `mentisdb skill` commands, REST (`/v1/skills/...`)
  and MCP skill tools are unchanged, so by default (bearer tokens off) REST and MCP still
  accept skill changes: a peer that can reach the REST or MCP port can upload, deprecate,
  revoke and delete global skills. Turn on `MENTISDB_BEARER_TOKEN_ACCESS` and create tokens
  before exposing those ports.
- **A dashboard without a PIN saves its first PIN only from the machine the daemon runs on.**
  Whoever chose the first PIN from elsewhere controlled the dashboard after the next restart.
  The dashboard now accepts it only when the connection comes from loopback, the `Host` names
  loopback (`localhost`, `127.0.0.1` or `[::1]`), and none of `Forwarded`, `Via`,
  `X-Forwarded-For`, `X-Forwarded-Host`, `X-Forwarded-Proto`, `X-Forwarded-Port` or
  `X-Real-IP` is present. Changing a PIN after signing in works from anywhere. Some
  reverse-proxy configurations can still appear local (a plain `proxy_pass` to `127.0.0.1`,
  for one), so **set `MENTISDB_DASHBOARD_PIN` in the environment or the `.env` file before
  exposing the dashboard through a proxy or a published container port.** The same goes while
  the daemon holds a private chain: Settings changes are then refused without a PIN even from
  the machine itself, so the first PIN goes in the environment or `.env`.

**What to do.** Set a dashboard PIN if anyone else can reach the dashboard, and turn on bearer
tokens if anyone else can reach REST or MCP.

## New

- **The dashboard looks and works like the menus of a 32-bit role-playing game**, matching
  mentisdb.com: blue windows, a side menu with a pointing hand, a help line, chains as save
  files, agents as a party with portraits, and a title screen for the PIN. Every screen and
  function is still there, and the arrow keys and Enter also work in the menu, the lists and
  the agent cards. The 3D memory view follows: flat shaded blocks on a tiled floor, at low
  resolution with 15-bit color. *CRT* and *Motion* switch the effects off (*CRT* also gives a
  sharp 3D view); the browser remembers both, and reduced motion in the system settings turns
  motion off. The sign-in page scrolls in a short window, such as a phone on its side. The
  fonts are embedded (SIL Open Font License); nothing is fetched from elsewhere.

## Fixes

- **A correct PIN no longer bounces back to the sign-in page.** Browsers may send each cookie
  in its own `Cookie` header over HTTP/2, and the dashboard read only the first header, so it
  could miss the session when the device cookie came first. It now reads them all, also when
  another dashboard on the same host, such as MentisChat, has cookies there.

## Upgrading

No data migration. Restart the daemon after upgrading.

```bash
cargo install mentisdb --locked --force
```

Or download a release binary.

**Docker:** pulling an image does not change a running container; recreate it.

- Compose: change `image:` to `ghcr.io/cloudllm-ai/mentisdb:0.13.1.62` (a file pinned to an
  older tag stays on it), then `docker compose pull && docker compose up -d`.
- Otherwise: `docker pull ghcr.io/cloudllm-ai/mentisdb:0.13.1.62`, `docker stop` the container
  (a graceful stop, so the daemon drains), `docker rm` it, and `docker run` the new image with
  the same volume, environment and ports.

Check the running version afterwards: the dashboard shows `v0.13.1`, and
`GET /dashboard/api/version` reports `0.13.1`.

Dashboard API changes, for scripts that use it:

- `POST` and `DELETE` on `/dashboard/api/skills...` return `403` while no PIN is set.
- `POST /dashboard/api/settings` with a first `MENTISDB_DASHBOARD_PIN` returns `403` for a
  caller that is not local (see above). Provision the PIN through the environment or `.env`.
- `GET /dashboard/api/settings` marks the first dashboard PIN as `locked` for a caller that is
  not local, while no PIN is set.
- `GET /dashboard/api/version` has a new field, `pin_set`.

## Benchmarks

Only the dashboard changed since [0.13.0.61](mentisdb-0.13.0.61-release-notes.md): no search,
storage or vector code was touched, so that release's LoCoMo, LongMemEval and latency results
apply unchanged and were not re-run.

Full changelog: [`changelog.txt`](https://github.com/CloudLLM-ai/mentisdb/blob/0.13.1.62/changelog.txt)
