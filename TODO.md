# SBP — Second Brain Protocol TODO

Updated: 2026-12-22 · Current release: `v0.4.7`

## Done in `v0.4.7` — Hardened Plugin Ecosystem (`publish`, Namespaces, Multi-Registry, Discovery)

- [x] `sb plugins publish` (dry-run default, archive SHA-256, secret/HTTPS guards, optional `--submit` via `gh` CLI).
- [x] `<owner>/<id>` namespaces + anti-impersonation checks (bare IDs reserved for `verified: true` official entries in `Alrevion/sb-registry`).
- [x] Multi-registry `registries:` in `sb.yaml` (`official` first unless `registries_replace: true`, `[registry]` labels, ambiguity refusal).
- [x] Quarantined `topic:sbp-plugin` discovery (`discovered.json`, `--include-community`, control-char sanitized) + static web catalog (`https://alrevion.github.io/sb-registry/`).

## Done in `v0.4.6` — Built-in Plugin Search & Bugfixes

- [x] Built-in `sb plugins search|info`, bare-ID `sb install <id>`, and read-only MCP `find_plugin` backed by `Alrevion/sb-registry` (`index.json`, 24h cache).
- [x] Preserved Unix executable bits (`0o755`) in `pack.rs` tar extraction and `copy_tree` (no manual `chmod +x` needed for verifier hooks).
- [x] Auto-verify sibling `SHA256SUMS.txt` on `/releases/latest/download/` URLs.
- [x] Fixed `sb accept --domain` to update `domain:` inside the moved atom's frontmatter.

## Done in `v0.4.5` — Remote Pack Downloads, Release Fix & Noncommercial License

- [x] `sb install` supports local dirs, HTTPS `.tar.gz`/`.tgz` (`--sha256` + sibling `SHA256SUMS.txt` on GitHub Releases), and `github:<owner>/<repo>[@<ref>][#<subpath>]` with pure-Rust `flate2` + `tar` and strict traversal/symlink/bomb guards (`rust/tests/pack_remote.rs`).
- [x] Fixed `.github/workflows/release.yml` (`macos-15` dual-target build for `aarch64` + `x86_64`, `timeout-minutes: 30`) and added `packs` job publishing `sb-pack-*.tar.gz` archives + `SHA256SUMS.txt`.
- [x] Switched license to **PolyForm Noncommercial License 1.0.0** (`Copyright (c) 2026 Alrevion`) + `COMMERCIAL-LICENSE.md` (`team@alrevion.com`).

## Done in `v0.4.4` — Auto-Update & Release Binaries

- [x] Pure-Rust self-update (`rust/src/update.rs`, `sb update [--check] [--force]`, CLI-only, SHA-256 fail-closed via `SHA256SUMS.txt`, atomic replace, `auto_update: auto|notify|off`).
- [x] Cross-platform release workflow (`.github/workflows/release.yml` for macOS arm64/x64, Linux x64, Windows x64 + `SHA256SUMS.txt`).

## Done in `v0.4.3` — Bugs, Graph, CLI Safety, Packaging & Docs

- [x] **[BUG] `store.rs` indexes frontmatter `links:` as `kind = 'link'`** and rebuilds `links` cleanly on re-index so removed edges vanish.
- [x] **[BUG] Recursive `staging/` scan in `sb audit`** (`collect_staging_md` walks `staging/<domain>/` subdirectories).
- [x] **[BUG] Standardized flat `staging/<file>.md` convention** across `README.md`, `docs/ENVELOPE.md`, and `docs/MANIFESTO.md` (readers stay recursive).
- [x] **Cross-tree stem/ID collision check** in `put`/`accept` (hard error) and `sb check` (`check_duplicate_stems` warning).
- [x] **Automatic bipartite `src` edges (`kind = 'src'`) in `store.rs`**; `neighbors --kind src` traverses atom ↔ provenance ↔ sibling atoms; `impact` accepts `raw/...` paths and URLs.
- [x] **Smart `shares src` hint in `put` / `accept`** via `verify::find_src_siblings`.
- [x] **Stop auto-creating `.sb/` in read-only commands** via `store::open_index_readonly` (`search`, `show`, `neighbors`, `impact`, `registry`, `audit`, `check`, `hit`).
- [x] **Strict CLI flag validation & uniform `--root <vault>` support** in `rust/src/main.rs`.
- [x] **Deduplicate `impact` counts per dependent atom** (merges edge kinds like `[from, link, wiki]`).
- [x] **Optional `src_archive` field** in `schemas/envelope.schema.json`, `put`, MCP schema, and regenerated `docs/ENVELOPE.md`.
- [x] **Synced long-form docs** (`docs/MANIFESTO.md`, `docs/ENVELOPE.md`, `docs/VECTOR-STORE.md`, `README.md`, `CHANGELOG.md`).
- [x] **Embedded default schemas (`include_str!`)** for `cargo install` outside a repo checkout (`sb init`, `sb doctor`, `model::load`).
- [x] **Human-only confirmation by default (`mcp_allow_confirm: false`)** — opt in via `sb.yaml` / `.sb/config.yaml`.
- [x] **Verification receipts + code-gated loop stages** (`verify_receipts` / `ask_sessions` in `.sb/state.db`), grounded evidence, macOS `sandbox-exec` hook containment, structured distillation (v0.4.8).
- [x] **Documented canonical language & token-efficiency convention** in `docs/ENVELOPE.md §9` and `docs/MANIFESTO.md §14`.
- [x] **Cross-domain mechanism transfer radar:** `## Candidate mechanisms (untested here)` computed section in `sb registry <domain>` + optional `watch_for: [...]` on domain cards with 1-line `TRANSFER HINT:` in `sb put`.

## Remaining Near-Term (Manual / Optional)

- [x] **Verification receipts / strict MCP writes:** receipt-gated verified accept + default-off MCP confirmation shipped in v0.4.8.
- [ ] **Vector embeddings on live vault:** configure `SB_EMBED_URL` (local Ollama) or `OPENAI_API_KEY` + `sb.yaml` and run `sb index . --embed` for hybrid FTS5 + cosine RRF retrieval.
- [ ] **GitHub Social Preview (manual):** upload `docs/assets/social-preview.png` in `Alrevion/second-brain-protocol` **Settings → General → Social preview** (not supported by GitHub API).

## Deferred Spec Items (`docs/MANIFESTO.md §15`)

- [ ] `sb sleep` — periodic consolidation, staleness sweep, and dedup suggestions.
- [ ] `sb agenda` — proactive surface for expired `volatile`, overdue `commitment`, stale `seed`, and `staging/` backlog.
- [ ] `mounts:` — read-only cross-vault mounts.
- [ ] Procedural loop — reusable workflow/skill promotion.
- [ ] Channel authentication for networked / multi-user MCP deployments.
- [ ] Duplicate-merge review helper for `shared alias` collisions.
- [ ] Remote M3 plugin registry.

## Live Vault Migration (Standalone iCloud Drive Vault)

- [x] Raw copy verified by SHA-256 (`910/912` useful Obsidian files match; only `__pycache__/model_v3.cpython-315.pyc` and `.omc/state/last-tool-error.json` skipped intentionally; duplicate `01 MATSP log.md` removed).
- [x] Remaining Morfiply/Furqan docs distilled via `sb put` (`event-2026-11-02-furqan-yc-rewrite`, `event-2026-11-02-furqan-combined-sketch`, `event-2026-11-17-furqan-call`, `note-2026-11-04-morfiply-eval-package`); 12-11 transcript linked in `event-2026-12-11-furqan-three-options`.
- [x] Duplicate Artur contact merged into `memory/founders/contact-artur-goremykin.md` (`scope: private`).
- [x] **All 167 live vault atoms (`114` `memory/` + `53` `staging/`) converted to compact English & linked via `links:`** (remaining Cyrillic limited to `raw/` paths, `aliases:`, and short verbatim quotes; `HOT.md` updated to 2026-12-22).
- [x] **All 53 staged atoms reviewed & accepted into `memory/`** (`167/167` indexed, `staging/` empty, `sb check` 0 errors / 0 warnings; fixed broken `src` path on `value-2026-12-13-standing-claims-rules`). Next: optionally generate `memory/experiment-engine/tried-methods.md` via `sb registry`.
- [ ] **Owner sanity-check of 17 already-accepted sensitive atoms in `memory/`** (`scope: private`, `decision`, `commitment` entered during earlier batch import).
- [ ] **Decide domain routing for `memory/inbox/`:** move project-specific events out of `inbox` only if desired (`cana-school-film`, `emaktab-requirements-audit`, `rattle-postponed`, `pyvrp-twsoft-port`).
- [ ] **Check `env` completeness when migrating future experiment logs** and configure embeddings for hybrid retrieval (`--embed`).
