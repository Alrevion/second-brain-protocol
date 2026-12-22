---
type: protocol
domain: <domain-name>
depth: L3                 # L1-L4; L0 is a de-escalation, never declared
status: open              # open | done | superseded
verdict: unresolved       # works | fails | partial | unresolved | degraded
conf: 0.5                 # 0..1 — required with works/fails/partial
stability: volatile       # omit to inherit the domain card's stability_default
recheck: YYYY-MM-DD       # required when volatile
# env: {country: UZ, app: 4.12}   # env-bound only
# basis: "why this cannot rot"    # invariant only
parameters: {country: UZ} # applicability contract: L0 requires every key supplied + equal
method: <one-line method name>
transfer: <conditions for reuse elsewhere>
from: []                  # lineage: clones, promotions
inherited: []             # evidence inherited through from, NOT re-verified
changes: []               # required non-empty when the filename carries -v2, -v3, …
tags: []
---

# <Question as a title>

## 0. Level declaration
<!-- L1-L4 + why. Regulator: novelty × stakes × verifiability. -->

## 1. Question
<!-- One precise question. This is the scope an L0 answer may not exceed. -->

## 2. Hypothesis & falsification
- Hypothesis: …
- Counts as "works": …
- Counts as "fails": …

## 3. Method
<!-- Steps. Every source gets provenance. -->

## 4. Evidence
<!-- raw/ links with access dates. Inherited evidence stays marked unverified. -->

## 5. Observations
<!-- What actually happened, traceable to evidence. -->

## 6. Verdict
<!-- works | fails | partial | unresolved | degraded + conf + what would change it. -->

## 7. Delta
<!-- What this changes; what it supersedes; what it spawns. -->

## 8. Transferable lessons
<!-- Method-level lessons for clones. -->

## 9. Reuse
<!-- Clone recipe: what changes in parameters, what must be re-verified. -->
