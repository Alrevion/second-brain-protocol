# Changelog

All notable changes to the **SB — Second Brain Protocol** are documented here.
The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/) and
versions follow [Semantic Versioning](https://semver.org/).

## [0.4.10] - 2026-12-29

Follow-up patch over v0.4.9: one UX trap and two VERIFY-stage holes found in
review.

### Added
- **`abandon` loop stage** (`sb run --ask <id> --stage abandon [--result "…"]`,
  MCP `run` with `stage: "abandon"`): closes a loop that will not be finished —
  no dummy stages needed. An abandoned session no longer gates `sb distill`
  (auto-binding skips it), refuses further stage advances, and the distill
  refusal message now points at the abandon escape hatch.

### Fixed
- **VERIFY can no longer be carried by a fabricated reference** (`facade::advance`):
  every non-URL token in `--refs` must resolve to a real file or atom under the
  vault — a made-up id is refused (`no such file or atom exists under the
  vault`) instead of silently satisfying the artifact check. URLs count as
  checkable external citations.
- **VERIFY honors the domain card's `verifier:` pin**: a receipt for a cited
  atom must come from the pinned verifier of the atom's own domain (same rule
  `accept` enforces), not from any installed verifier.
- **Docs**: `verifier:` documented in `templates/domain-card.md` and
  `docs/PLUGIN-SPEC.md` (§5 domain cards).

## [0.4.9] - 2026-12-28

Security-closing patch over the v0.4.8 gates: five bypass paths found in review
are shut fail-closed.

### Fixed
- **`$HOME` is now denied even when the vault lives outside home**
  (`sandbox::os_profile`): the macOS SBPL profile always emits
  `deny file-read* (subpath $HOME)` unless the vault root *is* `$HOME`, and only
  carves out `(allow file-read* (subpath vault))` when the vault sits inside
  home. `$HOME` is canonicalized the same way as the vault root, so symlink
  aliasing cannot dodge the deny. A plugin pointed at a `/tmp`/external-disk
  vault can no longer read `~/.ssh` or `~/.aws`.
- **Verifier receipts are bound to pre-run content** (`sandbox::cmd_hook`): the
  verify-target hash is computed BEFORE the hook spawns and re-checked after it
  exits. A verifier with write access to `staging/` that amends the atom
  mid-verification now fails with `verify target changed while the verifier ran`
  and records no receipt, instead of minting a PASSED receipt over amended
  content.
- **Domain cards can pin their verifier** (`verifier:` in
  `plugins/domains/<domain>/card.md`): `accept` for `cls: verified` in that
  domain only counts receipts issued by the pinned plugin — a lightweight
  verifier from another domain can no longer launder an atom through the gate.
- **Loop stages check reality, not wording** (`facade::advance`): VERIFY must
  cite what was checked and every cited atom (staging/memory) must carry a
  passing verifier receipt; WRITE-BACK refuses atoms older than the loop
  (`started_unix` on `ask_sessions`, with automatic migration for existing
  state files); `sb distill` without `--ask` auto-binds to the newest still-open
  loop, so omitting `--ask` no longer bypasses the stage gate.
- **Backticked prose is not evidence** (`model::has_evidence`): a backticked
  span counts as grounded only when it names a concrete artifact — a path
  (`/`), a dotted file/domain token without spaces, or an `sb …` invocation.
  "`I checked it`" no longer passes the evidence gate.

## [0.4.8] - 2026-12-28

Gates over prompts hardening: default-safe MCP confirmation, grounded evidence,
verifier receipts, code-gated loop stages, real sandbox containment, structured
distillation, and the env-bound applicability fix.

### Fixed
- **Env-bound protocols no longer close L0 when the caller omits `--env`**
  (`model::l0_blockers`): every pinned env key must be supplied AND equal, same contract as
  declared `parameters`; missing keys are hard blockers (`env 'k=v' not supplied`), mismatches
  stay `env drift: k`. (hostile t15)
- `Config::default().mcp_allow_confirm` is now `false` — an MCP agent can never
  self-confirm `verified`/`personal` atoms unless the vault owner opts in explicitly.
- `model::has_evidence` now requires grounded evidence: frontmatter `src` or an
  `## Evidence` block citing a URL, `[[atom]]`, vault path (`raw/…`), labelled reference
  (`command:`/`verifier:`/`receipt:`/`src:`), or backticked artifact. Self-asserted prose alone
  is refused.

### Added
- **Verification receipts** (`verify_receipts` in `.sb/state.db`): a successful
  `sb hook <verifier-plugin> verify <atom-ref>` (exit 0, `type: verifier`) records a receipt
  bound to the atom's normalized content hash. `sb accept --confirm-verified` now requires a
  matching passing receipt from a verifier plugin that still exists; post-verify edits
  invalidate it.
- **Code-gated loop stages** (`ask_sessions` in `.sb/state.db`): on an L0 miss `facade::ask`
  opens a loop session `ask-<id>` at stage REGULATOR and prints the next command. Stage
  progression is enforced by code via `sb run --ask <id> --stage <stage> --result "…"`
  (and MCP `run` with `ask`/`stage`/`result`): REGULATOR (must declare L1–L4 + why) →
  GATHER (must cite a source) → VERIFY (must record works/fails/partial) → DISTILL →
  WRITE-BACK (must reference a filed atom). `sb distill --ask <id>` refuses until VERIFY is
  recorded.
- **OS-level sandbox** (macOS `sandbox-exec`): hook processes now run under an SBPL profile that
  denies writes outside declared `permissions.paths`, hides `$HOME` except the vault, and fails
  closed on network unless `permissions.network: true`. Plugin env is scrubbed to an allowlist
  (`PATH`, `LANG`, `LC_ALL`, `LC_CTYPE`, `TERM`, `TMPDIR`, Windows basics) — all secrets, `HOME`
  and `SB_*` state are dropped instead of a 3-key denylist.
- **Structured distillation**: the core distiller parses headings and markers into `## 2.
  Hypothesis & falsification`, method steps, evidence, observed verdict signals, failures, and
  `## 6. Delta`; numeric-signal summary added.
- `rust/tests/v048.rs` (receipts, loop stages, sandbox containment, structured distillation)
  and hostile t15/t16.

## [0.4.7] - 2026-12-22

Hardened plugin ecosystem: `sb plugins publish`, `<owner>/<id>` namespaces, multi-registry
`registries:` config, and quarantined `topic:sbp-plugin` discovery.

### Added
- `rust/src/plugins_reg.rs`:
  - **`sb plugins publish <dir>`**: validates the pack fail-closed (`pack::validate_pack_dir`),
    derives namespaced `<owner>/<pack>` from `--repo`, rejects non-`https://` URLs and secret-like
    tokens, computes real SHA-256 from `--archive`, defaults to dry-run, and delegates optional
    `--submit` to the user's already-authenticated `gh` CLI (never stores tokens or auto-merges).
  - **Namespaces `<owner>/<id>`** with strict charset validation and anti-impersonation owner
    checks; bare IDs stay reserved for `verified: true` official entries in `sb-registry`.
  - **Multi-registry `registries:`** in `sb.yaml` / `.sb/config.yaml` (HTTPS-only; `official`
    stays first unless `registries_replace: true`; `[registry]` label on multi-registry search
    rows; ambiguous IDs refused on `install`/`info` unless `--registry` or `<owner>/<id>` is
    specified; per-registry fail-open warning).
  - **Quarantined `--include-community`** option (CLI + MCP `find_plugin`): fetches sibling
    `discovered.json` (`topic:sbp-plugin`), strips control characters, truncates descriptions to
    180 chars, marks `verified=false`, and blocks silent bare-ID installs.
- `rust/tests/v047.rs`: tests namespace validation, multi-registry labeling & ambiguity refusal,
  `discovered.json` sanitization, and `sb plugins publish` dry-run / secret / HTTP guards.

## [0.4.6] - 2026-12-22

Built-in plugin registry search (`Alrevion/sb-registry`), bare-ID install, executable bit
preservation, and `accept --domain` frontmatter fix.

### Added
- `rust/src/plugins_reg.rs`: built-in client reading `https://raw.githubusercontent.com/Alrevion/sb-registry/main/index.json`
  by default (24h cache in `~/.sb/registry-index.json`, stale-cache offline fallback,
  `SB_REGISTRY_URL` override).
- CLI `sb plugins search <query> [--type ...] [--license ...] [--no-exec] [--limit N] [--refresh]`
  and `sb plugins info <id>`.
- `sb install <plugin-id> [vault]`: resolves bare plugin IDs from the registry, picks the matching
  platform archive (or `any`), and enforces its pinned SHA-256 digest.
- 18th MCP tool `find_plugin` (read-only; compact 1-line projection).
- `rust/tests/v046.rs`: covers registry search/filters/info, bare-ID install with `+x` exec bit
  preservation, `/releases/latest/download/` SHA-256 check, and `accept --domain` frontmatter update.

### Fixed
- `rust/src/pack.rs`: preserve Unix executable permissions (`0o755`) when extracting `.tar.gz`
  archives and copying pack trees so verifier hooks run without manual `chmod +x`.
- `rust/src/pack.rs`: auto-check sibling `SHA256SUMS.txt` on `/releases/latest/download/` URLs as
  well as `/releases/download/`.
- `rust/src/ops.rs`: `sb accept --domain` now rewrites `domain:` inside the moved atom's
  frontmatter instead of leaving the previous domain.

## [0.4.5] - 2026-12-22

Remote plugin/pack downloads (SHA-256 verified, traversal-safe), fixed macOS release builds, and
PolyForm Noncommercial 1.0.0 licensing.

### Added
- `rust/src/pack.rs`: `sb install` now supports local directories, HTTPS `.tar.gz`/`.tgz` archives
  (`--sha256 <hex>` + automatic sibling `SHA256SUMS.txt` check on GitHub Releases), and
  `github:<owner>/<repo>[@<ref>][#<subpath>]` using pure-Rust `flate2` (`miniz_oxide`) + `tar`.
  Strictly rejects symlinks, hardlinks, device nodes, absolute paths, `..` traversal, and tar
  bombs before copying into the vault (fail-closed).
- `COMMERCIAL-LICENSE.md`: commercial licensing terms and contact (`team@alrevion.com`,
  https://alrevion.com) for **Alrevion**.
- `.github/workflows/release.yml`: added `packs` job publishing downloadable
  `sb-pack-*.tar.gz` archives alongside binaries and `SHA256SUMS.txt`.
- `rust/tests/pack_remote.rs`: mock-HTTP tests covering remote install, SHA-256 match/mismatch,
  traversal refusal, symlink refusal, and insecure `http://` refusal.

### Changed
- License switched from MIT to **PolyForm Noncommercial License 1.0.0** (`Copyright (c) 2026
  Alrevion`) in `LICENSE`, `rust/Cargo.toml`, `README.md`, and `docs/PLUGIN-SPEC.md` example.
  Previously published releases (`v0.4.0`–`v0.4.2`) remain under their attached MIT License.
- `.github/workflows/release.yml`: consolidated macOS release builds onto `macos-15`
  (building both `aarch64-apple-darwin` and `x86_64-apple-darwin`) with `timeout-minutes: 30` to
  eliminate the `macos-latest` runner acquisition cancellation that blocked `v0.4.4`.

## [0.4.4] - 2026-12-22

Pure-Rust self-update with SHA-256 verification and cross-platform GitHub Release binaries.

### Added
- `rust/src/update.rs` (`sb update [--check] [--force]`, CLI-only, never exposed over MCP):
  - Checks `Alrevion/second-brain-protocol` GitHub Releases at most once per 24h (cached in
    `~/.sb/update-check.json`, 3s timeout, silent on offline/rate-limit).
  - Strictly verifies `SHA256SUMS.txt` (SHA-256 fail-closed), HTTPS-only URLs (localhost allowed
    only when `SB_UPDATE_API` is overridden for tests), executable magic bytes, and atomic
    same-directory replacement (with Windows `.old` swap cleanup).
  - Skips `serve` (MCP stdio), `mcp-config`, `gen-docs`, `update`, `CI`, and cargo `/target/` dev
    builds.
  - Controlled via `auto_update: auto|notify|off` in `sb.yaml`/`.sb/config.yaml` (default `auto`)
    or env `SB_AUTO_UPDATE` / `SB_NO_UPDATE=1`.
- `.github/workflows/release.yml`: builds prebuilt binaries for macOS (arm64/x64), Linux (x64),
  and Windows (x64) on `v*` tags, generates `SHA256SUMS.txt`, and publishes the GitHub Release.
- `rust/tests/update.rs`: mock-HTTP tests covering semver, checksum verification, atomic swap,
  and fail-closed tamper refusal.

## [0.4.3] - 2026-12-22

Graph indexing completeness, recursive staging audit, CLI safety, cross-tree collision checks,
embedded schemas, and optional human-only MCP confirmation mode.

### Fixed
- **Frontmatter `links:` indexed in SQLite graph (`rust/src/store.rs`):** `index_vault` now emits
  `kind = 'link'` edges for frontmatter `links:` (previously only body `[[wiki-links]]`, `from`,
  and `supersedes` were indexed). Rebuilds `links` cleanly on re-index so removed edges vanish.
- **Recursive `staging/` scan in `sb audit` (`rust/src/audit.rs`):** walks subdirectories under
  `staging/` (matching `find_staged` and `sb check`) instead of counting only top-level files.
- **No stray `.sb/` creation in read-only commands (`rust/src/store.rs`, `search.rs`, `audit.rs`,
  `check.rs`, `ops.rs`):** added `open_index_readonly` so `search`, `show`, `neighbors`, `impact`,
  `registry`, `audit`, `check`, and `hit` fail cleanly instead of creating `.sb/` in arbitrary
  directories.
- **Strict CLI flag validation (`rust/src/main.rs`):** per-command allowlists reject unknown flags
  instead of silently consuming positional arguments; missing flag values fail loudly.

### Added
- **Automatic bipartite `src` edges (`kind = 'src'`):** `store.rs` connects each atom to its
  normalized `src` provenance entries (`raw/...` paths and exact URLs). `neighbors --kind src`
  walks atom -> provenance -> sibling atoms (respecting `local`/`scope`), and `impact` accepts a
  `raw/...` or URL provenance reference to show affected atoms and verified protocols.
- **Deduplicated `impact` counts:** merges multiple edge kinds between the same pair (e.g.
  `[from, wiki]`) and counts unique dependent atoms.
- **Smart `shares src` isolation hint in `put` / `accept`:** names existing atoms in `memory/` or
  `staging/` that share provenance when a new atom has no graph links.
- **Cross-tree stem/ID collision gate (`ops.rs`, `check.rs`):** `put`/`accept` refuse duplicate
  filename stems or `(id, version)` across `memory/**` and `staging/**`; `check` warns on existing
  collisions.
- **Uniform `--root <vault>` override** across CLI commands.
- **Optional `src_archive` envelope field** (`schemas/envelope.schema.json`, `put`, `docs/ENVELOPE.md`)
  for preserving Wayback Machine archive snapshot URLs.
- **Embedded default schemas (`include_str!`):** `sb init`, `sb doctor`, and `model::load` fall back
  to built-in schemas when running from `cargo install` outside a repo checkout.
- **Human-only confirmation config (`mcp_allow_confirm: false`):** lets `sb.yaml` / `.sb/config.yaml`
  keep `confirm_verified` / `confirm_personal` strictly CLI-only.
- **Cross-domain mechanism transfer radar (zero overhead when unused):**
  - `sb registry <domain>` appends `## Candidate mechanisms (untested here)` listing non-shadowed
    `tags: [mechanism]` atoms in or linked to `<domain>`.
  - Optional `watch_for: [...]` list on domain cards (`card.md`): `sb put` prints a 1-line
    `TRANSFER HINT:` when a new atom matches another domain's `watch_for` terms.

### Changed
- Standardized flat `staging/<file>.md` as canonical layout in docs (readers remain recursive);
  synced `docs/MANIFESTO.md`, `docs/ENVELOPE.md`, and `docs/VECTOR-STORE.md` with `v0.4.1`–`v0.4.3`
  including the canonical compact-English / token-efficiency convention.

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
