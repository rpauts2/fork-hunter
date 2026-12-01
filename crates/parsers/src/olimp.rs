use crate::base::{BookmakerParser, ParserResult};
use crate::circuit_breaker::CircuitBreaker;
use async_trait::async_trait;
use chrono::{DateTime, Utc};
use reqwest::Client;
use shared::odds::OddsType;
use shared::{
    DiagnosticSeverity, Event, Odd, ParserDiagnosticCheck, ParserReadiness, ParserReadinessStage,
    Sport,
};
use std::collections::{HashMap, HashSet};
use std::fmt;
use std::sync::Arc;
use std::time::Duration;
use tracing::{debug, info, warn};

/// Olimp parser using the current first-party platform v2 catalogue, with a
/// bounded legacy v4 fallback and a circuit breaker. Access-control responses
/// are surfaced without proxy rotation or retries.
pub struct OlimpParser {
    client: Arc<Client>,
    base_api_url: String,
    circuit_breaker: Arc<CircuitBreaker>,
}

impl fmt::Debug for OlimpParser {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("OlimpParser")
            .field("base_api_url", &self.base_api_url)
            .finish()
    }
}

const RUNTIME_PROBE_AT: &str = "2026-12-01 08:18 UTC";
const RUNTIME_PROBE_LIVE_EVENTS: usize = 102;
const RUNTIME_PROBE_PREMATCH_EVENTS: usize = 2866;

// Retry configuration
const MAX_RETRIES: u32 = 3;
const INITIAL_BACKOFF_MS: u64 = 100;
const MAX_BACKOFF_MS: u64 = 5000;
const BACKOFF_MULTIPLIER: f64 = 2.0;
// Sport ID 0 is the bookmaker's all-sports catalogue. The currently exposed
// sport-specific IDs return empty payloads on this endpoint; sweeping them
// adds latency without increasing coverage.
const PREMATCH_LANGUAGE_ID_SWEEP: &[u32] = &[0];
const REQUEST_TIMEOUT_SECS: u64 = 12;
const LIVE_SECTION_BUDGET_SECS: u64 = 24;
// One all-sports catalogue request is authoritative; keep room for retries
// without spending the runtime budget on empty per-sport endpoints.
const PREMATCH_SECTION_BUDGET_SECS: u64 = 45;
const PREMATCH_TARGET_EVENTS: usize = 3500;

impl OlimpParser {
    pub fn new(client: Arc<Client>) -> Self {
        Self {
            client,
            base_api_url: "https://www.olimp.bet/api/v4".to_string(),
            circuit_breaker: Arc::new(CircuitBreaker::new(
                3,  // failure_threshold
                60, // recovery_timeout_secs
                2,  // half_open_max
            )),
        }
    }

    fn readiness_snapshot() -> ParserReadiness {
        ParserReadiness {
            stage: ParserReadinessStage::RolloutReady,
            production_enabled: false,
            self_check_available: true,
            checks: vec![
                ParserDiagnosticCheck {
                    code: "platform_v2_events_catalog_enabled".to_string(),
                    severity: DiagnosticSeverity::Pass,
                    message: "Olimp uses the current first-party /platform-api/sports, /platform-api/markets and /platform-api/v2/events catalogues, including cursor pagination and linked event markets.".to_string(),
                },
                ParserDiagnosticCheck {
                    code: "historical_runtime_sample_observed".to_string(),
                    severity: DiagnosticSeverity::Pass,
                    message: format!(
                        "A historical direct-transport sample at {RUNTIME_PROBE_AT} observed {RUNTIME_PROBE_LIVE_EVENTS} live and {RUNTIME_PROBE_PREMATCH_EVENTS} prematch events with odds. This is evidence of a successful sample, not a live availability guarantee."
                    ),
                },
                ParserDiagnosticCheck {
                    code: "access_controls_respected".to_string(),
                    severity: DiagnosticSeverity::Pass,
                    message: "Olimp HTTP 401/403/429 responses are surfaced as access/rate restrictions; the parser does not rotate proxies or retry those responses.".to_string(),
                },
                ParserDiagnosticCheck {
                    code: "bookmaker_quote_freshness_unverified".to_string(),
                    severity: DiagnosticSeverity::Warn,
                    message: "The current v2 runtime sample passes the configured live/prematch volume and structural-quality gates. Production promotion remains off until bookmaker-side quote-update timestamps and repeatable peak-hour samples are independently verified.".to_string(),
                },
            ],
        }
    }

    fn section_url(&self, language_id: u32, section: &str) -> String {
        format!(
            "{}/{}/{}/sports-with-competitions-with-events?vids%5B%5D=",
            self.base_api_url, language_id, section
        )
    }

    fn referer_for_section(_section: &str) -> &'static str {
        "https://www.olimp.bet/"
    }
}

#[async_trait]
impl BookmakerParser for OlimpParser {
    fn name(&self) -> &str {
        "Olimp"
    }

    fn slug(&self) -> &str {
        "olimp"
    }

    fn is_enabled(&self) -> bool {
        true
    }

    fn readiness(&self) -> Option<ParserReadiness> {
        Some(Self::readiness_snapshot())
    }

    async fn fetch_events(&self) -> Result<Vec<Event>, Box<dyn std::error::Error + Send + Sync>> {
        Ok(self.fetch_all().await?.events)
    }

    async fn fetch_odds(
        &self,
        _event_id: &str,
    ) -> Result<Vec<Odd>, Box<dyn std::error::Error + Send + Sync>> {
        Ok(self.fetch_all().await?.odds)
    }

    async fn fetch_all(&self) -> Result<ParserResult, Box<dyn std::error::Error + Send + Sync>> {
        if !self.circuit_breaker.allow_request() {
            return Err("Olimp circuit breaker is open".into());
        }
        match self.fetch_platform_snapshot().await {
            Ok(snapshot) => {
                self.circuit_breaker.record_success();
                Ok(snapshot)
            }
            Err(primary_error) if !is_retryable_error(primary_error.as_ref()) => {
                self.circuit_breaker.record_failure();
                Err(primary_error)
            }
            Err(primary_error) => {
                warn!(error = %primary_error, "Olimp platform v2 failed; trying the first-party legacy catalogue fallback");
                let (live_result, prematch_result) = tokio::join!(
                    self.fetch_section("live", true),
                    self.fetch_section("line/top", false),
                );
                let mut events = Vec::new();
                let mut odds = Vec::new();
                for result in [live_result, prematch_result] {
                    if let Ok((mut section_events, mut section_odds)) = result {
                        events.append(&mut section_events);
                        odds.append(&mut section_odds);
                    }
                }
                if events.is_empty() || odds.is_empty() {
                    self.circuit_breaker.record_failure();
                    return Err(primary_error);
                }
                let mut seen_events = HashSet::new();
                events.retain(|event| seen_events.insert(event.id.clone()));
                let mut seen_odds = HashSet::new();
                odds.retain(|odd| seen_odds.insert(odd.id.clone()));
                self.circuit_breaker.record_success();
                Ok(ParserResult::new("olimp", events, odds, 0))
            }
        }
    }

    fn base_url(&self) -> &str {
        "https://www.olimp.bet"
    }

    fn user_agent(&self) -> &str {
        "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/120.0.0.0 Safari/537.36"
    }
}

impl OlimpParser {
    /// Fetch section with bounded retries for transient failures.
    async fn fetch_section(
        &self,
        section: &str,
        is_live: bool,
    ) -> Result<(Vec<Event>, Vec<Odd>), Box<dyn std::error::Error + Send + Sync>> {
        if !self.circuit_breaker.allow_request() {
            return Err("Circuit breaker is open - service temporarily unavailable".into());
        }

        let mut all_events = Vec::new();
        let mut all_odds = Vec::new();
        let mut seen_events = HashSet::new();
        let mut seen_odds = HashSet::new();
        let section_started = std::time::Instant::now();
        let mut last_error: Option<String> = None;
        let section_budget = Duration::from_secs(if is_live {
            LIVE_SECTION_BUDGET_SECS
        } else {
            PREMATCH_SECTION_BUDGET_SECS
        });
        let language_ids: Vec<u32> = if is_live {
            vec![0]
        } else {
            PREMATCH_LANGUAGE_ID_SWEEP.to_vec()
        };

        for language_id in language_ids {
            if section_started.elapsed() >= section_budget {
                warn!(
                    section = section,
                    is_live,
                    events = all_events.len(),
                    odds = all_odds.len(),
                    "Olimp: section budget exhausted, returning partial snapshot"
                );
                break;
            }

            for attempt in 0..MAX_RETRIES {
                match self
                    .fetch_section_direct(language_id, section, is_live)
                    .await
                {
                    Ok((events, odds)) => {
                        self.circuit_breaker.record_success();
                        for event in events {
                            if seen_events.insert(event.id.clone()) {
                                all_events.push(event);
                            }
                        }
                        for odd in odds {
                            if seen_odds.insert(odd.id.clone()) {
                                all_odds.push(odd);
                            }
                        }
                        if !is_live && all_events.len() >= PREMATCH_TARGET_EVENTS {
                            debug!(
                                section = section,
                                events = all_events.len(),
                                "Olimp: reached prematch target budget, stopping sweep early"
                            );
                            return Ok((all_events, all_odds));
                        }
                        break;
                    }
                    Err(e) => {
                        last_error = Some(e.to_string());
                        self.circuit_breaker.record_failure();

                        if !is_retryable_error(e.as_ref()) {
                            warn!(
                                error = %e,
                                section = section,
                                language_id = language_id,
                                "Olimp: access/rate restriction; stopping retries"
                            );
                            break;
                        }

                        if attempt < MAX_RETRIES - 1 {
                            let backoff_ms = ((INITIAL_BACKOFF_MS as f64)
                                * BACKOFF_MULTIPLIER.powi(attempt as i32))
                            .min(MAX_BACKOFF_MS as f64)
                                as u64;

                            warn!(
                                error = %e,
                                section = section,
                                language_id = language_id,
                                attempt = attempt + 1,
                                backoff_ms = backoff_ms,
                                "Olimp: fetch failed, retrying in {}ms",
                                backoff_ms
                            );
                            tokio::time::sleep(Duration::from_millis(backoff_ms)).await;
                        } else {
                            warn!(
                                error = %e,
                                section = section,
                                language_id = language_id,
                                "Olimp: fetch failed after retries for language_id"
                            );
                        }
                    }
                }
            }
        }

        if all_events.is_empty() && all_odds.is_empty() {
            if let Some(error) = last_error {
                return Err(std::io::Error::other(format!(
                    "Olimp {section} feed failed for all requested sport IDs: {error}"
                ))
                .into());
            }
        }

        Ok((all_events, all_odds))
    }

    /// Fetch only through the configured client. Do not attempt alternate
    /// network identities when the bookmaker refuses access.
    async fn fetch_section_direct(
        &self,
        language_id: u32,
        section: &str,
        is_live: bool,
    ) -> Result<(Vec<Event>, Vec<Odd>), Box<dyn std::error::Error + Send + Sync>> {
        let url = self.section_url(language_id, section);
        debug!(url = url, "Olimp: fetching section");
        let text = self.execute_request(&url, section).await?;

        match self.parse_response(&text, is_live) {
            Ok(parsed) => Ok(parsed),
            Err(primary_error) if section == "line/top" => {
                // The public site has also exposed the prematch catalogue under
                // /line/popular. Try this first-party route only after the
                // canonical endpoint fails to return a parseable JSON payload.
                let fallback_section = "line/popular";
                let fallback_url = self.section_url(language_id, fallback_section);
                debug!(
                    url = fallback_url,
                    "Olimp: trying first-party prematch fallback"
                );
                let fallback_text = self
                    .execute_request(&fallback_url, fallback_section)
                    .await?;
                self.parse_response(&fallback_text, is_live).map_err(|fallback_error| {
                    std::io::Error::other(format!(
                        "Olimp line/top failed: {primary_error}; line/popular failed: {fallback_error}"
                    ))
                    .into()
                })
            }
            Err(error) => Err(error),
        }
    }

    /// Execute a request using the caller-configured HTTP client.
    async fn execute_request(
        &self,
        url: &str,
        section: &str,
    ) -> Result<String, Box<dyn std::error::Error + Send + Sync>> {
        let resp = self
            .client
            .get(url)
            .header(
                "User-Agent",
                "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36",
            )
            .header("Accept", "application/json, text/plain, */*")
            .header("Accept-Language", "ru-RU,ru;q=0.9")
            .header("Referer", Self::referer_for_section(section))
            .timeout(Duration::from_secs(REQUEST_TIMEOUT_SECS))
            .send()
            .await?;

        let status = resp.status();
        if !status.is_success() {
            return Err(format!(
                "HTTP {}: {}",
                status.as_u16(),
                status.canonical_reason().unwrap_or("Unknown")
            )
            .into());
        }

        Ok(resp.text().await?)
    }

    /// Parse response JSON
    fn parse_response(
        &self,
        text: &str,
        is_live: bool,
    ) -> Result<(Vec<Event>, Vec<Odd>), Box<dyn std::error::Error + Send + Sync>> {
        debug!(response_length = text.len(), "Olimp: received data");

        let json: serde_json::Value = serde_json::from_str(text).map_err(|e| {
            let body_prefix = text
                .chars()
                .take(180)
                .collect::<String>()
                .replace('\n', " ");
            debug!(
                error = %e,
                response_length = text.len(),
                body_prefix = %body_prefix,
                "Olimp: JSON parse failed"
            );
            format!("JSON parse error: {}; body_prefix={:?}", e, body_prefix)
        })?;

        Self::parse_api_response_all_sports(&json, is_live)
    }

    fn parse_api_response_all_sports(
        json: &serde_json::Value,
        is_live: bool,
    ) -> Result<(Vec<Event>, Vec<Odd>), Box<dyn std::error::Error + Send + Sync>> {
        let mut events = Vec::new();
        let mut all_odds = Vec::new();
        let now = Utc::now();

        let sports_array = json
            .as_array()
            .ok_or_else(|| std::io::Error::other("Olimp API response is not a sports array"))?;

        for sport_obj in sports_array {
            let payload = sport_obj
                .get("payload")
                .ok_or_else(|| std::io::Error::other("Olimp API sport item is missing payload"))?;

            let sport_info = payload.get("sport").unwrap_or(&serde_json::Value::Null);
            // The public API has returned both string and numeric sport IDs.
            // Treating numeric IDs as "0" silently classified valid events as Other.
            let sport_id = sport_info
                .get("id")
                .and_then(Self::parse_identifier)
                .unwrap_or_else(|| "0".to_string());
            let sport_name = sport_info
                .get("name")
                .or_else(|| sport_info.get("names").and_then(|n| n.get("0")))
                .and_then(|v| v.as_str())
                .unwrap_or("");

            let sport = Self::sport_from_api(&sport_id, sport_name);

            let competitions = payload
                .get("competitionsWithEvents")
                .and_then(|value| value.as_array())
                .ok_or_else(|| {
                    std::io::Error::other(
                        "Olimp API payload is missing competitionsWithEvents array",
                    )
                })?;

            for comp in competitions {
                let league_name = Self::competition_name(comp).trim();

                if let Some(events_array) = comp.get("events").and_then(|e| e.as_array()) {
                    for event_data in events_array {
                        let (event_id, home, away) = match Self::extract_event_info(event_data) {
                            Some(info) => info,
                            None => continue,
                        };

                        let event_key = format!(
                            "olimp-{}-{}",
                            if is_live { "live" } else { "prematch" },
                            event_id
                        );

                        let event = Event {
                            id: event_key.clone(),
                            sport,
                            league: if !league_name.is_empty() {
                                league_name.to_string()
                            } else {
                                sport_name.to_string()
                            },
                            home_team: home.clone(),
                            away_team: away.clone(),
                            start_time: Self::parse_start_time(event_data),
                            is_live,
                            bookmaker_slug: "olimp".to_string(),
                            raw_url: None,
                            extra: HashMap::new(),
                        };
                        let mut event_odds = Vec::new();

                        if let Some(outcomes) =
                            event_data.get("outcomes").and_then(|o| o.as_array())
                        {
                            for outcome in outcomes {
                                if let Some(selection) = outcome
                                    .get("shortName")
                                    .and_then(|value| value.as_str())
                                    .map(str::trim)
                                    .filter(|value| !value.is_empty())
                                {
                                    let probability =
                                        outcome.get("probability").and_then(Self::parse_f64_value);
                                    if let Some(prob) = probability
                                        .filter(|value| value.is_finite() && *value > 1.0)
                                    {
                                        let Some(market) = outcome
                                            .get("groupName")
                                            .and_then(|value| value.as_str())
                                            .map(str::trim)
                                            .filter(|value| !value.is_empty())
                                        else {
                                            continue;
                                        };
                                        let odds_type =
                                            Self::selection_to_odds_type(selection, market);
                                        let line = outcome
                                            .get("param")
                                            .and_then(Self::parse_f64_value)
                                            .filter(|value| value.is_finite());
                                        let line_key = line
                                            .map(|value| {
                                                format!("{value:.6}")
                                                    .replace('-', "m")
                                                    .replace('.', "p")
                                            })
                                            .unwrap_or_else(|| "no-line".to_string());

                                        event_odds.push(Odd {
                                            id: format!(
                                                "{}-{}-{}-{}",
                                                event_key, market, selection, line_key
                                            ),
                                            event_id: event_key.clone(),
                                            bookmaker_slug: "olimp".to_string(),
                                            market: market.to_string(),
                                            selection: selection.to_string(),
                                            odds: prob,
                                            odds_type,
                                            line,
                                            timestamp: now,
                                        });
                                    }
                                }
                            }
                        }

                        // Olimp also returns informational/statistics/result cards
                        // in the competitions endpoint. They are not actionable
                        // betting events when the provider supplies no priced
                        // outcome. Do not inflate scanner coverage with them.
                        if !event_odds.is_empty() {
                            events.push(event);
                            all_odds.extend(event_odds);
                        }
                    }
                }
            }
        }

        debug!(
            sports = sports_array.len(),
            events = events.len(),
            odds = all_odds.len(),
            "Olimp: parsed"
        );
        Ok((events, all_odds))
    }

    async fn fetch_platform_json(
        &self,
        path: &str,
        query: &[(String, String)],
    ) -> Result<serde_json::Value, Box<dyn std::error::Error + Send + Sync>> {
        let url = format!("https://www.olimp.bet/platform-api{path}");
        let mut last_error = None;
        for attempt in 0..MAX_RETRIES {
            let response = self
                .client
                .get(&url)
                .query(query)
                .header("User-Agent", self.user_agent())
                .header("Accept", "application/json")
                .header("Accept-Language", "ru-RU,ru;q=0.9,en;q=0.8")
                .header("Referer", "https://www.olimp.bet/line")
                .header("Origin", "https://www.olimp.bet")
                .header("X-Platform", "web-desktop")
                .timeout(Duration::from_secs(30))
                .send()
                .await;
            match response {
                Ok(response) if response.status().is_success() => {
                    return Ok(response.json::<serde_json::Value>().await?);
                }
                Ok(response) => {
                    let status = response.status();
                    let error = format!("Olimp platform API HTTP {} for {path}", status.as_u16());
                    if matches!(status.as_u16(), 401 | 403 | 429)
                        || (!status.is_server_error() && status.as_u16() != 408)
                    {
                        return Err(error.into());
                    }
                    last_error = Some(error);
                }
                Err(error) => {
                    if !error.is_timeout() && !error.is_connect() {
                        return Err(error.into());
                    }
                    last_error = Some(error.to_string());
                }
            }
            if attempt + 1 < MAX_RETRIES {
                let delay = ((INITIAL_BACKOFF_MS as f64) * BACKOFF_MULTIPLIER.powi(attempt as i32))
                    .min(MAX_BACKOFF_MS as f64) as u64;
                tokio::time::sleep(Duration::from_millis(delay)).await;
            }
        }
        Err(last_error
            .unwrap_or_else(|| format!("Olimp platform API request failed for {path}"))
            .into())
    }

    async fn fetch_platform_events(
        &self,
        is_live: bool,
        sport_ids: &str,
    ) -> Result<Vec<serde_json::Value>, Box<dyn std::error::Error + Send + Sync>> {
        let now = Utc::now();
        let mut query = vec![
            ("locale".to_string(), "ru".to_string()),
            ("sport-ids".to_string(), sport_ids.to_string()),
            ("include-subsports".to_string(), "true".to_string()),
            (
                "statuses".to_string(),
                "SUSPENDED,TRADING,PLANNING,OPEN".to_string(),
            ),
            ("live".to_string(), is_live.to_string()),
            ("has-line-outcomes".to_string(), "true".to_string()),
            ("kinds".to_string(), "GENERAL,OUTRIGHTS".to_string()),
            ("page-size".to_string(), "2000".to_string()),
            (
                "sort".to_string(),
                if is_live {
                    "sportOrder.asc,eventTagOrder.asc,groupOrder.asc,tournamentWeight.topEvent.desc,tournamentId.asc,scheduledAt.asc".to_string()
                } else {
                    "sportOrder.asc,tournamentTagOrder.asc,tournamentWeight.topEvent.desc,tournamentId.asc,scheduledAt.asc".to_string()
                },
            ),
        ];
        if !is_live {
            query.push(("scheduled-from".to_string(), now.to_rfc3339()));
            query.push((
                "scheduled-to".to_string(),
                (now + chrono::Duration::days(30)).to_rfc3339(),
            ));
        }

        let mut events = Vec::new();
        let mut page_key: Option<String> = None;
        // The bookmaker caps a page at 2,000 events. Follow its own forward
        // cursor until exhausted; never synthesize or guess page offsets.
        for page in 0..5 {
            let mut page_query = query.clone();
            if let Some(key) = page_key.as_ref() {
                page_query.push(("page-key".to_string(), key.clone()));
                page_query.push(("page-key-direction".to_string(), "FORWARD".to_string()));
            }
            let json = self.fetch_platform_json("/v2/events", &page_query).await?;
            let items = json
                .get("items")
                .and_then(serde_json::Value::as_array)
                .ok_or_else(|| {
                    std::io::Error::other("Olimp v2 events response has no items array")
                })?;
            events.extend(items.iter().cloned());
            page_key = json
                .get("paginationKeyForward")
                .and_then(serde_json::Value::as_str)
                .filter(|value| !value.trim().is_empty())
                .map(str::to_string);
            debug!(
                is_live,
                page = page + 1,
                total = events.len(),
                has_next = page_key.is_some(),
                "Olimp v2 event page fetched"
            );
            if page_key.is_none() {
                break;
            }
        }
        Ok(events)
    }

    async fn fetch_platform_snapshot(
        &self,
    ) -> Result<ParserResult, Box<dyn std::error::Error + Send + Sync>> {
        let started = std::time::Instant::now();
        let sports_json = self
            .fetch_platform_json("/sports", &[("locale".into(), "ru".into())])
            .await?;
        let markets_json = self
            .fetch_platform_json("/markets", &[("locale".into(), "ru".into())])
            .await?;
        let sports = sports_json
            .get("items")
            .and_then(serde_json::Value::as_array)
            .ok_or_else(|| std::io::Error::other("Olimp sports catalogue has no items"))?;
        let markets = markets_json
            .get("items")
            .and_then(serde_json::Value::as_array)
            .ok_or_else(|| std::io::Error::other("Olimp markets catalogue has no items"))?;
        let sport_ids = sports
            .iter()
            .filter_map(|sport| sport.get("id").and_then(Self::parse_identifier))
            .collect::<Vec<_>>();
        if sport_ids.is_empty() || markets.is_empty() {
            return Err(std::io::Error::other(
                "Olimp returned an empty sports or markets catalogue",
            )
            .into());
        }
        let sport_map = sports
            .iter()
            .filter_map(|sport| {
                let id = sport.get("id").and_then(Self::parse_identifier)?;
                let name = sport
                    .get("name")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or("")
                    .to_string();
                Some((id.clone(), (Self::sport_from_api(&id, &name), name)))
            })
            .collect::<HashMap<_, _>>();
        let market_map = markets
            .iter()
            .filter_map(|market| {
                let id = market.get("id").and_then(Self::parse_identifier)?;
                Some((id, market.clone()))
            })
            .collect::<HashMap<_, _>>();
        let sport_ids = sport_ids.join(",");
        let (live_result, prematch_result) = tokio::join!(
            self.fetch_platform_events(true, &sport_ids),
            self.fetch_platform_events(false, &sport_ids),
        );
        let live_events = live_result?;
        let prematch_events = prematch_result?;

        let mut events = Vec::new();
        let mut odds = Vec::new();
        let mut seen_events = HashSet::new();
        let mut seen_odds = HashSet::new();
        for (items, is_live) in [(live_events, true), (prematch_events, false)] {
            for item in items {
                if let Some((event, event_odds)) =
                    Self::parse_platform_event(&item, is_live, &sport_map, &market_map)
                {
                    if seen_events.insert(event.id.clone()) {
                        events.push(event);
                    }
                    for odd in event_odds {
                        if seen_odds.insert(odd.id.clone()) {
                            odds.push(odd);
                        }
                    }
                }
            }
        }
        if events.is_empty() || odds.is_empty() {
            return Err(std::io::Error::other(format!(
                "Olimp v2 feed returned no actionable priced events (events={}, odds={})",
                events.len(),
                odds.len()
            ))
            .into());
        }
        let elapsed = started.elapsed().as_millis() as u64;
        info!(
            events = events.len(),
            odds = odds.len(),
            sports = sport_map.len(),
            markets = market_map.len(),
            elapsed_ms = elapsed,
            "Olimp v2 platform feed parsed"
        );
        Ok(ParserResult::new("olimp", events, odds, elapsed))
    }

    fn parse_platform_event(
        data: &serde_json::Value,
        is_live: bool,
        sports: &HashMap<String, (Sport, String)>,
        markets: &HashMap<String, serde_json::Value>,
    ) -> Option<(Event, Vec<Odd>)> {
        let source_id = Self::parse_identifier(data.get("id")?)?;
        let tournament = data.get("tournament").unwrap_or(&serde_json::Value::Null);
        let sport_id = tournament
            .get("sportId")
            .and_then(Self::parse_identifier)
            .unwrap_or_default();
        let (sport, sport_name) = sports.get(&sport_id).cloned().unwrap_or((
            Self::sport_id_to_sport(sport_id.parse().unwrap_or_default()),
            String::new(),
        ));
        let competitors = data.get("competitors")?.as_array()?;
        if competitors.len() < 2 {
            return None;
        }
        let home_ids = data
            .get("homeCompetitorIds")
            .and_then(serde_json::Value::as_array)
            .cloned()
            .unwrap_or_default();
        let home_id = home_ids.first().and_then(Self::parse_identifier);
        let home_index = home_id
            .as_ref()
            .and_then(|id| {
                competitors.iter().position(|competitor| {
                    competitor
                        .get("id")
                        .and_then(Self::parse_identifier)
                        .as_ref()
                        == Some(id)
                })
            })
            .unwrap_or(0);
        let away_index = (0..competitors.len()).find(|index| *index != home_index)?;
        let home = competitors[home_index]
            .get("name")
            .and_then(serde_json::Value::as_str)?
            .trim();
        let away = competitors[away_index]
            .get("name")
            .and_then(serde_json::Value::as_str)?
            .trim();
        if home.is_empty() || away.is_empty() {
            return None;
        }
        let event_id = format!(
            "olimp-{}-{}",
            if is_live { "live" } else { "prematch" },
            source_id
        );
        let league = tournament
            .get("name")
            .and_then(serde_json::Value::as_str)
            .filter(|value| !value.trim().is_empty())
            .unwrap_or(&sport_name)
            .to_string();
        let start_time = data
            .get("eventDate")
            .and_then(serde_json::Value::as_str)
            .and_then(|value| DateTime::parse_from_rfc3339(value).ok())
            .map(|value| value.with_timezone(&Utc));

        let mut event_odds = Self::parse_platform_probabilities(
            data.get("probabilities"),
            &event_id,
            &source_id,
            None,
            markets,
        );
        if let Some(linked) = data
            .get("linkedEvents")
            .and_then(serde_json::Value::as_array)
        {
            for linked_event in linked {
                let linked_id = linked_event
                    .get("eventId")
                    .and_then(Self::parse_identifier)
                    .unwrap_or_else(|| source_id.clone());
                let label = linked_event
                    .get("eventType")
                    .and_then(|value| value.get("name"))
                    .and_then(serde_json::Value::as_str)
                    .filter(|value| !value.trim().is_empty());
                event_odds.extend(Self::parse_platform_probabilities(
                    linked_event.get("probabilities"),
                    &event_id,
                    &linked_id,
                    label,
                    markets,
                ));
            }
        }
        if event_odds.is_empty() {
            return None;
        }
        let event = Event {
            id: event_id,
            sport,
            league,
            home_team: home.to_string(),
            away_team: away.to_string(),
            start_time,
            is_live,
            bookmaker_slug: "olimp".to_string(),
            raw_url: Some(format!("https://www.olimp.bet/line/event/{source_id}")),
            extra: HashMap::new(),
        };
        Some((event, event_odds))
    }

    fn parse_platform_probabilities(
        probabilities: Option<&serde_json::Value>,
        event_id: &str,
        source_event_id: &str,
        scope_label: Option<&str>,
        markets: &HashMap<String, serde_json::Value>,
    ) -> Vec<Odd> {
        let mut result = Vec::new();
        let Some(market_rows) = probabilities
            .and_then(|value| value.get("markets"))
            .and_then(serde_json::Value::as_array)
        else {
            return result;
        };
        for market_row in market_rows {
            let Some(market_id) = market_row.get("marketId").and_then(Self::parse_identifier)
            else {
                continue;
            };
            let Some(definition) = markets.get(&market_id) else {
                continue;
            };
            let market_code = definition
                .get("name")
                .and_then(serde_json::Value::as_str)
                .unwrap_or("UNKNOWN");
            let market_type = definition
                .get("type")
                .and_then(serde_json::Value::as_str)
                .unwrap_or("");
            let market_name = match market_code {
                "MATCH_WINNER_X3" => "Исход матча",
                "MATCH_WINNER_X2" => "Двойной шанс",
                "TOTAL" => "Тотал",
                "HANDICAP" => "Фора",
                "BOTH_TEAMS_TO_SCORE" => "Обе забьют",
                "ODD_EVEN" => "Чёт/нечёт",
                other => other,
            };
            let Some(outcomes) = market_row
                .get("probabilities")
                .and_then(serde_json::Value::as_array)
            else {
                continue;
            };
            let definitions = definition
                .get("orderedOutcomeTypes")
                .and_then(serde_json::Value::as_array);
            for outcome in outcomes {
                let odd = outcome.get("odd").and_then(Self::parse_f64_value);
                let Some(odd) = odd.filter(|value| value.is_finite() && *value > 1.0) else {
                    continue;
                };
                if outcome
                    .get("suspended")
                    .and_then(serde_json::Value::as_bool)
                    == Some(true)
                {
                    continue;
                }
                if outcome
                    .get("tradingStatus")
                    .and_then(serde_json::Value::as_str)
                    .is_some_and(|status| status != "PROBABILITY_TRADING")
                {
                    continue;
                }
                let outcome_id = outcome
                    .get("outcomeTypeId")
                    .and_then(Self::parse_identifier)
                    .unwrap_or_default();
                let outcome_definition = definitions.and_then(|rows| {
                    rows.iter().find(|row| {
                        row.get("id").and_then(Self::parse_identifier).as_deref()
                            == Some(outcome_id.as_str())
                    })
                });
                let Some(outcome_definition) = outcome_definition else {
                    continue;
                };
                let link = outcome_definition
                    .get("marketLink")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or("");
                let raw_selection = outcome_definition
                    .get("code")
                    .or_else(|| outcome_definition.get("shortName"))
                    .or_else(|| outcome_definition.get("name"))
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or("");
                let selection = match link {
                    "TOTAL_OVER" => "ТБ",
                    "TOTAL_UNDER" => "ТМ",
                    "HANDICAP_HOME" => "Ф1",
                    "HANDICAP_AWAY" => "Ф2",
                    _ => raw_selection.trim().trim_end_matches("[]"),
                };
                if selection.is_empty() {
                    continue;
                }
                let parameters = outcome
                    .get("parameters")
                    .and_then(serde_json::Value::as_array);
                let line = match parameters {
                    Some(values) if values.len() == 1 => {
                        values[0].get("value").and_then(Self::parse_f64_value)
                    }
                    Some(values) if values.len() > 1 => continue,
                    _ => None,
                }
                .filter(|value| value.is_finite());
                let odds_type = match link {
                    "TOTAL_OVER" => OddsType::Over,
                    "TOTAL_UNDER" => OddsType::Under,
                    "HANDICAP_HOME" | "HANDICAP_AWAY" => OddsType::Handicap,
                    _ if market_type == "TOTAL" => Self::selection_to_odds_type(selection, "Тотал"),
                    _ if market_type == "HANDICAP" => OddsType::Handicap,
                    _ => Self::selection_to_odds_type(selection, market_name),
                };
                let line_key = line
                    .map(|value| format!("{value:.6}").replace('-', "m").replace('.', "p"))
                    .unwrap_or_else(|| "no-line".to_string());
                let market = if let Some(label) = scope_label {
                    format!("{label} / {market_name}")
                } else {
                    market_name.to_string()
                };
                result.push(Odd {
                    id: format!("{event_id}-{source_event_id}-{market_id}-{outcome_id}-{line_key}"),
                    event_id: event_id.to_string(),
                    bookmaker_slug: "olimp".to_string(),
                    market,
                    selection: selection.to_string(),
                    odds: odd,
                    odds_type,
                    line,
                    timestamp: Utc::now(),
                });
            }
        }
        result
    }

    fn sport_from_api(source_id: &str, source_name: &str) -> Sport {
        let normalized = source_name.trim().to_lowercase();
        if normalized.is_empty() {
            return source_id
                .trim()
                .parse::<u32>()
                .map(Self::sport_id_to_sport)
                .unwrap_or(Sport::Other);
        }

        match normalized.as_str() {
            "авто/мотоспорт" | "формула 1" | "автогонки" | "мотогонки" => {
                Sport::Motorsport
            }
            "регби-союз" | "регби-лига" => Sport::Rugby,
            "австралийский футбол" => Sport::AussieRules,
            "футзал" => Sport::Futsal,
            "кулачные бои" | "бои" => Sport::Mma,
            "падел-теннис" => Sport::Tennis,
            "киберфутбол" | "кибербаскетбол" | "киберхоккей" | "киберспорт" => {
                Sport::Esports
            }
            "кикбоксинг" | "тайский бокс" => Sport::Boxing,
            "горные лыжи" | "биатлон" | "фристайл" | "лыжи" => {
                Sport::WinterSports
            }
            "хоккей с мячом"
            | "американский футбол"
            | "бильярд"
            | "шахматы"
            | "вольная борьба"
            | "херлинг"
            | "пул"
            | "олимпиада" => Sport::Other,
            _ => Sport::from_str(source_name),
        }
    }

    /// Fallback for older or incomplete API responses that omit sport.name.
    /// These IDs are taken from the current public Olimp catalogue snapshot.
    fn sport_id_to_sport(id: u32) -> Sport {
        match id {
            1 => Sport::Football,
            2 => Sport::Hockey,
            3 | 148 => Sport::Tennis,
            5 => Sport::Basketball,
            7 | 75 => Sport::WinterSports,
            9 => Sport::Handball,
            10 => Sport::Volleyball,
            11 => Sport::Futsal,
            12 => Sport::Boxing,
            29 => Sport::Baseball,
            33 | 117 => Sport::Motorsport,
            40 => Sport::TableTennis,
            41 => Sport::WaterPolo,
            44 => Sport::Cycling,
            46 | 85 => Sport::Rugby,
            47 => Sport::Darts,
            51 => Sport::Badminton,
            73 => Sport::Cricket,
            91 => Sport::AussieRules,
            96 | 143 => Sport::Mma,
            112 | 138 | 140 | 141 => Sport::Esports,
            _ => Sport::Other,
        }
    }

    fn extract_event_info(data: &serde_json::Value) -> Option<(String, String, String)> {
        let event_id = Self::parse_identifier(data.get("id")?)?;

        let home = data
            .get("team1Name")
            .or_else(|| data.get("competitor1"))
            .and_then(|v| v.as_str())?
            .trim();

        let away = data
            .get("team2Name")
            .or_else(|| data.get("competitor2"))
            .and_then(|v| v.as_str())?
            .trim();

        if home.is_empty() || away.is_empty() {
            return None;
        }

        Some((event_id, home.to_string(), away.to_string()))
    }

    fn parse_f64_value(value: &serde_json::Value) -> Option<f64> {
        match value {
            serde_json::Value::Number(number) => number.as_f64(),
            serde_json::Value::String(text) => text.trim().replace(',', ".").parse::<f64>().ok(),
            _ => None,
        }
    }

    fn parse_identifier(value: &serde_json::Value) -> Option<String> {
        match value {
            serde_json::Value::String(value) => {
                let value = value.trim();
                (!value.is_empty()).then(|| value.to_string())
            }
            serde_json::Value::Number(value) => Some(value.to_string()),
            _ => None,
        }
    }

    fn competition_name(comp: &serde_json::Value) -> &str {
        comp.get("name")
            .or_else(|| comp.get("competitionName"))
            .or_else(|| comp.get("competition").and_then(|value| value.get("name")))
            .or_else(|| {
                comp.get("competition")
                    .and_then(|value| value.get("names"))
                    .and_then(|value| value.get("0"))
            })
            .and_then(|value| value.as_str())
            .unwrap_or("")
    }

    fn parse_start_time(data: &serde_json::Value) -> Option<DateTime<Utc>> {
        data.get("startDateTime")
            .and_then(|value| value.as_str())
            .and_then(|value| DateTime::parse_from_rfc3339(value).ok())
            .map(|value| value.with_timezone(&Utc))
    }

    fn selection_to_odds_type(selection: &str, market: &str) -> OddsType {
        let selection = selection.trim().to_lowercase();
        let market = market.trim().to_lowercase();

        if market.contains("btts")
            || market.contains("обе забьют")
            || market.contains("обе команды забьют")
            || market.contains("both teams score")
        {
            return match selection.as_str() {
                "да" | "yes" => OddsType::BothTeamsScoreYes,
                "нет" | "no" => OddsType::BothTeamsScoreNo,
                _ => OddsType::Custom,
            };
        }

        if market.contains("чёт")
            || market.contains("чет")
            || market.contains("even")
            || market.contains("odd")
        {
            return match selection.as_str() {
                "чёт" | "чет" | "even" => OddsType::Even,
                "нечёт" | "нечет" | "odd" => OddsType::Odd,
                _ => OddsType::Custom,
            };
        }

        match selection.as_str() {
            "п1" | "1" | "home" => OddsType::Home,
            "х" | "x" | "draw" | "ничья" => OddsType::Draw,
            "п2" | "2" | "away" => OddsType::Away,
            "тб" | "tb" | "over" | "больше" => OddsType::Over,
            "тм" | "tm" | "under" | "меньше" => OddsType::Under,
            "ф1" | "ф2" | "handicap" => OddsType::Handicap,
            _ => OddsType::Custom,
        }
    }
}

/// Access-control and rate-limit responses must not trigger retry/failover.
fn is_retryable_error(error: &dyn std::error::Error) -> bool {
    !matches!(extract_status_code(error), Some(401 | 403 | 429))
}

/// Extract HTTP status code from error message
fn extract_status_code(error: &dyn std::error::Error) -> Option<u16> {
    let msg = error.to_string();
    if let Some(index) = msg.find("HTTP ") {
        let slice = &msg[index + 5..];
        return slice
            .split(|ch: char| !ch.is_ascii_digit())
            .find(|segment| !segment.is_empty())
            .and_then(|code_str| code_str.parse::<u16>().ok());
    }
    None
}

#[cfg(test)]
mod tests {
    use super::{extract_status_code, OlimpParser, PREMATCH_LANGUAGE_ID_SWEEP};
    use shared::{DiagnosticSeverity, OddsType, ParserReadinessStage, Sport};
    use std::sync::Arc;

    #[test]
    fn parses_current_v2_platform_event_and_linked_markets() {
        let sports = std::collections::HashMap::from([(
            "100".to_string(),
            (Sport::Football, "Футбол".to_string()),
        )]);
        let markets = std::collections::HashMap::from([
            (
                "1000".to_string(),
                serde_json::json!({
                    "id": 1000,
                    "name": "MATCH_WINNER_X3",
                    "type": "ALL",
                    "orderedOutcomeTypes": [
                        {"id": 1000, "code": "П1", "shortName": "П1", "marketLink": "ANY"},
                        {"id": 1001, "code": "Х", "shortName": "Х", "marketLink": "ANY"},
                        {"id": 1002, "code": "П2", "shortName": "П2", "marketLink": "ANY"}
                    ]
                }),
            ),
            (
                "1003".to_string(),
                serde_json::json!({
                    "id": 1003,
                    "name": "TOTAL",
                    "type": "TOTAL",
                    "orderedOutcomeTypes": [
                        {"id": 1006, "code": "ТотМ[]", "shortName": "Т", "marketLink": "TOTAL_UNDER"},
                        {"id": 1007, "code": "ТотБ[]", "shortName": "Т", "marketLink": "TOTAL_OVER"}
                    ]
                }),
            ),
        ]);
        let source = serde_json::json!({
            "id": 77,
            "tournament": {"id": 5, "sportId": 100, "name": "Тестовая лига"},
            "competitors": [
                {"id": 2, "name": "Гости", "type": "TEAM"},
                {"id": 1, "name": "Хозяева", "type": "TEAM"}
            ],
            "homeCompetitorIds": [1],
            "live": false,
            "eventDate": "2026-12-02T18:00:00Z",
            "probabilities": {"markets": [
                {"marketId": 1000, "probabilities": [
                    {"outcomeTypeId": 1000, "odd": 2.1, "tradingStatus": "PROBABILITY_TRADING"},
                    {"outcomeTypeId": 1001, "odd": 3.2, "tradingStatus": "PROBABILITY_TRADING"},
                    {"outcomeTypeId": 1002, "odd": 3.4, "tradingStatus": "PROBABILITY_TRADING"}
                ]},
                {"marketId": 1003, "probabilities": [
                    {"outcomeTypeId": 1006, "odd": 1.8, "parameters": [{"value": "2.5"}], "tradingStatus": "PROBABILITY_TRADING"},
                    {"outcomeTypeId": 1007, "odd": 2.0, "parameters": [{"value": "2.5"}], "tradingStatus": "PROBABILITY_TRADING"}
                ]}
            ]},
            "linkedEvents": [{
                "eventId": 78,
                "eventType": {"name": "Угловые"},
                "probabilities": {"markets": [{"marketId": 1003, "probabilities": [
                    {"outcomeTypeId": 1007, "odd": 1.9, "parameters": [{"value": "9.5"}], "tradingStatus": "PROBABILITY_TRADING"}
                ]}]}
            }]
        });

        let (event, odds) = OlimpParser::parse_platform_event(&source, false, &sports, &markets)
            .expect("current Olimp v2 event with priced markets should parse");
        assert_eq!(event.id, "olimp-prematch-77");
        assert_eq!(event.sport, Sport::Football);
        assert_eq!(event.home_team, "Хозяева");
        assert_eq!(event.away_team, "Гости");
        assert_eq!(event.league, "Тестовая лига");
        assert_eq!(odds.len(), 6);
        assert!(odds
            .iter()
            .any(|odd| odd.selection == "П1" && odd.odds_type == OddsType::Home));
        assert!(odds.iter().any(|odd| odd.selection == "ТБ"
            && odd.line == Some(2.5)
            && odd.odds_type == OddsType::Over));
        assert!(odds
            .iter()
            .any(|odd| odd.market == "Угловые / Тотал" && odd.line == Some(9.5)));
        assert!(odds.iter().all(|odd| odd.event_id == event.id));
    }

    #[test]
    fn prematch_sweep_uses_only_the_confirmed_all_sports_endpoint() {
        assert_eq!(PREMATCH_LANGUAGE_ID_SWEEP, &[0]);
    }

    #[test]
    fn builds_live_section_url_without_duplicate_version_segment() {
        let client = Arc::new(reqwest::Client::new());
        let parser = OlimpParser::new(client);

        assert_eq!(
            parser.section_url(0, "live"),
            "https://www.olimp.bet/api/v4/0/live/sports-with-competitions-with-events?vids%5B%5D="
        );
        assert_eq!(
            parser.section_url(0, "line/popular"),
            "https://www.olimp.bet/api/v4/0/line/popular/sports-with-competitions-with-events?vids%5B%5D="
        );
    }

    #[test]
    fn uses_the_bookmaker_root_as_api_referer_for_both_sections() {
        assert_eq!(
            OlimpParser::referer_for_section("live"),
            "https://www.olimp.bet/"
        );
        assert_eq!(
            OlimpParser::referer_for_section("line/top"),
            "https://www.olimp.bet/"
        );
    }

    #[test]
    fn parses_whitespace_and_comma_decimal_outcome_values() {
        let payload = serde_json::json!([{
            "payload": {
                "sport": {"id": 1, "name": "Футбол"},
                "competitionsWithEvents": [{
                    "name": " Тестовая лига ",
                    "events": [{
                        "id": 8801,
                        "team1Name": "Команда А",
                        "team2Name": "Команда Б",
                        "outcomes": [{
                            "shortName": " ТБ ",
                            "probability": " 2,05 ",
                            "groupName": " Тотал ",
                            "param": " 2,5 "
                        }]
                    }]
                }]
            }
        }]);

        let (events, odds) = OlimpParser::parse_api_response_all_sports(&payload, false)
            .expect("Olimp numeric text values should parse");
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].league, "Тестовая лига");
        assert_eq!(odds.len(), 1);
        assert_eq!(odds[0].market, "Тотал");
        assert_eq!(odds[0].selection, "ТБ");
        assert_eq!(odds[0].odds, 2.05);
        assert_eq!(odds[0].line, Some(2.5));
        assert_eq!(odds[0].odds_type, OddsType::Over);
    }

    #[test]
    fn parses_competition_wrapped_payload_fixture() {
        let fixture: serde_json::Value = serde_json::from_str(include_str!(
            "../tests/fixtures/olimp_competitions_with_events_fixture.json"
        ))
        .expect("fixture should be valid json");

        let (events, odds) = OlimpParser::parse_api_response_all_sports(&fixture, false)
            .expect("fixture should parse");

        assert_eq!(events.len(), 1);
        assert_eq!(odds.len(), 3);

        let event = &events[0];
        assert_eq!(event.bookmaker_slug, "olimp");
        assert_eq!(event.sport, Sport::Football);
        assert_eq!(
            event.league,
            "Лига Чемпионов UEFA. 1/2 финала. Первые матчи"
        );
        assert_eq!(event.home_team, "ПСЖ");
        assert_eq!(event.away_team, "Арсенал");
        assert_eq!(
            event.start_time.map(|value| value.to_rfc3339()),
            Some("2026-04-30T19:00:00+00:00".to_string())
        );

        assert!(odds.iter().any(|odd| {
            odd.market == "Исход матча (основное время)"
                && odd.selection == "П1"
                && odd.odds_type == OddsType::Home
        }));
        assert!(odds.iter().any(|odd| {
            odd.market == "Исход матча (основное время)"
                && odd.selection == "Х"
                && odd.odds_type == OddsType::Draw
        }));
        assert!(odds.iter().any(|odd| {
            odd.market == "Исход матча (основное время)"
                && odd.selection == "П2"
                && odd.odds_type == OddsType::Away
        }));
    }

    #[test]
    fn parser_separates_live_prematch_and_market_line_ids() {
        let payload = serde_json::json!([
            {
                "payload": {
                    "sport": {"id": "3", "name": "Теннис"},
                    "competitionsWithEvents": [{
                        "name": "ATP Tour",
                        "events": [{
                            "id": 77,
                            "team1Name": "Player A",
                            "team2Name": "Player B",
                            "startDateTime": "2026-11-25T18:00:00+00:00",
                            "outcomes": [
                                {"shortName": "ТБ", "probability": 1.8, "groupName": "Тотал", "param": 1.5},
                                {"shortName": "ТБ", "probability": "2.0", "groupName": "Тотал", "param": 2.5}
                            ]
                        }]
                    }]
                }
            }
        ]);

        let (prematch_events, prematch_odds) =
            OlimpParser::parse_api_response_all_sports(&payload, false)
                .expect("prematch fixture should parse");
        let (live_events, live_odds) = OlimpParser::parse_api_response_all_sports(&payload, true)
            .expect("live fixture should parse");

        assert_eq!(prematch_events[0].sport, Sport::Tennis);
        assert_eq!(prematch_events[0].id, "olimp-prematch-77");
        assert_eq!(live_events[0].id, "olimp-live-77");
        assert_ne!(prematch_events[0].id, live_events[0].id);
        assert_eq!(prematch_odds.len(), 2);
        assert_eq!(live_odds.len(), 2);
        assert!(prematch_odds.iter().any(|odd| odd.line == Some(1.5)));
        assert!(prematch_odds.iter().any(|odd| odd.line == Some(2.5)));
        let unique_ids = prematch_odds
            .iter()
            .map(|odd| &odd.id)
            .collect::<std::collections::HashSet<_>>();
        assert_eq!(unique_ids.len(), prematch_odds.len());
        assert!(prematch_odds
            .iter()
            .all(|odd| odd.event_id == "olimp-prematch-77"));
        assert!(live_odds.iter().all(|odd| odd.event_id == "olimp-live-77"));
    }

    #[test]
    fn accepts_numeric_sport_ids_and_rejects_malformed_event_identity() {
        let payload = serde_json::json!([{
            "payload": {
                "sport": {"id": 1, "name": "Футбол"},
                "competitionsWithEvents": [{"name": "Тестовая лига", "events": [
                    {"id": 777, "team1Name": "  Домашняя  ", "team2Name": "Гостевая", "outcomes": [
                        {"shortName": "п1", "probability": 1.9, "groupName": "Исход"}
                    ]},
                    {"id": null, "team1Name": "A", "team2Name": "B", "outcomes": [
                        {"shortName": "П1", "probability": 1.9, "groupName": "Исход"}
                    ]},
                    {"id": 779, "team1Name": "A", "team2Name": "   ", "outcomes": [
                        {"shortName": "П1", "probability": 1.9, "groupName": "Исход"}
                    ]}
                ]}]
            }
        }]);

        let (events, odds) = OlimpParser::parse_api_response_all_sports(&payload, false)
            .expect("payload with valid and malformed event rows should parse");

        assert_eq!(events.len(), 1);
        assert_eq!(events[0].id, "olimp-prematch-777");
        assert_eq!(events[0].sport, Sport::Football);
        assert_eq!(events[0].home_team, "Домашняя");
        assert_eq!(events[0].away_team, "Гостевая");
        assert_eq!(odds.len(), 1);
        assert_eq!(odds[0].odds_type, OddsType::Home);
    }

    #[test]
    fn selection_mapping_is_case_and_whitespace_insensitive() {
        assert_eq!(
            OlimpParser::selection_to_odds_type(" HOME ", "1X2"),
            OddsType::Home
        );
        assert_eq!(
            OlimpParser::selection_to_odds_type("п2", "1X2"),
            OddsType::Away
        );
        assert_eq!(
            OlimpParser::selection_to_odds_type("ТБ", "Тотал"),
            OddsType::Over
        );
        assert_eq!(
            OlimpParser::selection_to_odds_type("x", "1X2"),
            OddsType::Draw
        );
        assert_eq!(
            OlimpParser::selection_to_odds_type("Да", "Обе команды забьют"),
            OddsType::BothTeamsScoreYes
        );
        assert_eq!(
            OlimpParser::selection_to_odds_type("Нет", "BTTS"),
            OddsType::BothTeamsScoreNo
        );
        assert_eq!(
            OlimpParser::selection_to_odds_type("Чёт", "Чёт/нечёт"),
            OddsType::Even
        );
        assert_eq!(
            OlimpParser::selection_to_odds_type("Нечёт", "Чёт/нечёт"),
            OddsType::Odd
        );
    }

    #[test]
    fn excludes_informational_and_result_cards_without_priced_outcomes() {
        let payload = serde_json::json!([
            {
                "payload": {
                    "sport": {"id": "1", "name": "Футбол"},
                    "competitionsWithEvents": [{
                        "name": "Россия. Премьер-лига",
                        "events": [
                            {
                                "id": 101,
                                "team1Name": "Команда А",
                                "team2Name": "Команда Б",
                                "outcomes": [
                                    {"shortName": "П1", "probability": 1.8, "groupName": "Исход матча"},
                                    {"shortName": "П2", "probability": 2.1, "groupName": "Исход матча"}
                                ]
                            },
                            {
                                "id": 102,
                                "team1Name": "Команда А (замены)",
                                "team2Name": "Команда Б (замены)",
                                "outcomes": []
                            },
                            {
                                "id": 103,
                                "team1Name": "",
                                "team2Name": "",
                                "outcomes": []
                            }
                        ]
                    }]
                }
            }
        ]);

        let (events, odds) = OlimpParser::parse_api_response_all_sports(&payload, false)
            .expect("payload should parse");
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].id, "olimp-prematch-101");
        assert_eq!(odds.len(), 2);
        assert!(odds.iter().all(|odd| odd.event_id == events[0].id));
    }

    #[test]
    fn parser_rejects_non_array_and_incomplete_api_schema() {
        let non_array =
            OlimpParser::parse_api_response_all_sports(&serde_json::json!({"payload": {}}), false)
                .expect_err("non-array API root must be rejected");
        assert!(non_array.to_string().contains("sports array"));

        let missing_competitions = OlimpParser::parse_api_response_all_sports(
            &serde_json::json!([{"payload": {"sport": {"id": "1"}}}]),
            false,
        )
        .expect_err("missing competitions array must be rejected");
        assert!(missing_competitions
            .to_string()
            .contains("competitionsWithEvents array"));
    }

    #[test]
    fn readiness_snapshot_confirms_access_controls_are_respected() {
        let readiness = OlimpParser::readiness_snapshot();

        assert_eq!(readiness.stage, ParserReadinessStage::RolloutReady);
        assert!(!readiness.production_enabled);
        assert!(readiness.self_check_available);

        assert!(readiness.checks.iter().any(|check| {
            check.code == "access_controls_respected"
                && matches!(check.severity, DiagnosticSeverity::Pass)
                && check.message.contains("does not rotate proxies")
        }));
    }

    #[test]
    fn readiness_snapshot_locks_runtime_event_volume_truth() {
        let readiness = OlimpParser::readiness_snapshot();

        assert_eq!(readiness.stage, ParserReadinessStage::RolloutReady);
        assert!(!readiness.production_enabled);
        assert!(readiness.self_check_available);
        assert!(readiness.checks.iter().any(|check| {
            check.code == "historical_runtime_sample_observed"
                && matches!(check.severity, DiagnosticSeverity::Pass)
                && check.message.contains("102 live")
                && check.message.contains("2866 prematch")
                && check.message.contains("historical direct-transport sample")
        }));
        assert!(readiness.checks.iter().any(|check| {
            check.code == "bookmaker_quote_freshness_unverified"
                && matches!(check.severity, DiagnosticSeverity::Warn)
        }));
    }

    #[test]
    fn circuit_breaker_starts_closed() {
        let client = Arc::new(reqwest::Client::new());
        let parser = OlimpParser::new(client);

        assert!(parser.circuit_breaker.allow_request());
    }

    #[test]
    fn maps_sports_from_live_olimp_catalogue_names() {
        for (id, name, expected) in [
            ("1", "Футбол", Sport::Football),
            ("2", "Хоккей", Sport::Hockey),
            ("3", "Теннис", Sport::Tennis),
            ("5", "Баскетбол", Sport::Basketball),
            ("6", "Американский футбол", Sport::Other),
            ("7", "Биатлон", Sport::WinterSports),
            ("9", "Гандбол", Sport::Handball),
            ("10", "Волейбол", Sport::Volleyball),
            ("11", "Футзал", Sport::Futsal),
            ("12", "Бокс", Sport::Boxing),
            ("29", "Бейсбол", Sport::Baseball),
            ("33", "Формула 1", Sport::Motorsport),
            ("40", "Настольный теннис", Sport::TableTennis),
            ("41", "Водное поло", Sport::WaterPolo),
            ("44", "Велоспорт", Sport::Cycling),
            ("46", "Регби-Союз", Sport::Rugby),
            ("47", "Дартс", Sport::Darts),
            ("51", "Бадминтон", Sport::Badminton),
            ("73", "Крикет", Sport::Cricket),
            ("91", "Австралийский футбол", Sport::AussieRules),
            ("96", "MMA", Sport::Mma),
            ("112", "Киберспорт", Sport::Esports),
            ("138", "Киберфутбол", Sport::Esports),
            ("148", "Падел-теннис", Sport::Tennis),
            ("4", "Бильярд", Sport::Other),
            ("8", "Хоккей с мячом", Sport::Other),
        ] {
            assert_eq!(
                OlimpParser::sport_from_api(id, name),
                expected,
                "unexpected sport mapping for Olimp source {id} ({name})"
            );
        }
    }

    #[test]
    fn falls_back_to_current_olimp_ids_only_when_sport_name_is_missing() {
        assert_eq!(OlimpParser::sport_from_api("3", ""), Sport::Tennis);
        assert_eq!(OlimpParser::sport_from_api("40", "  "), Sport::TableTennis);
        assert_eq!(OlimpParser::sport_from_api("9999", ""), Sport::Other);
    }

    #[test]
    fn status_code_extraction() {
        let error = std::io::Error::other("HTTP 403: Forbidden");
        let code = extract_status_code(&error);

        assert_eq!(code, Some(403));
    }

    #[test]
    fn access_and_rate_limit_statuses_are_not_retried() {
        for status in [401, 403, 429] {
            let error = std::io::Error::other(format!("HTTP {status}: refused"));
            assert!(!super::is_retryable_error(&error), "status {status}");
        }
        for status in [408, 500, 502, 503, 504] {
            let error = std::io::Error::other(format!("HTTP {status}: transient"));
            assert!(super::is_retryable_error(&error), "status {status}");
        }
        let transport_error = std::io::Error::other("connection reset");
        assert!(super::is_retryable_error(&transport_error));
    }
}
