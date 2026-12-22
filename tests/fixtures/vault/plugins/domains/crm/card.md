---
name: crm-lite
type: domain-card
domains: [crm]
default_depth: L2
stability_default: volatile
recheck_days: 60
allow_invariant: true
applies_to: [contact, deal, commitment, client]
trusted_sources:
  - {id: raw-correspondence, rank: 1, url: null}
---

## When this card applies
Questions about clients, contacts, commitments and deals.

## What counts as evidence
The raw correspondence in raw/ outranks memory.

## Volatility policy
Deals and current-state cards are volatile; decisions are invariant with a basis.
