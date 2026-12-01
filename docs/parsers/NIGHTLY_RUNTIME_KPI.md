# Nightly Runtime KPI

Runtime diagnostics have a single entrypoint for strict KPI checks and machine-readable artifacts. The workflow is configured for a daily 11:00 UTC (14:00 Moscow) peak-hour audit, when the prior synchronized daytime sample showed materially higher line volume than late-night snapshots. **The repository default branch is `main`; this work is currently on `work/core-engine-refactor`. GitHub runs scheduled workflows only from the default branch, so the cron will activate after this branch is merged into `main`** (see https://docs.github.com/en/actions/reference/workflows-and-actions/events-that-trigger-workflows#schedule).

## Command

```powershell
pwsh ./scripts/nightly_runtime_kpi.ps1
```

What it does:

- runs `runtime_parser_diagnostics` with strict nightly exit semantics;
- uses default runtime-only slugs from `crates/parsers/src/diagnostics.rs` (16 active scan parsers; Tennisi is separately probed by the 17-partner GitHub Actions audit until its betting functionality is live);
- clears poisoned localhost proxy env (`127.0.0.1:9`) before invoking `cargo`, so nightly runtime checks are not zeroed by sandbox proxy poisoning;
- accepts `-Slugs` as either a PowerShell array or a comma-delimited list;
- writes machine-readable artifacts under `artifacts/nightly/runtime/`.

The repository workflow `.github/workflows/runtime-parser-audit.yml` probes all 17 entries in the current 1Cupis partner directory, stores the full JSON report as an Actions artifact, and fails its KPI gate unless every requested source reaches both volume thresholds and passes structural checks. Off-peak runs remain useful for diagnostics but are not evidence of peak-hour completeness.

## Artifacts

- `artifacts/nightly/runtime/runtime_parser_diagnostics_latest.json` - latest full snapshot;
- `artifacts/nightly/runtime/runtime_parser_diagnostics_history.jsonl` - append-only nightly history;
- `artifacts/nightly/runtime/runs/runtime_parser_diagnostics_<timestamp>.json` - immutable per-run snapshot.

## Exit code

- `0` - every requested parser met both KPI thresholds;
- `2` - at least one parser missed live or prematch KPI, or runtime fetch failed.

## Latest archived runtime snapshot

The 2026-12-01 08:12 UTC off-peak snapshot is archived at `docs/parsers/runtime_audit_2026-12-01_0812_17.json`. It returned actionable lines from 12/17 partners, passed structural checks for all 12 reachable sources, and met both volume KPIs for 3/17 (Leon, Olimp and Winline). Four sources returned no usable line: BetBoom and Liga Stavok (QRATOR protection), Bet-M (HTTP 403 from this region), MelBet (regional access restriction), plus Tennisi is still registered but not accepting actionable bets. This is a diagnostic baseline, not the peak-hour release pass. A fresh 16-active-bookmaker audit is scheduled for 11:00 UTC (14:00 Moscow) on 2026-12-01; it excludes Tennisi while its betting feed remains unavailable.

## Targeted usage

```powershell
pwsh ./scripts/nightly_runtime_kpi.ps1 -Slugs winline,betcity
```

Direct binary usage remains available:

```powershell
cargo run -p parsers --bin runtime_parser_diagnostics -- --help
```
