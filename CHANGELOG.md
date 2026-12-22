# Changelog

All notable changes to the **SB — Second Brain Protocol** are documented here.
The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/) and
versions follow [Semantic Versioning](https://semver.org/).

## [0.4.2] - 2026-12-22

Domain-level `env_required` contracts, sparse canonical writes, provenance verification with Wayback
Machine fallback, static type-property propagation, and reverse dependency (`impact`) analysis.

### Added
- `rust/src/verify.rs`:
  - Offline local `src` verification (checks existence and blocks `..`/symlink escapes in `put` and
    `accept`).
  - Optional external URL liveness check (`--verify-urls` on `put`, `accept`, `audit`;
    `verify_urls: true` in MCP) with automatic **Wayback Machine** Availability API lookup
    (`SB_WAYBACK_API` overridable) on `404`/`410`/network failure; `403`/`429` are honestly flagged
    as `blocked` (never bypassed).
  - Monotonic **type-property propagation** over `from` lineage (inspired by static type
    properties, `arXiv:2106.08470`): blocks deriving non-`local` atoms from `local: true` sources
    and blocks weakening `scope: private` or `scope: client:<id>` to broader scopes (checked in
    `put`, `accept`, and `check`).
  - Shared `[[wiki-link]]` extraction and structured graph reference checks (`from`, `links`,
    `supersedes` must resolve in `memory/` or `staging/`; unresolved body `[[wiki-links]]` warn).
- Domain-card `env_required: [...]` contract: `model::validate` rejects `env-bound` atoms missing
  any key required by their domain card (without hardcoding domain keys in core).
- `sb impact <ref>` (CLI + 17th MCP tool `impact`, inspired by SpannerCG): reverse BFS over
  incoming `links(src, dst, kind)` showing dependent atoms in compact one-line summaries, marking
  `verified` protocols that need re-validation when an upstream atom changes or expires.

### Changed
- `sb put` now emits sparse envelopes (omits `title` when equal to the first H1, `scope: work`,
  `local: false`, and type-default `status`/`cls`/`stability`) and prints a graph isolation hint
  when an atom has no links.
- `model::validate` warns when frontmatter `title` duplicates H1.
- `sb put` and `sb accept` require an existing domain card (`card.md`) for every domain except
  `inbox`.

## [0.4.1] - 2026-12-22

Hardened write-back, confirmation routing, and index-boundary validation.

### Added
- Closed structured write gate `sb put` (CLI `--json`/`--file [--stage-only]` and 16th MCP tool `put`
  with `additionalProperties: false`): rejects unknown fields, builds canonical sparse YAML with a
  strict `frontmatter::parse` round-trip check, and runs `model::validate` **before** creating any
  file on disk.
- Three-track confirmation routing: external/log/draft/CRM records (`seed`, `event`, `micro`,
  `synthesis`, `contact`, `company`, `deal` in non-private scope) auto-enter `memory/<domain>/` and
  re-index immediately; `cls: verified` protocols always stage for `confirm_verified=true`;
  `decision`, `value`, `commitment`, and `scope: private` records always stage for
  `confirm_personal=true` (`--confirm-personal`).
- `search` separation flags: `--verified` / `--unverified` (`verified_only` / `unverified_only` in
  MCP) plus a `(X verified, Y unverified)` summary line.

### Changed
- `store::index_vault` now runs `model::validate` on every atom before indexing: invalid files
  written directly to `memory/` are skipped (with warning and `N rejected` count), and previously
  valid files edited into an invalid state are evicted from `documents`, `chunks`, `chunk_vectors`,
  and `links`.
- `accept` for `cls: verified` now requires `status: done`, a decisive verdict (`works` / `fails` /
  `partial`), evidence (`src` frontmatter or non-empty `## Evidence` section), no `producer:`, and
  `confirm_verified=true`.
- `model::l0_blockers` now refuses `status: open` on `cls: verified` protocols.
- `capture` and `promote` now validate before writing; `distill` validates generated frontmatter
  syntax while keeping `producer:` as a quarantine marker in `staging/`.

## [0.4.0] - 2026-12-22

First public open-protocol release with a pure-Rust reference runtime.

### Added
- Pure-Rust `sb` binary + library crate (`rust/`, zero external interpreter dependencies).
- MCP stdio server (`sb serve`) and config snippet generator (`sb mcp-config`) with 15 gated tools:
  `ask`, `search`, `show`, `neighbors`, `hit`, `registry`, `audit`, `check`, `doctor`, `capture`,
  `promote`, `accept`, `run`, `distill`, `index` (`install` and `hook` stay CLI-only).
- Pure-Rust vector embedding pipeline (`rust/src/embed.rs`): Ollama (`SB_EMBED_URL`) and OpenAI
  (`OPENAI_API_KEY`) via `ureq` with TLS, `local: true` privacy gate, persistent `vec_cache`,
  exact cosine similarity over `chunk_vectors`, and RRF fusion alongside FTS5 (`porter` + `trigram`).
- Vault config loader (`rust/src/config.rs`): `sb.yaml` + `.sb/config.yaml` with strict validation.
- Gate-checked `accept` (CLI + MCP): validates staging items, prevents `(id, version)` collisions,
  refuses `cls: verified` without explicit `--confirm-verified` / `confirm_verified: true`, and
  re-indexes automatically.
- Typed provenance links (`links(src, dst, kind)` for `wiki`, `from`, `supersedes`), normalized
  `[[wiki-links]]` (paths and `-vN`), and `neighbors` (CLI + MCP, BFS depth `1..=5`, trust-filtered).
- Launch-time `sb hook` executes native binaries (`plugins/.../scripts/<hook>`) with scrubbed env,
  symlink escape protection, `+x` verification, hard timeout termination, and HTTPS/TLS POST without
  redirects (`max_redirects(0)`).
- Real semver compatibility enforcement for plugin `core` ranges (warn on minor/patch mismatch,
  refuse across major boundaries).
- Deterministic local trajectory extraction in `sb distill` (steps, refs/URLs/wiki-links, failure
  signals into `staging/`, never minting `verified`).
- Brand assets (`docs/assets/`), MIT `LICENSE`, `CONTRIBUTING.md`, and GitHub Actions CI.

### Changed
- Removed the legacy Python prototype completely; all 92 gate, hostile-pack, and golden retrieval
  tests run in Rust (`cargo test`).
- Updated `docs/VECTOR-STORE.md`, `docs/PLUGIN-SPEC.md`, `README.md`, and `docs/diagrams/*.drawio`
  to match the pure-Rust runtime.
- Neutralized example identifiers (`Acme`, `EduPortal`, `Experiment Engine`) for public release.

## [0.3.1]
- Applicability contract for L0 (`parameters` must match), `stability_default` from domain cards,
  `invariant` requires `basis` (unless `observed`), two computed supersession mechanisms,
  `permissions` + `license` for executing plugins, `emits` + `extraction` for intake,
  `sb audit`, `sb gen-docs --check`, Russian-capable FTS5 trigram channel.

## [0.3.0]
- Unified sparse atom envelope, epistemic classes, dual pull/push contours, Tier 0 `HOT.md`,
  events & projections, `scope`/`local` trust boundaries, staging, receipt rule, `sb doctor`.

## [0.2.0]
- Loop-stage hook names, three stability classes, git-like protocol versioning, L4 recursion
  guardrails, regulator reorder, enforcement gates.
