---
name: <plugin-name>          # must match plugin.json
type: domain-card
domains: [<memory-domain>]   # explicit routing: which memory domains this card governs
default_depth: L2            # depth this domain usually deserves
stability_default: volatile  # default truth half-life in this domain
recheck_days: 90             # suggested recheck interval (the atom stores a date)
allow_invariant: true        # false = this domain may never declare "never rots"
verifier:                    # optional: pin the ONLY verifier plugin whose receipts
                             # this domain accepts (checked at VERIFY and accept)
applies_to: []               # keywords/topics that route a question here
trusted_sources: []          # [{id, rank, url}] — rank 1 = primary evidence
---

<!-- A domain card teaches the loop how to behave in ONE area.
     Sections below are the contract; keep them, fill them. -->

## When this card applies
<!-- Concrete question types. The agent matches on domains + applies_to + this text. -->

## What counts as evidence
<!-- Source hierarchy (borrowed from evidence-based medicine): what outranks what,
     and how many independent sources a verdict needs per depth level. -->

## What "verify" means here
<!-- Can claims be tested locally, or only sourced? What is the minimal real experiment? -->

## Depth defaults & escalation triggers
<!-- Usual level; what pushes it up (contradictions, stakes); what lets it drop (memory hit). -->

## Volatility policy
<!-- What expires fast (prices, statuses, "current" facts) and what is stable (history, mechanics).
     Set allow_invariant: false when nothing in this domain is allowed to never rot. -->

## Registry
<!-- Link to the domain's method registry file, if any. -->
