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
