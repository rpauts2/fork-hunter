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

The 2026-11-30 20:34 UTC night snapshot is archived at `docs/parsers/runtime_audit_2026-11-30_2034_17.json`. It returned actionable lines from 11/17 partners, passed structural checks for all 11, and met both volume KPIs for 2/17. The configured 11:00 UTC audit is intended as the strict peak-hour acceptance window once the workflow is on `main`; the night snapshot is retained as a diagnostic baseline, not a release pass.

## Targeted usage

```powershell
pwsh ./scripts/nightly_runtime_kpi.ps1 -Slugs winline,betcity
```

Direct binary usage remains available:

```powershell
cargo run -p parsers --bin runtime_parser_diagnostics -- --help
```
