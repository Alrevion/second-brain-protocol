---
type: protocol
domain: compliance
date: 2026-12-20
depth: L2
status: open
verdict: unresolved
conf: 0.4
stability: volatile
recheck: 2027-03-20
parameters: {entity: Acme}
method: primary-list screening (OFAC/EU/OFSI/UN, spelling variants)
transfer: alias coverage must be declared, else verdicts are not comparable
tags: [compliance, sanctions, example]
---

# Is Acme connected to sanctions lists?

<!-- ══════════════════════════════════════════════════════════════════════
     EXAMPLE FILE — the entity name and process are illustrative.
     The verdict is intentionally `unresolved`: per the sanctions-fact-check
     domain card, an L2 verdict requires ≥ 2 independent primary-source hits,
     and this example did not run real checks.
     ══════════════════════════════════════════════════════════════════════ -->

## 0. Level declaration
L2 — not locally testable (legally defined status), stakes high. Regulator: novelty high ×
stakes high × verifiability external-sources-only. Domain card: `sanctions-fact-check`.

## 1. Question
Is the entity "Acme" (any jurisdiction) present on or connected to major sanctions lists?

## 2. Hypothesis & falsification
- Hypothesis: no listing exists under this name or close aliases.
- Counts as "works" (for the no-listing hypothesis): zero hits across all rank-1 lists.
- Counts as "fails": any rank-1 hit → escalate to L3 immediately (full chain analysis).

## 3. Method (desk research — L2)
1. Query each rank-1 list (OFAC SDN, EU consolidated, UK OFSI, UN) for the exact name and
   transliteration variants; record queries and hit counts.
2. Scan rank-2 national lists for the same.
3. One pass through rank-3 legal analysis and rank-4 media *only* to surface leads.

## 4. Evidence
- Query log with dates and hit counts: `raw/acme-sanctions-01/list-queries.md`

## 5. Observations
<!-- EXAMPLE placeholder. -->
- No rank-1 hits recorded for the checked spelling variants; alias coverage incomplete.

## 6. Verdict
**Unresolved** (confidence 0.4): absence of evidence in checked lists is not evidence of absence
while alias coverage is incomplete. Escalation trigger per card §"Depth defaults": any real-world
transaction decision would push this to L3.

## 7. Delta
First check on record; establishes the re-check schedule (volatile, 90 days).

## 8. Transferable lessons
- Name-based screening is alias-limited: the method section must always list which spelling
  variants were covered, otherwise the verdict is not comparable across re-checks.

## 9. Reuse
Re-check on 2027-03-20: rerun §3 with the same query log, compare hit counts, update verdict and
`supersedes` this note with the new one (history is kept, never deleted).