# Plugin Specification

Version 0.3.1 · Companion to `MANIFESTO.md` §7. Changes in 0.3.1: executing plugins declare
`permissions` + `license`; `intake` declares `emits` and `extraction` (cloud extraction refused by
default); cards declare `domains:` (explicit domain routing) and may set `allow_invariant: false`;
pack fragments live at `schemas/entities/<pack>/*.json` and may never redefine a type; a threat
model for hostile packs is part of the spec (§11).

## 1. Philosophy

> The loop is fixed. Everything else plugs in.

The core (the loop, the ladder, the memory model) is small and versioned like a constitution.
All domain knowledge, sources, verification methods, and ranking behavior live in **plugins** —
self-contained folders anyone can write, share, and install without touching the core.

Design rules:

1. **Declarative-first.** A plugin is Markdown + JSON Schema by default. Code is optional and
   only needed for connectors/verifiers/intakes that actually execute something.
2. **Explicit failure policy.** Breaking plugins degrade loudly or not at all — see §6. Silent
   fallback to defaults is allowed only where a wrong verdict cannot result from it.
3. **Side-effect-free by default.** Only `connector`, `verifier` and `intake` plugins may touch
   the outside world; they declare it in the manifest (`executes: true`) **and declare their
   blast radius** (`permissions`). Intake is read-first: it files raw material into Tier R and
   routes everything it extracts through `staging/`.
4. **Human-auditable.** Every plugin's behavior is readable as text before it is ever executed.
5. **A plugin cannot raise its own epistemic standing.** `emits` is a whitelist, and `verified` is
   never on it.

## 2. Plugin types and hook points

Hooks are named after the loop **stage they implement**. A bound plugin is the stage's executor;
the core default is the fallback, not the other way around.

| Type | Contributes | Hook (stage) | Default failure policy | May execute code |
|---|---|---|---|---|
| `domain-card` | evidence rules, trusted sources, verification criteria, default depth, volatility defaults, `domains:` routing, taxonomy | `question` — the card's context is **run-scoped**: loaded at QUESTION, its source ranks govern GATHER, its criteria govern VERIFY, its volatility defaults govern WRITE-BACK | fail-closed | no |
| `connector` | how to fetch a kind of source (web, API, local logs, DB) — **executes** GATHER for its source type | `gather` | fail-closed | yes (declared) |
| `verifier` | how to run a kind of test (live-site probe, benchmark, cross-check ≥ N sources) — **executes** VERIFY for its claim type | `verify` | fail-closed | yes (declared) |
| `distiller` | how to reduce a raw trajectory into protocol items; `emits` whitelist | `distill` | fail-open | no |
| `retention` | expiry policy: stability classes, re-check intervals, archive rules | `writeback` | fail-open | no |
| `retriever` | embedding model, chunking, ranking backend for a domain | `retrieve` | fail-open **only with the deterministic core fallback (FTS5 / ripgrep)**; without it → fail-closed | config only |
| `intake` | passive event receivers (email, CRM, messengers): dumb-file-first into Tier R, extraction async; `emits` ⊆ {seed, observed, commitment}; `extraction: local \| cloud \| none` | events (not a loop stage) | fail-open | yes (declared) |
| `surface` | how humans view memory (Obsidian Bases views, CLI reports, MCP bindings) | presentation only (no hook) | fail-open | no |

## 3. Layout

```
plugins/
  <type>s/                    # domains/ · connectors/ · verifiers/ · distillers/ · intakes/ · retentions/ · retrievers/ · surfaces/
    <plugin-name>/
      plugin.json             # manifest (validated against schemas/plugin.schema.json)
      card.md                 # the plugin body — instructions/config consumed by the agent or tools
      scripts/                # optional; executables named <hook> (no extension/interpreter), only for connectors/verifiers/intakes
      tests/                  # optional but encouraged
```

## 4. Manifest

`plugin.json`, validated by `schemas/plugin.schema.json`:

```json
{
  "name": "sanctions-fact-check",
  "type": "domain-card",
  "version": "0.3.1",
  "core": ">=0.3 <0.4",
  "hooks": ["question"],
  "failure_policy": "fail-closed",
  "description": "Evidence rules for sanctions/legal fact-checking research",
  "provenance": "docs/PRIOR-ART.md#hierarchy-of-evidence"
}
```

An executing plugin must also declare `permissions` and `license`; an intake must declare
`emits` and `extraction`:

```json
{
  "name": "email-imap",
  "type": "intake",
  "version": "0.1.0",
  "core": ">=0.3 <0.4",
  "hooks": ["events"],
  "failure_policy": "fail-open",
  "description": "Polls one IMAP mailbox; files letters into raw/email and stages observed atoms",
  "executes": true,
  "permissions": { "network": ["imap.example.com"], "shell": false,
                   "paths": ["raw/email", "staging/"] },
  "emits": ["observed", "commitment"],
  "extraction": "local",
  "license": "PolyForm-Noncommercial-1.0.0"
}
```

Rules:

- `name`: lowercase, hyphenated, unique within its type folder.
- `core`: semver range of the methodology core this plugin was written against. A loader warns on
  mismatch and refuses on hard breakage (major-version boundary).
- `hooks`: optional; defaults per type (see §2). Stage names: `question`, `retrieve`, `gather`,
  `verify`, `distill`, `writeback`; intake binds `events`. A plugin binds only hooks of its own
  type (enforced by `sb check`). A domain card's distillation requirements travel inside its
  card text, consumed via the run-scoped context — not as a foreign hook binding.
- `failure_policy`: optional; defaults per type (§2). `fail-closed` means: on plugin failure the
  loop degrades loudly — confidence is capped and the verdict marked `degraded`, or the run halts
  on high-stakes tasks. `fail-open` means: fall back to core defaults with a warning. `intake`
  must be fail-open: a dead mailbox cannot stop the working memory.
- `permissions`: required whenever `executes: true`. `network` (bool or host list), `shell`
  (bool), `paths` (list). Declaration is mandatory and enforced at spawn: the child env is an
  allowlist (secrets, `HOME`, `SB_*` dropped) and on macOS hook scripts run under `sandbox-exec`
  (writes denied outside `paths`, `$HOME` reads denied except the vault, network denied unless
  `network: true`; host allowlists are enforced in-process by `http_post_json`). A pack install
  must never mean "run unknown code with an unstated blast radius".
- **Verifier receipt contract**: `sb hook <verifier-plugin> verify <atom-ref> [args…]` where the
  plugin has `type: verifier` and `executes: true`. On exit 0 a receipt is written to
  `.sb/state.db` (`verify_receipts`) binding the verifier name, exit code, output hash and the
  atom's normalized content hash; `sb accept --confirm-verified` requires a matching passing
  receipt from a verifier plugin that still exists. Any edit to the staged file invalidates it.
- `emits`: required for `intake`/`distiller`; a subset of {seed, observed, commitment, synthesis}.
  `verified` is not representable — a plugin cannot mint a verdict.
- `extraction`: required for `intake`. `local` runs extraction on this machine; `cloud` sends
  content to an LLM provider and is refused by default because third-party PII would leave the
  machine (MANIFESTO §6.6). `none` = dumb filing only.
- Plugins are discovered by globbing `plugins/**/plugin.json` and validating each manifest.

## 5. The `card.md` body

A card is a Markdown document with two parts:

1. **Frontmatter config** (machine-readable, schema-checked per type).
2. **Instructions** (prose — injected into the agent's context when the hook fires; for
   `domain-card`, the config part stays active for the whole run).

Domain-card frontmatter — the routing fields are load-bearing:

```yaml
---
name: sanctions-fact-check
type: domain-card
domains: [compliance]          # memory domains this card governs (explicit, not guessed)
default_depth: L2
stability_default: volatile    # the default for protocols in this domain
recheck_days: 90
allow_invariant: false         # a card can forbid "this never rots"
verifier: sanctions-probe      # optional: pin the ONLY verifier plugin whose receipts
                               # this domain accepts (enforced at VERIFY and accept)
applies_to: [sanctions, export-control, watchlist]
trusted_sources:
  - {id: ofac-sdn, rank: 1, url: "https://ofac.treasury.gov/…"}
---
```

`domains:` is how the indexer and `check` know which evidence contract governs a memory domain.
Without it, a protocol has no stability default and no source hierarchy — `check` warns about a
protocol whose domain has no card.

`verifier:` (optional) pins the domain's evidence source of last resort: when set, a `cls:
verified` atom in this domain is only accepted with a passing receipt from that exact verifier
plugin — a receipt from any other installed verifier is ignored (`ops::has_passing_receipt`),
and the loop's VERIFY stage enforces the same pin for cited atoms. Leave it unset to accept a
receipt from any installed verifier.

## 6. Lifecycle and failure handling

1. **Discover**: glob `plugins/**/plugin.json`, validate manifests.
2. **Load**: parse `card.md` (config + instructions).
3. **Bind**: stage hooks are wired; `domain-card` config is merged into run-scoped context
   (core defaults ← plugin defaults ← `sb.yaml` at the vault root — versioned, optional ←
   `.sb/config.yaml` — machine-local, gitignored, per-machine overrides only).
4. **Run**: the loop executes; plugins never call each other directly (no hidden dependency
   graph). Unattended and intake products land in `staging/` for review (MANIFESTO §9.3) instead
   of writing Tier A directly.
5. **On failure**:
   - `fail-open` types → core defaults + visible warning; the run continues.
   - `fail-closed` types → the run **degrades loudly**: confidence is capped and the verdict
     marked `degraded`; on high-stakes tasks (declared by the domain card or the user) the run
     halts instead of answering on a broken evidence contract.
   - `connector` nuance: one failed source (a single API 503 among three) degrades confidence;
     the run halts only when **all** trusted connectors of the domain are unavailable.
6. **Never silent**: a skipped or degraded plugin is always reported in the answer's trail.

## 7. Retriever index contract

A `retriever` plugin owns the index but must honor it as a cache with a version:

- the index stores its `index_version`, embedding model id and dimension;
- switching the model or chunking strategy **triggers a full re-index** of Tier A — never a hot
  swap, never mixed-model vectors;
- after re-index, the golden-set evaluation (see `docs/VECTOR-STORE.md` §7) must pass before the
  new index replaces the old one.

The core fallback for retrieval is deterministic and always available: full-text search (FTS5 with
porter + trigram tokenizers) and ripgrep over the Markdown. A `retriever` plugin may be `fail-open`
only because this fallback exists — a broken embedding path must degrade to keyword search with a
visible warning, never to silence; a retriever that removes the fallback must declare
`fail-closed`.

## 8. Packs

Users install scenarios, not five folders. A **pack** is a meta-manifest bundling everything a
scenario needs:

```
packs/crm-lite/
  pack.json        # { "pack": "crm-lite", "version": "0.1.0",
                   #   "installs": ["plugins/domains/crm-lite", "plugins/intakes/email-imap",
                   #                "schemas/entities/crm/*.json", "surfaces/obsidian-crm"] }
  ...              # the bundled folders, exactly in the layout above
```

Entity types travel as fragments under `schemas/entities/<pack>/*.json`:

```json
{ "types": { "contact": { "class": "observed", "mutability": "current",
                          "defaults": { "status": "active", "stability": "volatile" },
                          "required": ["name"] } } }
```

`sb install packs/crm-lite` (later: `@community/crm-lite` from a registry) copies the bundle,
merges its fragments into the registry, and runs `sb doctor` + the smoke test. **A fragment may
never redefine an existing type**: a collision is a hard error, not a merge — otherwise a pack can
silently change the meaning of core memory. A pack never patches the core — if it needs that, it
is a core proposal (§10).

## 9. Write your first plugin (10 minutes)

Want SB to cover a new area — say, apartment rental research in Tashkent?

1. `mkdir -p plugins/domains/rental-tashkent`
2. Copy `templates/domain-card.md` → `plugins/domains/rental-tashkent/card.md`; fill it in:
   `domains: [rental-tashkent]`, what counts as evidence (listings are claims, not facts; a
   verdict needs a call or a visit), trusted sources, default depth (L2: cross-check ≥ 2 listings
   before believing a price), stability classes (prices: volatile, re-check in 7 days,
   `allow_invariant: false`).
3. Create `plugin.json` per §4 with `"type": "domain-card"`.
4. Validate: `sb check .` (manifest + frontmatter validation).
5. Done. No core changes, no fork. Share the folder — that's the whole install.

## 10. Versioning and evolution

- The **core** (`MANIFESTO.md` + this spec + schemas) is semver'd. Major bump = breaking change to
  plugin authors; the changelog must include a migration note.
  **0.3 → 0.3.1**: executing plugins add `permissions` + `license`; intake adds `emits` +
  `extraction`; cards add `domains:` (and optionally `allow_invariant: false`); pack fragments
  move to `schemas/entities/<pack>/*.json`. Existing domain cards only need `domains:`.
  **0.2 → 0.3**: unified spec — `intake` type and Packs added; atom envelope keys moved to
  `docs/ENVELOPE.md` (sparse: `conf`, `env`, `due`, `from`, `src`, `local`, `cls`).
  **0.1 → 0.2 migration**: rename hook ids in manifests — `on_question`→`question`,
  `on_retrieve`→`retrieve`, `before_gather`→`gather`, `before_experiment`→`verify`,
  `after_evidence`→`distill`, `on_writeback`→`writeback`; optionally set `failure_policy`.
- **Plugins** evolve independently; a `domain-card` edit is the normal way the methodology grows
  (double-loop: the loop rewriting its own rules).
- **Methodology proposals** live as protocols too: a proposed core change is filed as an
  `open`-status protocol with evidence, so even the constitution changes through the loop.

## 11. Threat model — the hostile pack

A friendly domain pack tests whether the design is *usable*; a hostile pack tests whether the
gates *hold*. The full walkthrough is in `docs/DESIGN-JOURNAL.md` §12; the rules it produced:

| Attack | Rule that stops it | Enforced by |
|---|---|---|
| Plugin files `cls: verified` on an event | `verified` reserved for protocols; class upgrades rejected | `check` (envelope) |
| Distiller/intake emits `verified` | `emits` whitelist; `producer` + `verified` rejected | `check` (manifest + atom) |
| Author declares `invariant` to buy permanent L0 | `basis` required; card `allow_invariant: false` | `check` |
| Protocol scope-creeps a neighbouring question | applicability: every `parameters` key supplied and equal at L0 | `search --l0`, `hit` |
| Pack ships code with no stated blast radius | `permissions` + `license` mandatory for `executes: true` | `check` (manifest) |
| Pack redefines a core type | fragment collision is a hard error | registry load |
| Card masquerades as memory / wins the graph boost | cards in a separate table, not in the atom graph | indexer |
| Staging bypass (background write straight to Tier A) | `staging/` never indexed; `verified` never auto-accepts | indexer, §9.3 |
| Clone launders inherited evidence into confidence | `inherited` list; a clone cannot close L0 without its own parameters | `check` (warn), L0 gate |
| Registry rows retrieved as memory | `atom: false` types never indexed | indexer |
| Malformed frontmatter silently drops a field | strict parser: malformed = hard error | parser, `check` |
| Two agents race the same (id, version) | duplicate filing rejected; next free version required | `check` |

The lesson: every gate that matters had to be moved from prose into code, and the hostile pack
found exactly the places where it was still prose.
