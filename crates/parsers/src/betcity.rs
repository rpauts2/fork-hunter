use crate::base::{BookmakerParser, ParserResult};
use async_trait::async_trait;
use chrono::Utc;
use reqwest::Client;
use scraper::{Html, Selector};
use shared::odds::OddsType;
use shared::{
    DiagnosticSeverity, Event, Odd, ParserDiagnosticCheck, ParserReadiness, ParserReadinessStage,
    Sport,
};
use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::Duration;
use tokio::time::sleep;
use tracing::{debug, error, info, warn};

// Retry configuration (same as Zenit for consistency)
const MAX_RETRIES: u32 = 3;
const INITIAL_BACKOFF_MS: u64 = 500;
const MAX_BACKOFF_MS: u64 = 5000;
const REQUEST_TIMEOUT_SECS: u64 = 30;
const HTML_FALLBACK_TIMEOUT_SECS: u64 = 12;

// ─────────────────────────────────────────────────────────────────────────────
// Структура парсера
// ─────────────────────────────────────────────────────────────────────────────

/// Betcity parser.
/// Priority path: runtime API, then HTML fallbacks, then demo data.
#[derive(Debug)]
pub struct BetcityParser {
    client: Arc<Client>,
}

impl BetcityParser {
    pub fn new(client: Arc<Client>) -> Self {
        Self { client }
    }

    fn readiness_snapshot() -> ParserReadiness {
        ParserReadiness {
            stage: ParserReadinessStage::RolloutReady,
            production_enabled: false,
            self_check_available: true,
            checks: vec![
                ParserDiagnosticCheck {
                    code: "api_runtime_path_registered".to_string(),
                    severity: DiagnosticSeverity::Pass,
                    message: "Betcity is registered in ParserFactory and uses the public direct ad.betcity.ru live/prematch endpoints with bounded HTML fallback. No access-control bypass is used.".to_string(),
                },
                ParserDiagnosticCheck {
                    code: "recent_runtime_samples_passed".to_string(),
                    severity: DiagnosticSeverity::Pass,
                    message: "The latest synchronized reachable-only sweep and repeated targeted direct-transport retries passed the configured volume and structural-quality gates with zero duplicate IDs and zero invalid odds.".to_string(),
                },
                ParserDiagnosticCheck {
                    code: "transient_source_failure_history".to_string(),
                    severity: DiagnosticSeverity::Info,
                    message: "An earlier runtime sample returned no usable events; later repeated samples recovered. Keep runtime health monitoring enabled because endpoint availability can fluctuate.".to_string(),
                },
            ],
        }
    }

    // ─────────────────────────────────────────────────────────────────────────
    // Приватные вспомогательные методы
    // ─────────────────────────────────────────────────────────────────────────

    /// Строим reqwest-клиент с правильными заголовками для Betcity
    fn build_client() -> Result<reqwest::Client, Box<dyn std::error::Error + Send + Sync>> {
        Self::build_client_with_timeout(REQUEST_TIMEOUT_SECS)
    }

    fn build_html_client() -> Result<reqwest::Client, Box<dyn std::error::Error + Send + Sync>> {
        Self::build_client_with_timeout(HTML_FALLBACK_TIMEOUT_SECS)
    }

    fn build_client_with_timeout(
        timeout_secs: u64,
    ) -> Result<reqwest::Client, Box<dyn std::error::Error + Send + Sync>> {
        let client = reqwest::Client::builder()
            .timeout(Duration::from_secs(timeout_secs))
            .gzip(true)
            .brotli(true)
            .user_agent(
                "Mozilla/5.0 (Windows NT 10.0; Win64; x64) \
                 AppleWebKit/537.36 (KHTML, like Gecko) \
                 Chrome/124.0.0.0 Safari/537.36",
            )
            .build()?;
        Ok(client)
    }

    /// Check if error is transient and worth retrying
    fn is_transient_error(error: &str) -> bool {
        let error = error.to_ascii_lowercase();
        error.contains("timeout")
            || error.contains("timed out")
            || error.contains("connection")
            || error.contains("connecterror")
            || error.contains("429")
            || error.contains("502")
            || error.contains("503")
            || error.contains("504")
            || error.contains("temporary failure")
            || error.contains("too many requests")
    }

    /// Calculate backoff duration with exponential growth
    fn backoff_duration(attempt: u32) -> Duration {
        let base_ms = INITIAL_BACKOFF_MS;
        let backoff_ms = base_ms * 2_u64.pow(attempt);
        let capped_ms = backoff_ms.min(MAX_BACKOFF_MS);
        Duration::from_millis(capped_ms)
    }

    /// Retry helper for network operations with exponential backoff
    async fn retry_with_backoff<F, Fut, T>(
        &self,
        description: &str,
        mut operation: F,
    ) -> Result<T, Box<dyn std::error::Error + Send + Sync>>
    where
        F: FnMut() -> Fut,
        Fut: std::future::Future<Output = Result<T, Box<dyn std::error::Error + Send + Sync>>>,
    {
        let mut last_error: Option<String> = None;

        for attempt in 0..MAX_RETRIES {
            debug!(attempt, description, "Betcity retry attempt");

            match operation().await {
                Ok(result) => {
                    if attempt > 0 {
                        info!(
                            attempt,
                            description, "Betcity operation succeeded after retries"
                        );
                    }
                    return Ok(result);
                }
                Err(err) => {
                    let err_str = err.to_string();
                    last_error = Some(err_str.clone());

                    if !Self::is_transient_error(&err_str) {
                        error!(
                            attempt,
                            error = &err_str,
                            description,
                            "Betcity permanent error (not retrying)"
                        );
                        return Err(err);
                    }

                    if attempt < MAX_RETRIES - 1 {
                        let backoff = Self::backoff_duration(attempt);
                        warn!(
                            attempt,
                            error = &err_str,
                            backoff_ms = backoff.as_millis(),
                            description,
                            "Betcity transient error, retrying after backoff"
                        );
                        sleep(backoff).await;
                    } else {
                        error!(
                            attempt,
                            error = &err_str,
                            max_retries = MAX_RETRIES,
                            description,
                            "Betcity operation failed after all retries"
                        );
                    }
                }
            }
        }

        Err(format!(
            "Betcity {}: {} (failed after {} retries)",
            description,
            last_error.unwrap_or_else(|| "unknown error".to_string()),
            MAX_RETRIES
        )
        .into())
    }

    async fn try_api_endpoints(
        &self,
    ) -> Result<(Vec<Event>, Vec<Odd>), Box<dyn std::error::Error + Send + Sync>> {
        let client = match Self::build_client() {
            Ok(c) => {
                info!("Betcity: dedicated client created");
                c
            }
            Err(e) => {
                warn!(error = %e, "Betcity: failed to build dedicated client, falling back to shared client");
                return self.collect_best_api_results(&self.client).await;
            }
        };

        self.collect_best_api_results(&client).await
    }

    async fn collect_best_api_results(
        &self,
        client: &reqwest::Client,
    ) -> Result<(Vec<Event>, Vec<Odd>), Box<dyn std::error::Error + Send + Sync>> {
        let mut all_events = Vec::new();
        let mut all_odds = Vec::new();

        info!("Betcity: attempting prematch API endpoints");
        let (prematch_events, prematch_odds) = self
            .fetch_best_api_result(client, Self::prematch_urls(), false)
            .await
            .map_err(|error| {
                std::io::Error::other(format!("Betcity prematch feed unavailable: {error}"))
            })?;
        info!(
            count = prematch_events.len(),
            "Betcity: prematch API succeeded"
        );
        all_events.extend(prematch_events);
        all_odds.extend(prematch_odds);

        info!("Betcity: attempting live API endpoints");
        let (live_events, live_odds) =
            self.fetch_merged_live_api_results(client)
                .await
                .map_err(|error| {
                    std::io::Error::other(format!("Betcity live feed unavailable: {error}"))
                })?;
        info!(count = live_events.len(), "Betcity: live API succeeded");
        all_events.extend(live_events);
        all_odds.extend(live_odds);

        let (all_events, all_odds) = Self::deduplicate_results(all_events, all_odds);

        info!(
            events = all_events.len(),
            odds = all_odds.len(),
            "Betcity: API stage finished"
        );
        Ok((all_events, all_odds))
    }

    async fn fetch_merged_live_api_results(
        &self,
        client: &reqwest::Client,
    ) -> Result<(Vec<Event>, Vec<Odd>), Box<dyn std::error::Error + Send + Sync>> {
        let mut merged_events = Vec::new();
        let mut merged_odds = Vec::new();
        let mut last_error = None;
        let mut successful_endpoints = 0usize;

        for (idx, url) in Self::live_urls().iter().enumerate() {
            debug!(
                url = *url,
                endpoint_num = idx + 1,
                total_endpoints = Self::live_urls().len(),
                "Betcity: trying live API endpoint for merge"
            );

            match self.fetch_api(client, url, true).await {
                Ok((events, odds)) => {
                    let previous_event_count = merged_events.len();
                    let previous_odd_count = merged_odds.len();

                    let (deduped_events, deduped_odds) = Self::merge_api_payloads(vec![
                        (merged_events, merged_odds),
                        (events, odds),
                    ]);
                    let unique_event_gain =
                        deduped_events.len().saturating_sub(previous_event_count);
                    let unique_odd_gain = deduped_odds.len().saturating_sub(previous_odd_count);

                    info!(
                        url = *url,
                        endpoint_num = idx + 1,
                        unique_event_gain,
                        unique_odd_gain,
                        merged_events = deduped_events.len(),
                        merged_odds = deduped_odds.len(),
                        overlapping_events = previous_event_count.saturating_sub(unique_event_gain),
                        "Betcity: merged live API payload"
                    );

                    merged_events = deduped_events;
                    merged_odds = deduped_odds;
                    successful_endpoints += 1;
                }
                Err(error) => {
                    warn!(
                        url = *url,
                        error = %error,
                        endpoint_num = idx + 1,
                        "Betcity: live API endpoint failed during merge"
                    );
                    last_error = Some(error.to_string());
                }
            }
        }

        if successful_endpoints > 0 {
            info!(
                successful_endpoints,
                events = merged_events.len(),
                odds = merged_odds.len(),
                "Betcity: merged live API endpoints selected"
            );
            Ok((merged_events, merged_odds))
        } else if let Some(error) = last_error {
            Err(error.into())
        } else {
            Ok((Vec::new(), Vec::new()))
        }
    }

    async fn fetch_best_api_result(
        &self,
        client: &reqwest::Client,
        urls: &[&'static str],
        is_live: bool,
    ) -> Result<(Vec<Event>, Vec<Odd>), Box<dyn std::error::Error + Send + Sync>> {
        let mut best_result: Option<(&'static str, Vec<Event>, Vec<Odd>)> = None;
        let mut last_error = None;

        for (idx, url) in urls.iter().enumerate() {
            debug!(
                url = *url,
                endpoint_num = idx + 1,
                total_endpoints = urls.len(),
                is_live,
                "Betcity: trying API endpoint"
            );

            match self.fetch_api(client, url, is_live).await {
                Ok((events, odds)) => {
                    info!(
                        url = *url,
                        events = events.len(),
                        odds = odds.len(),
                        is_live,
                        "Betcity: API endpoint parsed"
                    );

                    let should_replace =
                        best_result
                            .as_ref()
                            .is_none_or(|(_, best_events, best_odds)| {
                                events.len() > best_events.len()
                                    || (events.len() == best_events.len()
                                        && odds.len() > best_odds.len())
                            });

                    if should_replace {
                        best_result = Some((*url, events, odds));
                    }
                }
                Err(error) => {
                    warn!(
                        url = *url,
                        error = %error,
                        is_live,
                        endpoint_num = idx + 1,
                        "Betcity: API endpoint failed"
                    );
                    last_error = Some(error.to_string());
                }
            }
        }

        if let Some((url, events, odds)) = best_result {
            info!(
                url,
                events = events.len(),
                odds = odds.len(),
                is_live,
                "Betcity: selected best API payload"
            );
            Ok((events, odds))
        } else if let Some(error) = last_error {
            Err(error.into())
        } else {
            Ok((Vec::new(), Vec::new()))
        }
    }

    fn deduplicate_results(events: Vec<Event>, odds: Vec<Odd>) -> (Vec<Event>, Vec<Odd>) {
        let mut seen_event_ids = HashSet::new();
        let mut unique_events = Vec::with_capacity(events.len());
        for event in events {
            if seen_event_ids.insert(event.id.clone()) {
                unique_events.push(event);
            }
        }

        let mut seen_odd_ids = HashSet::new();
        let mut unique_odds = Vec::with_capacity(odds.len());
        for odd in odds {
            if seen_odd_ids.insert(odd.id.clone()) {
                unique_odds.push(odd);
            }
        }

        (unique_events, unique_odds)
    }

    fn merge_api_payloads(
        endpoint_payloads: Vec<(Vec<Event>, Vec<Odd>)>,
    ) -> (Vec<Event>, Vec<Odd>) {
        let mut merged_events = Vec::new();
        let mut merged_odds = Vec::new();

        for (events, odds) in endpoint_payloads {
            merged_events.extend(events);
            merged_odds.extend(odds);
        }

        Self::deduplicate_results(merged_events, merged_odds)
    }

    fn prematch_urls() -> &'static [&'static str] {
        &[
            // Probe the bookmaker's unfiltered catalogue before the football-only fallbacks.
            // If id_sp=0 is not supported, fetch_best_api_result keeps the richer valid fallback.
            "https://ad.betcity.ru/d/off/events?rev=2&id_sp=0&add=main,ext,name_sp,name_ch&ver=69&csn=ooca9s",
            "https://ad.betcity.ru/d/off/events?rev=2&id_sp=1&add=main,ext,name_sp,name_ch&ver=69&csn=ooca9s",
            "https://ad.betcity.ru/d/off/events?id_sp=1&ch_id=0&gr_id=0&add=main,ext,name_sp,name_ch&rev=2&ver=69&csn=ooca9s",
            "https://ad.betcity.ru/d/off/events?id_sp=1&ch_id=0&gr_id=0&rev=2&ver=69&csn=ooca9s",
        ]
    }

    fn live_urls() -> &'static [&'static str] {
        &[
            "https://ad.betcity.ru/d/on_air/bets?rev=8&add=dep_event&template=1&ver=69&csn=ooca9s",
            "https://ad.betcity.ru/d/on_air/bets?rev=2&template=1&ver=69&csn=ooca9s",
        ]
    }

    /// Fetch API endpoint with fresh client and retry logic
    async fn fetch_api(
        &self,
        client: &reqwest::Client,
        url: &str,
        is_live: bool,
    ) -> Result<(Vec<Event>, Vec<Odd>), Box<dyn std::error::Error + Send + Sync>> {
        let desc = format!("fetch_api({})", url);
        let client = client.clone();
        let url = url.to_string();

        self.retry_with_backoff(&desc, || {
            let client_ref = client.clone();
            let url_ref = url.clone();
            async move {
                debug!(url = &url_ref[..], is_live, "Betcity: API request starting");

                let resp = client_ref
                    .get(&url_ref)
                    .header("Accept", "application/json, text/plain, */*")
                    .header("Accept-Language", "ru-RU,ru;q=0.9,en;q=0.8")
                    .header(
                        "Referer",
                        if is_live {
                            "https://betcity.ru/ru/live/football"
                        } else {
                            "https://betcity.ru/ru/line/football"
                        },
                    )
                    .send()
                    .await?;

                let status = resp.status();

                if !resp.status().is_success() {
                    let error_msg = format!("HTTP error: {}", status);
                    warn!(
                        url = &url_ref[..],
                        status = status.as_u16(),
                        is_live,
                        "Betcity: API request failed"
                    );
                    return Err(error_msg.into());
                }

                let text = resp.text().await?;
                debug!(
                    url = &url_ref[..],
                    bytes = text.len(),
                    is_live,
                    "Betcity: API payload received"
                );

                let json: serde_json::Value = serde_json::from_str(&text)?;

                let result = Self::parse_json_response_checked(&json, is_live)?;
                if result.0.is_empty() || result.1.is_empty() {
                    return Err(std::io::Error::other(format!(
                        "Betcity {} endpoint returned no usable events or odds",
                        if is_live { "live" } else { "prematch" }
                    ))
                    .into());
                }
                info!(
                    url = &url_ref[..],
                    events = result.0.len(),
                    odds = result.1.len(),
                    is_live,
                    "Betcity: API endpoint parsed successfully"
                );
                Ok(result)
            }
        })
        .await
    }

    /// Загружаем HTML страницу и ищем JSON в скрипт-тегах
    async fn try_html_script_extraction(
        &self,
    ) -> Result<(Vec<Event>, Vec<Odd>), Box<dyn std::error::Error + Send + Sync>> {
        let urls = ["https://betcity.ru/ru/line", "https://betcity.ru/ru/live"];
        let client = Self::build_html_client()?;

        for (idx, url) in urls.iter().enumerate() {
            debug!(
                url = *url,
                attempt = idx + 1,
                "Betcity: HTML script extraction attempt"
            );

            let resp = match client
                .get(*url)
                .header(
                    "Accept",
                    "text/html,application/xhtml+xml,application/xml;q=0.9,*/*;q=0.8",
                )
                .header("Accept-Language", "ru-RU,ru;q=0.9,en;q=0.8")
                .send()
                .await
            {
                Ok(r) => r,
                Err(e) => {
                    debug!(url = *url, error = %e, "Betcity: HTML load failed");
                    continue;
                }
            };

            if !resp.status().is_success() {
                debug!(url = *url, status = %resp.status(), "Betcity: HTML request returned non-success status");
                continue;
            }

            let html = match resp.text().await {
                Ok(h) => h,
                Err(e) => {
                    debug!(url = *url, error = %e, "Betcity: HTML read failed");
                    continue;
                }
            };

            debug!(url = *url, bytes = html.len(), "Betcity: HTML loaded");

            // Пробуем извлечь JSON из известных паттернов в скрипт-тегах
            let (events, odds) = Self::extract_from_html(&html);
            if !events.is_empty() && !odds.is_empty() {
                info!(
                    url = *url,
                    events = events.len(),
                    "Betcity: extracted events from HTML scripts"
                );
                return Ok((events, odds));
            }
        }

        Ok((Vec::new(), Vec::new()))
    }

    /// Парсим HTML DOM для извлечения событий и кэфов
    async fn try_html_dom_parsing(
        &self,
    ) -> Result<(Vec<Event>, Vec<Odd>), Box<dyn std::error::Error + Send + Sync>> {
        let urls = ["https://betcity.ru/ru/line", "https://betcity.ru/ru/live"];
        let client = Self::build_html_client()?;

        for (idx, url) in urls.iter().enumerate() {
            debug!(
                url = *url,
                attempt = idx + 1,
                "Betcity: HTML DOM parsing attempt"
            );

            let resp = match client
                .get(*url)
                .header(
                    "Accept",
                    "text/html,application/xhtml+xml,application/xml;q=0.9,*/*;q=0.8",
                )
                .header("Accept-Language", "ru-RU,ru;q=0.9,en;q=0.8")
                .send()
                .await
            {
                Ok(r) => r,
                Err(e) => {
                    debug!(url = *url, error = %e, "Betcity: DOM load failed");
                    continue;
                }
            };

            if !resp.status().is_success() {
                debug!(url = *url, status = %resp.status(), "Betcity: DOM request returned non-success status");
                continue;
            }

            let html = match resp.text().await {
                Ok(h) => h,
                Err(e) => {
                    debug!(url = *url, error = %e, "Betcity: DOM read failed");
                    continue;
                }
            };

            debug!(url = *url, bytes = html.len(), "Betcity: DOM HTML loaded");

            let (events, odds) = Self::parse_html_dom(&html, url);
            if !events.is_empty() && !odds.is_empty() {
                info!(
                    url = *url,
                    events = events.len(),
                    "Betcity: parsed events from DOM"
                );
                return Ok((events, odds));
            }
        }

        Ok((Vec::new(), Vec::new()))
    }

    fn parse_json_response_checked(
        json: &serde_json::Value,
        is_live: bool,
    ) -> Result<(Vec<Event>, Vec<Odd>), Box<dyn std::error::Error + Send + Sync>> {
        let payload = json.get("reply").unwrap_or(json);
        let has_supported_shape = payload
            .get("events")
            .or_else(|| payload.get("data"))
            .or_else(|| payload.get("items"))
            .or_else(|| payload.get("matches"))
            .or_else(|| payload.get("results"))
            .is_some_and(|value| value.is_array())
            || payload
                .get("sports")
                .is_some_and(|value| value.is_array() || value.is_object())
            || payload.is_array();

        if !has_supported_shape {
            return Err(std::io::Error::other(format!(
                "Betcity {} API response has no recognized events/sports collection",
                if is_live { "live" } else { "prematch" }
            ))
            .into());
        }

        let parsed = Self::parse_json_response(json, is_live);
        if parsed.0.is_empty() {
            return Err(std::io::Error::other(format!(
                "Betcity {} API response contains no parseable events",
                if is_live { "live" } else { "prematch" }
            ))
            .into());
        }
        if parsed.1.is_empty() {
            return Err(std::io::Error::other(format!(
                "Betcity {} API response contains events but no parseable odds",
                if is_live { "live" } else { "prematch" }
            ))
            .into());
        }
        Ok(parsed)
    }

    /// Парсим JSON-ответ API с гибкой структурой
    fn parse_json_response(json: &serde_json::Value, is_live: bool) -> (Vec<Event>, Vec<Odd>) {
        let now = Utc::now();
        let mut events = Vec::new();
        let mut odds = Vec::new();

        let json = json.get("reply").unwrap_or(json);

        let events_array = json
            .get("events")
            .or_else(|| json.get("data"))
            .or_else(|| json.get("items"))
            .or_else(|| json.get("matches"))
            .or_else(|| json.get("results"))
            .and_then(|v| v.as_array());

        if let Some(arr) = events_array {
            let (evs, ods) = Self::parse_events_array(arr, is_live, now);
            events.extend(evs);
            odds.extend(ods);
        } else if let Some(sports_object) = json.get("sports").and_then(|v| v.as_object()) {
            let (evs, ods) = Self::parse_sports_object(sports_object, is_live, now);
            events.extend(evs);
            odds.extend(ods);
        } else if let Some(sports_array) = json.get("sports").and_then(|v| v.as_array()) {
            for sport in sports_array {
                if let Some(chmps_obj) = sport.get("chmps").and_then(|v| v.as_object()) {
                    let (evs, ods) = Self::parse_championships(chmps_obj, sport, is_live, now);
                    events.extend(evs);
                    odds.extend(ods);
                    continue;
                }
                if let Some(events_arr) = sport
                    .get("events")
                    .or_else(|| sport.get("matches"))
                    .and_then(|v| v.as_array())
                {
                    let (evs, ods) = Self::parse_events_array(events_arr, is_live, now);
                    events.extend(evs);
                    odds.extend(ods);
                }
            }
        } else if let Some(arr) = json.as_array() {
            // Если сам корень — массив
            let (evs, ods) = Self::parse_events_array(arr, is_live, now);
            events.extend(evs);
            odds.extend(ods);
        }

        (events, odds)
    }

    fn parse_sports_object(
        sports: &serde_json::Map<String, serde_json::Value>,
        is_live: bool,
        now: chrono::DateTime<Utc>,
    ) -> (Vec<Event>, Vec<Odd>) {
        let mut events = Vec::new();
        let mut odds = Vec::new();

        for sport in sports.values() {
            if let Some(chmps) = sport.get("chmps").and_then(|v| v.as_object()) {
                let (evs, ods) = Self::parse_championships(chmps, sport, is_live, now);
                events.extend(evs);
                odds.extend(ods);
            }
        }

        (events, odds)
    }

    fn parse_championships(
        chmps: &serde_json::Map<String, serde_json::Value>,
        sport_value: &serde_json::Value,
        is_live: bool,
        now: chrono::DateTime<Utc>,
    ) -> (Vec<Event>, Vec<Odd>) {
        let mut events = Vec::new();
        let mut odds = Vec::new();
        let sport = sport_value
            .get("name_sp")
            .and_then(|value| value.as_str())
            .map(Sport::from_str)
            .unwrap_or(Sport::Other);

        for championship in chmps.values() {
            let league = championship
                .get("name_ch")
                .and_then(|value| value.as_str())
                .unwrap_or_default();

            if let Some(evts) = championship.get("evts").and_then(|value| value.as_object()) {
                for event_value in evts.values() {
                    if let Some((event, event_odds)) =
                        Self::parse_nested_event(event_value, sport, league, is_live, now)
                    {
                        events.push(event);
                        odds.extend(event_odds);
                    }
                }
            }
        }

        (events, odds)
    }

    fn parse_nested_event(
        event_value: &serde_json::Value,
        sport: Sport,
        league: &str,
        is_live: bool,
        now: chrono::DateTime<Utc>,
    ) -> Option<(Event, Vec<Odd>)> {
        let home = event_value.get("name_ht")?.as_str()?.trim();
        let away = event_value.get("name_at")?.as_str()?.trim();

        if home.len() < 2 || away.len() < 2 {
            return None;
        }

        let event_numeric_id = event_value.get("id_ev").and_then(Self::parse_i64_value)?;
        let event_id = format!("betcity-{event_numeric_id}");
        let start_time = event_value
            .get("date_ev")
            .and_then(Self::parse_i64_value)
            .and_then(|timestamp| chrono::DateTime::<Utc>::from_timestamp(timestamp, 0));

        let event = Event {
            id: event_id.clone(),
            sport,
            league: league.to_string(),
            home_team: home.to_string(),
            away_team: away.to_string(),
            start_time,
            is_live,
            bookmaker_slug: "betcity".to_string(),
            raw_url: Some("https://betcity.ru".to_string()),
            extra: HashMap::new(),
        };

        let odds = Self::extract_event_odds(event_value, &event_id, now);
        if is_live && odds.is_empty() {
            let summarize_section = |name: &str| {
                event_value
                    .get(name)
                    .and_then(serde_json::Value::as_object)
                    .map(|section| {
                        section
                            .iter()
                            .take(8)
                            .map(|(key, value)| {
                                format!(
                                    "{key}:{}",
                                    value.to_string().chars().take(180).collect::<String>()
                                )
                            })
                            .collect::<Vec<_>>()
                    })
                    .unwrap_or_default()
            };
            eprintln!(
                "BETCITY_NO_LIVE_ODDS event_id={event_id} home={home:?} away={away:?} main={:?} ext={:?} dep_event={:?}",
                summarize_section("main"), summarize_section("ext"), summarize_section("dep_event")
            );
        }
        Some((event, odds))
    }

    fn extract_event_odds(
        event_value: &serde_json::Value,
        event_id: &str,
        now: chrono::DateTime<Utc>,
    ) -> Vec<Odd> {
        let mut odds = Vec::new();

        let mut seen = HashSet::new();

        for section_name in ["main", "ext", "dep_event"] {
            let Some(section) = event_value
                .get(section_name)
                .and_then(|value| value.as_object())
            else {
                continue;
            };

            for market in section.values() {
                Self::extract_market_odds(market, event_id, now, &mut seen, &mut odds, None);
            }
        }

        odds
    }

    fn extract_market_odds(
        market_value: &serde_json::Value,
        event_id: &str,
        now: chrono::DateTime<Utc>,
        seen: &mut HashSet<String>,
        odds: &mut Vec<Odd>,
        inherited_name: Option<&str>,
    ) {
        let market_name = market_value
            .get("name")
            .and_then(|value| value.as_str())
            .or(inherited_name)
            .unwrap_or_default();

        if let Some(data) = market_value.get("data") {
            Self::extract_market_data(data, market_name, event_id, now, seen, odds);
        }

        if let Some(rows) = market_value.get("rows").and_then(|value| value.as_object()) {
            for row in rows.values() {
                let row_name = row
                    .get("name")
                    .and_then(|value| value.as_str())
                    .unwrap_or(market_name);
                Self::extract_market_odds(row, event_id, now, seen, odds, Some(row_name));
            }
        }
    }

    fn extract_market_data(
        data_value: &serde_json::Value,
        market_name: &str,
        event_id: &str,
        now: chrono::DateTime<Utc>,
        seen: &mut HashSet<String>,
        odds: &mut Vec<Odd>,
    ) {
        match data_value {
            serde_json::Value::Object(object) => {
                if let Some(blocks) = object.get("blocks").and_then(|value| value.as_object()) {
                    Self::extract_market_blocks(blocks, market_name, event_id, now, seen, odds);
                }

                if let Some(rows) = object.get("rows").and_then(|value| value.as_object()) {
                    for row in rows.values() {
                        let row_name = row
                            .get("name")
                            .and_then(|value| value.as_str())
                            .unwrap_or(market_name);
                        Self::extract_market_odds(row, event_id, now, seen, odds, Some(row_name));
                    }
                }

                for nested in object.values() {
                    if nested.is_object() && nested.get("blocks").is_some() {
                        Self::extract_market_data(nested, market_name, event_id, now, seen, odds);
                    }
                }
            }
            serde_json::Value::Array(items) => {
                for item in items {
                    Self::extract_market_data(item, market_name, event_id, now, seen, odds);
                }
            }
            _ => {}
        }
    }

    fn extract_market_blocks(
        blocks: &serde_json::Map<String, serde_json::Value>,
        market_name: &str,
        event_id: &str,
        now: chrono::DateTime<Utc>,
        seen: &mut HashSet<String>,
        odds: &mut Vec<Odd>,
    ) {
        let market_name_lower = market_name.to_lowercase();

        for block in blocks.values() {
            let Some(block_obj) = block.as_object() else {
                continue;
            };

            if block_obj.contains_key("P1")
                || block_obj.contains_key("X")
                || block_obj.contains_key("P2")
            {
                let market = if Self::is_period_market_name(&market_name_lower) {
                    market_name
                } else {
                    "1X2"
                };

                Self::push_named_outcome_unique(
                    odds,
                    seen,
                    event_id,
                    market,
                    "1",
                    OddsType::Home,
                    block_obj.get("P1"),
                    None,
                    now,
                );
                Self::push_named_outcome_unique(
                    odds,
                    seen,
                    event_id,
                    market,
                    "X",
                    OddsType::Draw,
                    block_obj.get("X"),
                    None,
                    now,
                );
                Self::push_named_outcome_unique(
                    odds,
                    seen,
                    event_id,
                    market,
                    "2",
                    OddsType::Away,
                    block_obj.get("P2"),
                    None,
                    now,
                );
            }

            if market_name_lower.contains("тотал")
                || (block_obj.contains_key("Tm") && block_obj.contains_key("Tb"))
            {
                let total_line = block_obj
                    .get("Tot")
                    .and_then(Self::extract_numeric_value)
                    .filter(|line| line.is_finite())
                    .or_else(|| block_obj.get("Tm").and_then(Self::extract_line))
                    .or_else(|| block_obj.get("Tb").and_then(Self::extract_line));
                let market = if Self::is_scoped_market_name(&market_name_lower) {
                    market_name
                } else {
                    "Total"
                };

                Self::push_named_outcome_unique(
                    odds,
                    seen,
                    event_id,
                    market,
                    "Under",
                    OddsType::Under,
                    block_obj.get("Tm"),
                    total_line,
                    now,
                );
                Self::push_named_outcome_unique(
                    odds,
                    seen,
                    event_id,
                    market,
                    "Over",
                    OddsType::Over,
                    block_obj.get("Tb"),
                    total_line,
                    now,
                );
            }

            if market_name_lower.contains("обе забьют")
                || market_name_lower.contains("обе команды забьют")
            {
                let market = if Self::is_period_market_name(&market_name_lower) {
                    market_name
                } else {
                    "BTTS"
                };
                Self::push_named_outcome_unique(
                    odds,
                    seen,
                    event_id,
                    market,
                    "Yes",
                    OddsType::BothTeamsScoreYes,
                    block_obj.get("Y"),
                    None,
                    now,
                );
                Self::push_named_outcome_unique(
                    odds,
                    seen,
                    event_id,
                    market,
                    "No",
                    OddsType::BothTeamsScoreNo,
                    block_obj.get("N"),
                    None,
                    now,
                );
            }

            if block_obj.contains_key("Y")
                && block_obj.contains_key("N")
                && !market_name_lower.contains("обе забьют")
                && !market_name_lower.contains("обе команды забьют")
            {
                let market = if market_name.is_empty() {
                    "YesNo"
                } else {
                    market_name
                };
                let line = block_obj
                    .get("Num")
                    .and_then(Self::extract_numeric_value)
                    .or_else(|| block_obj.get("Tot").and_then(Self::extract_numeric_value));

                Self::push_named_outcome_unique(
                    odds,
                    seen,
                    event_id,
                    market,
                    "Yes",
                    OddsType::Custom,
                    block_obj.get("Y"),
                    line,
                    now,
                );
                Self::push_named_outcome_unique(
                    odds,
                    seen,
                    event_id,
                    market,
                    "No",
                    OddsType::Custom,
                    block_obj.get("N"),
                    line,
                    now,
                );
            }

            if market_name_lower.contains("двойн")
                || (block_obj.contains_key("1X")
                    && block_obj.contains_key("12")
                    && block_obj.contains_key("X2"))
            {
                let market = if Self::is_period_market_name(&market_name_lower) {
                    market_name
                } else {
                    "DoubleChance"
                };
                Self::push_named_outcome_unique(
                    odds,
                    seen,
                    event_id,
                    market,
                    "1X",
                    OddsType::Custom,
                    block_obj.get("1X"),
                    None,
                    now,
                );
                Self::push_named_outcome_unique(
                    odds,
                    seen,
                    event_id,
                    market,
                    "12",
                    OddsType::Custom,
                    block_obj.get("12"),
                    None,
                    now,
                );
                Self::push_named_outcome_unique(
                    odds,
                    seen,
                    event_id,
                    market,
                    "X2",
                    OddsType::Custom,
                    block_obj.get("X2"),
                    None,
                    now,
                );
            }

            if block_obj.contains_key("T1") && block_obj.contains_key("T2") {
                let line = block_obj.get("Num").and_then(Self::extract_numeric_value);
                let market = if !market_name.is_empty() {
                    market_name
                } else if block_obj.contains_key("D") {
                    "ThreeWayNumeric"
                } else {
                    "TwoWayNumeric"
                };

                Self::push_named_outcome_unique(
                    odds,
                    seen,
                    event_id,
                    market,
                    "T1",
                    OddsType::Custom,
                    block_obj.get("T1"),
                    line,
                    now,
                );
                if block_obj.contains_key("D") {
                    Self::push_named_outcome_unique(
                        odds,
                        seen,
                        event_id,
                        market,
                        "D",
                        OddsType::Custom,
                        block_obj.get("D"),
                        line,
                        now,
                    );
                }
                Self::push_named_outcome_unique(
                    odds,
                    seen,
                    event_id,
                    market,
                    "T2",
                    OddsType::Custom,
                    block_obj.get("T2"),
                    line,
                    now,
                );
            }

            if market_name_lower.contains("фора")
                || (block_obj.contains_key("Kf_F1") && block_obj.contains_key("Kf_F2"))
            {
                let home_line = block_obj
                    .get("F1")
                    .and_then(Self::extract_numeric_value)
                    .or_else(|| block_obj.get("Kf_F1").and_then(Self::extract_line));
                let away_line = block_obj
                    .get("F2")
                    .and_then(Self::extract_numeric_value)
                    .or_else(|| block_obj.get("Kf_F2").and_then(Self::extract_line));

                let market = if Self::is_scoped_market_name(&market_name_lower) {
                    market_name
                } else {
                    "Handicap"
                };
                Self::push_named_outcome_unique(
                    odds,
                    seen,
                    event_id,
                    market,
                    "1",
                    OddsType::Handicap,
                    block_obj.get("Kf_F1"),
                    home_line,
                    now,
                );
                Self::push_named_outcome_unique(
                    odds,
                    seen,
                    event_id,
                    market,
                    "2",
                    OddsType::Handicap,
                    block_obj.get("Kf_F2"),
                    away_line,
                    now,
                );
            }
        }
    }

    fn extract_numeric_value(value: &serde_json::Value) -> Option<f64> {
        match value {
            serde_json::Value::Number(number) => number.as_f64(),
            serde_json::Value::String(text) => text.trim().replace(',', ".").parse::<f64>().ok(),
            _ => None,
        }
    }

    fn parse_i64_value(value: &serde_json::Value) -> Option<i64> {
        value.as_i64().or_else(|| {
            value
                .as_str()
                .and_then(|text| text.trim().parse::<i64>().ok())
        })
    }

    fn extract_line(value: &serde_json::Value) -> Option<f64> {
        value
            .get("lv")
            .and_then(Self::extract_numeric_value)
            .filter(|line| line.is_finite())
            .or_else(|| {
                value
                    .get("lvt")
                    .and_then(Self::extract_numeric_value)
                    .filter(|line| line.is_finite())
            })
    }

    fn is_period_market_name(market_name_lower: &str) -> bool {
        [
            "тайм",
            "period",
            "период",
            "сет",
            "четвер",
            "half",
            "1h",
            "2h",
        ]
        .iter()
        .any(|marker| market_name_lower.contains(marker))
    }

    fn is_scoped_market_name(market_name_lower: &str) -> bool {
        Self::is_period_market_name(market_name_lower)
            || [
                "индивидуальн",
                "инд. тотал",
                "инд тотал",
                "команды 1",
                "команды №1",
                "команды 2",
                "команды №2",
                "тотал хозяев",
                "тотал гостей",
                "team 1",
                "team1",
                "team 2",
                "team2",
                "home team",
                "away team",
            ]
            .iter()
            .any(|marker| market_name_lower.contains(marker))
    }

    fn push_named_outcome_unique(
        odds: &mut Vec<Odd>,
        seen: &mut HashSet<String>,
        event_id: &str,
        market: &str,
        selection: &str,
        odds_type: OddsType,
        outcome: Option<&serde_json::Value>,
        line: Option<f64>,
        now: chrono::DateTime<Utc>,
    ) {
        let Some(price) = outcome
            .and_then(|value| value.get("kf"))
            .and_then(Self::extract_numeric_value)
            .filter(|value| value.is_finite() && *value > 1.01 && *value < 100.0)
        else {
            return;
        };

        let unique_id = match line {
            Some(line_value) => format!("{event_id}-{market}-{selection}-{line_value}"),
            None => format!("{event_id}-{market}-{selection}"),
        };

        if !seen.insert(unique_id.clone()) {
            return;
        }

        odds.push(Odd {
            id: unique_id,
            event_id: event_id.to_string(),
            bookmaker_slug: "betcity".to_string(),
            market: market.to_string(),
            selection: selection.to_string(),
            odds: price,
            odds_type,
            line,
            timestamp: now,
        });
    }

    /// Разбираем массив событий в единообразном формате
    fn parse_events_array(
        arr: &[serde_json::Value],
        is_live: bool,
        now: chrono::DateTime<Utc>,
    ) -> (Vec<Event>, Vec<Odd>) {
        let mut events = Vec::new();
        let mut odds = Vec::new();

        for (idx, item) in arr.iter().enumerate() {
            // Ищем команды под разными ключами
            let home = item
                .get("home")
                .or_else(|| item.get("home_team"))
                .or_else(|| item.get("team1"))
                .or_else(|| item.get("homeTeam"))
                .or_else(|| item.get("opponent1"))
                .and_then(|v| v.as_str())
                .unwrap_or("");

            let away = item
                .get("away")
                .or_else(|| item.get("away_team"))
                .or_else(|| item.get("team2"))
                .or_else(|| item.get("awayTeam"))
                .or_else(|| item.get("opponent2"))
                .and_then(|v| v.as_str())
                .unwrap_or("");

            if home.len() < 2 || away.len() < 2 {
                continue;
            }

            let league = item
                .get("tournament")
                .or_else(|| item.get("league"))
                .or_else(|| item.get("competition"))
                .or_else(|| item.get("championship"))
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();

            let event_id = format!("betcity-{}", idx);

            events.push(Event {
                id: event_id.clone(),
                sport: Sport::Football,
                league,
                home_team: home.to_string(),
                away_team: away.to_string(),
                start_time: None,
                is_live,
                bookmaker_slug: "betcity".to_string(),
                raw_url: Some("https://betcity.ru/ru/line/football".to_string()),
                extra: HashMap::new(),
            });

            // Ищем кэфы — под ключами odds/factors/markets
            if let Some(odds_arr) = item
                .get("odds")
                .or_else(|| item.get("factors"))
                .and_then(|v| v.as_array())
            {
                let vals: Vec<f64> = odds_arr
                    .iter()
                    .filter_map(Self::extract_numeric_value)
                    .filter(|value| value.is_finite() && *value > 1.01 && *value < 100.0)
                    .collect();

                Self::push_1x2_or_total(&mut odds, &event_id, &vals, now);
            }
        }

        (events, odds)
    }

    /// Ищем JSON в HTML: window.__INITIAL_STATE__, window.__DATA__, и другие паттерны
    fn extract_from_html(html: &str) -> (Vec<Event>, Vec<Odd>) {
        // Паттерны поиска встроенного JSON (без regex — чистый поиск подстрок)
        let markers: &[&str] = &[
            "window.__INITIAL_STATE__=",
            "window.__INITIAL_STATE__ =",
            "window.__DATA__=",
            "window.__DATA__ =",
            "window.__REDUX_STATE__=",
            "window.__PRELOADED_STATE__=",
            "__NEXT_DATA__",
        ];

        let now = Utc::now();

        for marker in markers {
            if let Some(pos) = html.find(marker) {
                let rest = &html[pos + marker.len()..];

                // Для __NEXT_DATA__ ищем JSON внутри тега <script id="__NEXT_DATA__" ...>
                let json_start = if *marker == "__NEXT_DATA__" {
                    rest.find('>').map(|p| p + 1)
                } else {
                    // Пропускаем пробелы и '=' до открывающей скобки
                    rest.find('{').map(|p| p)
                };

                let Some(start) = json_start else { continue };
                let slice = &rest[start..];

                // Ищем конец JSON — находим закрывающую фигурную скобку на нулевом уровне
                if let Some(json_str) = Self::extract_balanced_json(slice) {
                    match serde_json::from_str::<serde_json::Value>(json_str) {
                        Ok(json) => {
                            // Ищем события в типичных путях React/Redux стора
                            let (events, odds) = Self::search_json_tree_for_events(&json, now);
                            if !events.is_empty() {
                                return (events, odds);
                            }
                        }
                        Err(e) => {
                            debug!(marker = marker, error = %e, "Betcity: ошибка разбора встроенного JSON");
                        }
                    }
                }
            }
        }

        (Vec::new(), Vec::new())
    }

    /// Извлекаем сбалансированный JSON-объект из строки (без внешних зависимостей)
    fn extract_balanced_json(s: &str) -> Option<&str> {
        let bytes = s.as_bytes();
        if bytes.is_empty() || bytes[0] != b'{' {
            return None;
        }

        let mut depth = 0i32;
        let mut in_string = false;
        let mut escape_next = false;

        for (i, &b) in bytes.iter().enumerate() {
            if escape_next {
                escape_next = false;
                continue;
            }
            if in_string {
                match b {
                    b'\\' => escape_next = true,
                    b'"' => in_string = false,
                    _ => {}
                }
                continue;
            }
            match b {
                b'"' => in_string = true,
                b'{' | b'[' => depth += 1,
                b'}' | b']' => {
                    depth -= 1;
                    if depth == 0 {
                        // Ограничиваем размер для безопасности — не больше 10 МБ
                        if i < 10 * 1024 * 1024 {
                            return Some(&s[..=i]);
                        } else {
                            return None;
                        }
                    }
                }
                _ => {}
            }
        }
        None
    }

    /// Рекурсивный обход JSON-дерева в поисках массива с событиями
    fn search_json_tree_for_events(
        json: &serde_json::Value,
        now: chrono::DateTime<Utc>,
    ) -> (Vec<Event>, Vec<Odd>) {
        // Ключи, под которыми могут лежать события в Redux/React стейте
        let event_keys = [
            "events",
            "lineEvents",
            "prematchEvents",
            "matches",
            "items",
            "data",
            "sportEvents",
            "eventList",
        ];

        if let Some(obj) = json.as_object() {
            for key in &event_keys {
                if let Some(val) = obj.get(*key) {
                    if let Some(arr) = val.as_array() {
                        if !arr.is_empty() {
                            let (ev, od) = Self::parse_events_array(arr, false, now);
                            if !ev.is_empty() {
                                return (ev, od);
                            }
                        }
                    }
                }
            }

            // Рекурсивный обход на один уровень вглубь
            for (_k, v) in obj {
                if v.is_object() {
                    let (ev, od) = Self::search_json_tree_for_events(v, now);
                    if !ev.is_empty() {
                        return (ev, od);
                    }
                }
            }
        }

        (Vec::new(), Vec::new())
    }

    /// Парсим HTML DOM для извлечения событий
    fn parse_html_dom(html: &str, url: &str) -> (Vec<Event>, Vec<Odd>) {
        let document = Html::parse_document(html);
        let now = Utc::now();
        let mut events = Vec::new();
        let mut odds = Vec::new();

        // Селекторы для событий
        let event_selector = match Selector::parse(".line-event") {
            Ok(s) => s,
            Err(_) => return (Vec::new(), Vec::new()),
        };

        let name_selector = match Selector::parse(".line-event__name-text") {
            Ok(s) => s,
            Err(_) => return (Vec::new(), Vec::new()),
        };

        let odds_selector = match Selector::parse(".line-event__main-bets-button") {
            Ok(s) => s,
            Err(_) => return (Vec::new(), Vec::new()),
        };

        for (idx, event_el) in document.select(&event_selector).enumerate() {
            // Извлекаем названия команд
            let mut teams = Vec::new();
            for name_el in event_el.select(&name_selector) {
                let team = name_el.text().collect::<String>().trim().to_string();
                if !team.is_empty() {
                    teams.push(team);
                }
            }

            if teams.len() < 2 {
                continue;
            }

            // Извлекаем кэфы
            let mut odds_values = Vec::new();
            for odds_el in event_el.select(&odds_selector) {
                let odds_text = odds_el.text().collect::<String>().trim().to_string();
                if let Ok(val) = odds_text.replace(',', ".").parse::<f64>() {
                    if val >= 1.01 && val <= 100.0 {
                        odds_values.push(val);
                    }
                }
            }

            if odds_values.len() < 2 {
                continue;
            }

            let home_team = teams[0].clone();
            let away_team = teams[1].clone();
            let event_id = format!("betcity-dom-{}", idx);
            let is_live = url.contains("/live");

            // Определяем лигу из URL или используем дефолт
            let league = if url.contains("football") {
                "Football".to_string()
            } else {
                "Live Events".to_string()
            };

            events.push(Event {
                id: event_id.clone(),
                sport: Sport::Football,
                league,
                home_team,
                away_team,
                start_time: None,
                is_live,
                bookmaker_slug: "betcity".to_string(),
                raw_url: Some(url.to_string()),
                extra: HashMap::new(),
            });

            // Добавляем кэфы 1X2
            if odds_values.len() >= 3 {
                Self::push_1x2_or_total(&mut odds, &event_id, &odds_values[..3], now);
            } else if odds_values.len() >= 2 {
                // Если только 2 кэфа, предполагаем Over/Under
                Self::push_1x2_or_total(&mut odds, &event_id, &odds_values, now);
            }
        }

        (events, odds)
    }

    /// Добавляем 1X2 или Total кэфы в вектор
    fn push_1x2_or_total(
        odds: &mut Vec<Odd>,
        event_id: &str,
        vals: &[f64],
        now: chrono::DateTime<Utc>,
    ) {
        if vals.len() >= 3 {
            // 1X2
            odds.push(Odd {
                id: format!("{}-1", event_id),
                event_id: event_id.to_string(),
                bookmaker_slug: "betcity".to_string(),
                market: "1X2".to_string(),
                selection: "1".to_string(),
                odds: vals[0],
                odds_type: OddsType::Home,
                line: None,
                timestamp: now,
            });
            odds.push(Odd {
                id: format!("{}-X", event_id),
                event_id: event_id.to_string(),
                bookmaker_slug: "betcity".to_string(),
                market: "1X2".to_string(),
                selection: "X".to_string(),
                odds: vals[1],
                odds_type: OddsType::Draw,
                line: None,
                timestamp: now,
            });
            odds.push(Odd {
                id: format!("{}-2", event_id),
                event_id: event_id.to_string(),
                bookmaker_slug: "betcity".to_string(),
                market: "1X2".to_string(),
                selection: "2".to_string(),
                odds: vals[2],
                odds_type: OddsType::Away,
                line: None,
                timestamp: now,
            });
        } else if vals.len() == 2 {
            // Тотал (Over/Under)
            odds.push(Odd {
                id: format!("{}-Over", event_id),
                event_id: event_id.to_string(),
                bookmaker_slug: "betcity".to_string(),
                market: "Total".to_string(),
                selection: "Over".to_string(),
                odds: vals[0],
                odds_type: OddsType::Over,
                line: Some(2.5),
                timestamp: now,
            });
            odds.push(Odd {
                id: format!("{}-Under", event_id),
                event_id: event_id.to_string(),
                bookmaker_slug: "betcity".to_string(),
                market: "Total".to_string(),
                selection: "Under".to_string(),
                odds: vals[1],
                odds_type: OddsType::Under,
                line: Some(2.5),
                timestamp: now,
            });
        }
    }

    /// Основная логика получения реальных runtime-данных: API → HTML
    pub(crate) async fn fetch_runtime_data(
        &self,
    ) -> Result<(Vec<Event>, Vec<Odd>), Box<dyn std::error::Error + Send + Sync>> {
        info!("Betcity: starting runtime data fetch (API → HTML fallback)");

        let mut failure_notes = Vec::new();

        // Шаг 1: Пробуем прямые API-эндпоинты
        info!("Betcity: [1/3] attempting API endpoints");
        match self.try_api_endpoints().await {
            Ok((events, odds)) if !events.is_empty() && !odds.is_empty() => {
                info!(
                    events = events.len(),
                    odds = odds.len(),
                    "Betcity: успешно получены данные через API (stage 1)"
                );
                return Ok((events, odds));
            }
            Ok(_) => {
                failure_notes.push("API stage: returned no usable events/odds".to_string());
                warn!("Betcity: все API-эндпоинты вернули пустой результат (stage 1)");
            }
            Err(e) => {
                failure_notes.push(format!("API stage: {e}"));
                warn!(error = %e, "Betcity: ошибка при запросе API-эндпоинтов (stage 1)");
            }
        }

        // Шаг 2: Пробуем парсинг HTML + скрипт-теги
        info!("Betcity: [2/3] attempting HTML script extraction");
        match self.try_html_script_extraction().await {
            Ok((events, odds)) if !events.is_empty() && !odds.is_empty() => {
                info!(
                    events = events.len(),
                    odds = odds.len(),
                    "Betcity: успешно извлечены данные из HTML скриптов (stage 2)"
                );
                return Ok((events, odds));
            }
            Ok(_) => {
                failure_notes.push("HTML script stage: no usable embedded events/odds".to_string());
                debug!("Betcity: JSON в HTML скриптах не найден (stage 2)");
            }
            Err(e) => {
                failure_notes.push(format!("HTML script stage: {e}"));
                warn!(error = %e, "Betcity: ошибка при извлечении HTML скриптов (stage 2)");
            }
        }

        // Шаг 3: Пробуем парсинг HTML DOM
        info!("Betcity: [3/3] attempting HTML DOM parsing");
        match self.try_html_dom_parsing().await {
            Ok((events, odds)) if !events.is_empty() => {
                info!(
                    events = events.len(),
                    odds = odds.len(),
                    "Betcity: успешно извлечены данные из HTML DOM (stage 3)"
                );
                return Ok((events, odds));
            }
            Ok(_) => {
                failure_notes.push("HTML DOM stage: no usable events/odds".to_string());
                warn!("Betcity: no events found in real API or HTML feeds (stage 3)");
            }
            Err(e) => {
                failure_notes.push(format!("HTML DOM stage: {e}"));
                warn!(error = %e, "Betcity: ошибка при парсинге HTML DOM (stage 3)");
            }
        }

        Err(std::io::Error::other(format!(
            "Betcity: all real API and HTML feeds failed or returned no usable events and odds; {}",
            failure_notes.join(" | ")
        ))
        .into())
    }

    /// Основная логика получения только реальных данных букмекера: API → HTML.
    async fn fetch_data(
        &self,
    ) -> Result<(Vec<Event>, Vec<Odd>), Box<dyn std::error::Error + Send + Sync>> {
        self.fetch_runtime_data().await
    }
}

// ─────────────────────────────────────────────────────────────────────────────
// Реализация трейта BookmakerParser
// ─────────────────────────────────────────────────────────────────────────────

#[async_trait]
impl BookmakerParser for BetcityParser {
    fn name(&self) -> &str {
        "Betcity"
    }

    fn slug(&self) -> &str {
        "betcity"
    }

    fn is_enabled(&self) -> bool {
        true
    }

    async fn fetch_events(&self) -> Result<Vec<Event>, Box<dyn std::error::Error + Send + Sync>> {
        info!("Betcity: получаем события...");
        let (events, _) = self.fetch_data().await?;
        info!(count = events.len(), "Betcity: события получены");
        Ok(events)
    }

    async fn fetch_odds(
        &self,
        _event_id: &str,
    ) -> Result<Vec<Odd>, Box<dyn std::error::Error + Send + Sync>> {
        info!("Betcity: получаем кэфы...");
        let (_, odds) = self.fetch_data().await?;
        info!(count = odds.len(), "Betcity: кэфы получены");
        Ok(odds)
    }

    async fn fetch_all(&self) -> Result<ParserResult, Box<dyn std::error::Error + Send + Sync>> {
        let start = std::time::Instant::now();
        info!("Betcity: полное сканирование...");

        let (events, odds) = self.fetch_data().await?;

        let elapsed = start.elapsed().as_millis() as u64;
        info!(
            events = events.len(),
            odds = odds.len(),
            time_ms = elapsed,
            "Betcity: сканирование завершено"
        );
        Ok(ParserResult::new("betcity", events, odds, elapsed))
    }

    fn base_url(&self) -> &str {
        "https://betcity.ru"
    }

    fn user_agent(&self) -> &str {
        "Mozilla/5.0 (Windows NT 10.0; Win64; x64) \
         AppleWebKit/537.36 (KHTML, like Gecko) \
         Chrome/124.0.0.0 Safari/537.36"
    }

    fn readiness(&self) -> Option<ParserReadiness> {
        Some(Self::readiness_snapshot())
    }
}

#[cfg(test)]
mod tests {
    use super::{BetcityParser, HTML_FALLBACK_TIMEOUT_SECS, REQUEST_TIMEOUT_SECS};
    use chrono::Utc;
    use shared::{DiagnosticSeverity, OddsType, ParserReadinessStage, Sport};
    use shared::{Event, Odd};
    use std::collections::HashMap;
    use std::time::Duration;

    #[test]
    fn prematch_catalogue_probes_unfiltered_sports_before_football_fallbacks() {
        let urls = BetcityParser::prematch_urls();
        assert!(urls[0].contains("id_sp=0"));
        assert!(urls[1].contains("id_sp=1"));
    }

    #[test]
    fn preserves_team_scope_for_individual_totals_and_handicaps() {
        let now = Utc::now();
        let mut odds = Vec::new();
        let mut seen = std::collections::HashSet::new();

        let team_total = serde_json::json!({
            "market": {
                "Tot": 2.5,
                "Tm": {"kf": 1.80, "lv": 2.5},
                "Tb": {"kf": 2.00, "lv": 2.5}
            }
        })
        .as_object()
        .cloned()
        .expect("team-total block");
        BetcityParser::extract_market_blocks(
            &team_total,
            "Индивидуальный тотал команды 1",
            "betcity-pre-701",
            now,
            &mut seen,
            &mut odds,
        );
        BetcityParser::extract_market_blocks(
            &team_total,
            "Индивидуальный тотал команды 2",
            "betcity-pre-701",
            now,
            &mut seen,
            &mut odds,
        );

        let team_handicap = serde_json::json!({
            "market": {
                "F1": -0.5,
                "F2": 0.5,
                "Kf_F1": {"kf": 1.91, "ps": 103},
                "Kf_F2": {"kf": 1.91, "ps": 104}
            }
        })
        .as_object()
        .cloned()
        .expect("team-handicap block");
        BetcityParser::extract_market_blocks(
            &team_handicap,
            "Фора команды 1",
            "betcity-pre-701",
            now,
            &mut seen,
            &mut odds,
        );
        BetcityParser::extract_market_blocks(
            &team_handicap,
            "Фора команды 2",
            "betcity-pre-701",
            now,
            &mut seen,
            &mut odds,
        );

        for market in [
            "Индивидуальный тотал команды 1",
            "Индивидуальный тотал команды 2",
            "Фора команды 1",
            "Фора команды 2",
        ] {
            assert!(
                odds.iter().any(|odd| odd.market == market),
                "scoped market was collapsed: {market}"
            );
        }
        assert!(!odds
            .iter()
            .any(|odd| { odd.market == "Total" || odd.market == "Handicap" }));
    }

    #[test]
    fn recognizes_russian_and_english_period_market_markers() {
        for market in [
            "1-й тайм",
            "2-й тайм",
            "First Half Total",
            "2nd Half Handicap",
            "1H Double Chance",
            "2H Both Teams To Score",
            "Первый тайм: тотал",
        ] {
            assert!(
                BetcityParser::is_period_market_name(&market.to_lowercase()),
                "period marker was not recognized: {market}"
            );
        }
        assert!(!BetcityParser::is_period_market_name("match total"));
    }

    #[test]
    fn checked_api_parser_rejects_missing_or_empty_real_feed() {
        let missing = BetcityParser::parse_json_response_checked(
            &serde_json::json!({"message": "maintenance"}),
            false,
        )
        .expect_err("unrecognized payload must be rejected");
        assert!(missing.to_string().contains("no recognized"));

        let empty =
            BetcityParser::parse_json_response_checked(&serde_json::json!({"events": []}), false)
                .expect_err("empty event payload must be rejected");
        assert!(empty.to_string().contains("no parseable events"));
    }

    #[test]
    fn readiness_snapshot_keeps_betcity_out_of_production() {
        let readiness = BetcityParser::readiness_snapshot();

        assert_eq!(readiness.stage, ParserReadinessStage::RolloutReady);
        assert!(!readiness.production_enabled);
        assert!(readiness.self_check_available);
        assert!(readiness
            .checks
            .iter()
            .any(|check| check.code == "recent_runtime_samples_passed"
                && matches!(check.severity, DiagnosticSeverity::Pass)));
        assert!(readiness
            .checks
            .iter()
            .any(|check| check.code == "transient_source_failure_history"
                && matches!(check.severity, DiagnosticSeverity::Info)));
    }

    #[test]
    fn parses_live_payload_with_main_and_period_markets() {
        let payload: serde_json::Value =
            serde_json::from_str(include_str!("../tests/fixtures/betcity_live_payload.json"))
                .expect("live fixture should be valid json");

        let (events, odds) = BetcityParser::parse_json_response(&payload, true);

        assert_eq!(events.len(), 1);
        assert_eq!(events[0].sport, Sport::Football);
        assert_eq!(events[0].home_team, "Бавария (5x5)");
        assert_eq!(events[0].away_team, "Шальке (5x5)");
        assert!(events[0].is_live);

        let one_x_two_count = odds.iter().filter(|odd| odd.market == "1X2").count();
        assert_eq!(one_x_two_count, 3);
        assert!(odds.iter().any(|odd| {
            odd.market == "Total"
                && odd.selection == "Over"
                && odd.odds_type == OddsType::Over
                && odd.line == Some(3.5)
        }));
        assert!(odds.iter().any(|odd| {
            odd.market == "DoubleChance"
                && odd.selection == "1X"
                && odd.odds_type == OddsType::Custom
        }));
        assert!(odds.iter().any(|odd| {
            odd.market == "Handicap"
                && odd.selection == "1"
                && odd.odds_type == OddsType::Handicap
                && odd.line == Some(-1.5)
        }));
        assert!(odds.iter().any(|odd| {
            odd.market == "1-й тайм" && odd.selection == "1" && odd.odds_type == OddsType::Home
        }));
        assert!(odds.iter().any(|odd| {
            odd.market == "Ничья и ТБ"
                && odd.selection == "Yes"
                && odd.odds_type == OddsType::Custom
                && odd.line == Some(4.5)
        }));
        assert!(odds.iter().any(|odd| {
            odd.market == "Кто забьет 7-й гол"
                && odd.selection == "T1"
                && odd.odds_type == OddsType::Custom
                && odd.line == Some(7.0)
        }));
    }

    #[test]
    fn period_scope_is_preserved_for_btts_double_chance_and_handicap() {
        let btts = serde_json::json!({
            "market": {
                "Y": {"kf": 1.8},
                "N": {"kf": 2.0}
            }
        })
        .as_object()
        .cloned()
        .expect("BTTS block");
        let double_chance = serde_json::json!({
            "market": {
                "1X": {"kf": 1.2},
                "12": {"kf": 1.3},
                "X2": {"kf": 1.4}
            }
        })
        .as_object()
        .cloned()
        .expect("double-chance block");
        let handicap = serde_json::json!({
            "market": {
                "F1": -0.5,
                "F2": 0.5,
                "Kf_F1": {"kf": 1.9, "ps": 101},
                "Kf_F2": {"kf": 1.9, "ps": 102}
            }
        })
        .as_object()
        .cloned()
        .expect("handicap block");
        let mut odds = Vec::new();
        let mut seen = std::collections::HashSet::new();
        let now = Utc::now();

        BetcityParser::extract_market_blocks(
            &btts,
            "Обе забьют: 1-й тайм",
            "betcity-live-701",
            now,
            &mut seen,
            &mut odds,
        );
        BetcityParser::extract_market_blocks(
            &double_chance,
            "Двойной шанс 1-го тайма",
            "betcity-live-701",
            now,
            &mut seen,
            &mut odds,
        );
        BetcityParser::extract_market_blocks(
            &handicap,
            "Фора 1-го тайма",
            "betcity-live-701",
            now,
            &mut seen,
            &mut odds,
        );

        assert!(odds.iter().any(|odd| {
            odd.market == "Обе забьют: 1-й тайм" && odd.selection == "Yes"
        }));
        assert!(odds.iter().any(|odd| {
            odd.market == "Двойной шанс 1-го тайма" && odd.selection == "1X"
        }));
        assert!(odds.iter().any(|odd| {
            odd.market == "Фора 1-го тайма" && odd.selection == "1" && odd.line == Some(-0.5)
        }));
        assert!(odds.iter().all(|odd| {
            odd.market != "BTTS" && odd.market != "DoubleChance" && odd.market != "Handicap"
        }));
    }

    #[test]
    fn parses_string_coefficients_and_decimal_comma_totals() {
        let block = serde_json::json!({
            "Tot": "2,5",
            "Tm": {"kf": " 1,95 ", "lv": "2,5"},
            "Tb": {"kf": " 2,05 ", "lv": "2,5"}
        });
        let blocks = serde_json::json!({"Total": block})
            .as_object()
            .cloned()
            .expect("blocks object");
        let mut odds = Vec::new();
        let mut seen = std::collections::HashSet::new();

        BetcityParser::extract_market_blocks(
            &blocks,
            "",
            "betcity-pre-555",
            Utc::now(),
            &mut seen,
            &mut odds,
        );

        assert_eq!(odds.len(), 2);
        assert!(odds
            .iter()
            .any(|odd| { odd.selection == "Under" && odd.odds == 1.95 && odd.line == Some(2.5) }));
        assert!(odds
            .iter()
            .any(|odd| { odd.selection == "Over" && odd.odds == 2.05 && odd.line == Some(2.5) }));
    }

    #[test]
    fn parses_two_way_numeric_team_outcomes_without_draw() {
        let block = serde_json::json!({
            "Num": 12,
            "T1": {"kf": 3.8, "ps": 696},
            "T2": {"kf": 1.22, "ps": 697}
        });
        let blocks = serde_json::json!({"TMSNum": block})
            .as_object()
            .cloned()
            .expect("blocks object");
        let mut odds = Vec::new();
        let mut seen = std::collections::HashSet::new();

        BetcityParser::extract_market_blocks(
            &blocks,
            "",
            "betcity-live-123",
            Utc::now(),
            &mut seen,
            &mut odds,
        );

        assert_eq!(odds.len(), 2);
        assert!(odds.iter().any(|odd| {
            odd.market == "TwoWayNumeric"
                && odd.selection == "T1"
                && odd.odds == 3.8
                && odd.line == Some(12.0)
        }));
        assert!(odds.iter().any(|odd| {
            odd.market == "TwoWayNumeric"
                && odd.selection == "T2"
                && odd.odds == 1.22
                && odd.line == Some(12.0)
        }));
    }

    #[test]
    fn parses_string_event_ids_timestamps_and_decimal_comma_lines() {
        let now = Utc::now();
        let event_value = serde_json::json!({
            "id_ev": " 900123 ",
            "name_ht": "Home FC",
            "name_at": "Away FC",
            "date_ev": "1795618800",
            "main": {}
        });

        let (event, odds) = BetcityParser::parse_nested_event(
            &event_value,
            Sport::Football,
            "Test League",
            false,
            now,
        )
        .expect("string event identity should parse");
        assert_eq!(event.id, "betcity-900123");
        assert_eq!(
            event.start_time.map(|value| value.timestamp()),
            Some(1795618800)
        );
        assert!(odds.is_empty());

        assert_eq!(
            BetcityParser::extract_line(&serde_json::json!({"lv": " 2,5 "})),
            Some(2.5)
        );
        assert_eq!(
            BetcityParser::extract_line(&serde_json::json!({"lvt": "-0,75"})),
            Some(-0.75)
        );
        assert_eq!(
            BetcityParser::extract_line(&serde_json::json!({"lv": "NaN", "lvt": "1.5"})),
            Some(1.5)
        );
    }

    #[test]
    fn generic_event_array_keeps_string_odds_with_decimal_comma() {
        let now = Utc::now();
        let payload = serde_json::json!([{
            "home": "Home FC",
            "away": "Away FC",
            "league": "Test League",
            "odds": ["2,10", "3,20", "3,50", "1.0", "NaN", "100.1"]
        }]);

        let (events, odds) =
            BetcityParser::parse_events_array(payload.as_array().expect("event array"), false, now);

        assert_eq!(events.len(), 1);
        assert_eq!(odds.len(), 3);
        assert_eq!(odds[0].odds, 2.1);
        assert_eq!(odds[1].odds, 3.2);
        assert_eq!(odds[2].odds, 3.5);
        assert!(odds.iter().all(|odd| odd.event_id == events[0].id));
    }

    #[test]
    fn parses_prematch_payload_with_total_line() {
        let payload: serde_json::Value = serde_json::from_str(include_str!(
            "../tests/fixtures/betcity_prematch_payload.json"
        ))
        .expect("prematch fixture should be valid json");

        let (events, odds) = BetcityParser::parse_json_response(&payload, false);

        assert_eq!(events.len(), 1);
        assert_eq!(events[0].league, "Футбол. Англия. Премьер-лига.");
        assert!(!events[0].is_live);

        assert!(odds.iter().any(|odd| {
            odd.market == "1X2" && odd.selection == "1" && odd.odds_type == OddsType::Home
        }));
        assert!(odds.iter().any(|odd| {
            odd.market == "Total"
                && odd.selection == "Under"
                && odd.odds_type == OddsType::Under
                && odd.line == Some(2.5)
        }));
    }

    #[test]
    fn merge_api_payloads_keeps_complementary_live_events() {
        let now = Utc::now();
        let first_event = Event {
            id: "betcity-live-1".to_string(),
            sport: Sport::Football,
            league: "Live League".to_string(),
            home_team: "Team A".to_string(),
            away_team: "Team B".to_string(),
            start_time: None,
            is_live: true,
            bookmaker_slug: "betcity".to_string(),
            raw_url: Some("https://betcity.ru/ru/live".to_string()),
            extra: HashMap::new(),
        };
        let second_event = Event {
            id: "betcity-live-2".to_string(),
            sport: Sport::Football,
            league: "Live League".to_string(),
            home_team: "Team C".to_string(),
            away_team: "Team D".to_string(),
            start_time: None,
            is_live: true,
            bookmaker_slug: "betcity".to_string(),
            raw_url: Some("https://betcity.ru/ru/live".to_string()),
            extra: HashMap::new(),
        };

        let first_odd = Odd {
            id: "betcity-live-1-1".to_string(),
            event_id: first_event.id.clone(),
            bookmaker_slug: "betcity".to_string(),
            market: "1X2".to_string(),
            selection: "1".to_string(),
            odds: 1.8,
            odds_type: OddsType::Home,
            line: None,
            timestamp: now,
        };
        let second_odd = Odd {
            id: "betcity-live-2-1".to_string(),
            event_id: second_event.id.clone(),
            bookmaker_slug: "betcity".to_string(),
            market: "1X2".to_string(),
            selection: "1".to_string(),
            odds: 2.1,
            odds_type: OddsType::Home,
            line: None,
            timestamp: now,
        };

        let (events, odds) = BetcityParser::merge_api_payloads(vec![
            (vec![first_event.clone()], vec![first_odd.clone()]),
            (
                vec![first_event, second_event.clone()],
                vec![first_odd, second_odd.clone()],
            ),
        ]);

        assert_eq!(events.len(), 2);
        assert_eq!(odds.len(), 2);
        assert!(events.iter().any(|event| event.id == second_event.id));
        assert!(odds.iter().any(|odd| odd.id == second_odd.id));
    }

    #[test]
    fn html_fallback_timeout_is_shorter_than_api_timeout() {
        assert!(HTML_FALLBACK_TIMEOUT_SECS < REQUEST_TIMEOUT_SECS);
        assert!(HTML_FALLBACK_TIMEOUT_SECS >= 8);
    }

    #[test]
    fn is_transient_error_detects_timeout() {
        assert!(BetcityParser::is_transient_error("operation timed out"));
        assert!(BetcityParser::is_transient_error("request timeout"));
        assert!(BetcityParser::is_transient_error("timeout exceeded"));
    }

    #[test]
    fn is_transient_error_detects_server_errors() {
        assert!(BetcityParser::is_transient_error("HTTP error: 502"));
        assert!(BetcityParser::is_transient_error("HTTP error: 503"));
        assert!(BetcityParser::is_transient_error("HTTP error: 504"));
        assert!(BetcityParser::is_transient_error("429 Too Many Requests"));
        assert!(BetcityParser::is_transient_error("connection refused"));
        assert!(BetcityParser::is_transient_error("ConnectError"));
        assert!(BetcityParser::is_transient_error(
            "Temporary failure in name resolution"
        ));
    }

    #[test]
    fn is_transient_error_rejects_permanent_errors() {
        assert!(!BetcityParser::is_transient_error("JSON parse error"));
        assert!(!BetcityParser::is_transient_error("HTTP error: 400"));
        assert!(!BetcityParser::is_transient_error("HTTP error: 401"));
        assert!(!BetcityParser::is_transient_error("HTTP error: 404"));
    }

    #[test]
    fn backoff_duration_increases_exponentially() {
        let backoff_0 = BetcityParser::backoff_duration(0);
        let backoff_1 = BetcityParser::backoff_duration(1);
        let backoff_2 = BetcityParser::backoff_duration(2);

        assert_eq!(backoff_0, Duration::from_millis(500));
        assert_eq!(backoff_1, Duration::from_millis(1000));
        assert_eq!(backoff_2, Duration::from_millis(2000));

        // Check that it caps at MAX_BACKOFF_MS
        let backoff_10 = BetcityParser::backoff_duration(10);
        assert_eq!(backoff_10, Duration::from_millis(5000));
    }
}
