---
name: sanctions-fact-check
type: domain-card
domains: [compliance]
default_depth: L2
stability_default: volatile
recheck_days: 90
allow_invariant: false
applies_to: [sanctions, watchlist, export control]
trusted_sources:
  - {id: primary-lists, rank: 1, url: null}
---

## When this card applies
Sanctions and watchlist screening.

## Volatility policy
Nothing in this domain is allowed to never rot: statuses change by the hour.
