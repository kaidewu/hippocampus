# Changelog

## Unreleased

## 1.3.0 - 2026-12-25

`recall` costs about half the tokens. There is no schema migration. Eval baselines recorded with
earlier versions are refused.

### Changed

- `recall` returns the best matches in detail and many more as one line each under `## more`, and its default budget drops from 40,000 to 20,000 characters.
- `read` returns long node cards in pages of up to 10,000 characters that continue with `offset`, so every link and document of a node can be reached.
- `hippocampus eval` also reports how many expected memories are visible in what the agent receives, how many come in detail and how long the output is, and fails when visible ones drop. Older baselines are refused; record a new one.

## 1.2.1 - 2026-12-25

Stored memory can now be in Spanish. There is no schema migration. Upgrade the cloud server
and every device before renaming anything: 1.2.0 refuses the new change version.

### Added

- `hippocampus migrate text <file.jsonl> [--dry-run]` replaces names, summaries and notes in
  place as normal synced changes. A renamed page keeps its old name as an alias. Stop the
  service first.
- Page renames sync between devices and the cloud (change version 2).

### Changed

- Names, summaries, notes and persona are written in Spanish. The server no longer rejects
  non-English text, and the MCP instructions ask for Spanish. The web UI stays in English.

## 1.2.0 - 2026-12-25

The cloud web UI becomes a personal memory wiki. There is no schema migration and no new
runtime dependency. The web UI stays read-only for memory.

### Added

- Private home with a single search field and page suggestions while typing.
- Pages read as articles: linked names with previews, connections, a local map, a trail of the
  pages visited, and dated excerpts split into the owner's words and agent material.
- Index of every page and document, document reader, conversations and activity.
- Search results with filters and an Agent Lens note on what an unfiltered search means.
- Living Persona, Personal Dictionary and Memory Timeline pages.
- Graph exploration: Focus Mode, shortest path between two pages, and a Source Inspector for
  the recorded source of a relationship.
- Privacy Mode: Alt+Shift+H or the on-screen control hides the wiki. It is a cover, not a lock.
- Read routes `/api/suggest`, `/api/persona`, `/api/relation`, `/api/dictionary` and
  `/api/timeline/*`.

### Changed

- The global graph uses circles in palette colors, avoids overlapping nodes and reads more like
  a map: thin links, labels that fade in with zoom.
- `/api/graph` links carry each stored relationship's direction and type.
- The document read returns `occurred_at` and `saved_at`.
- A forgotten conversation now answers 410 Gone.

### Fixed

- The graph failed to lay out its links ("node not found") in 1.0.0.
- Cached views no longer show the names of forgotten pages and documents once the server has
  reported them gone.

### Known limits

- Only documents with a recorded occurrence date appear on a date in the Memory Timeline; the
  rest are listed under "No date recorded". Other lists still show the save day when no
  occurrence date was recorded.
