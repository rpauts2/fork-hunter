# Fork Hunter Pro — Russian bookmaker parser inventory

Audit date: 2026-12-01 (latest synchronized 17-partner runtime sample: 2026-12-01 08:12 UTC; Olimp v2 feed verified; Tennisi remains excluded from the active scan set pending an actionable betting feed).
Regulatory scope: all 20 operators in the FNS list linked below. The current 1Cupis partner directory lists 17 partner entries, including Tennisi; this directory is not proof that every listed site is currently accepting bets. The runtime audit probes all 17 entries, while the default active scan set remains 16 until Tennisi's betting functionality and direct event/odds feed are verified. Poolbet, Golden Bet and ABET remain outside the 17-entry partner list.

**Integration policy: direct bookmaker sources only.** Functional ingestion may use only an operator-published API/feed, the operator's own public website endpoints where access is permitted, or a feed/session explicitly authorized by that operator. Third-party odds aggregators (including API-SPORT, ODDSCORP, Odds-API.io and OpticOdds) are excluded from the architecture: no adapters, fallbacks, ingestion or production dependencies. No CAPTCHA, QRATOR, Cloudflare, authentication or regional restriction is bypassed.

A parser being registered, compiling or passing fixture tests is not proof of a working live feed. This inventory distinguishes parser implementation, fixture/CI validation, live source reachability, structural data quality, volume and source-side quote freshness.

## Market depth audit — 2026-11-27 04:23 UTC

- Runtime artifact: [runtime_market_depth_summary_2026-11-27.json](runtime_market_depth_summary_2026-11-27.json).
- The synchronized sample contains **38,979 events** (690 live / 38,289 prematch) and **844,206 valid odds** across the 12 reachable direct feeds. Four blocked active feeds returned no events in this environment.
- Raw distinct market-label counts: Baltbet 317, Bettery 253, Marathon 251, Bet24/Fonbet/PARI 126 each, Winline 84, Betcity 47, Leon 6, Olimp 6, SportBet 5, Zenit 4.
- These are raw labels, not canonical market totals. Parser names, market variants and segment/period suffixes differ, so a low count must be compared with the bookmaker's own rendered market catalogue before treating it as missing data.
- Bet24, Fonbet and PARI still expose sizeable clusters of technical `factor_####` labels. Unknown/ambiguous factor IDs must remain quarantined until the direct bookmaker catalogue proves their market, selection, period/team scope and line semantics. They are not safe to compare as arbitrary markets.
- The latest audit's off-peak event-volume gates failed. The runtime sample is useful for market-depth analysis, but it does not establish peak-hour completeness or bookmaker-side quote freshness.

## Feed access research — 2026-11-27

Detailed first-party access findings are recorded in [RUSSIAN_BK_FEED_ACCESS_RESEARCH_2026-11-27.md](RUSSIAN_BK_FEED_ACCESS_RESEARCH_2026-11-27.md). The 2026-12-01 synchronized audit probes all 17 1Cupis-listed partner entries. BetBoom and Liga Stavok remain QRATOR-blocked in the runner; MelBet and Bet-M return regional access restrictions. Olimp's former `/api/v4` path is obsolete, but the current first-party `/platform-api/sports`, `/platform-api/markets` and `/platform-api/v2/events` endpoints are now implemented and pass runtime volume/quality gates. Tennisi still returns no actionable betting events and remains disabled for scanning. Poolbet's announced 2026-12-01 launch did not produce an operator-owned line: a direct check of `poolbet.ru` returned HTTP 301 to `vsestavkinasport.com`, a third-party information site. Golden Bet and ABET still have no verified public interactive line. Environment-specific blocks do not prove global operator unavailability.

## Runtime validation — 2026-11-27 04:06 UTC (off-peak snapshot)

- Snapshot: [runtime_audit_2026-11-27_full_16.json](runtime_audit_2026-11-27_full_16.json).
- **Structural data quality: 12/12 reachable active feeds passed.** The four feeds blocked before parsing are BetBoom (QRATOR HTTP 401), Liga Stavok (QRATOR warm-up challenge), Melbet (regional HTTP 403) and Bet-M (regional HTTP 403).
- Reachable feed output: **38,829 events** (703 live / 38,126 prematch), **843,631 valid odds**, and 38,697 events with at least one usable quote.
- Structural checks: **0 duplicate event IDs, 0 duplicate odds IDs, 0 invalid odds and 0 stale ingestion timestamps**. Overall odds coverage was 98.1–100%; live coverage 84.7–100%; prematch coverage 98.3–100%.
- The nightly KPI exit was **2 / fail** because the 04:06 UTC sample did not reach the configured event-volume thresholds: 0/12 live volume targets and 11/12 prematch targets passed. This is a volume shortfall in a low-activity time window, not a structural parser-quality failure. Recheck during peak hours before changing parser extraction.
- bookmaker_quote_freshness_verified=false remains in force. The sample timestamps are ingestion times and do not prove when the bookmaker last updated a specific price.

## Runtime validation — 2026-11-30 12:23 UTC (17 current partners)

- Direct runtime artifact: [GitHub Actions run 46417661324](https://github.com/rpauts2/fork-hunter/actions/runs/46417661324) — artifact `russian-bookmaker-runtime-audit`.
- **11/17 feeds returned live/prematch events and usable odds and passed structural checks.** The 6 sources with no usable runtime feed in this environment were BetBoom, Bet-M, Liga Stavok, MelBet, Olimp and Tennisi.
- Reachable feeds returned **25,946 events** (1,469 live / 24,477 prematch), **590,334 valid odds**, and 25,811 events with at least one usable quote. Structural checks: **0 duplicate event IDs, 0 duplicate odds IDs, 0 invalid odds and 0 stale ingestion timestamps**.
- The configured volume gate passed **1/17** operators in this 12:23 UTC (15:23 Moscow) snapshot. Live thresholds passed for 4/17 (SportBet, Leon, Winline, Zenit); prematch thresholds passed for 1/17 (SportBet). The other 10 reachable feeds passed structural quality but were below one or both volume thresholds. This is an off-peak volume sample, not proof that those feeds are broken: the earlier 2026-11-26 14:05 UTC sample passed 12/16. A daily peak-hour audit is now scheduled for 11:00 UTC (14:00 Moscow).
- Per-operator counts are events **with usable odds**, not all event objects:

| Operator | Live / target | Prematch / target | Structural result | Runtime status |
|---|---:|---:|---|---|
| SportBet | 41 / 25 | 1,324 / 1,000 | Pass | Full KPI passed |
| Marathon | 133 / 150 | 2,034 / 3,000 | Pass | Volume short |
| Baltbet | 136 / 150 | 2,343 / 3,000 | Pass | Volume short |
| BetBoom | 0 / 150 | 0 / 3,000 | No feed | QRATOR HTTP 401 |
| Betcity | 137 / 140 | 2,829 / 3,000 | Pass | Volume short |
| Bet-M | 0 / 150 | 0 / 3,000 | No feed | No events received |
| Bettery | 135 / 150 | 2,033 / 3,000 | Pass | Volume short |
| Fonbet | 125 / 150 | 2,033 / 3,000 | Pass | Volume short |
| Leon | 170 / 100 | 2,679 / 2,800 | Pass | Live passed; prematch short |
| Liga Stavok | 0 / 150 | 0 / 3,000 | No feed | QRATOR warm-up blocked |
| MelBet | 0 / 150 | 0 / 3,000 | No feed | Runtime wall-clock timeout |
| Olimp | 0 / 100 | 0 / 1,450 | No feed | Former API route returns HTML, not JSON |
| PARI | 117 / 150 | 2,035 / 3,000 | Pass | Volume short |
| Winline | 146 / 100 | 2,121 / 2,500 | Pass | Live passed; prematch short |
| Zenit | 155 / 125 | 2,928 / 3,000 | Pass | Live passed; prematch short by 72 |
| Bet24 | 123 / 150 | 2,034 / 3,000 | Pass | Volume short |
| Tennisi | 0 / 150 | 0 / 3,000 | No feed | No events received after announced return |

- **Zenit is now reachable again:** bounded parallel sport fetching and a capped raw Ross diagnostic pass returned 155 live and 2,928 prematch events with 22,236 odds in this sample. Its extra Ross payload remains raw and is sampled for at most 200 games per sport; it is not yet normalized into additional actionable markets.
- The BetCity `id_sp=0` first-party catalogue probe returned the same 2,824 events and 21,880 odds as `id_sp=1`; it was removed as a redundant request. The current source response remains below the prematch volume target.
- Olimp's former `/api/v4/0/{live,line/top}` route is obsolete. The replacement first-party `/platform-api/v2/events` endpoint is now implemented using the bookmaker's `/sports` and `/markets` catalogues, 145 sport IDs, cursor pagination, event-linked market groups and strict odds validation.
- `bookmaker_quote_freshness_verified=false` remains in force. The parser timestamps are ingestion times, not bookmaker-side quote-update timestamps.

## Latest runtime validation — 2026-11-30 20:34 UTC (night sample, 17 partner entries)

- Direct runtime run: [GitHub Actions run 46507090813](https://github.com/rpauts2/fork-hunter/actions/runs/46507090813). Machine-readable snapshot: [runtime_audit_2026-11-30_2034_17.json](runtime_audit_2026-11-30_2034_17.json).
- **2/17 met both configured volume KPIs:** SportBet and Zenit. The audit is correctly marked failed overall; it is not a full-ready result.
- **11/17 returned actionable event/odds data and passed structural quality checks.** Across those 11 feeds: 29,523 events with at least one usable price, 651,472 valid odds, zero duplicate event IDs, zero duplicate odds IDs, zero invalid odds and zero stale ingestion timestamps. `bookmaker_quote_freshness_verified=false` remains in force: parser ingestion timestamps do not prove bookmaker-side quote-update freshness.
- Aggregate report: 29,664 event objects (1,495 live / 28,169 prematch); 1,422 live and 28,101 prematch events had usable prices. The volume gates were met by 6/17 feeds for live and 2/17 for prematch. Full pass was 2/17.
- The other 9 reachable feeds passed structural checks but were below one or both volume thresholds in this 20:34 UTC sample. This is a nighttime snapshot; do not lower thresholds or claim parser breakage from volume alone. The older 2026-11-26 daytime sample passed 12/12 reachable feeds at 11:06 UTC, so the workflow declares a daily strict audit for 11:00 UTC (14:00 Moscow). The repository default branch is `main`, while this work currently remains on `work/core-engine-refactor`; GitHub scheduled workflows execute only from the default branch, so this cron becomes active after the workflow is merged into `main` (see https://docs.github.com/en/actions/reference/workflows-and-actions/events-that-trigger-workflows#schedule).

| Operator | Live usable / target | Prematch usable / target | Structural checks | Runtime result |
|---|---:|---:|---|---|
| SportBet | 49 / 25 | 1,472 / 1,000 | Pass | Full KPI passed |
| Zenit | 145 / 125 | 3,243 / 3,000 | Pass | Full KPI passed |
| Baltbet | 154 / 150 | 2,326 / 3,000 | Pass | Live passed; prematch short |
| Bet24 | 127 / 150 | 2,667 / 3,000 | Pass | Both volume gates short |
| Betcity | 146 / 140 | 2,945 / 3,000 | Pass | Live passed; prematch short by 55 |
| Bettery | 129 / 150 | 2,667 / 3,000 | Pass | Both volume gates short |
| Fonbet | 120 / 150 | 2,319 / 3,000 | Pass | Both volume gates short |
| Leon | 161 / 100 | 2,740 / 2,800 | Pass | Live passed; prematch short by 60 |
| Marathon | 130 / 150 | 2,666 / 3,000 | Pass | Both volume gates short |
| PARI | 122 / 150 | 2,676 / 3,000 | Pass | Both volume gates short |
| Winline | 139 / 100 | 2,380 / 2,500 | Pass | Live passed; prematch short by 120 |
| BetBoom | 0 / 150 | 0 / 3,000 | No feed | QRATOR HTTP 401 |
| Bet-M | 0 / 150 | 0 / 3,000 | No feed | Regional HTTP 403 |
| Liga Stavok | 0 / 150 | 0 / 3,000 | No feed | QRATOR blocked warm-up navigation |
| MelBet | 0 / 150 | 0 / 3,000 | No feed | Regional HTTP 403 on both official routes |
| Olimp | 0 / 100 | 0 / 1,450 | No feed | Expected JSON endpoint returns the site's HTML application shell |
| Tennisi | 0 / 150 | 0 / 3,000 | No feed | No actionable priced events; public relaunch did not yet enable betting/login |

- Distinct source market-label counts in this sample: Baltbet 1,112; Bettery 267; Marathon 247; Winline 174; Betcity 109; Bet24/Fonbet/PARI 14 each; Leon 10; SportBet 5; Zenit 4. These are source labels including period/segment/market qualifiers, not counts of canonical cross-book market families. They are diagnostic, not a coverage KPI.
- The six no-feed cases are not interchangeable: four are access/region blocked, Olimp has an HTML-vs-JSON API mismatch, and Tennisi's public relaunch still did not expose a usable betting line.
- All event counts in the table are events with usable odds, not raw event cards. Structural quality is separate from bookmaker availability and volume.

## Readiness definitions

- **Full runtime gate passed** — real feed returns both live and prematch events, valid odds linked to the correct events, no duplicate IDs, ingestion timestamps are current, and the current event-volume gates pass. This does not by itself prove bookmaker-side quote freshness.
- **Quality passed / volume gate not met** — real feeds return correctly linked, valid odds and pass structural checks, but the current event-count threshold is not met. Recheck at peak hours before treating the parser as incomplete.
- **Blocked from this environment** — endpoint returns 401/403, QRATOR, challenge, timeout, or other access refusal. This does not prove the bookmaker is globally unavailable; retest from a Russian network and, where required, a user-authorized session.
- **No usable public feed observed** — official site is under maintenance, parked, informational only, or does not expose a public sports-line endpoint during this audit.
- **Not implemented** — no Rust parser is registered yet.

## FNS target list and current state

The current 1Cupis partner directory (https://1cupis.ru/info/partners/) lists Tennisi. However, the 2026-11-27 Sports.ru report (https://www.sports.ru/betting/industry/1117450253-tennisi-vozobnovil-rabotu-v-rossii-bukmeker-ne-prinimal-stavki-s-1-sen.html) says the relaunched site's betting and account-login functions were still unavailable. Tennisi therefore remains outside the default active scan set until the operator resumes betting and the first-party feed returns real priced events. Golden Bet is listed as a dormant licence in the SRO register (https://bookmakersunion.ru/reestr-chlenov/); Poolbet and ABET have no verified public interactive feed.

## Parser hardening update — 2026-11-30

The current Rust parser branch was validated by GitHub Actions run [46507090512](https://github.com/rpauts2/fork-hunter/actions/runs/46507090512): compilation of the parser crate and all targets passed; **516 parser unit tests passed, 0 failed, 2 network-only diagnostics ignored**; parser integration targets (12), tennis integration tests (2), and `cargo fmt -p parsers -- --check` passed. This is code/test validation; the live-feed result is recorded in the 2026-11-30 runtime section above.

- **Bet-M:** the diagnostic headless parser now discovers iframe URLs on public pages, navigates only HTTPS URLs whose host is exactly `sport.bet-m.ru`, and caps the combined lazy-discovery pass at two first-party frame probes per route. Frame contents are parsed in the parent route's sport/live context. The official page still returned HTTP 403 from the development region in the prior direct probe, so event/odds payload and production readiness remain unverified; parser and scan execution remain disabled.
- **Zenit:** numeric and string IDs are accepted when resolving league/region/tournament dictionary references, and discovered game IDs are trimmed. Sport catalogues are fetched concurrently with a bounded Tokio task set. Request timeouts/retries were tightened; raw Ross expansion is capped at 200 games per sport so it cannot block the main feed. The 2026-11-30 runtime audit now returned live and prematch odds. Expanded Ross markets remain preserved as raw first-party payload in `Event.extra`; they are not emitted as guessed odds until selection, period and line semantics are explicitly mapped.
- **Winline:** the legacy DOM/JSON fallback preserves string event IDs instead of replacing them with a synthetic team-name key. The active WebSocket feed path is unchanged.
- **Shared Line51 feeds (Marathon, Bettery, Baltbet, Bet24, Fonbet, PARI):** events with no safely classified, valid price are no longer published into the scanner's actionable event set. This raised their structural odds coverage to 100% in the fresh runtime sample without fabricating prices.
- **Betcity:** a direct `id_sp=0` prematch catalogue candidate is probed before the football-specific endpoints; it did not yet satisfy the prematch volume gate.
- **Olimp:** malformed JSON diagnostics now include a bounded response prefix. The current first-party endpoint returned the site's HTML shell, so the parser remains unverified rather than treating the HTML as a feed.
- **Tennisi:** its 1Cupis partner-directory entry is recorded separately from runtime scan eligibility. The 2026-11-27 public relaunch report says users still could not place bets or log into the account; the new fail-closed guard now marks a response with no actionable priced events as a runtime error. Keep it disabled until the operator enables betting and the first-party line returns real events and priced markets.


## Latest runtime validation — 2026-12-01 08:12 UTC (off-peak, 17 partner entries)

- Direct runtime artifact: [runtime_audit_2026-12-01_0812_17.json](runtime_audit_2026-12-01_0812_17.json).
- **12/17 partner entries returned actionable events and priced odds; all 12 passed structural-quality checks.** Five returned no usable feed: BetBoom, Bet-M, Liga Stavok, MelBet and Tennisi.
- **3/17 passed both configured volume gates:** Leon, Olimp and Winline. The other nine reachable feeds passed structural checks but were below one or both volume thresholds in this 08:12 UTC (11:12 Moscow) off-peak sample. This is not a peak-hour release pass.
- Across the 12 reachable feeds: 35,122 event objects, 1,280 raw live / 33,842 raw prematch, with zero duplicate event IDs, zero duplicate odds IDs, zero invalid odds and zero stale ingestion timestamps. Bookmaker-side quote freshness remains unverified.
- BetBoom and Liga Stavok remain QRATOR-protected; Bet-M and MelBet remain region-restricted from this runner. Tennisi is registered as a 1Cupis partner but its feed returns no actionable priced events; it remains disabled. No access-control bypass, proxy rotation or third-party aggregator is used.
- A separate Zenit recheck at 08:32 UTC is archived at runtime_audit_2026-12-01_0832_zenit.json: 139 live / 3,662 prematch events with odds, 25,873 valid odds, zero duplicates and zero invalid odds; both Zenit gates passed in 25.8 seconds. The earlier GitHub 429 was addressed by limiting sport fetch concurrency to two, serializing live/prematch phases, adding 250 ms request spacing and respecting Retry-After; GitHub Actions recheck is pending.
- The synchronized 16-active-bookmaker off-peak run at 08:36 UTC is archived at runtime_audit_2026-12-01_0836_16.json: 12/16 returned actionable data and passed structural checks; 5/16 passed both configured volume gates (Leon, Olimp, SportBet, Winline, Zenit); 7 reachable feeds remained below one or both gates; 4 were inaccessible (BetBoom, Bet-M, Liga Stavok, MelBet). Zenit no longer hit HTTP 429 after the request-throttling fix.
- A fresh 16-active-bookmaker audit is scheduled for 11:00 UTC (14:00 Moscow) on 2026-12-01; it excludes Tennisi while its betting functionality remains unavailable. The workflow runs on pushes to this branch; its daily schedule runs on the default branch.

| # | Operator | Slug | Rust parser | Corrected 2026-11-26 runtime result |
|---:|---|---|---|---|
| 1 | SportBet | sportbet | Yes | Direct `events.table` parser iterates every active market/outcome in the response; no market-family whitelist found. Numeric/string market IDs are preserved (no `market-0` collisions); event timestamps accept numeric strings. Odds conversion accepts decimal-comma strings and rejects non-finite values. Regression fixture covers string IDs/timestamps and non-finite numbers. The 2026-11-27 sample had 5 raw market labels; whether the endpoint is a main-markets-only view still requires source-vs-frontend validation. |
| 2 | Marathon | marathon | Yes | Post-hardening full sweep previously passed. Shared Line51 extraction now accepts numeric or string event/factor IDs, odds and line values (including decimal commas), rejects non-finite numbers, and preserves parent/child market attachment. Added a regression fixture for string IDs and prices. |
| 3 | Baltbet | baltbet | Yes | Direct feed keeps numeric/string IDs and decimal-comma odds parsing; parser-wide numeric conversion now rejects non-finite values. Regression fixture added for decimal-comma prices and NaN/Infinity rejection. Previous full sweep passed after grouping fallback fix: 192 live / 179 with odds, 3,639 prematch / 3,513 with odds, 18,259 valid odds. |
| 4 | BetBoom | `betboom` | Yes | Blocked from this environment. Official host returns HTTP 401 / QRATOR; browser bootstrap returns no usable feed. |
| 5 | Olimp | olimp | Yes | Current first-party `/platform-api/sports`, `/platform-api/markets` and `/platform-api/v2/events` API. Loads the bookmaker's 145-sport and 1,723-market dictionaries, requests live plus 30-day prematch events, follows forward pagination cursors, maps source outcome IDs/market links and includes priced linked-event markets (corners/cards/etc.) under their parent match. Rejects suspended/non-trading/invalid odds and multi-parameter markets whose line scope is ambiguous. Runtime recheck: 102 live / 2,866 prematch events with odds, 24,280 valid odds, zero duplicate event/odd IDs and zero invalid odds; both Olimp-specific volume gates passed. Production promotion remains gated on source quote freshness and repeatable peak-hour validation. |
| 6 | Zenit | zenit | Yes | Direct first-party live/prematch JSON parser with bounded pagination, two concurrent sport tasks, 250 ms request spacing and Retry-After-aware backoff. The 2026-12-01 08:32 UTC runtime sample passed 139 live / 3,662 prematch events with odds, 25,873 valid odds, zero duplicate IDs and zero invalid odds in 25.8 seconds. Auxiliary Ross market requests are paused: that separate endpoint repeatedly returns HTTP 502 and its raw payload is not normalized into actionable odds. Production promotion remains gated on quote-freshness verification and peak-hour repeatability. |
| 7 | Leon | leon | Yes | Direct `leon.bet/api-2/betline/events/{inplay,prematch}` parser iterates every returned open market and runner; no market-family whitelist found. Market/selection labels are trimmed; market/runner IDs accept numeric/string sources and null IDs fall back to semantic names; numeric price/line values now reject non-finite values. Regression fixtures cover string/null IDs and decimal-comma/non-finite numbers. The 2026-11-27 sample exposed 6 raw market names; confirm whether the response contains the complete expanded market set. |
| 8 | Liga Stavok | `ligastavok` | Yes | Public first-party homepage and event detail pages expose event names, event IDs and displayed odds (verified in a separate 2026-11-28 public-page inspection); direct API/session bootstrap from the development runner remains QRATOR-blocked. Public-page visibility is not the same as runtime parser validation. |
| 9 | Tennisi | `tennisi` | Yes | Company announced its return on 2026-11-29 and Tennisi is again listed on the current 1Cupis partner and rates pages. The parser retains first-party CGI probes (`LiveBetsLines` and `CategoryInfo`), but no post-relaunch event/odds payload has been verified from this environment (official domain returned HTTP 403 to the prior direct probe). Counted among 17 current 1Cupis partners, but excluded from the 16-feed runtime sweep and kept disabled until real event/odds validation. |
| 10 | Winline | winline | Yes | Post-hardening full sweep passed. 182 live / 167 with odds, 2,914 prematch / 2,908 with odds, 82,185 valid odds; coverage 99.3% overall, 91.8% live, 99.8% prematch. |
| 11 | Betcity | betcity | Yes | Readiness remains RolloutReady and production enablement off. Nested event IDs/timestamps accept numeric strings; `lv`/`lvt`, `Tot`, `kf`, and generic fallback odds arrays accept decimal-comma numeric strings. Non-finite/invalid values are rejected, and malformed primary lines fall back to valid secondary lines. Regression fixtures added. |
| 12 | Melbet | `melbet` | Yes | Official RU site publicly describes prematch/live sports lines, but the embedded sportsbook host remains HTTP 403 from the inspection environment; no event/odds payload was extracted and runtime parsing remains unverified. |
| 13 | Poolbet | `poolbet` | No | 2026-12-01 direct domain check: `poolbet.ru` returns HTTP 301 to `vsestavkinasport.com` (third-party informational site), not an operator-owned betting line. No first-party event/odds feed or accepted-bets flow verified; do not build a parser against the redirect target. |
| 14 | Bettery | bettery | Yes | Post-hardening full sweep passed after semantic-quote deduplication. 175 live / 164 with odds, 3,268 prematch / 3,268 with odds, 181,614 valid odds; coverage 99.7% overall, 93.7% live, 100.0% prematch. |
| 15 | Fonbet | fonbet | Yes | Direct `line-lb61-w.bk6bba-resources.com` factor catalog is now loaded for scope 1600 and resolved by source sport ID before legacy fallbacks. Known but ambiguous or unsupported catalog IDs are quarantined, not guessed; numeric-string IDs/prices/lines and event timestamps are supported, non-finite factor values rejected. Synthetic catalog and ambiguous-ID fixtures added. |
| 16 | PARI | pari | Yes | Direct `line-lb51-w.pb06e2-resources.ru` factor catalog is loaded for scope 2300 and resolved by source sport ID. Known but ambiguous or unsupported catalog IDs are quarantined; numeric-string IDs/prices/lines and event timestamps are supported, non-finite factor values rejected. Synthetic catalog and ambiguous-ID fixtures added. |
| 17 | Golden Bet | `goldenbet` | No | Inactive / dormant licence. Official domain is `golden-bet.bet`; no operational public line verified. |
| 18 | БЕТ-М | `betm` | Yes | Public first-party pages identify the current football/live routes as `/ru/sport/sports/football` and `/ru/sport/live`; route probes and fixture URLs were updated. The pages expose a JavaScript application shell, but no real event/odds payload has yet been extracted. The development runner's earlier HTTP 403 remains an environment-specific runtime blocker; keep disabled. |
| 19 | 24bet | bet24 | Yes | Direct `line51.tf39be-resources.com` factor catalog is loaded for scope 3000 and resolved by source sport ID. Ambiguous catalog IDs are quarantined; numeric-string IDs/prices/lines and event timestamps are supported. `_24bet` and `bet24` aliases now enumerate one parser instance only, preventing duplicate feed execution. Synthetic catalog and alias fixtures added. |
| 20 | ABET | `abet` | No | No verified online sports line. Official FNS domain currently serves informational content; no public sports-line feed found. |

**Latest runtime evidence (2026-11-26 14:05 UTC):** The full 16-operator post-hardening sweep passed **12/16**. All 12 reachable operators passed the configured volume and structural-quality gates together; the four remaining operators were blocked before odds parsing: BetBoom (QRATOR HTTP 401), Liga Stavok (QRATOR warm-up block), Melbet (HTTP 403 regional restriction) and Bet-M (HTTP 403 region unavailable). Across reachable feeds there were zero duplicate event IDs, zero duplicate odd IDs and zero invalid odds. The full report is [runtime_audit_2026-11-26_full_16_after_factor_mapping_fix.json](runtime_audit_2026-11-26_full_16_after_factor_mapping_fix.json). Sport-scoped factor mapping now rejects ambiguous reused IDs instead of silently assigning a potentially incorrect market/selection; after this change, the five shared line51 feeds passed a targeted 5/5 run and all 12 reachable feeds passed a synchronized 12/12 run. Betcity remains `RolloutReady` with production enablement off. Baltbet's live grouping fallback recovers active prices when inline coefficients are empty; Bettery deduplicates repeated semantic quotes; PARI resolves sports/leagues through the source hierarchy. Source-side quote freshness remains unverified because timestamps are parser-ingestion times, not bookmaker quote-update times. Four FNS-listed operators (Tennisi, Poolbet, Golden Bet and ABET) were outside the original 16-feed runtime sweep: Tennisi is now again listed as a 1Cupis partner after its 2026-11-29 return announcement, but its direct odds feed is unverified; Poolbet's announced launch is 2026-12-01; Golden Bet and ABET have no verified public interactive line. “Blocked from this environment” is not a claim that a site is unavailable to users in Russia.

## Code changes in this phase

1. Rust registry retains all 20 FNS-listed operators. Seventeen have Rust parser instances; Poolbet, Golden Bet and ABET have explicit `not_implemented` registry records. Default runtime gates cover the 16 active operators; the four inactive entries are tracked separately.
2. Tennisi is again listed among 1Cupis partners after its 2026-11-29 return announcement. Its parser exists and has direct probes for first-party `LiveBetsLines` and `CategoryInfo` CGI routes. The new event/odds response has not yet been verified, so it is counted among the 17 active partners but not included in the 16-feed runtime gate.
3. Leon parser migrated to the current public API (`leon.bet`): fetches dynamic `ctag`, requests `inplay` and `prematch`, uses `homeAway` for participant ordering, maps sport family, preserves market lines, excludes closed/invalid runners and namespaces event IDs by feed mode.
4. Marathon runtime snapshots deduplicate repeated events and odds and discard orphan odds. Regression test covers repeated events and orphan odds.
5. Zenit runtime diagnostics now expose live parsed-event/odds linkage counts; latest probe confirms live coverage recovered to 90.1% with no duplicate IDs.
6. Runtime volume gates are bookmaker-specific for Winline, SportBet, Leon and Olimp. Quality rules (freshness, event ownership, odds validity, duplicate IDs and live/prematch coverage) are unchanged.
7. The browser runtime in the development box was missing Chrome shared libraries. Chromium and its missing libraries were installed locally in the temporary development environment so browser-based probes could run; this does not change repository dependencies.
8. Olimp now uses the current first-party platform v2 catalogue as primary transport, with bounded retries only for transient connection/5xx errors and a legacy v4 fallback for non-access failures. HTTP 401/403/429 are surfaced without proxy rotation or retries. The v2 parser follows cursor pagination, maps source market/outcome dictionaries, attaches linked-event markets, and keeps production promotion gated until source quote freshness and peak-hour repeatability are verified.
11. Shared line51 factor parsing now collapses duplicate source factor IDs that resolve to the same bookmaker/event/market/selection/line key, retaining the best available price and logging the number of collapsed source rows. This prevents duplicate odds from leaking downstream.
12. PARI resolves `sportId` through the source `sports` hierarchy when an event points to a tournament segment rather than a root sport ID. Empty event names now retain the source segment as the league; empty factor lists remain unpriced.
13. Baltbet now requests grouping metadata for every live event, not only events with inline active coefficients. For events with an empty inline `c` array, it reads active prices from the official grouping payload; an explicit suspended inline coefficient is never revived from a grouping value.
14. Runtime diagnostics now include bounded samples of duplicate odds IDs and events without linked odds, allowing source-side empty markets to be distinguished from parser omissions.
15. Fonbet, PARI, Bet24, SportBet, Leon, Olimp and Winline map BTTS and/or Even/Odd outcomes to semantic `OddsType` values rather than generic `Custom`. The shared Even/Odd normalizer checks the negative `Нечёт` form before the positive `Чёт` substring.

**Validation after this phase:** `cargo test -p parsers -- --test-threads=1` passed across all targets (parser library: 424 passed, 0 failed, 2 ignored; parser-factory integration: 12 passed; tennis integration: 2 passed). `cargo check -p parsers --all-targets --quiet`, rustfmt checks for all changed Rust files, and `git diff --check` passed. Existing dead-code warnings remain in legacy/blocked parser paths; they do not fail validation.

## Latest parser hardening — 2026-11-27 17:12 UTC

Source code and normalization changes on `work/core-engine-refactor`:

1. Shared Line51 factor resolution now fails closed if one factor ID maps to conflicting market/selection definitions within the same sport. Numeric JSON sport IDs are accepted; matching IDs are trimmed. New regression tests cover conflicting same-sport reuse and numeric sport IDs.
2. First-/second-half market normalization recognizes Russian and English spelling variants and keeps those periods separate from full-match markets. Team 1/team 2 totals, BTTS and double-chance aliases are normalized into explicit market families.
3. Total and handicap selection labels accept common bookmaker forms (`ТБ`, `ИТБ`, `ТМ`, `ИТМ`, `Ф1`, `Ф2`). Double-chance selections normalize Cyrillic `Х`, verbose alternatives and reversed labels into only `1X`, `X2` or `12`.
4. The shared Line51 classifier rejects unrecognized 1X2, BTTS and double-chance outcome captions. Even/Odd checks the negative `Нечёт` outcome before positive `Чёт` matching. The 1X2 classifier no longer uses a broad Cyrillic `х` substring that could misread `Хозяева` as a draw.
5. Winner markets can resolve an explicitly named participant to side 1 or 2 only when the normalized label exactly matches the corresponding event participant; otherwise the quote is quarantined.
6. Third-party odds aggregators are explicitly excluded from the integration architecture. Direct bookmaker endpoints and authorized direct sessions remain the only permitted feed paths.

**CI validation — commit `75c073d67b4eed176c16e695d28422f24a9d1be4`:**

- `cargo check -p parsers --all-targets --quiet`: passed.
- Parser library tests: **473 passed, 0 failed, 2 ignored** (475 discovered).
- Runtime-diagnostics integration tests: **4 passed**.
- Parser-factory integration tests: **12 passed**.
- Tennis boundary tests: **2 passed**.
- Total in this workflow: **491 passed, 0 failed, 2 ignored**.
- `cargo fmt -p parsers -- --check`: passed.

This validates compilation and deterministic tests. It does **not** make the four environment-blocked active feeds live-verified, establish source-side quote freshness, or sign off the full parser catalogue. The 12 reachable direct feeds still require peak-hour volume checks and source-vs-frontend market-depth reconciliation; unknown factors remain quarantined.

## Runtime quality rules

1. A parser must return both live and prematch feeds where the operator offers them.
2. Event IDs are stable and namespaced by feed mode if a source reuses IDs.
3. Odds must point to a returned event from the same bookmaker.
4. Odds must be finite and greater than 1.0. `Odd.timestamp` currently measures parser ingestion time (five-minute age limit; 30-second future tolerance), not the bookmaker's own quote update time. Source-side quote freshness remains unverified for the current 16 feeds unless a documented source timestamp is exposed.
5. Suspended/closed outcomes are excluded.
6. Duplicate event IDs fail quality checks; parsers should deduplicate only genuinely repeated source rows and must not merge different matches.
7. Low event volume is reported separately from data-quality failure. Current event-volume thresholds are provisional and must be checked across peak and off-peak hours; do not use the 150-live default as a universal parser correctness test.

## Known remaining blockers

- **BetBoom, Bet-M, Melbet, Liga Stavok:** access/bootstrap blocked from the current development network. Bet-M explicitly reports that the site is unavailable in this region; Melbet asks to disable VPN; BetBoom and Liga Stavok return QRATOR challenge pages. Retest from a permitted Russian network. Liga Stavok specifically requires a validated QRATOR session bootstrap; do not hardcode or invent cookies.
- **Tennisi:** return announced 2026-11-29 and current 1Cupis partner/rates pages list the operator. Existing first-party CGI probes still need post-relaunch response validation; the parser remains disabled until actual events and odds are obtained.
- **Poolbet, Golden Bet:** no operational public line verified; Poolbet official domain is failing, and Golden Bet is listed as a dormant licence.
- **ABET:** the official site is informational and does not expose a public sports-line feed.

The four active blocked operators cannot honestly be marked “working” until fresh public data or an authorized session is available. The four inactive FNS entries should be reactivated only after their betting lines resume and a real feed is verified. No placeholder parser is reported as production-ready.

## Additional correction on 2026-11-26

8. Fonbet, PARI, Marathon, Bettery and 24bet now use the source `place` field (`live`, `line`, `notActive`) to split the combined line51 event catalogue. Previous runtime counts around 3,200 Live events were false classifications and are superseded by the corrected snapshot. Direct `listBase` probes on all five official resource hosts also returned combined catalogues: 207–213 `place=live`, 79 `place=notActive`, and about 10,427–10,511 `place=line` events per response.
9. Betcity now parses valid two-way numeric `T1`/`T2` blocks that omit `D`, preserving them as custom outcomes rather than discarding them or misclassifying them as 1X2.
10. Current corrected runtime report: [runtime_audit_2026-11-26_place_filter.json](runtime_audit_2026-11-26_place_filter.json).


## Historical parser worklog and runtime audit — 2026-11-26 06:55 UTC

The historical runtime snapshot in [runtime_audit_2026-11-26_final.json](runtime_audit_2026-11-26_final.json) was taken after the parser corrections at that time. It is superseded by the 09:42 UTC snapshot linked above. Runtime gate result in this historical sample: 1/16 passed (Leon); 12/16 passed structural odds quality; four active operators were blocked by access restrictions. The volume gate is intentionally separate from structural quality.

Additional parser corrections in this work session:

1. **Baltbet:** the live parser now fetches /api/grouping/event/{id} and joins active coefficient IDs to the bookmaker’s source-declared market and outcome metadata. It preserves market names, map/period context and signed handicap/total lines. Final runtime: 78 live / 64 with odds, 3,326 prematch / 3,193 with odds, 9,407 valid odds; structural quality passed. Continue checking unmatched source coefficient IDs before calling live coverage fully complete.
2. **SportBet:** handicap lines are parsed per outcome, preserving the source sign (e.g. side 1 and side 2 may have opposite lines) and using OddsType::Handicap; previously both sides could inherit one unsigned market-level specifier and be labelled Home/Away.
3. **Winline:** live quotes arriving before their event packet are buffered and attached when the event arrives. Event/line removals clear buffered data, and the temporary buffer is capped at 512 event groups.
4. **Zenit:** sport classification now reads the current dictionary mapping; double-chance factors 4/5/6 (1X/12/X2) are parsed with strict header matching.
5. **Olimp:** sport classification follows source names and current fallback IDs. The confirmed all-sports live and line/top endpoints replace a stale 40-ID sweep and invalid /line/line/all probes; runtime acquisition fell from about 76 seconds to roughly 6–9 seconds without material catalogue loss.
6. **Fonbet and PARI:** recognizable source sport labels now take precedence over legacy numeric IDs, with IDs retained only as fallback.
7. **Line51 bookmaker integrations:** authoritative place field partitioning remains in place for Fonbet, PARI, Marathon, Bettery and 24bet.

## Validation after current corrections

- cargo test -p parsers --tests -- --test-threads=1: **408 unit tests passed, 0 failed, 2 ignored; 4 runtime-diagnostics tests passed; 12 parser-factory integration tests passed; 2 tennis-boundary tests passed.**
- cargo check -p parsers: passed.
- Parser-file rustfmt --check: passed.
- git diff --check: passed.

## Still open before parser sign-off

- Four active feeds cannot be runtime-verified from this development environment: BetBoom (QRATOR HTTP 401), Liga Stavok (QRATOR blocks warm-up before API bootstrap), Melbet (regional HTTP 403) and Bet-M (regional HTTP 403). Need permitted network or authorized session/API material; no bypass work was attempted.
- Poolbet, Golden Bet and ABET have no verified operational public interactive sports line. Tennisi's public site has relaunched, but its full event-feed operation remains unverified. All four remain accounted for in the 20-operator registry.
- Eleven reachable feeds are below their current configured volume targets in this sample. Gather peak-hour source-side counts before changing thresholds.
- bookmaker_quote_freshness_verified=false for all 16 runtime records: parser ingestion timestamps are not bookmaker quote-update timestamps.
- Baltbet source grouping did not resolve every active coefficient/outcome ID in the source payload; although structural quality passed in the final snapshot, keep market-level reconciliation under review.

No scanner or arbitrage-engine work has started. Parser sign-off remains blocked by the open items above.

## Latest full runtime sweep — 2026-11-26 09:42 UTC

- Snapshot: [runtime_audit_2026-11-26_0942_all_russian.json](runtime_audit_2026-11-26_0942_all_russian.json).
- Runtime gate: **5/16 passed** (Betcity, Leon, SportBet, Winline, Zenit).
- Structural odds quality: **12/16 passed**; four active operators remain access-blocked from this environment (BetBoom, Liga Stavok, Melbet, Bet-M).
- Seven reachable operators pass structural quality but miss a volume threshold: Baltbet, Bet24, Bettery, Fonbet, Marathon, Olimp, PARI. Baltbet is one priced live event below its current gate; Olimp is 17 prematch events below its current gate.
- All 12 reachable reports have zero duplicate event IDs, zero duplicate odd IDs and zero invalid odds. Parser-ingestion timestamps still do not prove bookmaker-side quote freshness.
- No parser code changed during this diagnostic sweep.

## Official auxiliary routes checked — 2026-11-26

These routes were checked as legal, first-party alternatives to the blocked sportsbook pages. They are **not** counted as odds feeds:

- **BetBoom:** the official documentation route (`/pages/documentation`) and root page returned an access challenge/403 from the independent browser environment as well. No public feed documentation was exposed. Support contact shown by the official challenge page: `support@betboom.ru`.
- **Liga Stavok:** `top.ligastavok.ru` is publicly readable and lists selected weekly events, but its event links lead back to the protected main sportsbook and the page does not expose bookmaker prices. It may be useful as an auxiliary event-discovery source only. Main line remains QRATOR-blocked. Official contact shown on the challenge page: `info@ligastavok.ru`.
- **Melbet:** `livescore.melbet.ru` is publicly readable and exposes live score/event listings, but no bookmaker odds were found there. The official Russian prematch/live/event pages return an explicit regional denial (`Cloudflare ERROR 1000s box`) from the independent browser environment. The livescore host can be considered an auxiliary score/status source, not a replacement odds feed. Official site lists `support@melbet.ru`.

No third-party odds providers were added or evaluated as fallback sources. No CAPTCHA, anti-bot challenge, login, or regional access control was bypassed. Next legal options are operator-confirmed data access or a user-authorized session in an environment where the operator permits access; neither is currently available to this development box.

## Latest full runtime sweep — 2026-11-26 12:50 UTC

- Snapshot: [runtime_audit_2026-11-26_1250_all_russian.json](runtime_audit_2026-11-26_1250_all_russian.json).
- Runtime gate: **5/16 passed** (Betcity, Leon, SportBet, Winline, Zenit).
- Structural odds quality: **12/16 passed**; four active operators remain access-blocked from this environment (BetBoom, Liga Stavok, Melbet, Bet-M).
- Seven reachable operators pass structural quality but miss a volume threshold: Baltbet, Bet24, Bettery, Fonbet, Marathon, Olimp, PARI.
- All 12 reachable reports have zero duplicate event IDs, zero duplicate odd IDs and zero invalid odds. Parser-ingestion timestamps still do not prove bookmaker-side quote freshness.
- The 09:42 snapshot is retained as a historical comparison; no parser code changed between the two runtime sweeps.

## Latest full runtime sweep — 2026-11-26 17:12 UTC

- Snapshot: [runtime_audit_2026-11-26_1712_full_16.json](runtime_audit_2026-11-26_1712_full_16.json).
- Runtime gate: **12/16 passed**. All 12 reachable feeds passed both configured volume gates and structural quality checks.
- Aggregate reachable-feed catalogue: **41,190 events** (2,216 live / 38,974 prematch). The four blocked operators returned no parsed events and are excluded from those aggregate counts.
- Structural checks across all 16 reports: **0 duplicate event IDs, 0 duplicate odds IDs, 0 invalid odds and 0 stale-ingestion flags**.
- The four pre-parse blockers are unchanged: BetBoom (QRATOR HTTP 401), Liga Stavok (QRATOR blocks warm-up before API bootstrap), Melbet (regional HTTP 403) and Bet-M (regional HTTP 403). No challenge, CAPTCHA, authentication or regional restriction was bypassed.
- Nightly strict status remains **fail / exit 2** because those four active feeds are unavailable to this development environment; this does not indicate a parsing regression in the 12 reachable feeds.
- `bookmaker_quote_freshness_verified=false` remains in force: zero stale-ingestion flags do not prove that source-side bookmaker quote timestamps are fresh. Parser ingestion timestamps are not bookmaker quote-update timestamps.

## Baltbet targeted live recheck — 2026-11-26 17:23 UTC

- Snapshot: [runtime_audit_2026-11-26_1723_baltbet_targeted.json](runtime_audit_2026-11-26_1723_baltbet_targeted.json).
- Result: **4,001 events** (208 live / 3,793 prematch), 20,840 valid odds, 96.5% overall odds coverage and 94.2% live odds coverage. Volume and structural-quality gates passed; duplicate event IDs, duplicate odds IDs, invalid odds and stale-ingestion flags were all zero.
- A live-source fixture for an active Baltbet esports event was added at `crates/parsers/tests/fixtures/baltbet_live_grouping_active_event.json`. Its grouping contains 5 markets and 11 priced outcomes; the new regression test confirms all 11 are normalized into valid odds.
- Several other sampled events returned `isActive=false` or empty market arrays when checked directly. A separate 209-event grouping-endpoint probe at concurrency 8 returned HTTP 200 for all 209 requests. The source changes market availability during live play; no reproducible extraction defect or persistent endpoint throttling was established, so the fetch algorithm was not changed speculatively.
