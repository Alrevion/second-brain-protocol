---
name: school-platforms
type: domain-card
domains: [school-platforms]
default_depth: L3
stability_default: volatile
recheck_days: 90
allow_invariant: true
applies_to: [eduportal, school platform, education, parent account, school app]
trusted_sources:
  - {id: own-account-probe, rank: 1, url: null}
  - {id: official-help-center, rank: 2, url: null}
---

## When this card applies
Questions about how school platforms (EduPortal, similar regional platforms) actually behave for a
parent or student account: registration, notifications, schedules, payments.

## What counts as evidence
- **Rank 1**: a real registered-account probe with a full request trace (Tier R).
- **Rank 2**: the platform's own help center / documented behaviour.
Forum posts and screenshots are hypotheses, never verdicts.

## What "verify" means here
Create an account with a local phone number and exercise the 6 core flows. Behaviour that
depends on country, app version, or payment flow must be filed as `parameters:` so a clone can
state exactly what it inherits and what it must re-verify.

## Depth defaults & escalation triggers
Default **L3** (a real probe). Drop to L1/L2 when memory already holds a matching verified
protocol; escalate to L4 when comparing several platforms or regions.

## Volatility policy
Platform behaviour is `volatile`: notifications and flows change with app releases; set a
`recheck` date. Historical facts about one probe (the record) are invariant; the verdict ages.
