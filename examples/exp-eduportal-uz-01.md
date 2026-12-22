---
type: protocol
domain: school-platforms
date: 2026-12-20
depth: L3
verdict: partial
conf: 0.7
stability: volatile
recheck: 2027-03-20
parameters: {country: UZ, platform: eduportal.example}
method: registered-account flow probe (6 core flows, full request trace)
transfer: requires a local phone number before starting
tags: [school-platforms, uz, example]
---

# How does EduPortal (eduportal.example) actually behave for a parent/student account?

<!-- ══════════════════════════════════════════════════════════════════════
     EXAMPLE FILE — content is illustrative, part of it is placeholder.
     Real runs replace placeholders with actual evidence links.
     ══════════════════════════════════════════════════════════════════════ -->

## 0. Level declaration
L3 — the claim is locally testable (register an account, exercise the flows), stakes are moderate,
memory has no prior verdict on this platform. Regulator: novelty high × stakes medium ×
verifiability local.

## 1. Question
How does the platform actually behave end-to-end for a parent/student account: registration,
schedule access, grade notifications, and mobile-app parity — as opposed to how it is documented?

## 2. Hypothesis & falsification
- Hypothesis: documented flows match real behavior for all core features.
- Counts as "works": all 6 checked flows behave as documented with no blocking errors.
- Counts as "fails": ≥ 2 flows blocked or materially different from documentation.

## 3. Method
1. Register a test parent account and a linked student account (fresh phone number).
2. Exercise flows: login web · schedule view · grade view · notification delivery · mobile app
   login · password reset.
3. Record every request/response pair into Tier R; screenshot every UI state.
4. Compare against official documentation/help pages (links in Tier R).

## 4. Evidence
- Full session trace: `raw/eduportal-uz-01/session-trace.md`
- Screenshots: `raw/eduportal-uz-01/screenshots/`
- Docs snapshot: `raw/eduportal-uz-01/docs-snapshot.md`

## 5. Observations
<!-- EXAMPLE placeholder — replace with real observations. -->
- 5 of 6 flows matched documentation; notification delivery showed delays (see trace, steps 14–18).

## 6. Verdict
**Partial** (confidence 0.7): core flows behave as documented; asynchronous notifications are
unreliable in the observed window. Limited by single-region, single-account, one-week window.

## 7. Delta
First filed verdict for this platform. Nothing superseded. New open question spawned for the
notification pipeline timing.

## 8. Transferable lessons
- Registration requires a local phone number — any clone of this protocol for another country
  needs a local number source *before* starting.
- Web and mobile behave the same for checked flows — testing one is a reasonable L2 proxy,
  testing both is only needed for notification features.

## 9. Reuse
Clone recipe for Kazakhstan: copy this file → change `parameters` to `{country: KZ, platform: <kz-school-platform>}` →
keep method, reset verdict/confidence, set `from: [exp-eduportal-uz-01]` and `inherited: [exp-eduportal-uz-01]`
(everything you actually re-used), add a non-empty `changes[]`. The `spawned` back-link in the
parent is COMPUTED by the indexer from `from:` — never write it by hand. Lessons §8 item 1
applies: obtain a local number first.