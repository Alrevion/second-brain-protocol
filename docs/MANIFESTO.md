# The Second Brain Protocol — Manifesto

Version 0.4.0 · **This file is the single source of truth.** There are no parallel version
documents: experiment journals live in `docs/DESIGN-JOURNAL.md`, machine contracts in `schemas/`
(the ENVELOPE tables are generated from them). Everything domain-specific lives in plugins
(see `docs/PLUGIN-SPEC.md`).

> Changelog: **0.4.0** — the M1/M2 runtime lands: `sb serve` (MCP server over the vault, same
> gates — `ask` is the pull-loop facade as an MCP tool, not a CLI verb), launch-time enforcement
> of declared `permissions` (`sb hook` + the sandbox guard), `sb distill` (trajectory →
> staged draft, never a verdict), `sb install` (local packs, fail-closed per PLUGIN-SPEC §8),
> `sb mcp-config`; `emits` became mandatory for intake/distiller; empty `env: {}` refused;
> schema conditionals match the validator's exemptions (volatile-unless-due/current,
> invariant-unless-observed). The hosted plugin registry is still M3.
> **0.3.1** — applicability contract for L0 (parameters must match); stability
> defaults derive from the domain card, `invariant` requires a `basis`, observations are grounded
> by `src`; two supersession kinds named and both computed; `value`/`synthesis`/`micro` types
> frozen; projections (`atom: false`) never indexed; domain cards carry `domains:` and are
> indexed separately from memory; executing plugins declare `permissions`, intake declares
> `emits` + `extraction`; staging auto-accept policy; `sb audit` (over-run detection) and
> `sb gen-docs --check` (docs cannot drift from schemas); Russian-capable FTS (trigram channel).
> **0.3** — unified the v0.2 engine with the v0.3 sockets: atom envelope (sparse), epistemic
> classes, two contours over one store (pull loop + push/capture), Tier 0 hot profile, events &
> projections, scope/local trust, staging, receipt rule, `sb doctor`, facade (`init/capture/ask`).
> **0.2** — hooks renamed to stage names; three stability classes; git-like protocol versioning;
> recursion guardrails; regulator reorder; enforcement section.

## 1. The problem

Most interaction with AI produces answers that evaporate. Tomorrow, the same question costs the
same tokens, the same search, the same mistakes. Meanwhile the *knowledge bought during a session*
— what was checked, what worked, what failed and why — is scattered across chat logs nobody reads.

A "second brain" made of notes solves storage but not method. Notes accumulate; verdicts don't.
An AI pointed at a pile of notes re-interprets them every time, with no record of *how firmly* each
fact is known, whether it was ever tested, and when it stops being true.

## 2. Thesis

1. **The unit of memory is a protocol of a conducted experiment** — not a note, not a transcript.
2. **Answers are cheap, verdicts are expensive. Store verdicts.**
3. **One loop, any domain.** The loop skeleton is fixed; the domain is a pluggable configuration.
4. **Depth is a budget, not a virtue** — declared explicitly, scaled to stakes.
5. **No experiment without a report.** Whatever the loop runs, it writes back, scaled to depth.
6. **Failure memory ≥ success memory.**
7. **Humans can audit everything.** Memory is Markdown in a git repo, readable without any tool.
8. **Extend by plugin, not by fork.**
9. **Two entries, one store**: active questions (pull) and life happening before questions
   (push: capture, incubation) — with an epistemic class on every atom so they never poison
   each other.
10. **A memory-and-protocol layer, never a monolithic superagent.** SB plugs into any runtime
    (Cursor, Claude Code, Hermes, a human) via MCP and files.

## 3. Two contours, one store

### 3.1 Tier 0 — Hot Profile

Tiny, hard-limited, always-in-context file(s) read BEFORE any retrieval: vault-root `HOT.md`
(global priorities, style, invariants) + one per active domain (`memory/<domain>/HOT.md`). Hard
caps — **2200 chars global / 1375 per domain** (Hermes's shipped tuning; revisit from our own
usage data) — enforced by `check`; overflow fails loudly, never silently truncated. Not an indexed
atom — the scanner excludes `**/HOT.md`; the agent reads it directly. Lives in git.

### 3.2 Pull contour — the loop (fixed skeleton)

```
  QUESTION ──► RETRIEVE ──┬─ hit? ─yes─► WRITE-BACK(counter) ──► ANSWER (L0)
   (parse,       (memory  │
    domain)       first)  no
                            ▼
                       REGULATOR ──► GATHER ──► VERIFY ──► DISTILL ──► WRITE-BACK ──► ANSWER
                       (declare     (world:    (test:    (raw →      (protocol      (with
                        ceiling      sources,   local     protocol)   filed,          links,
                        L1–L4 +      people,    exper-                validity,       confidence,
                        why)         internet)  iment)                versions)       level)
```

Stage invariants:

| Stage | Always | Never |
|---|---|---|
| QUESTION | parse + route to a domain (hook `question`); the ceiling is NOT declared here — RETRIEVE runs unconditionally first | start searching the world before memory |
| RETRIEVE | search memory before the world (vector + keyword + links); on a fresh confident hit → **de-escalate to L0** | re-buy knowledge the base already holds |
| REGULATOR (memory miss only) | declare the preliminary ceiling L1–L4 + why (novelty → stakes → verifiability) | run an undeclared experiment |
| GATHER | record provenance for every source | cite without a link/path |
| VERIFY (L3: real test; L1–L2: source cross-check) | state what would count as a positive/negative result | call an untested claim "verified" |
| DISTILL | separate the reusable lesson from the raw trace | index raw transcripts |
| WRITE-BACK | file a record at **every** depth — including the L0 usage counter; set validity | leave the loop without a record |
| ANSWER | confidence + links to protocols + declared depth | answer without memory trail |

**Short-circuit rule, two tiers.** For *external claims about the world*, only a fresh
`verified` protocol closes L0. For *own records* (`decision`, `value`, and direct queries over
own `commitment` / `observed`), memory IS the primary source: the answer exits immediately,
explicitly labeled with its class, never masquerading as verified. "Why did we decline?" reads
the decision; it does not GATHER the internet for it.

**Applicability contract — a protocol answers its own question, not its neighbours.** An L0 exit
requires class + freshness + **applicability**: every key declared in the protocol's `parameters`
must be supplied and equal (`sb hit --param country=UZ`). A verified "push notifications are
flaky in UZ" cannot close "are they flaky on Android 14 in December 2026" — the question is
narrower than the protocol, so the protocol is a source for an L1/L2 run, not an answer. The gate
enforces the mechanical part; the agent must still judge that the question falls inside the
protocol's declared question. Evidence inherited through `from` lineage is listed in `inherited`
and stays unverified until re-checked under the new parameters: a clone inherits method, not
confidence.

**Escalation is a bus, not a branch.** Any stage may emit `escalate(+1, reason)` — sources
contradict at GATHER, confidence drops at VERIFY, the retriever falls back at RETRIEVE
(connectors work at GATHER). Escalation always carries a reason and re-enters the loop at
QUESTION with a re-declared level. The run context survives escalation: sources gathered so far
are reused, never re-fetched. Escalation from L4 is impossible — the ceiling exit is
`unresolved`: return to the user with the contradiction documented.

### 3.3 Push contour — capture & incubation

Life produces material before any question: a quote, an insight, a screenshot, a client event.

```
CAPTURE ──► LINK ──► INCUBATE ──► SYNTHESIS ──► PROMOTION
```

- **CAPTURE**: zero friction — `sb capture "…"` or any plain `.md` without frontmatter inside
  `memory/` is silently a `seed` (see §6 envelope). No regulator, no gates.
- **LINK & INCUBATE**: seeds are indexed (Tier A) but class-isolated; the graph channel collides
  them with each other and with protocols. A seed that sits unborn is surfaced by `sb audit`.
- **SYNTHESIS**: seeds + protocols may be combined into `synthesis` drafts — ideas, strategies,
  analogies. `synthesis` is class `seed`: no verdict is demanded from material that has not
  matured, and it can never close L0.
- **PROMOTION** is the only door from push to pull: a ripened idea becomes a QUESTION
  (`sb promote <seed> "question"` writes a staged protocol skeleton), and the resulting protocol
  carries `from: [seed-…]` + `inherited: [seed-…]`. The seed itself never becomes a verdict —
  and it is never edited: "promoted" is the computed inverse of `from`, not a status flip.

## 4. The depth ladder

| Level | What the agent does | Example | Write-back |
|---|---|---|---|
| **L0** | Answer from memory (fresh verified hit that is *applicable*, or own-record hit per §3.2) | "why did we decline?" | usage counter (`hit`) |
| **L1** | Quick check: 1–3 sources | "how to cook fried eggs" | run-log line in `.sb/state.db` (mandatory) · `micro` note optional |
| **L2** | Recon: multi-source, cross-check, contradiction scan | "how is X related to sanctions" | short protocol |
| **L3** | Full experiment: actually conduct the test | "verify how EduPortal behaves" | full protocol |
| **L4** | Decompose: too big for one protocol/run; sub-questions each run their own loop | "assess migration of all schools" | parent + child protocols |

A `micro` note is class `observed` — it records that a quick check happened; it never closes L0.

## 5. The regulator

Depth is a function of three factors, evaluated in this order:

1. **Novelty** — is a confident, applicable verdict already in memory? (no → depth ↑)
2. **Stakes** — cost of a wrong answer, plus whether the user explicitly asked for real
   verification. Low stakes without an explicit verification request → L1, full stop.
3. **Verifiability** — locally testable → experiments beat sources; externally defined → sources
   beat experiments.

**Test-cost gate — immediately before L3, never an escalation trigger.** An expensive or
irreversible test never *pulls* a low-stakes question into L3. The gate reads: *is the test cheap
and reversible — or is its budget explicitly approved?* No → L2, or ask the user. Yes → L3, with
the budget declared in the protocol.

**Anti-overthinking clause**: a declared level is a ceiling — finishing below it early is a
success; over-running it is a defect. The clause is only real if somebody reads the run-log:
`sb audit` lists declared-L3/L4 runs that filed no reference (over-run suspects), together with
the L0 hit distribution. The regulator is calibrated by its own outcomes, not by faith.

**Recursion guardrails (L4)**, baked into the core: decomposition depth ≤ 2; ≤ 7 children per
level; stop as soon as a sub-question fits one protocol; the parent is not done without synthesis
+ links to every child.

## 6. Memory model

### 6.1 Tiers

| Tier | Content | Indexed | Who reads it |
|---|---|---|---|
| **0 — Hot** | `HOT.md` profiles: priorities, style, invariants | never — read directly, always in context | agent, before anything |
| **A — Distilled** | atoms of all classes (see §6.2) | **yes** — one atom = one vector | agent, on every question |
| **R — Raw** | transcripts, logs, screenshots, letters | **never** — only linked from Tier A; git holds text and links, binaries → LFS | humans and agents on demand |

`staging/` is not a tier: it is the review queue for unattended writes, never indexed.

### 6.2 Atom envelope & epistemic classes

Every Tier A atom is an envelope (sparse field table: `docs/ENVELOPE.md`; machine contract:
`schemas/envelope.schema.json` + `schemas/type-registry.json`). The frozen epistemic classes:

| Class | Types that carry it | Behavior in the loop |
|---|---|---|
| `seed` | seed, synthesis | indexed for association & synthesis; never closes L0 |
| `observed` | event, micro, contact, company, deal | fact-of-observation with provenance; events are invariant records, current-state types (contact, company, deal) default volatile and are audited by mtime/recheck |
| `commitment` | commitment | expires by `due`; surfaces in digests |
| `value` / `decision` | value, decision | no VERIFY — participates as an agent constraint; revised via supersession |
| `verified` | protocol (L2–L4) | the only class that closes L0 (for external claims), and only when fresh + applicable |

Classes and types are different axes: the class is the epistemic standing, the type is the
schema. A new class is a core (constitution) change; new types are pack fragments. A `cls:`
override may only deviate downward — `verified` is reserved for protocols and is never reachable
from the write path of a plugin.

### 6.3 Events & projections

Events are append-only and immutable (protocols, obs, filed commitments). Projections are views
over events: registries and dashboards are fully generated (`sb registry`) and carry
`atom: false` — they are **never indexed**, because their rows duplicate the protocols they
summarize. Contact/deal cards are **hybrid files** — frontmatter + a human-edited free block on
top, the auto-generated event summary strictly below a `<!-- generated -->` marker (rebuilt by
tooling from M2; until then the file is hand-maintained, the manual part is what survives). Cards are current state, events are history; conflicts
surface as review flags, never silent overwrites.

Domain cards (`plugins/**/card.md`) are configuration, not memory: indexed in a separate `cards`
table for card selection, never returned as memory hits.

### 6.4 Fact validity (three stability classes)

`stability: invariant | env-bound | volatile` — invariant never expires; env-bound carries an
`env` fingerprint object and is invalidated when the environment drifts; volatile carries
`recheck` (calendar). Expired or drifted facts are down-ranked (×0.5) and flagged, never silently
trusted. "A measured result does not rot" is true *only within its declared environment*.

Guards against write-side optimism (a memory that poisons itself at write time cannot be rescued
at read time):

- the default comes from the **domain card** (`stability_default`), not from the author's mood;
- `invariant` requires a one-line `basis` (why it cannot rot) — except `observed` atoms, whose
  invariance is grounded by `src`;
- a domain card may set `allow_invariant: false` (prices, sanctions status);
- `volatile` requires `recheck` unless the atom expires by `due` (commitments) or is a
  current-state card (audited by `sb audit`, not by a calendar);
- `sb check` fails a protocol that inherits a card default it does not honour.

### 6.5 Versioning, immutability, concurrency

A re-run of the same question with a tweak produces the **next version of the same protocol**
(same id — the filename stem minus a trailing `-vN` — bumped `version`, non-empty `changes[]`),
running the same path; the declared changes are the diff. Version files are immutable once filed:
a duplicate (id, version) filing is rejected — an agent racing another files the next free version
and declares the sibling in its `changes[]`.

Two supersession mechanisms, both **computed at index time, never file edits**:

- **version shadowing** — same id, a higher filed version exists;
- **explicit revision** — a newer atom declares `supersedes: <old-id>` (decisions, values, or a
  protocol whose question itself changed).

The older atom is marked `shadowed`, leaves default search, and is visible with `--history`; the
file is never touched, so immutability holds.

Concurrent edits to `current` cards: humans edit cards, agents append events; where a card is a
view over events, the event log wins. A conflict is a review flag, never a silent overwrite.

### 6.6 Scope & trust

`scope: private | work | client:<id>` partitions the vault; `local: true` means the atom never
leaves this machine through SB tooling — no cloud embeddings, and search/show hide it unless the
session itself is marked local. Intake content is untrusted: quoted and linked, never executed;
extraction from it never emits `verified`.

**Extraction is a trust boundary too.** `local: true` gates embeddings, not reasoning: an intake
plugin that sends third-party letters to a cloud LLM leaks PII at extraction time. Therefore every
`intake` manifest declares `extraction: local | cloud | none`, and `cloud` is refused by default —
a pack that needs it must say so and say why. `scope: private` is a filter, not an ACL: full
access control is a deployment concern, out of the format's scope.

### 6.7 Identity & living cards

`aliases` on contact/company atoms are identity hints, not keys. Resolution: exact alias match →
link; ambiguous match → the atom is filed with a `possible_duplicate` review flag. **Merge is
always a reviewed act with provenance — never automatic.** A wrong merge is worse than a
duplicate: it silently fuses two people's histories, and no retrieval gate can undo it.

## 7. Extensibility: core + plugins

Hooks are named after the loop stages they implement — a bound plugin **is** the stage executor;
the core default is the fallback:

| Plugin type | Contributes | Hook (stage) | Failure policy | Executes |
|---|---|---|---|---|
| `domain-card` | evidence rules, trusted sources, default depth, volatility defaults, domain mapping — **run-scoped context** | `question` | fail-closed | no |
| `connector` | fetches a source type | `gather` | fail-closed* | yes |
| `verifier` | runs a kind of test | `verify` | fail-closed | yes |
| `distiller` | trajectory → protocol items; `emits` whitelist | `distill` | fail-open | no |
| `retention` | stability classes, re-check intervals, archive rules | `writeback` | fail-open | no |
| `retriever` | embedding model, chunking, backend | `retrieve` | fail-open** | config only |
| `intake` | passive event receivers (email, CRM, messengers) — dumb-file-first into Tier R, extraction async; `emits` ⊆ {seed, observed, commitment}; declares `extraction` | events | fail-open | yes |
| `surface` | how humans view memory (Obsidian Bases views, CLI reports, MCP bindings) | presentation only | fail-open | no |

\* a connector halts the run only when **all** trusted domain connectors are down; one failed
source degrades confidence. \*\* fail-open only because the deterministic core fallback exists
(FTS5 / ripgrep).

- **Fail-closed** types degrade loudly: confidence capped, verdict marked `degraded`, or — on
  high-stakes tasks — the run halts. A silently confident verdict on a broken evidence contract
  is the worst failure mode.
- **Executing plugins declare `permissions`** (`network`, `shell`, `paths`) and a license in the
  manifest. Declaration is mandatory from day one; sandbox enforcement arrives with the M1
  runtime. "Install a pack" must never be "run unknown code with no stated blast radius".
- **Packs** (`packs/<name>/pack.json`) bundle plugins + entity fragments + surfaces for
  one-command install — users install scenarios, not five folders.
- Full contract, walkthrough, migration notes: `docs/PLUGIN-SPEC.md`.

The methodology itself evolves by editing cards — a second-order loop: the loop that rewrites the
loop.

## 8. Semantic layer

Tier A is embedded — one atom = one vector, metadata filters, hybrid retrieval: full-text with
**two tokenizers** (porter for Latin morphology, trigram for Cyrillic and substring recall) plus
vectors, fused by RRF, plus a bounded additive link-graph boost that hubs cannot win. Latest
versions only by default. Raw tier never embedded. Storage split: rebuildable `.sb/index.db` +
persistent `.sb/state.db` (counters, run-log). Full design: `docs/VECTOR-STORE.md`.

## 9. Enforcement — gates over prompts

The loop is executed by an existing AI agent via instructions + MCP tools; its exits are enforced
by code:

1. **Answer gate** — an answer leaves the loop only with a trail: (a) an L0 memory hit registered
   via `sb hit` **after the gate passes** (class + freshness + applicability), (b) a filed
   protocol/micro-note (L2–L4), or (c) a run-log entry for declared-L1 answers. Own-record answers
   exit with the class label and provenance and require an explicit `--own`. Seeds never exit.
2. **Write-back gate** — `sb put` (closed JSON/MCP write gate, `additionalProperties: false`)
   and `sb check` accept an atom only if the expanded frontmatter validates against
   `schemas/envelope.schema.json` + the type registry (verdict ⇒ conf, volatile ⇒ recheck unless
   due/current, env-bound ⇒ env + domain card `env_required`, invariant ⇒ basis or observed,
   version > 1 ⇒ non-empty `changes[]`, duplicate stem or `(id, version)` rejected across
   `memory/**` and `staging/**`, class upgrades rejected, plugin producers never verified, local
   `src` verified offline, broken `from`/`links`/`supersedes` rejected, monotonic `local`/`scope`
   type-property propagation enforced over `from`). `store::index_vault` re-validates every atom at
   index time, skipping/evicting invalid direct writes. Optional `--verify-urls` checks external
   URLs with Wayback Machine fallback (`src_archive` stores snapshots). **Receipt rule**: a write is
   confirmed only after the tool response is checked AND the stored artifact re-read — "I remembered"
   without a verified artifact is a process defect.
3. **Staging & confirmation tracks** — flat `staging/<file>.md` is the canonical quarantine layout
   (readers walk recursively). `put` auto-accepts non-private `seed`, `event`, `micro`, `synthesis`,
   `contact`, `company`, and `deal` atoms straight to `memory/<domain>/` + re-indexes; `cls: verified`
   protocols always stage and require `status: done`, a decisive verdict, **grounded** evidence
   (frontmatter `src`, or an `## Evidence` block citing a URL / `[[atom]]` / `raw/…` path /
   `command:`/`verifier:`/`receipt:` reference — self-asserted prose is refused), a passing
   **verifier receipt** (`sb hook <verifier-plugin> verify <staged-ref>` exit 0, bound to the
   staged content hash in `.sb/state.db`; any edit invalidates it), and `confirm_verified=true`
   (`--confirm-verified`); `decision`, `value`, `commitment`, and `scope: private` records always
   stage for `confirm_personal=true` (`--confirm-personal`). MCP confirmation is refused by
   default (`mcp_allow_confirm: false`); setting `mcp_allow_confirm: true` in
   `sb.yaml`/`.sb/config.yaml` is the only way to let an agent confirm. `verified` never
   auto-accepts.
3b. **Loop stage gate** — an L0 miss creates a code-gated ask session (`ask-<id>`); REGULATOR →
   GATHER → VERIFY → DISTILL → WRITE-BACK progression lives in `.sb/state.db` and is advanced only
   through `sb run --ask <id> --stage <stage> --result "…"` (CLI or MCP `run`). Out-of-order
   stages, a REGULATOR without an L1–L4 ceiling + why, a GATHER without a source, a VERIFY without
   a decisive outcome, a WRITE-BACK without a filed atom, and `sb distill --ask <id>` before
   VERIFY are all refused by code. ABANDON (`sb run --ask <id> --stage abandon`) closes a loop
   that will not be finished — no dummy stages — and an abandoned session never gates
   `sb distill` again. ABANDON is deliberately agent-reachable through MCP: distill only stages an
   unverified draft (verdict unresolved, producer-marked), and the unbypassable gate for
   `verified` is accept — verifier receipts, domain `verifier:` pins, and
   `mcp_allow_confirm: false`.
3c. **Hook containment** — verifier/hook scripts run with an allowlisted env (all secrets, `HOME`
   and `SB_*` dropped) and, on macOS, under `sandbox-exec`: writes denied outside declared
   `permissions.paths`, `$HOME` reads denied except the vault, network denied unless
   `permissions.network: true` (host allowlists are enforced in-process by `http_post_json` and
   fail closed for spawned scripts).
4. **CI check** — `sb check` catches unparseable frontmatter, drifted fields, broken manifests,
   registry collisions, concurrent version conflicts, expired volatile facts, stale indexes;
   `sb gen-docs --check` catches documentation drift from the schemas; `tests/` carries the gate
   suite and a golden retrieval set. On a clean checkout (no `.sb/`) drift alarms are skipped with
   a notice; for full coverage: `sb index . && sb check .`.
5. **Audit** — `sb audit` reads the run-log and the validity queue: expired facts, shadowed
   versions, staging backlog, stale seeds, over-run suspects, L0 hit distribution, domains with no
   evidence contract. The double loop needs a dashboard, not a promise.

A standalone orchestrator hard-driving the state machine is a later option for autonomous batch
runs (overnight engine sweeps) — it would reuse the same gates, templates, and plugins.

## 10. Worked scenarios

**EduPortal UZ → KZ**: L3 experiment → protocol filed with `parameters: {country: UZ}` → next
month, clone for KZ: method and pitfalls inherited, inherited evidence marked
`inherited/unverified` until confirmed independent of the changed parameters; the comparison note
shows what is universal vs country-specific. The KZ clone cannot close L0 until `country=KZ` is
supplied and the evidence re-checked.

**Experiment Engine**: every run is a trajectory; the distiller fills `method` / `transfer` fields; the
registry (`sb registry experiment-engine`) aggregates method → verdict → protocol — the engine queries
"what was already tried" **first, at L0/L1**, and memorized failures are mandatory rows. L3 is the
escalation when the registry has no row, not the default. See `plugins/domains/experiment-engine/card.md`.

**CRM pack**: intake files letters as `observed` events; commitments carry `due`; deals are
current-state cards over event history; decisions ("why we said no") constrain the agent. Identity
resolution is alias-match + reviewed merge (§6.7); PII-bearing intake declares local extraction
(§6.6). See `docs/DESIGN-JOURNAL.md` for the walkthrough and the hostile-pack test.

## 11. Prior art

ReasoningBank (failure-aware strategy memory), Graphiti/Zep (fact validity windows),
Adaptive-RAG + thinking budgets (depth routing), Case-Based Reasoning (4R reuse), AI Scientist
(autonomous experiment loop), evidence-based medicine (evidence hierarchies), PDCA/OODA/double-loop,
Zettelkasten/PARA (human layer), Hermes (Tier 0 discipline, staging, receipt rule). Full table:
`docs/PRIOR-ART.md`.

## 12. What we claim as ours

No component is invented from scratch — and nothing like the whole exists. The claim is the
**integration**: one fixed loop with declared depth (L0–L4) and a regulator · epistemic classes
over one store · an applicability contract that stops claim-scope creep · push and pull contours
with a single promotion door · depth-scaled mandatory write-back · validity windows with
write-side guards · human-readable auditable Markdown memory · plugin-based universality ·
sparse-on-disk, compact-in-context delivery.

## 13. Principles

1. Memory first: never answer from the world what memory already knows with confidence.
2. Declare the ceiling — after the memory miss, not before the search.
3. No experiment without a report; no report without provenance; no "remembered" without a receipt.
4. Raw is archived, never indexed; distilled is indexed, never bloated.
5. Facts expire (three stability classes); history is kept; supersession over deletion.
6. Failure memory is an asset, never garbage.
7. Markdown + git + open schemas: no lock-in, any agent, any human.
8. Extend by plugin, not by fork.
9. Depth is a budget: stop early below the ceiling; never over-run it.
10. Class discipline: only `verified` closes L0 for external claims; own records answer as
    themselves, labeled.
11. Events are immutable; projections are views; conflicts are flags, not overwrites.
12. Store deviations on disk, serve compactness in context.
13. Gates beat prompts: the loop's exits are enforced by code.
14. A memory hit is not an answer until it is applicable: class + freshness + parameters.
15. Plugins declare their blast radius before they execute.
16. SB is a memory layer, never a superagent.

## 14. Facade & positioning

`sb init` (vault skeleton with embedded default schemas) · `sb capture "…"` (zero-friction push) ·
`sb put` (closed validated write gate) · `sb ask "…"` (the loop, run by the agent via MCP — not a
CLI verb) · `sb neighbors` / `sb impact` (typed graph & reverse blast-radius over `wiki`, `from`,
`link`, `supersedes`, and bipartite `src` edges) · `sb show` / `sb audit` (inspection and
double-loop metrics) · `sb doctor` (environment + smoke test). All CLI commands accept
`--root <vault>`, reject unknown flags, and keep read-only commands strictly side-effect free (no
auto-created `.sb/`). Canonical `memory/` style is compact, telegraphic English (`ENVELOPE.md` §9).
Positioning: **the first agent-native second brain with epistemic hygiene** — raw ideas, working
CRM and verified facts live in one Markdown repository and do not poison each other. SB sits next
to Obsidian/Cursor/Hermes as their verifiable memory, not instead of them.

## 15. Reserved & deferred (by design)

| Item | Revisit when |
|---|---|
| `sb sleep` / consolidate (bundle compression, orphaned seeds, contradiction scan, validity queue) | after ~1 month of real push-layer usage |
| `sb agenda` / tick (read-only digest over state.db + validity) | first "I forgot to ask" incident |
| sandboxed enforcement of `permissions:` (declaration is mandatory now) | M1 runtime |
| multi-vault overlays (`mounts:` in sb.yaml) | a second vault actually exists |
| procedural loop (3+ similar runs → propose a method via staging) | recurring pattern observed in real usage |
| channel auth (session-vs-profile, Telegram/CLI/IDE) | multi-channel deployment |
| `sb mcp-config` generator | with the M1 MCP server |
| duplicate-merge UI (resolution is policy-complete, tooling is not) | first real duplicate in a CRM pack |
| product packaging (role scenarios, self-host vs cloud, comparison pages) | after the prototype survives a month |
