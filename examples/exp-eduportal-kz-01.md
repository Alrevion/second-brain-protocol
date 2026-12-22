---
type: protocol
domain: school-platforms
date: 2026-12-21
depth: L3
status: open
verdict: unresolved
conf: 0.3
stability: volatile
recheck: 2027-01-20
parameters: {country: KZ, platform: kz-school-platform}
from: [exp-eduportal-uz-01]
inherited: [exp-eduportal-uz-01]
method: registered-account flow probe (cloned from the UZ run)
transfer: local phone number required before starting; notification timing untested here
tags: [school-platforms, kz, example]
---

# How does the KZ school platform behave for a parent/student account?

## 0. Level declaration
L3 — same method as the UZ run, different parameters. The clone inherits method and pitfalls,
not confidence: inherited evidence is listed in `inherited` and stays unverified until re-checked
under `country: KZ`.

## 1. Question
Same six core flows as the UZ protocol, on the KZ platform, with a local phone number.

## 2. Hypothesis & falsification
- Counts as "works": all 6 flows behave as documented.
- Counts as "fails": ≥ 2 flows blocked or materially different.

## 3. Method
Clone of [[exp-eduportal-uz-01]] §3 with `parameters.country = KZ`. Obtain a local number first
(the UZ lesson).

## 4. Evidence
<!-- Not yet run. Inherited: raw/eduportal-uz-01/* — unverified for KZ. -->

## 5. Verdict
Unresolved (0.3): no KZ run yet. This protocol cannot close L0 for a KZ question until it is
filed with its own evidence — and even then, only with `--param country=KZ`.
