# Direct bookmaker feed recovery — 2026-12-07

Scope: first-party bookmaker sources only. Third-party odds aggregators and paid feed APIs are explicitly excluded.

## Findings

### Tennisi — first-party CGI feed is still discoverable

The current parser already targets the legacy public CGI surface:

- Live: `https://tennisi.bet/rt/cgi/!book2_free.LiveBetsLines?val=1&gameid=5&categoryid=29010669&lang=rus&tbnohdr=1`
- Prematch category: `https://tennisi.bet/rt/cgi/!rt_home.CategoryInfo?gameid=5&categoryid={category_id}&more={horizon}&lang=rus`
- Category discovery: `https://tennisi.bet/sport/{slug}`

A current indexed first-party Tennisi CGI URL is present in public search results:
`https://tennisi.bet/rt/cgi/!rt_home.CategoryInfo?gameid=5&categoryid=138&more=today&lang=rus`

However, live retrieval from this environment failed. Search indexing is not runtime validation. Do not mark Tennisi ready until the parser receives non-empty current payloads and extracts linked events + odds in a live runtime run.

The existing parser correctly attempts Windows-1251 decoding and detects the maintenance/soon-back page. Keep those safeguards. Do not promote legacy category IDs to authoritative IDs; discovered IDs must remain primary.

### Bet-M — browser-rendered extraction remains unverified

Existing implementation probes the public live and sport routes with headless Chrome and attempts to extract event/market/selection labels from the DOM. No independently verified first-party JSON feed endpoint was found in this research pass. Next investigation must capture network requests initiated by the first-party page in an authenticated/normal browser session, then classify XHR/fetch and WebSocket frames. Do not infer odds from unrelated numeric DOM text.

### MelBet — bootstrap-only transport hints are not a working parser

The current implementation explicitly describes transport collection as passive hints only and states that WebSocket interception/frame decoding/runtime transport execution is not enabled. This is diagnostic groundwork, not a successful odds feed. Next work: instrument the first-party sportsbook page's network lifecycle, capture the exact bootstrap requests and subsequent feed messages, then implement the observed protocol with bounded reconnect/backoff and schema validation. Do not promote a discovered URL until it returns current bookmaker-owned events and prices.

### BetBoom — first-party endpoint remains unidentified

No reliable first-party public API contract or endpoint was established in this pass. Third-party pages claiming a generic “BetBoom API” and odds aggregators are not acceptable evidence. Next work: inspect first-party page network traffic and application bundles, record host/path/method/required headers/cookies/response schema, and replay only public website requests. If session or anti-bot controls prevent access, report the exact blocker rather than returning fabricated readiness.

### Liga Stavok — first-party endpoint remains unidentified

No reliable first-party public API contract or endpoint was established in this pass. Next work: inspect first-party site bundles and browser network traffic, distinguishing line/live feeds from account, tracking, and promotional APIs. Validate response data against visible event pages before implementation.

## Runtime acceptance gates (all mandatory)

1. Non-empty current payload from the bookmaker's own domain.
2. Event identity is stable and bookmaker-scoped.
3. At least one real market with named selection and valid decimal odds is linked to each counted event.
4. Live/prematch classification comes from source route or source metadata, not a default fallback when it can be determined.
5. Market/selection/line participate in odd identity; no collisions across distinct markets.
6. Source quote-update timestamp is captured where provided. Ingestion time must never be represented as bookmaker quote freshness.
7. Suspended/closed selections are excluded or explicitly marked unavailable.
8. Runtime KPI is met using unique price-bearing events, not raw scoreboard cards.
9. Repeated snapshots show stable parsing and bounded latency; empty/error responses remain failures.
10. CI and a fresh live runtime report both pass. A green compile/test suite alone is not parser acceptance.

## Evidence limitation

This research pass did not establish current runtime availability for the four blocked bookmakers. Firecrawl could not retrieve Tennisi's CGI URL or the bookmaker pages directly in this environment. The first-party Tennisi URL above is a search-index lead only. No endpoint in this document should be treated as runtime-confirmed until the acceptance gates pass.
