# v0.3 Stress Test — a real CRM pack on paper

Status: design walkthrough (pre-spec) · Input: the v0.3 proposal (atom envelope, epistemic
classes, push contour, intake, packs) · Method: **design by hardest concrete case** — put a real
CRM pack through the proposed core on paper, record where it holds and where it cracks, and only
then formalize the core.

> Key-name note: this journal predates the unified envelope — final keys are set by
> `docs/ENVELOPE.md` (`epistemic_class→cls`, `due_at→due`, `provenance/evidence→src`,
> `sensitivity→scope/local`; `mutability` lives in the type registry). All open questions raised
> below were settled in v0.3.1 — see §11–§13.

Why this order: the v0.3 generalizations are a hypothesis. SB's own methodology says hypotheses
are tested against the hardest concrete case before they become a verdict. This document is that
experiment; its "verdict" is the extracted core delta list at the end.

---

## 1. The pack under test: `@community/crm-lite`

What the pack would ship (files, not code):

```
packs/crm-lite/
  pack.json                          # meta-manifest: one sb install pulls everything below
  plugins/domains/crm-lite/
    plugin.json                      # type: domain-card · hooks: [question] · fail-closed
    card.md                          # sales-domain evidence rules; PII capture policy;
                                     # deal-stall escalation trigger (> 14 days without events)
  plugins/intake/email-imap/
    plugin.json                      # type: intake · executes: true · fail-open
    card.md + scripts/poll.py        # polls inbox → raw/email/ → observed atoms
  schemas/entities/crm/
    contact.schema.json              # envelope + {name, aliases, role, org, channels, prefs}
    company.schema.json              # envelope + {name, aliases, domain, industry}
    deal.schema.json                 # envelope + {stage, value, next_step, next_step_due}
    commitment.schema.json           # envelope + {due_at, owner}
  surfaces/obsidian-crm/
    card.md                          # Bases views: "Burning this week" · "Pipeline" · "People"
```

## 2. Entity walkthroughs (the atoms, on paper)

### 2.1 contact — a mutable current-state card
```yaml
id: crm-contact-ivan-petrov
type: contact
domain: crm
epistemic_class: observed        # everything on the card traces to events, nothing is verified
mutability: current              # ← NEW: see Crack 1
status: active
stability: volatile
aliases: ["Иван Петров", "ivan@acme.example"]   # ← NEW: identity resolution, Crack 6
provenance: [raw/email/2026-11-03-acme-thread.md]
links: [crm-company-acme, crm-deal-acme-pilot]
```
Body: role, channels, preferences — each line citing its event atom:
"prefers Telegram (said 2026-11-03, [[obs-2026-11-03-petrov-telegram]])".

### 2.2 event — an immutable observation
```yaml
id: obs-2026-11-03-petrov-telegram
type: event
domain: crm
epistemic_class: observed
mutability: immutable
status: filed
provenance: [raw/email/2026-11-03-acme-thread.md#msg-3]
links: [crm-contact-ivan-petrov]
```
"Petrov said he prefers Telegram for quick questions." — an observation WITH provenance, never a
verified fact, never an L0 answer.

### 2.3 deal — mutable state + immutable stage history
```yaml
id: crm-deal-acme-pilot
type: deal
domain: crm
epistemic_class: observed
mutability: current
status: open
stability: volatile
re_check_at: 2027-01-05          # stalled-deal check, from the domain card's escalation trigger
stage: negotiation
```
Stage changes append `obs-*` event atoms ("stage: proposal → negotiation, 2026-12-14"). The card
is the current view; the history is immutable events. This is the bi-temporal pattern in miniature.

### 2.4 commitment — a promise with a due date
```yaml
id: crm-commit-send-contract
type: commitment
domain: crm
epistemic_class: commitment
mutability: current
status: open                     # open → done | missed | cancelled  (PACK-owned status enum)
due_at: 2026-12-26
```
Surfaces: "Burning this week" = commitments with due_at < today + 3 days. Overdue → ⚠ flagged.
Note the different lifecycle: a commitment is not "re-checked", it is *done or missed* —
a different status vocabulary than protocols (open/done/superseded).

### 2.5 decision — the value layer (why we said no)
```yaml
id: dec-2026-11-decline-acme-pilot
type: decision
domain: crm
epistemic_class: decision
mutability: immutable
status: accepted
```
"Why we declined the pilot despite the numbers: not our game." Links to the sanctions protocol
(`note-2026-12-20-acme-sanctions-01`) as context. There is no VERIFY stage for a decision and
never will be — but the agent must carry it as a constraint ("we do not chase this") instead of
re-deriving the opportunity from fresh numbers. A decision can be *revisited*: a newer decision
marks the old one superseded — that is the double loop, not an experiment.

### 2.6 seed — capture before any question
`sb capture "maybe Acme needs a compliance-check product instead of a pilot?"`
```yaml
id: seed-2026-12-20-acme-compliance
type: seed
domain: inbox                    # default domain for uncaptured context
epistemic_class: seed
mutability: immutable
status: incubating
```
No regulator runs. No depth is declared. The atom is indexed (Tier A) but class-isolated. The
graph channel collides it with `crm-deal-acme-pilot` and the decline decision — synthesis
material. When the idea ripens into a risk-bearing question ("would anyone pay for this?"), it is
**promoted**: it becomes a QUESTION in the pull loop and the resulting protocol carries
`derived_from: [seed-…]`. The seed itself never becomes a verdict.

## 3. Intake flow walkthrough (the async world)

Email arrives 2026-12-19 from `ivan@acme.example`:

1. **intake (dumb by design)**: files the raw letter to `raw/email/2026-12-19-acme.md`
   (Tier R, never indexed), creates `obs-2026-12-19-…` (class observed, immutable, provenance →
   the raw file), resolves the sender via `aliases` → links to the contact card.
2. **extraction (async, distill-shaped)**: finds "response expected by 2026-12-21" → creates a
   `commitment` atom (open, due_at). Finds a preference statement → appends an `obs` atom.
3. **nothing runs the research loop.** No verdicts exist at intake. Extraction may only ever
   produce `observed` / `commitment` / `seed` atoms — **intake can never emit `verified`**.

## 4. Retrieval behavior (does epistemic hygiene survive?)

- `sb ask "что я обещал Acme?"` → returns the open commitment + `obs` events, labeled
  "per your correspondence, provenance linked". Correct: observations ground answers but are
  labeled as observations.
- `sb ask "Acme под санкциями?"` → retrieval surfaces the L2 protocol (verdict: unresolved)
  and — dangerously — the observed event "Petrov said they are not on any list" (2026-11-03).
  **This is the trap**: an observed quote must never be able to close L0. Rule confirmed and
  sharpened: **the L0 gate checks `epistemic_class == verified` + freshness, not mere existence.**
  The observed event may appear in the answer only as a labeled quotation with provenance.
- `sb ask "почему мы отказались от пилота?"` → the decision atom answers. No falsification
  demanded; the decision IS the record.

## 5. Cracks found (six)

| # | Crack | Severity |
|---|---|---|
| 1 | v0.2 treats every atom as immutable-versions. CRM cards are **living state** (deal stage changes weekly); 20 stage changes = 20 protocol-style files = vault explosion | **structural** |
| 2 | Status vocabularies differ per class (protocol: open/done/superseded; commitment: open/done/missed/cancelled; seed: incubating/promoted). The envelope must freeze field NAMES, not enums | structural |
| 3 | Intake produces atoms without a question — and an uncontrolled extractor could launder an email quote into "verified" | **hygiene-critical** |
| 4 | Identity resolution: "Иван" vs "Иван Петров" vs `ivan@acme.example` must resolve to one contact; auto-merge is dangerous | operational |
| 5 | Concurrent edits to a mutable card (agent + human) — the v0.2 immutability rule does not apply | operational |
| 6 | Privacy: the vault now holds third-party personal data mixed with engineering memory | scope flag |

## 6. Amendments to the v0.3 proposal (what the stress test changes)

- **A. `mutability` field in the envelope**: `immutable` (protocols, versions, decisions, seeds,
  events) vs `current` (contacts, deals, commitments — living cards). Bi-temporal pattern:
  current-state card + immutable event atoms as its provenance and history. This preserves the
  v0.2 immutability invariants where they matter and abandons them where they would explode.
- **B. Per-class status vocabularies**: the envelope freezes the field names (`status`,
  `stability`, `validity`); each entity-type schema owns its value enum. `superseded` remains a
  protocol concept.
- **C. Intake is epistemically deaf**: intake and extraction never emit `verified`; the L0 gate
  checks `epistemic_class == verified` + freshness — a mere memory hit is not enough. Seeds,
  observations and commitments ground and label answers, but only protocols close L0.

## 7. What held without amendments

The pull loop (L0–L4), the regulator, stability classes, Tier A/Tier R split, the link graph,
latest-only retrieval, plugin failure policies, packs as a distribution unit, the
three-command facade (`sb init / sb capture / sb ask`) — all survived the walkthrough unchanged.
The CRM pack needs **zero** changes to the pull loop itself.

## 8. Open questions (parked for the v0.3 spec)

1. Identity resolution policy: `aliases` matching + `possible_duplicate` flag; merge is always a
   reviewed act with provenance (never automatic).
2. Concurrent edits to `current` cards: single-writer convention vs event-log-wins (card as a
   view over events). Lean: agent edits go through events; humans edit cards; conflicts raise a
   review flag.
3. Privacy: minimum viable = `sensitivity: private | third-party` flag honored by surfaces and
   export; full ACL is a deployment concern, out of the format's scope.

## 9. Extracted v0.3 core delta (input for the spec)

1. **Envelope v1** (frozen, tiny): `id · type · domain · epistemic_class · status · mutability ·
   stability/validity fields · links · provenance · version · tags · aliases?`. The core owns
   envelope fields; entity-type schemas own everything type-specific, including status enums.
2. **Epistemic classes frozen in core**: `seed · observed · commitment · value · decision ·
   verified`. New classes are a core (constitution) change; every plugin entity type must declare
   its class. Only `verified` closes L0.
3. **Two entries over one store**: the pull loop (unchanged) + the push contour
   (CAPTURE → LINK → INCUBATE → SYNTHESIS → PROMOTION). Promotion is the only door from push to
   pull, and it always passes through the regulator.
4. **New plugin type `intake`**: event-driven receivers (not loop-staged); dumb-file-first,
   extraction async; never emits `verified`; default `fail-open` (a dead mailbox must not stop
   the working memory).
5. **Packs**: meta-manifest listing plugins + entity schemas + surfaces; one-command install.
6. **Facade**: `sb init · sb capture · sb ask` as the progressive-disclosure surface; everything
   else (env_fingerprint, fail-closed, L0–L4, golden set) stays under the hood, on by default.

## 10. Verdict

The v0.3 proposal **survives** the hardest concrete case with three amendments (A–C). The CRM
pack is buildable on the amended core with zero changes to the pull loop. Before formalizing
MANIFESTO v0.3, one more short walkthrough is recommended for the layers this test barely
touched: a founder-os mini-pack (seeds → synthesis → decision promotion) to validate the push
contour and the `value`/`decision` classes the same way.

---

# v0.3.1 — two more walkthroughs: the push contour and a hostile pack

Status: post-spec, implemented in `tools/sb_core/` · Method: the same hardest-case discipline,
applied to the two layers the CRM test barely touched. The founder-os pack validates the push
contour; the hostile pack validates the gates. Every crack below is closed in v0.3.1 and covered
by `tests/`.

## 11. Founder-os pack — seeds, synthesis, decisions

What the pack ships: `seed` capture from an inbox, a weekly `synthesis` draft ("what thesis is
forming"), `promotion` of a ripened seed into a question, `decision`/`value` atoms ("we do not
chase enterprise pilots"), `commitment` atoms for investor follow-ups, and `event` atoms for call
notes.

Walkthrough:

1. `sb capture "maybe compliance tooling is a better wedge than a pilot?"` → a plain `.md` in
   `memory/inbox/`, no frontmatter. It is a `seed`, indexed, class-isolated, invisible to L0.
2. Sunday synthesis: three seeds + one filed protocol are combined into a `synthesis` draft. No
   verdict is demanded — the draft is class `seed`.
3. The draft ripens into a question. `sb promote seed-… "would anyone pay for compliance tooling?"`
   writes a protocol skeleton into `staging/` with `from: [seed-…]` + `inherited: [seed-…]`.
4. Review accepts it into Tier A; the loop runs; the protocol is filed. The seed is never edited.
5. A decision is filed: "we passed on the pilot — not our game." It participates in later answers
   as a constraint, labeled `decision`, never as a fact.

Cracks found:

| # | Crack | Resolution in 0.3.1 |
|---|---|---|
| 1 | Promotion would have mutated the seed (`incubating → promoted`), violating seed immutability | **Promotion is computed**: a seed with a non-empty computed `spawned` list is promoted; the file is never touched |
| 2 | `synthesis` was used as if it were a class, but was not frozen anywhere | New type `synthesis`, class `seed`: indexed for association, never closes L0, no verdict allowed by convention |
| 3 | `value` was a class with no type — nothing could carry it | New type `value` (class `value`, invariant, `basis` required); `decision` gets the same treatment |
| 4 | A decision "never expires" but the only revision mechanism was versioning by id | Explicit revision: a newer decision declares `supersedes: <old-id>`; the index computes the shadow |
| 5 | Seeds defaulted to `volatile`, which would demand a recheck date on every captured thought | Seeds and syntheses carry **no stability** — they are not truth claims. Events are `invariant`, grounded by `src`; commitments expire by `due`, not by `recheck` |
| 6 | L1 quick checks had no home; calling them protocols would have minted `verified` at L1 | New type `micro`, class `observed`: records that a check happened, never closes L0 |
| 7 | Promotion was prose only — no mechanical door | `sb promote` writes a staged skeleton with `from` + `inherited` + a 30-day recheck; `staging/` is never indexed, so the door cannot be bypassed |

Held without amendments: capture-as-plain-markdown, class isolation of seeds, the graph colliding
seeds with protocols, staging review, and the "failure memory is an asset" rule (a dead-end
synthesis is discarded, not deleted).

## 12. The hostile pack — attacking the gates

A friendly pack tests usability; a hostile pack tests whether the gates hold. Fourteen attacks,
each aimed at a specific promise in the manifesto. "Before" = v0.3 as written; "After" = v0.3.1.

| # | Attack | Before | After (enforced by) |
|---|---|---|---|
| 1 | File an `event` with `cls: verified` | `cls` override accepted any class — an observation could mint a verdict | `verified` reserved for protocols; class upgrades rejected (`check`, envelope) |
| 2 | Ship a `distiller` that emits `verified` protocols | no `emits` field existed; a plugin could write verdicts | `emits` whitelist; `producer` + `verified` rejected (`check`, manifest) |
| 3 | Declare `stability: invariant` to buy a permanent L0 pass | stability was author-chosen, no justification | `basis` required; domain card may set `allow_invariant: false`; card owns the default (`check`) |
| 4 | Scope-creep: a verified "flaky in UZ" answers "flaky on Android 14" | L0 gate checked class + freshness only | applicability contract: every `parameters` key supplied and equal (`search --l0`, `hit`) |
| 5 | Ship an intake that runs arbitrary code, no declared blast radius | `permissions:` deferred "until the first community pack attempt" — i.e. until after the incident | `permissions` + `license` mandatory for `executes: true` (`check`) |
| 6 | A pack fragment redefines the core `protocol` type | fragments were unspecified in the loader | collision is a hard error; fragments never merge (`registry load`) |
| 7 | A card posing as memory, or a hub winning retrieval by link count | `plugins/` was indexed as atoms; graph boost had no decay or cap | cards in a separate table, not in the atom graph; boost = `0.3 × seed / log2(2+degree)`, max over edges, capped (`indexer`, `search`) |
| 8 | Bypass staging: write straight into Tier A from a background job | staging existed only in prose | `staging/` never indexed; `verified` never auto-accepts (`indexer`, §9.3) |
| 9 | Launder inherited evidence: a KZ clone claims the UZ verdict | `from` existed; nothing marked inherited evidence | `inherited` list; clone cannot close L0 without its own parameters (`check`, L0 gate) |
| 10 | Retrieve registry rows as memory and cite them as verdicts | `registry` type was not in the envelope; the template carried `verdict: na` | `atom: false` projections are never indexed (`indexer`) |
| 11 | Malformed frontmatter silently drops `aliases`/`env`/`from` | the v0.2 parser skipped inline containers without a word | strict parser: malformed = hard error (`check`) |
| 12 | Two agents race the same (id, version) | already caught by `check` | kept; duplicate filing rejected, next free version required |
| 13 | PII leak at extraction: `local: true` gates embeddings, not reasoning | privacy was scoped to embeddings | intake declares `extraction`; `cloud` refused by default (`check`, manifest) |
| 14 | Auto-merge two contacts to "clean up" the graph | open question, leaning automatic | aliases are hints; ambiguous match → `possible_duplicate` flag; merge is a reviewed act with provenance (policy §6.7) |

The lesson: every attack succeeded where a rule lived only in prose. The fixes are therefore not
new prose — they are fields, validators, and tests. `tests/test_hostile.py` replays all fourteen
attacks against the CLI and asserts each is refused.

## 13. Verdict — v0.3.1

- The pull loop, the regulator, the depth ladder, Tier 0/A/R, the push contour and packs all
  survive both walkthroughs.
- The core delta from 0.3 to 0.3.1 is **defensive**: applicability, write-side validity guards,
  plugin blast radius, projection separation, computed supersession, strict parsing, audit.
- The reference CLI implements the spec it documents: `init · capture · promote · index · search ·
  show · hit · run · registry · audit · check`, with the gate suite and a golden retrieval set in
  `tests/`.
- Open, deliberately: duplicate-merge tooling (§6.7 policy is complete, the UI is not), sandboxed
  permission enforcement (M1), and `sb sleep`/consolidation (after real push-layer usage).
