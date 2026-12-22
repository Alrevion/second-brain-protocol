<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/assets/logo-dark.svg">
    <source media="(prefers-color-scheme: light)" srcset="docs/assets/logo-light.svg">
    <img alt="SBP — Second Brain Protocol" src="docs/assets/logo-dark.svg" width="96" height="96">
  </picture>
</p>

<h1 align="center">SBP — Second Brain Protocol</h1>

<p align="center">
  <strong>Reusable, auditable experimental memory for AI agents.</strong><br>
  One pure-Rust binary (<code>sb</code>) · MCP server · Markdown + Git · FTS5 + vector RRF · strict epistemic gates.
</p>

<p align="center">
  <img alt="Version 0.4.7" src="https://img.shields.io/badge/version-0.4.7-F59E0B?style=flat-square&labelColor=18181B">
  <img alt="Rust" src="https://img.shields.io/badge/runtime-Rust-F4F4F5?style=flat-square&labelColor=18181B">
  <img alt="MCP" src="https://img.shields.io/badge/interface-MCP%20%2B%20CLI-2DD4BF?style=flat-square&labelColor=18181B">
  <a href="LICENSE"><img alt="License PolyForm Noncommercial 1.0.0" src="https://img.shields.io/badge/license-PolyForm--NC--1.0.0-A1A1AA?style=flat-square&labelColor=18181B"></a>
</p>

---

One loop, any domain. Ask "how does EduPortal actually work in Uzbekistan?" and the agent runs a
real experiment and files a protocol. Next month, the same protocol is cloned for Kazakhstan —
method inherited, evidence marked unverified until re-checked, parameters swapped. Ask "why did we
decline the Acme pilot?" and memory answers as an explicitly labeled own record. The system
remembers **which methods worked, which failed, and why** — so an engine (or a person) never
re-pays for knowledge it already bought.

> **The idea in one line:** The unit of memory is not a note and not a transcript — it is the
> **protocol of a conducted experiment**: question → method → evidence → verdict → what it changes.

## How the loop works

```mermaid
flowchart LR
    H["HOT.md (Tier 0)"] --> Q["ask / search"]
    Q -->|"fresh verified + params match"| L0["L0 hit (state.db counter)"]
    Q -->|"miss / expired / drift"| ESC["ESCALATE (run-log)"]
    ESC --> W["capture / promote / distill"]
    W --> ST["staging/ (quarantine)"]
    ST -->|"accept (verified needs review)"| M["memory/<domain>/ (Tier A)"]
    M --> IDX["index (FTS5 + links + vectors)"]
    IDX --> Q
```

## Quick start

```bash
cargo install --path rust        # builds and installs the `sb` binary
sb init my-vault
cd my-vault
sb capture "maybe compliance tooling is a better wedge than a pilot"
sb index .
sb search "compliance wedge" --limit 5
sb promote <seed-id> "would anyone pay for compliance tooling?"
sb audit .            # validity queue, staging backlog, over-run suspects
sb check .            # write-back gate over the vault
```

### Connect to any AI agent (MCP)

Generate a ready-to-paste MCP snippet pointing at your vault:

```bash
sb mcp-config my-vault
```

```json
{
  "mcpServers": {
    "sb": {
      "command": "/path/to/sb",
      "args": ["serve", "/path/to/my-vault"]
    }
  }
}
```

Paste it into Claude Code, Claude Desktop, Cursor, Codex, or any stdio MCP client.
Agents get **18 gated tools**:

- **Read & gates:** `ask`, `search`, `show`, `neighbors`, `impact`, `hit`, `registry`, `find_plugin`, `audit`, `check`, `doctor`
- **Write & loop:** `capture`, `put`, `promote`, `accept`, `run`, `distill`, `index`

`install` and `hook` are deliberately **CLI-only** so an agent cannot install packs or execute
binaries over MCP.

### Search, download & install plugins / packs

Built-in plugin search reads the official **[Alrevion/sb-registry](https://github.com/Alrevion/sb-registry)**
catalog by default (cached 24h in `~/.sb/registry-index.json`; no extra setup). AI agents can also
query the read-only MCP tool `find_plugin` (compact 1-line rows; `install` stays CLI-only):

```bash
sb plugins search math
sb plugins search compliance --no-exec
sb plugins search math --include-community   # opt-in unverified topic:sbp-plugin repos
sb plugins info formula-verifier
sb install formula-verifier                 # bare ID (official) or <owner>/<id>, --registry <name>
sb plugins publish ./my-pack --repo https://github.com/you/sb-pack-foo --url https://...tar.gz --archive my-pack.tar.gz
sb install ./packs/my-pack
sb install github:owner/sb-pack-example@v0.1.0
sb install https://github.com/Alrevion/second-brain-protocol/releases/latest/download/sb-pack-experiment-engine.tar.gz
sb install https://example.com/pack.tar.gz --sha256 <64-hex-digest>
```

Web catalog: https://alrevion.github.io/sb-registry/ · Teams can add private catalogs via
`registries:` in `sb.yaml` (`official` stays first unless `registries_replace: true`; ambiguous
IDs require `--registry <name>` or `<owner>/<id>`). `sb plugins publish` defaults to dry-run and
uses your local `gh` CLI only when `--submit` is passed (never stores tokens).

Archives are extracted to a temp directory (preserving executable `+x` bits), checked against
symlinks, hardlinks, path traversal, and size/entry limits, and validated against
`schemas/plugin.schema.json` + the vault registry before anything is copied (fail-closed; never
auto-executed).

### Working in this repo

Demo examples live in `examples/` (not indexed unless explicitly included):

```bash
sb index . --include examples
sb search "eduportal push notifications" --limit 3
sb search "Петров Телеграм" --limit 3         # trigram channel (Cyrillic)
sb search "eduportal" --l0 --param country=UZ --param platform=eduportal.example
sb hit exp-eduportal-uz-01 --param country=UZ --param platform=eduportal.example
sb neighbors exp-eduportal-uz-01 --depth 2
sb search "sanctions" --cards                 # domain-card selection
sb gen-docs . --check                         # docs ↔ schema drift gate
cargo test --manifest-path rust/Cargo.toml    # gate suite + golden set
```

### Optional semantic layer & config

FTS5 (`porter` + `trigram`) works out of the box with zero configuration. Add vector embeddings
with pure-Rust cosine similarity fused into RRF (no external `sqlite-vec` extension needed):

```bash
export SB_EMBED_URL=http://localhost:11434        # Ollama (local); or OPENAI_API_KEY for cloud
sb index . --embed    # stores float32 vectors in .sb/index.db (`vec_cache` + `chunk_vectors`)
                      # without a provider configured, stays FTS-only (porter + trigram)
```

- Atoms with `local: true` never go to a cloud embedding provider and are hidden from
  `search` / `show` / `neighbors` unless the session passes `--local`.
- `scope: private|work|client:<id>` filters inclusively.
- Optional vault config lives in `sb.yaml` (versioned) and `.sb/config.yaml` (machine-local
  override): `scope`, `stale_days`, `hook_timeout_secs`, `search_limit`, `default_depth*`,
  `embed_url`, `embed_model`, `allow_cloud_embed`, `mcp_allow_confirm`, `auto_update`
  (`auto` | `notify` | `off`, default `auto`).
- Default schemas are embedded inside the `sb` binary, so `sb init` works anywhere after
  `cargo install`. All CLI commands accept `--root <vault>` and reject unknown flags.
- **Auto-update (CLI-only, never MCP):** `sb` checks GitHub Releases at most once per 24h on normal
  CLI commands (skipping `serve`, `mcp-config`, `gen-docs`, `CI`, and cargo `/target/` builds),
  verifies `SHA256SUMS.txt` strictly, and atomically replaces the binary. Run `sb update [--check]
  [--force]` manually anytime, or set `SB_NO_UPDATE=1` / `auto_update: notify|off`.

## Vault layout

```
vault/
  HOT.md           # optional Tier 0 hot profile (read directly, never indexed)
  memory/          # Tier A — the ONLY directory indexed by default
    <domain>/      # protocols, micro-notes, decisions, contacts, events, seeds …
  raw/             # Tier R — raw evidence: transcripts, logs, letters (never indexed)
  staging/         # flat review queue staging/<file>.md (never indexed; audit/check scan recursively)
  plugins/         # domain cards (plugins/**/card.md + plugin.json) and other plugins
  templates/       # blank templates
  schemas/         # schemas + pack fragments (schemas/entities/<pack>/*.json)
  sb.yaml          # optional versioned vault config
  .sb/             # gitignored: index.db (rebuildable) + state.db (counters, run-log) + config.yaml
```

## The epistemic contract in one table

| Rule | Enforced by |
|---|---|
| Only `protocol` can carry `cls: verified`; `verified` or decisive verdict requires `conf` | `check`, `accept`, schema |
| L0 exit = verified + decisive verdict + not shadowed + fresh + every `parameters` key supplied and equal | `search --l0`, `hit` |
| Own records (`decision`, `value`, `commitment`, `observed`) answer only with `--own`, labeled | `hit` |
| Seeds/syntheses never close L0; promotion is computed from `protocol.from` (seed file untouched) | model, `hit` |
| Volatile expires by `recheck` (or `due` for commitments); env-bound needs `env`; invariant needs `basis` (or `src` for observed); cards may set `allow_invariant: false` | `check` |
| Shadowing (same id, higher version) and `supersedes:` revision are computed at index time — files are never edited | indexer |
| `staging/` is never indexed; `put` emits sparse envelopes (omits defaults and `title == H1`), requires a domain card (except `inbox`), blocks cross-tree stem/ID collisions, validates local `src`, checks broken refs and monotonic `local`/`scope` propagation over `from`, and routes non-private `seed`/`observed`/CRM atoms straight to `memory/` while staging `verified` and personal records; `accept` requires `status: done`, decisive verdict, evidence, and `confirm_verified` for `verified`, plus `confirm_personal` for personal records (optionally CLI-only via `mcp_allow_confirm: false`); `--verify-urls` checks external URLs with Wayback Machine fallback (`src_archive` stores snapshots); `indexer` rejects/evicts any invalid file bypassing `sb` and indexes `wiki`, `from`, `link`, `supersedes`, and bipartite `src` edges | `put`, `check`, `accept`, `audit`, indexer |
| Registry/dashboard projections (`atom: false`) are never indexed | indexer |
| Malformed frontmatter or config is a hard error, never a silent drop | strict parser, `check` |

## Repository map

| Path | What it is |
|---|---|
| `docs/MANIFESTO.md` | The methodology core (constitution): loop, depth ladder, regulator, memory model, push contour, enforcement. Start here. |
| `docs/ENVELOPE.md` | Sparse atom envelope, applicability contract, supersession, type/field tables **generated** from `schemas/` by `sb gen-docs`. |
| `docs/VECTOR-STORE.md` | Semantic layer: allowlist, dual FTS (porter + trigram), RRF + bounded graph boost, index/state split, L0 gate, golden set. |
| `docs/PLUGIN-SPEC.md` | Extending the methodology without forking: plugin types, manifests (`permissions`, `emits`, `extraction`), packs, threat model. |
| `docs/DESIGN-JOURNAL.md` | Experiment journal: CRM walkthrough, founder-os pack, hostile-pack attack log, verdict. |
| `docs/PRIOR-ART.md` | Concepts we build on (ReasoningBank, Graphiti, Adaptive-RAG, CBR, …). |
| `docs/assets/` | Logo SVGs (`logo-dark.svg`, `logo-light.svg`) and GitHub social preview (`social-preview.png`). |
| `docs/diagrams/` | Visual business logic (draw.io; EN + RU). |
| `schemas/` | Machine contracts: `envelope.schema.json`, `type-registry.json`, `plugin.schema.json`. |
| `templates/` | Sparse fill-in templates: protocol, micro-note, domain card, method registry. |
| `plugins/` | Example plugins: domain cards (`experiment-engine`, `sanctions-fact-check`, `school-platforms`). Cards are configuration, indexed separately, never memory hits. |
| `examples/` | Illustrative v0.4.0 atoms: protocol, clone, micro/synthesis, decision, commitment, event, contact. Not indexed unless `--include examples`. |
| `rust/` | Pure-Rust reference runtime: one `sb` binary (`init · capture · put · promote · accept · index · search · show · neighbors · impact · hit · run · registry · audit · check · doctor · serve · mcp-config · distill · install · hook · gen-docs`) + library crate (`rusqlite`, `serde`, `regex`, `sha2`, `ureq`). |
| `rust/tests/` | Gate suite (92 tests: CLI flows, search gates, hostile pack, golden retrieval), fixture vault, and golden set. |

## Status / roadmap

- **M0** — methodology, specs, schemas, templates, reference CLI implementing all gates, gate + golden tests, docs-sync generator. ✅
- **M1** — MCP server (`sb serve` + `mcp-config`), sandboxed `sb hook` (native executables, hard timeout, TLS, env scrub), `sb doctor`, `ask` facade, `sb.yaml` / `.sb/config.yaml`, semver `core` checks, typed links + `neighbors`, gated `accept`. ✅
- **M2** — local and remote pack install (`sb install` from dir / `github:` / HTTPS `.tar.gz` with SHA-256 + traversal/symlink checks), local distiller presets (`sb distill`). ✅
- **M3** — official plugin registry (`Alrevion/sb-registry`) with built-in CLI search (`sb plugins search|info`), bare-ID `sb install <id>`, and read-only MCP `find_plugin`. ✅
- Deferred by design (`docs/MANIFESTO.md` §15): `sb sleep`, `sb agenda`, `mounts:`, procedural loop, channel auth, duplicate-merge UI.

## Contributing & License

Contributions welcome — see [CONTRIBUTING.md](CONTRIBUTING.md).
Licensed under the **PolyForm Noncommercial License 1.0.0** (`Copyright (c) 2026 Alrevion`) — see
[LICENSE](LICENSE). Commercial use requires a separate paid commercial license from Alrevion —
see [COMMERCIAL-LICENSE.md](COMMERCIAL-LICENSE.md) (`team@alrevion.com`). Prior releases
(`v0.4.0`–`v0.4.2`) remain under the MIT License attached to them.
