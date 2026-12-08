# Parser phase handoff — 2026-12-08

## Decision

The parser layer is structurally buildable and the current parser validation suite passes, but the parser phase is **not certified as 16/16 production-ready**. The latest completed full runtime audit for commit `3f285431fa21bce96da2d2c4eab0f7ce3fa55f9e` passed 5 of 16 active bookmakers. Do not promote blocked or near-threshold parsers by changing KPI thresholds or by substituting cached/demo prices.

## Latest runtime evidence

Thresholds are bookmaker-calibrated by the diagnostics suite. The 16-bookmaker audit reported:

| Status | Bookmakers | Evidence |
|---|---|---|
| Passed volume + structural checks | Betcity, Leon, Olimp, SportBet, Zenit | 5/16 |
| Near threshold; still failing | Bet24, Bettery, Fonbet, Marathon, Pari, Winline | Real events and odds returned, but at least one configured live/prematch minimum was missed |
| Near threshold after partial-feed recovery | Baltbet | Successful first-party groups are now retained when sibling groups return 503, with lower request fan-out and bounded retries. Latest sample: 164 live and 2,999 prematch events with odds — one prematch event below its configured threshold |\n| Source unavailable / server failure | BetBoom, Bet-M, Liga Stavok, MelBet | BetBoom/Liga Stavok were stopped by QRATOR; Bet-M and MelBet returned HTTP 403 from the GitHub Actions region |
| Separate Tennisi probe | Tennisi | 0 actionable priced events; several configured sports had no discovered category IDs |

The MelBet implementation was improved on this branch by removing the artificial five-sport discovery cap and raising the event retrieval cap and request budgets. Baltbet now uses lower concurrent fan-out, bounded retries for transient 5xx/429 responses, and retains successfully fetched groups rather than discarding the whole prematch feed. The current CI region still returns HTTP 403 for all tested official MelBet routes, so this code change cannot be credited with a runtime coverage gain until it is tested from a permitted network region.

## Important data-quality limitation

Every report still declares `quote_timestamp_basis=parser_ingestion_timestamp_only` and `bookmaker_quote_freshness_verified=false`. The current `Odd.timestamp` is local ingestion time, not an independently verified bookmaker quote-update time. Volume and structural checks therefore do not prove source-side price freshness. Production promotion remains disabled until source timestamps or a defensible repeat-snapshot freshness mechanism is implemented and verified.

## Validation

- Parser crate: `cargo check -p parsers --all-targets` passed.
- Parser tests: `cargo test -p parsers --all-targets` passed.
- Parser formatting: `cargo fmt -p parsers -- --check` passed.
- Full runtime audit: completed and failed the 16/16 gate (5/16 passed).

## Handoff to core engine

The parser layer can now be treated as a **scan-only integration baseline**, not a finished production feed fleet. Continue the core engine work against validated event/odds contracts. Keep the six near-threshold parsers and five unavailable parsers in the parser backlog; do not silently mark them ready. Re-run the full audit after source access or feed logic changes.
