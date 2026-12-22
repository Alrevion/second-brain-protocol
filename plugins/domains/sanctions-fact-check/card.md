---
name: sanctions-fact-check
type: domain-card
domains: [compliance]
default_depth: L2
stability_default: volatile
recheck_days: 90
allow_invariant: false
applies_to: [sanctions, export-control, watchlist, compliance, embargo]
trusted_sources:
  - {id: ofac-sdn, rank: 1, url: "https://ofac.treasury.gov/specially-designated-nationals-and-blocked-persons-list-sdn-human-readable-lists"}
  - {id: eu-consolidated, rank: 1, url: "https://webgate.ec.europa.eu/europeaid/fsd/fsf.do"}
  - {id: uk-ofsi, rank: 1, url: "https://www.gov.uk/government/publications/financial-sanctions-consolidated-list-of-targets"}
  - {id: un-security-council, rank: 1, url: "https://main.un.org/securitycouncil/en/content/un-sc-consolidated-list"}
  - {id: national-lists, rank: 2, url: null}
  - {id: reputable-legal-analysis, rank: 3, url: null}
  - {id: media, rank: 4, url: null}
---

## When this card applies
Questions about sanctions status, listing/delisting, ownership and control chains, sectoral
restrictions, export controls — for any jurisdiction combination.

## What counts as evidence
Borrowed from evidence-based medicine — a hierarchy, not a pile:

- **Rank 1 (primary lists)** outrank everything. A name's absence from a list is itself evidence.
- **Rank 2 (national lists)** independent, must be named specifically.
- **Rank 3 (legal analysis)** may interpret, never establish, a listing fact.
- **Rank 4 (media)** triggers questions, never answers them.

Depth rules:
- **L2 verdict requires**: ≥ 2 independent rank-1 sources, or 1 rank-1 source + explicit
  statement of what was checked and when. Otherwise the verdict is `unresolved`.
- **L3 (when stakes demand it)**: snapshot every consulted list with access dates into Tier R
  (`raw/`), because lists change; the snapshot *is* the evidence.

## What "verify" means here
Not locally testable — verification = cross-checking primary sources + freshness. The experiment
is the retrieval procedure itself, and its method section must list exact queries and filters used.

## Depth defaults & escalation triggers
- Default L2. Escalate to L3/L4 when: ownership chains (multi-hop), conflicting lists,
  money/legal consequences ride on the answer.
- De-escalate to L1 only for well-known, historical (settled) facts.

## Stability policy (three classes)
- Listing status: volatile, re-check 90 days (or immediately on known listing-round dates).
- Historical events (e.g. "was listed in 2014"): observed records, invariant — grounded in `src`.
- No verdict or other claim in this domain may declare `stability: invariant`
  (`allow_invariant: false`): statuses and ownership change by the hour.
- Ownership chains: volatile, re-check 180 days.
- Tooling facts (list-parsing scripts, list schema/format): env-bound — pin the `env` fingerprint object
  (parser version, list schema date); re-validate when the fingerprint drifts.
