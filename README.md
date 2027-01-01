<div align="center">

# Hippocampus

**Personal, brain-like memory about you, served to AI agents over MCP. Local-first and offline.**

[![CI](https://github.com/kaidewu/hippocampus/actions/workflows/ci.yml/badge.svg)](https://github.com/kaidewu/hippocampus/actions/workflows/ci.yml)
[![License: MIT](https://img.shields.io/badge/license-MIT-blue.svg)](LICENSE)
[![Rust](https://img.shields.io/badge/rust-1.94%2B-orange.svg)](https://www.rust-lang.org)

</div>

---

## Why

Most agent memory tools remember coding sessions. Hippocampus remembers **the user**: who you are,
the people and places in your life, events, tastes, emotions, goals, your personal lexicon and your
own reflections. It stores this as a graph of entities linked to verbatim documents and serves it to
AI agents over MCP, aiming for the lowest token cost and the highest context quality.

Each device runs its own always-on service with a full SQLite replica, so memory works offline.
An optional self-hosted cloud on your home LAN adds multi-device sync and a read-only
web UI. There is no server-side LLM and no third-party service in the loop.

## Features

| Feature |
|---|
| Always-on local MCP service over Streamable HTTP on `127.0.0.1` (`serve`) |
| Five MCP tools: `brief`, `recall`, `read`, `remember`, `update_persona` |
| Hybrid recall: full-text search (FTS5) + multilingual embeddings + graph expansion |
| `init` with embedding-model download and SHA-256 verification |
| `service install` (launchd, systemd user unit, Windows logon task) |
| `eval` command and recall quality measurement |
| Self-hosted LAN cloud (`serve --cloud`) with automatic sync, SQLite or PostgreSQL |
| Read-only web UI (search, library, graph, reader, activity, settings) |
| Terminal UI, conversation capture hook, `forget` / `merge` / `backup` / `doctor` |
| One-time migration from `agent-k` |
| Prebuilt binaries via `cargo-dist` (GitHub Releases, Homebrew, apt), Docker image, `cargo install --git` |

## Architecture

```mermaid
flowchart LR
    CC["Claude Code sessions"] -- "MCP over HTTP<br/>127.0.0.1" --> L
    subgraph L["hippocampus serve (per device)"]
        DB[("SQLite replica<br/>+ FTS5")]
        IDX["In-memory RecallIndex<br/>(vectors, adjacency)"]
        LOG["Change log (HLC)"]
    end
    TUI["TUI"] --> L
    LOG -- "push / pull<br/>LAN only" --> C
    subgraph C["hippocampus serve --cloud (home server)"]
        CDB[("SQLite or PostgreSQL")]
        WEB["Read-only web UI"]
        RMCP["Remote MCP"]
    end
```

- The local service is the sole writer on its device and binds to `127.0.0.1`. It validates
  `Host` and `Origin` headers against DNS rebinding; a token is optional for shared machines.
- Every mutation is appended to a change log with a hybrid logical clock, which is what sync will
  push and pull.
- Embeddings and full-text indexes are derived per device and never synced.

<details>
<summary>Stack</summary>

- **Backend:** Rust (`tokio`, `rmcp`, `axum`, `sqlx`), SQLite + FTS5 locally; SQLite or PostgreSQL in the cloud.
- **Embeddings:** `multilingual-e5-small` int8 via `ort` (ONNX Runtime), brute-force cosine in memory.
- **TUI:** `ratatui`.
- **Web UI:** React + Vite + TypeScript, TanStack Router/Query, `force-graph`, embedded in the binary.
- **Distribution:** `cargo-dist`, Docker image, Helm chart.

</details>

## Install

Pick one channel. Supported targets: macOS arm64, Linux x64 / arm64, Windows x64. Intel macOS is
not supported (no static ONNX Runtime build exists for it).

ONNX Runtime is linked into the binary on every channel except `cargo install --git`, so no
channel installs a separate ORT library. The embedding model is never bundled: `hippocampus init`
downloads it with SHA-256 checks.

| Channel | ONNX Runtime | Runtime requirement |
|---|---|---|
| GitHub Release archives | inside the binary | Linux glibc >= 2.38 (Ubuntu 24.04+, Debian 13+); Windows needs the VC++ 2015+ runtime |
| Homebrew (macOS arm64, Linuxbrew x64 / arm64) | inside the binary | Linuxbrew: the host glibc rule above |
| `.deb` | inside the binary | `apt` refuses distros with an older libc6 |
| Docker image (GHCR) | inside the binary | Debian trixie base, nothing to install |
| `cargo install --git` | downloaded at build time from `cdn.pyke.io` | C/C++ toolchain, glibc >= 2.38 on Linux |

### GitHub Release binaries

Download the archive for your platform from the
[Releases page](https://github.com/kaidewu/hippocampus/releases), verify it against the `.sha256`
file next to it, extract it and put `hippocampus` on your `PATH`. Windows builds are `.zip`, the
others `.tar.xz`. On Windows, install the
[VC++ 2015+ x64 runtime](https://learn.microsoft.com/cpp/windows/latest-supported-vc-redist) first.

### Homebrew

```sh
brew install kaidewu/tap/hippocampus
hippocampus init
brew services start hippocampus
```

Run `hippocampus init` **before** `brew services start`: the model loads when the service starts,
so restart it (`brew services restart hippocampus`) after any later `init`.

Use `brew services` **or** `hippocampus service install`, never both: both would start `serve`,
and the loser would restart in a loop. `service install` refuses a Homebrew-managed binary.

### `.deb` (Debian, Ubuntu)

Download `hippocampus_<version>_<arch>.deb` (amd64 or arm64) from the Releases page:

```sh
sudo apt install ./hippocampus_<version>_<arch>.deb
```

The binary lands in `/usr/bin/hippocampus`. The package ships no unit file: run
`hippocampus service install` for a per-user service.

### Docker (cloud)

```sh
docker pull ghcr.io/kaidewu/hippocampus:<version>
```

Multi-arch image (`linux/amd64`, `linux/arm64`) for the self-hosted cloud. Compose and Helm are
covered in [`deploy/README.md`](deploy/README.md).

### `cargo install --git`

```sh
cargo install --git https://github.com/kaidewu/hippocampus --tag v1.2.1 --locked hippocampus
```

Requirements: Rust **1.94** or newer; a C/C++ toolchain (`g++` on Debian/Ubuntu, Xcode Command Line
Tools on macOS, MSVC Build Tools on Windows); network access to crates.io and `cdn.pyke.io`, where
`ort-sys` fetches static ONNX Runtime (offline: set `ORT_LIB_LOCATION`). No Node, protoc or cmake.

This build has **no embedded web UI** (`web/dist` is not in git; `build.rs` prints a warning). Only
`serve --cloud` is affected. For the cloud, use the Docker image or a release binary.

### From a clone

```sh
git clone https://github.com/kaidewu/hippocampus.git
cd hippocampus
cargo install --path .
```

To embed the cloud web UI, build `web/` first (Node >= 22.22.2, pnpm):

```sh
pnpm -C web install --frozen-lockfile && pnpm -C web build && cargo build --release
```

Without `web/dist/index.html` the build succeeds with a warning and pages answer 503. Set
`HIPPOCAMPUS_REQUIRE_WEB=1` to make that a build error.

### Upgrading

Homebrew keeps a stable path, so the service survives `brew upgrade`. For every other install,
re-run `hippocampus service install` after an upgrade whose binary path changed (`cargo
install`, manual extraction).

## Quickstart

### Set up

```sh
hippocampus init              # config + embedding model download (SHA-256 verified)
hippocampus service install   # run the local service at login
```

`init` prints the exact command to register Hippocampus with Claude Code. Without a token it looks
like this (the port shown is an example):

```sh
claude mcp add --transport http hippocampus --scope user http://127.0.0.1:7473/mcp
```

Or, for a single project, a `.mcp.json` entry:

```json
{ "mcpServers": { "hippocampus": { "type": "http", "url": "http://127.0.0.1:7473/mcp" } } }
```

When a token is configured, `init` prints `claude mcp add` commands with an `Authorization` header
instead, and never suggests `.mcp.json`, so the token stays out of your repository.

### CLI

| Command | Purpose |
|---|---|
| `init` | First-time setup and model download |
| `service` | Install and manage the always-on local service |
| `serve` | Run the MCP service in the foreground |
| `migrate` | One-time import from `agent-k` |
| `embed` | Compute embeddings |
| `model` | Manage the embedding model |
| `config` | Inspect and edit configuration |

Run `hippocampus --help` for details.

## MCP tools

| Tool | What it does |
|---|---|
| `brief()` | Compact overview of the user to start a session, with the open threads, newest news first. Over the 20k limit the oldest threads are dropped first and counted |
| `recall(query, focus?, max_chars)` | Hybrid search over memory: the best matches in detail and further ones as one line each under `## more`, within a character budget (default 20k). A `## more` line is partial; open it with `read`. A resolved thread is marked `closed <date>` |
| `read(handle, offset?)` | Read a node or document by short handle (e.g. `n:7kq2m9`, `d:x4b8tq`). Long node cards come in pages of up to 10,000 characters and documents in pages of 20,000; continue with `offset` |
| `remember{…}` | Atomically store a document with its entities and links. An existing `OpenThread` entity takes `status` `open` or `closed`, only with the user's own words (`text`, `author: "user"`) |
| `update_persona(section, content, base_rev)` | Edit a persona section with optimistic concurrency |

There is no server-side LLM. Write quality comes from validation, length caps, duplicate
detection and a `client` stamp on every write.

## How recall works

1. **Pins.** Exact name and alias matches are always included, so your personal lexicon is guaranteed to resolve.
2. **Two legs.** A vector leg (`multilingual-e5-small`, brute-force cosine) and a full-text leg run in parallel.
3. **Fusion.** Weighted reciprocal rank fusion (vector 1.0, FTS 0.3, k = 60).
4. **Graph expansion.** Up to 2 hops, never through `Self` or through nodes with degree above 25.
5. **Scoring.** Document score = relevance + graph + recency (180-day half-life), with a relevance floor.
6. **Output.** Compact text within a budget (default 20k chars, 2k to 48k with `max_chars`, below Claude Code's 50k file-spill threshold; raise it for a broad question). The best matches come in detail (nodes, links, document excerpts) and further ones as one line each under `## more`. Such a line is partial: call `read` with its handle before relying on it. An `## omitted` list names relevant items that did not fit.

If the embedding model is not installed, recall falls back to full-text search only.

<details>
<summary>Data model</summary>

- Synced entities: nodes, aliases, edges, documents, node–document links, persona, conversations, originals, redirects, attachments.
- Derived, local-only: FTS tables, embeddings, the in-memory recall index.
- Node types (closed set): Self, Person, Place, Event, Theme, Emotion, Goal, OpenThread, Value, Term, Routine, Health, Item, Brand.
- An `OpenThread` is open until the user says it is resolved. It keeps the state and the time of the user's last statement; `read` shows `closed <date>`. Closing or reopening keeps its name, summary, aliases, links and documents, and syncs to every device.
- IDs are UUIDv7 (edges and documents use deterministic UUIDv5); agents see short git-style handles.
- Structured fields are in Spanish; aliases in both languages; documents are kept verbatim with their language.

</details>

## HTTPS for the cloud

`serve --cloud` can serve the web UI, device sync and blob transfer over HTTPS, with a certificate
authority it creates itself or with [your own certificate](#your-own-certificate). It is off by
default.

```sh
hippocampus serve --cloud --addr 0.0.0.0:7474 --data-dir /data \
  --tls --tls-host cloud.lan --tls-host 192.168.1.20
```

| Flag | Environment | Value |
|---|---|---|
| `--tls` | `HIPPOCAMPUS_TLS` | `true` or `1` turns TLS on, `false` or `0` turns it off. `--tls` alone means `true`; a value needs `=`, as in `--tls=false`. |
| `--tls-host` (repeatable) | `HIPPOCAMPUS_TLS_HOSTS` (comma-separated) | Every address or name you type in the browser to reach the cloud. |

A host is an address in `10.0.0.0/8`, `172.16.0.0/12`, `192.168.0.0/16`, `100.64.0.0/10`,
`127.0.0.0/8` or `::1`, or a name ending in `.home.arpa`, `.lan`, `.local` or `.internal`, without
scheme or port. `--tls-host` does not accept public addresses and domains. A wrong or incomplete setting stops
the start; the cloud never falls back to HTTP. With TLS on, the port answers HTTPS only and plain
HTTP requests are dropped without a redirect.

To go back, set `--tls=false` (or `HIPPOCAMPUS_TLS=false`) and restart; the hosts can stay. For
Compose, Helm and the image, and for the order of the steps with linked devices, see
[HTTPS in the deployment guide](deploy/README.md#5-https).

### Trusting the authority

The first start creates `tls/` in the data directory. Copy only `tls/root.crt` to the machine that
runs the browser and, before you trust it, compare its fingerprint with the one the cloud logs on
every start (`tls on ... fingerprint=...`):

```sh
openssl x509 -in root.crt -noout -fingerprint -sha256
```

[Steps per system](deploy/README.md#trust-the-certificate), iPhone and Android included, are in the
deployment guide. Trusting the authority on phones was not verified on a real phone. The server
certificate renews itself while the cloud runs. The authority lasts 10 years.

### Linking a device over HTTPS

```sh
hippocampus cloud link https://cloud.lan:7474
```

If a public authority signed the cloud's certificate, the command asks for the password as usual and
stores no authority, unless you pass `--fingerprint`. Otherwise it downloads the cloud's authority, which carries no secret, and
shows its fingerprint. Compare it with the one in the cloud's log (`tls on ... fingerprint=...`) and
type `yes`. Only then is the connection verified against that authority and the address, and the
password asked. Answering anything else stores nothing and sends no password.

The device stores the confirmed authority and from then on accepts only that one for this cloud.

With `--password-stdin`, or without a terminal, nothing can be confirmed: a certificate that is not
from a public authority needs the expected fingerprint, with or without colons. A missing or
different one fails before anything secret is sent. A given fingerprint is always enforced: with a
public certificate the cloud must also offer the matching authority (`--tls-authority`), which is
then stored, or linking fails. With `http://` it is an error.

```sh
hippocampus cloud link https://cloud.lan:7474 --password-stdin --fingerprint <sha256> < password.txt
```

If the certificate later stops verifying, sync sends nothing, reports a `certificate` error in
`sync status`, the TUI and `doctor`, keeps retrying (at most 5 minutes apart) and recovers by itself
when the right cloud answers. Away from home this is expected.

Turning TLS on stops sync and MCP access over `http://` for devices already linked, and `cloud link`
refuses a linked device: move it with `cloud relink`. Until then such a device sends its token in
clear before the TLS port rejects it, so TLS does not protect that device.

To write the stored authority to a file, for a browser or another machine, and print its
fingerprint:

```sh
hippocampus cloud ca authority.crt
```

It never overwrites a file and writes no key.

### Moving a linked device

`cloud relink` points a linked device at a new address, a new authority, HTTPS or back to HTTP, and
replaces its token. Local data, the sync position and pending changes stay, and nothing is downloaded
again. It is also the way back for a device whose token was revoked.

1. Stop the device's service (Ctrl-C on `hippocampus serve`, or `hippocampus service uninstall`), so
   that it sends nothing to the changed cloud.
2. Change the cloud (address, TLS or authority) and start it.
3. Relink, confirming the fingerprint as in `cloud link`:

   ```sh
   hippocampus cloud relink https://cloud.lan:7474
   ```

4. Start the service again (`hippocampus serve` or `hippocampus service install`).

Without a terminal, or with `--password-stdin`, a private authority needs `--fingerprint`, also when
it is the one the device already stores: a relink trusts only what is confirmed now.

```sh
hippocampus cloud relink https://cloud.lan:7474 --password-stdin --fingerprint <sha256> < password.txt
```

The cloud must be v1.4.0 or later; with an older one, update it first. A cloud that does not know the
device is refused, and the configuration does not change. If the command is interrupted, or says that
the cloud may have replaced the token, run the same command again.

To go back to `http://`, turn TLS off on the cloud and relink to the `http://` address. The stored
authority is removed, and the command warns that the password and the new token travel in clear.

### Your own certificate

| Flag | Environment | Value |
|---|---|---|
| `--tls-cert` | `HIPPOCAMPUS_TLS_CERT` | PEM file: the server certificate, followed by any intermediates. |
| `--tls-key` | `HIPPOCAMPUS_TLS_KEY` | PEM file with its private key, not encrypted. |
| `--tls-authority` | `HIPPOCAMPUS_TLS_AUTHORITY` | Optional PEM file with the one authority of a private chain. |

```sh
hippocampus serve --cloud --addr 0.0.0.0:7474 --data-dir /data \
  --tls --tls-cert server.crt --tls-key server.key --tls-authority root.crt
```

They need `--tls` and cannot be combined with `--tls-host`: the certificate already names its hosts.
The server certificate cannot be marked as an authority, as a default `openssl req -x509` one is.
With a private authority, pass `--tls-authority` so that linking can offer it and show its
fingerprint; without it, devices accept only a public authority's certificate. The files are read at
start, so restart the cloud after renewing them. In this mode the cloud creates no authority and does
not touch an existing `tls/`.

### Accepted risks

- The intermediate key is in the data volume and in its backups. Whoever has it can impersonate any
  private address or name to machines that trust the root.
- A device still linked with `http://` sends its token in clear. The server cannot prevent it.
- Accepting the browser's warning, or confirming in `cloud link`, without comparing the fingerprint
  with the cloud's log gives no protection against a machine in the middle on first contact.
- `cloud link http://...` to a cloud that serves TLS sends the password in clear before the
  connection fails.
- With a public certificate and no `--fingerprint` no authority is stored, so any public authority can
  vouch for that name.
- If the cloud issues a token and the link then fails, that token stays valid until revoked.
- After `cloud relink` back to `http://`, the password and the new token can be read on the network.
  Change the password after moving to HTTPS again.
- Any token on record, even a revoked one, proves to `cloud relink` that it is the same cloud, so a
  copy of the cloud's database passes as the cloud.
- Two machines with a copy of the same local database share the device id: relinking one revokes the
  token of the other.
- After restoring an old backup of the cloud, `cloud relink` works, but the device's sync position may
  be ahead of the cloud's.

### Replacing the authority

Do this if the intermediate key or a backup may have leaked, or the authority expired: stop the
cloud, delete the `tls/` directory in the data directory, start it again, trust the new
`tls/root.crt` and remove the old one from every machine that trusted it. Removing the old one
matters: until then, whoever holds the old key can still impersonate private hosts.

Devices linked over HTTPS accept only the authority they stored. After replacing it, or after
changing `--tls-authority` to a different one, they report a `certificate` error and stop syncing
until you move each one with `cloud relink` (see "Moving a linked device").

## Privacy

Hippocampus holds private life data, so the design keeps it on hardware you own:

- The local service listens on `127.0.0.1` only, with `Host` / `Origin` validation.
- The database relies on OS disk encryption and `0600` file permissions; tokens are stored hashed.
- Logs never contain personal content.
- No server-side LLM and no external services; the embedding model runs locally.
- The cloud is LAN-only: clients refuse plain `http://` to non-private hosts.
- `forget` emits a redaction change that scrubs payloads on every replica, and `backup`.

## License

Released under the [MIT License](LICENSE). Copyright (c) 2026 Kaide Wu.

You may use, modify and distribute Hippocampus, including commercially, provided the copyright
notice and the license text are kept in all copies or substantial portions (attribution).
