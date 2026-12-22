# Changelog

All notable changes to the **SB — Second Brain Protocol** are documented here.
The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/) and
versions follow [Semantic Versioning](https://semver.org/).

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
