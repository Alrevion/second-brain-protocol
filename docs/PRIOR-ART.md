# Prior Art — existing concepts and what we take from each

Companion to `MANIFESTO.md`. Verdict: **every component exists somewhere; the integration does not.**
This table is both a literature review and a "bill of materials".

## 1. Agent memory from experience (2025–2026 research)

### ReasoningBank — Google Cloud AI Research (arXiv:2509.25140)
- **What it is**: distills an agent's trajectories (successes *and* failures, self-judged via
  LLM-as-a-Judge) into short, reusable strategy items; retrieves them for new tasks;
  memory-aware test-time scaling on top.
- **Evidence**: benchmark gains from including failures (46.5% → 49.7%) where older
  workflow-extraction baselines *degrade* when given failures (44.4%).
- **We take**: failure-aware distillation schema (strategy / why-it-failed / transfer conditions);
  the idea that verdicts — not transcripts — are the memory; self-judged verdicts when no ground
  truth exists.
- **We leave**: internal, invisible memory items. SB protocols are human-readable Markdown the
  owner can audit and edit.

### Experience-driven agents (survey "From Trajectories to Experience", 2026; awesome-experience-driven-agents)
- **What it is**: the field turning agent trajectories into reusable experience; explicitly notes
  fragmentation across reflection, memory, workflow learning, and skills.
- **We take**: the confirmation that no unified frame exists — SB positions itself as that frame
  at the methodology level (not a model-level mechanism).

### Reflexion (arXiv:2303.11366) and conditional transfer ("Knowing When Not to Reuse", XferAgent)
- **We take**: verbal self-reflection after failure (feeds our DISTILL stage); the caution that
  experience transfer must be conditional (feeds `transfer conditions` fields in registries).

### Zep / Graphiti — bi-temporal knowledge graph (arXiv:2501.13956)
- **What it is**: facts with validity windows (`valid_at`/`invalid_at` + ingestion time),
  automatic invalidation/supersession of contradicted facts.
- **We take**: the three stability classes, `recheck`, and computed supersession
  (MANIFESTO §6.4–6.5) — a simplified, human-readable version of bi-temporality.
- **We leave**: graph database machinery; Markdown + link graph suffices at personal scale.

### Adaptive-RAG (arXiv:2403.14403) and adaptive thinking budgets (2026 TTS literature)
- **What it is**: route queries by complexity to no-retrieval / single-hop / multi-hop; calibrate
  reasoning depth per task (reported 40–74% cost cuts without accuracy loss); "overthinking" is a
  documented failure mode of fixed-depth reasoning.
- **We take**: the depth router (our §5 regulator), the explicit anti-overthinking clause, and the
  principle of *declaring* the level rather than hiding it inside a model.

### AI Scientist v1/v2/v3 — Sakana AI (v2: arXiv:2504.08066; v3: "Agentic Scientist")
- **What it is**: end-to-end autonomous research loop: ideation → literature → experiments →
  analysis → manuscript; v2 produced a peer-review-accepted workshop paper.
- **We take**: rubric-driven experiment evaluation; "task.md → loop" ergonomics (our QUESTION
  stage); the proof that a full loop-with-experiments is tractable.
- **We leave**: paper-writing machinery and the ML-paper-only scope. SB is domain-universal.

### Case-Based Reasoning — Aamodt & Plaza (1994)
- **What it is**: solve new problems by retrieving and adapting past cases;
  the 4R cycle: **retrieve → reuse → revise → retain**.
- **We take**: the reuse mechanics verbatim — cloning a protocol (UZ → KZ) is literally
  retrieve + revise + retain, and our `from` / computed `spawned` links keep the case lineage.

### Hermes Agent / FlyHermes (shipped product, 2026)
- **What it is**: an agent runtime with a tiered memory — a tiny always-in-context `MEMORY.md` /
  `USER.md` (2200 / 1375 chars, overflow fails loudly instead of silent truncation), a staging
  queue for background writes, a "confirmation ≠ receipt" write discipline, a procedural loop
  (3+ similar runs → propose a reusable skill), channel-scoped sessions, and DX packaging
  (`doctor` + smoke test, ready skill catalog, honest self-host vs cloud fork).
- **We take**: the Tier 0 hot-profile discipline and its limits; staging for background/intake
  writes; the receipt rule (MANIFESTO §9); `sb doctor` + smoke-test onboarding; the positioning
  "next to, not instead of the IDE".
- **We leave**: the monolithic superagent runtime (browser, sandbox, a thousand integrations) —
  SB stays a memory-and-protocol layer plugged in via MCP.

## 2. Classic methodology (pre-AI, load-bearing)

| Concept | Origin | What SB takes |
|---|---|---|
| Scientific method + pre-registration | Popper; clinical trials registries | state hypothesis *and* falsification condition before VERIFY (our "what would count as a result") |
| Lab notebooks / ELN | laboratory practice | protocol discipline, provenance, raw-data linkage (Tier R) |
| Hierarchy of evidence | evidence-based medicine | source-trust ladders inside `domain-card` plugins |
| PDCA / Deming cycle | quality management | the loop's iterative character; CHECK = VERIFY, ACT = WRITE-BACK |
| OODA loop | military strategy | RETRIEVE-then-orient before acting under uncertainty |
| Double-loop learning | Argyris | the methodology modifies itself by editing plugins — second-order loop |
| Zettelkasten, evergreen notes, PARA | Luhmann; Matuschak; Forte | atomic notes, links-as-graph, the human-readable layer (Tier A presentation) |

## 3. The gap SB fills

| Capability | ReasoningBank | Graphiti | Adaptive-RAG | AI Scientist | CBR | **SB** |
|---|---|---|---|---|---|---|
| Memory of failures | ✅ | — | — | partial | — | ✅ |
| Fact expiry/supersession | — | ✅ | — | — | — | ✅ (simplified) |
| Depth routing + declared level | partial (MaTTS) | — | ✅ | — | — | ✅ (explicit) |
| Full experiment loop | — | — | — | ✅ | — | ✅ |
| Human-readable, auditable memory | ❌ | ❌ | — | ❌ | ❌ | ✅ |
| Domain-universal (life + dev + research) | ❌ | ❌ | ❌ | ❌ (ML) | ✅ (theory) | ✅ |
| Plugin-based extension | ❌ | ❌ | ❌ | ❌ | ❌ | ✅ |

**Honest claim**: SB is a *methodology and file format* unifying proven mechanisms — not a new
learning algorithm. That is a feature: every piece is de-risked literature, the novelty is the
protocol that binds them.
