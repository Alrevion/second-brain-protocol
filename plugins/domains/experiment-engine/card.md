---
name: experiment-engine
type: domain-card
domains: [experiment-engine]
default_depth: L2
stability_default: env-bound
recheck_days: null
allow_invariant: true
env_required: [problem, engine, commit]
applies_to: [experiment-engine, engine, optimization, solver, benchmark, heuristic]
trusted_sources:
  - {id: own-run-logs, rank: 1, url: null}
  - {id: benchmark-snapshots, rank: 1, url: null}
  - {id: papers, rank: 2, url: null}
---

## When this card applies
Any question about the Experiment Engine engine: new methods, parameter changes, "why is the engine
stuck on X", "has Y been tried", cross-domain method transfer.

## What counts as evidence
- **Rank 1**: the engine's own run logs and benchmark snapshots (Tier R), produced by a
  reproducible protocol. A claimed improvement without a filed run protocol does not exist.
- **Rank 2**: papers/known methods — hypotheses to test, never verdicts.

## What "verify" means here
A method is real when a run protocol shows it beating the baseline under a declared rubric (same
instances, same budget, same seeds). Desk analysis is L1/L2 and can only produce hypotheses,
never registry rows.

## Depth defaults & escalation triggers
- **Registry first (L0/L1)**: "has this been tried?" is answered from
  `memory/experiment-engine/tried-methods.md` and the protocol it links. This is the common path and
  the cheapest experiment there is.
- **L2**: literature and cross-domain questions — micro-note, must link the eventual test.
- **L3**: proposing a *new* method, or a registry row whose `env` no longer matches the current
  engine. Default L2 exists so that the registry query does not get billed as an experiment.
- **L4**: "why does the engine stall on X" — decompose into hypothesis sub-protocols
  (generation quality / selection pressure / budget allocation …).

## Stability policy (three classes)
- Verdicts about methods: env-bound — a measured result does not rot *within its environment*;
  pin the `env` fingerprint object (engine version, instance class, budget, seeds). Fingerprint
  drift means the verdict needs re-validation, not blind trust.
- "Current engine state" facts (best-known score, default config): volatile, re-check after every
  merged change to the engine.
- Mathematical properties of the solver (complexity, invariants): invariant, with a `basis`.

## Registry (the failure ledger)
- File: `memory/experiment-engine/tried-methods.md` — a **generated view** (`type: registry`,
  `atom: false`, never indexed), rebuilt by
  `sb registry experiment-engine --write memory/experiment-engine/tried-methods.md`. Never hand-edit rows:
  the distiller fills the `method` and `transfer` frontmatter fields in each protocol, and the
  registry aggregates them (manual notes live below the `<!-- manual -->` marker).
- **Failure rows are mandatory.** A run that produced a dead end and no registry row is a
  process defect (ReasoningBank: memorized failures improve the agent, dropped failures degrade it).
- Before proposing any new method, the engine (or the human) must query this registry first —
  "what was already tried" is the cheapest experiment there is.
