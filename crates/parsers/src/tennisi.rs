use crate::base::{BookmakerParser, ParserResult};
use async_trait::async_trait;
use chrono::{DateTime, Datelike, Duration, FixedOffset, NaiveDate, TimeZone, Utc};
use futures::stream::{self, StreamExt};
use regex::Regex;
use reqwest::Client;
use scraper::{ElementRef, Html, Selector};
use serde_json::Value;
use shared::odds::OddsType;
use shared::{Event, Odd, Sport};
use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use tracing::{debug, info, warn};

const BOOKMAKER_SLUG: &str = "tennisi";
const BASE_URL: &str = "https://tennisi.bet";
const LIVE_CATEGORY_ID: &str = "29010669";
const LIVE_LINES_URL: &str = "https://tennisi.bet/rt/cgi/!book2_free.LiveBetsLines?val=1&gameid=5&categoryid=29010669&lang=rus&tbnohdr=1";
const SPORT_PAGE_URL_TEMPLATE: &str = "https://tennisi.bet/sport/{slug}";
const CATEGORY_INFO_URL_TEMPLATE: &str = "https://tennisi.bet/rt/cgi/!rt_home.CategoryInfo?gameid=5&categoryid={category_id}&more={horizon}&lang=rus";
const CATEGORY_INFO_URL_NO_HORIZON_TEMPLATE: &str =
    "https://tennisi.bet/rt/cgi/!rt_home.CategoryInfo?gameid=5&categoryid={category_id}&lang=rus";
const PREMATCH_FETCH_CONCURRENCY: usize = 4;
const MAX_DISCOVERED_CATEGORY_IDS: usize = 25;
const MAX_CATEGORY_IDS_PER_PROBE: usize = 5;
const PREFLIGHT_CATEGORY_HORIZONS: &[Option<&str>] =
    &[None, Some("today"), Some("tomorrow"), Some("7"), Some("30")];
const CATEGORY_HORIZONS: &[Option<&str>] = &[
    Some("today"),
    Some("tomorrow"),
    Some("2"),
    Some("3"),
    Some("4"),
    Some("5"),
    Some("6"),
    Some("7"),
    Some("8"),
    Some("9"),
    Some("10"),
    Some("11"),
    Some("12"),
    Some("13"),
    Some("14"),
    Some("15"),
    Some("16"),
    Some("17"),
    Some("18"),
    Some("19"),
    Some("20"),
    Some("21"),
    Some("22"),
    Some("23"),
    Some("24"),
    Some("25"),
    Some("26"),
    Some("27"),
    Some("28"),
    Some("29"),
    Some("30"),
    None,
];

fn is_maintenance_page(body: &str) -> bool {
    let normalized = body.to_lowercase();
    normalized.contains("скоро вернёмся")
        || normalized.contains("скоро вернемся")
        || normalized.contains("мы скоро вернёмся")
        || normalized.contains("we will be back soon")
}

#[derive(Clone, Copy, Debug)]
struct PrematchProbe {
    slug: &'static str,
    sport: Sport,
    category_id: Option<&'static str>,
}

const PREMATCH_PROBES: &[PrematchProbe] = &[
    PrematchProbe {
        slug: "football",
        sport: Sport::Football,
        category_id: Some("137"),
    },
    PrematchProbe {
        slug: "hockey",
        sport: Sport::Hockey,
        category_id: Some("138"),
    },
    PrematchProbe {
        slug: "tennis",
        sport: Sport::Tennis,
        category_id: Some("139"),
    },
    PrematchProbe {
        slug: "basketball",
        sport: Sport::Basketball,
        category_id: Some("140"),
    },
    PrematchProbe {
        slug: "volleyball",
        sport: Sport::Volleyball,
        category_id: Some("9027116"),
    },
    PrematchProbe {
        slug: "cybersport",
        sport: Sport::Esports,
        category_id: Some("439908280"),
    },
    PrematchProbe {
        slug: "pingpong",
        sport: Sport::TableTennis,
        category_id: Some("1085860065"),
    },
    PrematchProbe {
        slug: "baseball",
        sport: Sport::Baseball,
        category_id: Some("326835"),
    },
    PrematchProbe {
        slug: "handball",
        sport: Sport::Handball,
        category_id: Some("5662396"),
    },
    PrematchProbe {
        slug: "waterpolo",
        sport: Sport::WaterPolo,
        category_id: Some("8029783"),
    },
    PrematchProbe {
        slug: "futsal",
        sport: Sport::Futsal,
        category_id: Some("23565786"),
    },
    PrematchProbe {
        slug: "rugby",
        sport: Sport::Rugby,
        category_id: Some("466447415"),
    },
    PrematchProbe {
        slug: "box",
        sport: Sport::Boxing,
        category_id: Some("8152637"),
    },
    PrematchProbe {
        slug: "billiard",
        sport: Sport::Snooker,
        category_id: Some("17076577"),
    },
    PrematchProbe {
        slug: "races",
        sport: Sport::Motorsport,
        category_id: Some("17076134"),
    },
    PrematchProbe {
        slug: "amfootball",
        sport: Sport::Other,
        category_id: Some("4076387"),
    },
    PrematchProbe {
        slug: "other",
        sport: Sport::Other,
        category_id: Some("1960530"),
    },
    PrematchProbe {
        slug: "darts",
        sport: Sport::Other,
        category_id: Some("58446467"),
    },
    PrematchProbe {
        slug: "trends",
        sport: Sport::Other,
        category_id: Some("29010668"),
    },
    PrematchProbe {
        slug: "beach_volleyball",
        sport: Sport::BeachVolleyball,
        category_id: None,
    },
    PrematchProbe {
        slug: "aussie_rules",
        sport: Sport::AussieRules,
        category_id: None,
    },
    PrematchProbe {
        slug: "floorball",
        sport: Sport::Floorball,
        category_id: None,
    },
    PrematchProbe {
        slug: "cycling",
        sport: Sport::Cycling,
        category_id: None,
    },
    PrematchProbe {
        slug: "motorsport",
        sport: Sport::Motorsport,
        category_id: None,
    },
    PrematchProbe {
        slug: "golf",
        sport: Sport::Golf,
        category_id: Some("439908283"),
    },
    PrematchProbe {
        slug: "mma",
        sport: Sport::Mma,
        category_id: Some("439908281"),
    },
    PrematchProbe {
        slug: "biathlon",
        sport: Sport::WinterSports,
        category_id: Some("439908284"),
    },
    PrematchProbe {
        slug: "skiing",
        sport: Sport::Other,
        category_id: Some("439908285"),
    },
    PrematchProbe {
        slug: "badminton",
        sport: Sport::Badminton,
        category_id: None,
    },
    PrematchProbe {
        slug: "cricket",
        sport: Sport::Cricket,
        category_id: None,
    },
    PrematchProbe {
        slug: "snooker",
        sport: Sport::Snooker,
        category_id: None,
    },
    PrematchProbe {
        slug: "esoccer",
        sport: Sport::Esports,
        category_id: None,
    },
];

#[derive(Debug)]
pub struct TennisiParser {
    client: Arc<Client>,
}

impl TennisiParser {
    pub fn new(client: Arc<Client>) -> Self {
        Self { client }
    }

    async fn fetch_text(
        &self,
        url: &str,
    ) -> Result<String, Box<dyn std::error::Error + Send + Sync>> {
        let mut last_error: Option<Box<dyn std::error::Error + Send + Sync>> = None;
        for attempt in 0..2 {
            let response = self
                .client
                .get(url)
                .header(
                    "Accept",
                    "text/html,application/xhtml+xml,application/xml;q=0.9,*/*;q=0.8",
                )
                .header("Accept-Language", "ru-RU,ru;q=0.9,en;q=0.8")
                .header("Cache-Control", "no-cache")
                .header("Pragma", "no-cache")
                .header("Referer", BASE_URL)
                .send()
                .await;

            let response = match response {
                Ok(resp) => resp,
                Err(error) => {
                    last_error = Some(Box::new(error));
                    if attempt == 0 {
                        tokio::time::sleep(std::time::Duration::from_millis(350)).await;
                    }
                    continue;
                }
            };

            if !response.status().is_success() {
                last_error =
                    Some(format!("Tennisi returned HTTP {} for {url}", response.status()).into());
                if attempt == 0 {
                    tokio::time::sleep(std::time::Duration::from_millis(350)).await;
                }
                continue;
            }

            // Tennisi's public CGI pages are served in Windows-1251; decoding as UTF-8
            // corrupts Cyrillic team/league labels and causes valid event rows to be discarded.
            let body = response.text_with_charset("windows-1251").await?;
            if body.trim().is_empty() {
                last_error = Some(format!("Tennisi returned empty body for {url}").into());
                if attempt == 0 {
                    tokio::time::sleep(std::time::Duration::from_millis(350)).await;
                }
                continue;
            }
            if is_maintenance_page(&body) {
                return Err(format!(
                    "Tennisi official site is in maintenance mode (soon-back page); feed endpoint {url} currently serves the maintenance page"
                ).into());
            }
            return Ok(body);
        }

        Err(last_error.unwrap_or_else(|| "Tennisi request failed".into()))
    }

    async fn discover_category_ids(
        &self,
        slug: &str,
    ) -> Result<Vec<String>, Box<dyn std::error::Error + Send + Sync>> {
        let legacy_fallback = match slug {
            "badminton" => Some("1000000"),
            "cricket" => Some("2000000"),
            "mma" => Some("3000000"),
            "snooker" => Some("4000000"),
            "esoccer" => Some("5000000"),
            _ => None,
        };
        let sport_page_url = SPORT_PAGE_URL_TEMPLATE.replace("{slug}", slug);
        let html = match self.fetch_text(&sport_page_url).await {
            Ok(html) => html,
            Err(error) => {
                if let Some(fallback) = legacy_fallback {
                    warn!(
                        slug = slug,
                        fallback = fallback,
                        error = %error,
                        "Tennisi: category discovery failed, using legacy fallback id"
                    );
                    return Ok(vec![fallback.to_string()]);
                }
                return Err(error);
            }
        };
        let regex = Regex::new(r#"(?i)(?:categoryid=|categoryId["'=:\s]+)(\d+)"#)?;
        let mut ids = Vec::new();
        let mut seen = HashSet::new();
        for caps in regex.captures_iter(&html) {
            if let Some(value) = caps.get(1).map(|v| v.as_str().to_string()) {
                if seen.insert(value.clone()) {
                    ids.push(value);
                }
            }
        }
        if ids.is_empty() {
            if let Some(fallback) = legacy_fallback {
                warn!(
                    slug = slug,
                    fallback = fallback,
                    "Tennisi: no category ids discovered, using legacy fallback id"
                );
                return Ok(vec![fallback.to_string()]);
            }
            return Err(format!("Tennisi category ids not found for sport {slug}").into());
        }
        if ids.len() > MAX_DISCOVERED_CATEGORY_IDS {
            ids.truncate(MAX_DISCOVERED_CATEGORY_IDS);
        }
        Ok(ids)
    }

    fn merge_category_ids(discovered: Vec<String>, fallback: Option<&str>) -> Vec<String> {
        let mut seen = HashSet::new();
        let mut ids = discovered
            .into_iter()
            .map(|id| id.trim().to_string())
            .filter(|id| !id.is_empty() && seen.insert(id.clone()))
            .collect::<Vec<_>>();
        if let Some(fallback) = fallback {
            let fallback = fallback.trim();
            if !fallback.is_empty() && seen.insert(fallback.to_string()) {
                ids.push(fallback.to_string());
            }
        }
        ids.truncate(MAX_CATEGORY_IDS_PER_PROBE);
        ids
    }

    async fn fetch_prematch_probe(
        &self,
        probe: PrematchProbe,
    ) -> Result<(Vec<Event>, Vec<Odd>), Box<dyn std::error::Error + Send + Sync>> {
        // Category IDs can change when Tennisi rolls out a new platform.
        // Discover the current first-party IDs first, then retain the known ID
        // only as a fallback for older pages or temporary discovery failures.
        let discovered = match self.discover_category_ids(probe.slug).await {
            Ok(ids) => ids,
            Err(error) if probe.category_id.is_some() => {
                warn!(
                    sport = probe.slug,
                    fallback = probe.category_id.unwrap_or_default(),
                    error = %error,
                    "Tennisi category discovery failed; using configured fallback"
                );
                Vec::new()
            }
            Err(error) => return Err(error),
        };
        let category_ids = Self::merge_category_ids(discovered, probe.category_id);
        if category_ids.is_empty() {
            return Err(
                format!("Tennisi category IDs unavailable for sport {}", probe.slug).into(),
            );
        }
        info!(
            sport = probe.slug,
            category_ids = ?category_ids,
            "Tennisi category IDs resolved"
        );
        let mut merged_events = Vec::new();
        let mut merged_odds = Vec::new();
        let mut seen_events = HashSet::new();
        let mut seen_odds = HashSet::new();

        for category_id in category_ids {
            let mut category_has_data = false;
            let remaining_horizons = CATEGORY_HORIZONS
                .iter()
                .copied()
                .filter(|horizon| !PREFLIGHT_CATEGORY_HORIZONS.contains(horizon))
                .collect::<Vec<_>>();

            // Probe the broad and near-term windows first. If a category is
            // empty across these windows, avoid issuing the remaining 27 CGI
            // requests for a category that currently has no events.
            for horizon in PREFLIGHT_CATEGORY_HORIZONS {
                let url = match horizon {
                    Some(horizon) => CATEGORY_INFO_URL_TEMPLATE
                        .replace("{category_id}", &category_id)
                        .replace("{horizon}", horizon),
                    None => {
                        CATEGORY_INFO_URL_NO_HORIZON_TEMPLATE.replace("{category_id}", &category_id)
                    }
                };
                let html = self.fetch_text(&url).await?;
                let (events, odds) =
                    Self::parse_prematch_page(&html, probe.sport, probe.slug, &category_id);
                category_has_data |= !events.is_empty() || !odds.is_empty();

                for event in events {
                    if seen_events.insert(event.id.clone()) {
                        merged_events.push(event);
                    }
                }
                for odd in odds {
                    if seen_odds.insert(odd.id.clone()) {
                        merged_odds.push(odd);
                    }
                }
            }

            if !category_has_data {
                info!(
                    sport = probe.slug,
                    category_id,
                    "Tennisi category empty in preflight windows; skipping remaining horizons"
                );
                continue;
            }

            for horizon in remaining_horizons {
                let url = match horizon {
                    Some(horizon) => CATEGORY_INFO_URL_TEMPLATE
                        .replace("{category_id}", &category_id)
                        .replace("{horizon}", horizon),
                    None => {
                        CATEGORY_INFO_URL_NO_HORIZON_TEMPLATE.replace("{category_id}", &category_id)
                    }
                };
                let html = self.fetch_text(&url).await?;
                let (events, odds) =
                    Self::parse_prematch_page(&html, probe.sport, probe.slug, &category_id);

                for event in events {
                    if seen_events.insert(event.id.clone()) {
                        merged_events.push(event);
                    }
                }
                for odd in odds {
                    if seen_odds.insert(odd.id.clone()) {
                        merged_odds.push(odd);
                    }
                }
            }
        }

        Ok((merged_events, merged_odds))
    }

    async fn fetch_live_runtime_data(
        &self,
    ) -> Result<(Vec<Event>, Vec<Odd>), Box<dyn std::error::Error + Send + Sync>> {
        let html = self.fetch_text(LIVE_LINES_URL).await?;
        Ok(Self::parse_live_page(&html))
    }

    fn parse_prematch_page(
        html: &str,
        fallback_sport: Sport,
        sport_slug: &str,
        category_id: &str,
    ) -> (Vec<Event>, Vec<Odd>) {
        Self::parse_table_page(
            html,
            fallback_sport,
            false,
            Some(sport_slug),
            Some(category_id),
        )
    }

    fn parse_live_page(html: &str) -> (Vec<Event>, Vec<Odd>) {
        Self::parse_table_page(html, Sport::Other, true, None, Some(LIVE_CATEGORY_ID))
    }

    fn parse_table_page(
        html: &str,
        fallback_sport: Sport,
        is_live: bool,
        sport_slug: Option<&str>,
        category_id: Option<&str>,
    ) -> (Vec<Event>, Vec<Odd>) {
        let document = Html::parse_document(html);
        let row_selector = Selector::parse("tr").expect("valid selector");
        let cell_selector = Selector::parse("th, td").expect("valid selector");
        let title_selector = Selector::parse("a[id^='evtl']").expect("valid selector");
        let link_selector = Selector::parse("a[href]").expect("valid selector");

        let mut events = Vec::new();
        let mut odds = Vec::new();
        let mut current_league = String::new();
        let mut current_date = None;
        let mut current_headers: Vec<String> = Vec::new();
        for row in document.select(&row_selector) {
            let row_id = row.value().attr("id").unwrap_or_default();
            let expanded_cells = Self::expand_row_cells(&row, &cell_selector);

            if row_id.starts_with("el") {
                let Some(event_id_suffix) = row_id.strip_prefix("el") else {
                    continue;
                };

                let title = row
                    .select(&title_selector)
                    .next()
                    .map(|node| node.text().collect::<String>())
                    .map(|value| Self::normalize_whitespace(&value))
                    .unwrap_or_default();
                let title = Self::sanitize_event_title(&title);
                let Some((home_team, away_team, is_outright)) =
                    Self::classify_event_title(&title, is_live)
                else {
                    continue;
                };
                if !Self::is_valid_competitor(&home_team) || !Self::is_valid_competitor(&away_team)
                {
                    continue;
                }

                let league = if current_league.is_empty() {
                    "Unknown".to_string()
                } else {
                    current_league.clone()
                };
                let sport = if is_live {
                    Self::detect_live_sport(&league, &title)
                } else {
                    fallback_sport
                };
                let event_id = format!("{BOOKMAKER_SLUG}-{event_id_suffix}");
                let raw_url = row
                    .select(&link_selector)
                    .next()
                    .and_then(|node| node.value().attr("href"))
                    .map(Self::absolute_url)
                    .or_else(|| Some(BASE_URL.to_string()));

                let start_time = if is_live {
                    None
                } else {
                    expanded_cells.get(1).and_then(|value| {
                        Self::parse_prematch_start_time(current_date.as_deref(), value)
                    })
                };

                let mut extra = HashMap::new();
                if is_outright {
                    extra.insert(
                        "tennisi_event_kind".to_string(),
                        Value::String("outright".to_string()),
                    );
                }

                events.push(Event {
                    id: event_id.clone(),
                    sport,
                    league: league.clone(),
                    home_team,
                    away_team,
                    start_time,
                    is_live,
                    bookmaker_slug: BOOKMAKER_SLUG.to_string(),
                    raw_url,
                    extra,
                });

                odds.extend(Self::extract_primary_odds(
                    &event_id,
                    &current_headers,
                    &expanded_cells,
                    sport,
                ));
                continue;
            }

            let non_empty_cells = expanded_cells
                .iter()
                .filter(|value| !value.is_empty())
                .count();

            if non_empty_cells == 1 {
                let text = expanded_cells
                    .iter()
                    .find(|value| !value.is_empty())
                    .cloned()
                    .unwrap_or_default();
                if is_live {
                    if !Self::is_generic_live_filter_row(&text) {
                        current_league = text;
                    }
                } else if Self::is_date_marker(&text) {
                    current_date = Some(text);
                } else if !text.is_empty() {
                    current_league = text;
                }
                continue;
            }

            let has_headers = row
                .select(&Selector::parse("th").expect("valid selector"))
                .next()
                .is_some();
            if has_headers || non_empty_cells >= 8 {
                current_headers.clear();
                for (index, (text, span)) in Self::row_cells_with_colspan(&row, &cell_selector)
                    .into_iter()
                    .enumerate()
                {
                    if is_live
                        && index == 0
                        && span >= 2
                        && !text.is_empty()
                        && !Self::looks_like_market_label(&text)
                    {
                        current_league = text.clone();
                        for _ in 0..span {
                            current_headers.push(String::new());
                        }
                    } else {
                        for _ in 0..span {
                            current_headers.push(text.clone());
                        }
                    }
                }
            }
        }

        debug!(
            sport = sport_slug.unwrap_or("live"),
            category_id = category_id.unwrap_or_default(),
            events = events.len(),
            odds = odds.len(),
            is_live,
            "Tennisi page parsed"
        );

        (events, odds)
    }

    fn expand_row_cells(row: &ElementRef<'_>, cell_selector: &Selector) -> Vec<String> {
        let mut values = Vec::new();
        for (text, span) in Self::row_cells_with_colspan(row, cell_selector) {
            for _ in 0..span {
                values.push(text.clone());
            }
        }
        values
    }

    fn row_cells_with_colspan(
        row: &ElementRef<'_>,
        cell_selector: &Selector,
    ) -> Vec<(String, usize)> {
        row.select(cell_selector)
            .map(|cell| {
                let text = Self::normalize_whitespace(&cell.text().collect::<Vec<_>>().join(" "));
                let span = cell
                    .value()
                    .attr("colspan")
                    .and_then(|value| value.parse::<usize>().ok())
                    .unwrap_or(1);
                (text, span)
            })
            .collect()
    }

    fn extract_primary_odds(
        event_id: &str,
        headers: &[String],
        cells: &[String],
        sport: Sport,
    ) -> Vec<Odd> {
        let header_map: HashMap<String, usize> = headers
            .iter()
            .enumerate()
            .filter_map(|(index, header)| {
                let canonical = Self::canonical_header(header);
                (!canonical.is_empty()).then_some((canonical, index))
            })
            .collect();

        let now = Utc::now();
        let mut odds = Vec::new();

        let home =
            Self::header_value(cells, &header_map, &["П1", "1"]).and_then(Self::parse_odds_value);
        let draw =
            Self::header_value(cells, &header_map, &["X", "Х"]).and_then(Self::parse_odds_value);
        let away =
            Self::header_value(cells, &header_map, &["П2", "2"]).and_then(Self::parse_odds_value);

        if let (Some(home), Some(away)) = (home, away) {
            let three_way = draw.is_some()
                || matches!(
                    sport,
                    Sport::Football
                        | Sport::Hockey
                        | Sport::WaterPolo
                        | Sport::Handball
                        | Sport::Futsal
                );
            if three_way && draw.is_some() {
                odds.push(Self::make_odd(
                    event_id,
                    "1",
                    "1X2",
                    "1",
                    OddsType::Home,
                    home,
                    None,
                    now,
                ));
                odds.push(Self::make_odd(
                    event_id,
                    "X",
                    "1X2",
                    "X",
                    OddsType::Draw,
                    draw.unwrap_or_default(),
                    None,
                    now,
                ));
                odds.push(Self::make_odd(
                    event_id,
                    "2",
                    "1X2",
                    "2",
                    OddsType::Away,
                    away,
                    None,
                    now,
                ));
            } else {
                odds.push(Self::make_odd(
                    event_id,
                    "1",
                    "Moneyline",
                    "1",
                    OddsType::Home,
                    home,
                    None,
                    now,
                ));
                odds.push(Self::make_odd(
                    event_id,
                    "2",
                    "Moneyline",
                    "2",
                    OddsType::Away,
                    away,
                    None,
                    now,
                ));
            }
        }

        let handicap_home_line =
            Self::header_value(cells, &header_map, &["Ф1"]).and_then(Self::parse_line_value);
        let handicap_home_odds =
            Self::header_value(cells, &header_map, &["К1"]).and_then(Self::parse_odds_value);
        if let (Some(line), Some(value)) = (handicap_home_line, handicap_home_odds) {
            odds.push(Self::make_odd(
                event_id,
                "hc1",
                "Handicap",
                "1",
                OddsType::Handicap,
                value,
                Some(line),
                now,
            ));
        }

        let handicap_away_line =
            Self::header_value(cells, &header_map, &["Ф2"]).and_then(Self::parse_line_value);
        let handicap_away_odds =
            Self::header_value(cells, &header_map, &["К2"]).and_then(Self::parse_odds_value);
        if let (Some(line), Some(value)) = (handicap_away_line, handicap_away_odds) {
            odds.push(Self::make_odd(
                event_id,
                "hc2",
                "Handicap",
                "2",
                OddsType::Handicap,
                value,
                Some(line),
                now,
            ));
        }

        let total_line = Self::header_value(cells, &header_map, &["TM", "ТМ", "TOTAL"])
            .and_then(Self::parse_line_value);
        let under_odds = Self::header_value(cells, &header_map, &["<", "М", "U", "UNDER"])
            .and_then(Self::parse_odds_value);
        if let (Some(line), Some(value)) = (total_line, under_odds) {
            odds.push(Self::make_odd(
                event_id,
                "under",
                "Total",
                "Under",
                OddsType::Under,
                value,
                Some(line),
                now,
            ));
        }

        let over_odds = Self::header_value(cells, &header_map, &[">", "Б", "O", "OVER"])
            .and_then(Self::parse_odds_value);
        if let (Some(line), Some(value)) = (total_line, over_odds) {
            odds.push(Self::make_odd(
                event_id,
                "over",
                "Total",
                "Over",
                OddsType::Over,
                value,
                Some(line),
                now,
            ));
        }

        odds
    }

    fn header_value<'a>(
        cells: &'a [String],
        header_map: &HashMap<String, usize>,
        keys: &[&str],
    ) -> Option<&'a str> {
        keys.iter().find_map(|key| {
            header_map
                .get(&Self::canonical_header(key))
                .and_then(|index| cells.get(*index))
                .map(String::as_str)
        })
    }

    fn make_odd(
        event_id: &str,
        suffix: &str,
        market: &str,
        selection: &str,
        odds_type: OddsType,
        value: f64,
        line: Option<f64>,
        timestamp: DateTime<Utc>,
    ) -> Odd {
        Odd {
            id: format!("{event_id}-{suffix}"),
            event_id: event_id.to_string(),
            bookmaker_slug: BOOKMAKER_SLUG.to_string(),
            market: market.to_string(),
            selection: selection.to_string(),
            odds: value,
            odds_type,
            line,
            timestamp,
        }
    }

    fn canonical_header(value: &str) -> String {
        value
            .chars()
            .filter(|ch| !ch.is_whitespace() && *ch != '\u{a0}')
            .collect::<String>()
            .to_uppercase()
    }

    fn parse_odds_value(value: &str) -> Option<f64> {
        let parsed = value.trim().replace(',', ".").parse::<f64>().ok()?;
        (1.01..=100.0).contains(&parsed).then_some(parsed)
    }

    fn parse_line_value(value: &str) -> Option<f64> {
        let normalized = value.trim().replace(',', ".");
        let parsed = normalized.parse::<f64>().ok()?;
        (parsed.abs() <= 1000.0).then_some(parsed)
    }

    fn normalize_whitespace(value: &str) -> String {
        value
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
            .trim()
            .to_string()
    }

    fn sanitize_event_title(value: &str) -> String {
        let mut cleaned = value.to_string();
        for suffix in [
            ". Специальные ставки",
            " Специальные ставки",
            ". Спец. ставки",
            " Спец. ставки",
        ] {
            if cleaned.ends_with(suffix) {
                cleaned.truncate(cleaned.len().saturating_sub(suffix.len()));
            }
        }
        Self::normalize_whitespace(&cleaned)
    }

    fn split_match_title(title: &str) -> Option<(String, String)> {
        for separator in [" - ", " – ", " — ", " vs ", " VS ", " v "] {
            let parts: Vec<&str> = title.splitn(2, separator).collect();
            if parts.len() == 2 {
                let home = Self::normalize_whitespace(parts[0]);
                let away = Self::normalize_whitespace(parts[1]);
                if !home.is_empty() && !away.is_empty() && home != away {
                    return Some((home, away));
                }
            }
        }

        for separator in ['-', '–', '—'] {
            let Some(index) = title
                .char_indices()
                .find_map(|(index, ch)| (ch == separator).then_some(index))
            else {
                continue;
            };

            let before = title[..index].chars().last();
            let after = title[index + separator.len_utf8()..].chars().next();
            let has_whitespace_boundary =
                before.is_some_and(char::is_whitespace) || after.is_some_and(char::is_whitespace);
            if !has_whitespace_boundary {
                continue;
            }

            let home = Self::normalize_whitespace(&title[..index]);
            let away = Self::normalize_whitespace(&title[index + separator.len_utf8()..]);
            if !home.is_empty() && !away.is_empty() && home != away {
                return Some((home, away));
            }
        }

        None
    }

    fn classify_event_title(title: &str, is_live: bool) -> Option<(String, String, bool)> {
        if let Some((home_team, away_team)) = Self::split_match_title(title) {
            return Some((home_team, away_team, false));
        }

        if !is_live && Self::is_valid_outright_title(title) {
            return Some((title.to_string(), "Field".to_string(), true));
        }

        None
    }

    fn is_valid_outright_title(title: &str) -> bool {
        let normalized = Self::normalize_whitespace(title);
        if !Self::is_valid_competitor(&normalized) {
            return false;
        }

        let lower = normalized.to_lowercase();
        ![
            "лучший",
            "количество",
            "тотал",
            "гандикап",
            "фора",
            "точный счет",
            "специальные ставки",
            "спец. ставки",
        ]
        .iter()
        .any(|needle| lower.contains(needle))
    }

    fn is_valid_competitor(name: &str) -> bool {
        let trimmed = name.trim();
        if trimmed.len() < 2 || trimmed.len() > 120 {
            return false;
        }

        let lower = trimmed.to_lowercase();
        let invalid_exact = [
            "live",
            "матч",
            "событие",
            "ставки",
            "specials",
            "специальные ставки",
            "unknown",
            "tbd",
            "n/a",
        ];
        if invalid_exact.iter().any(|item| lower == *item) {
            return false;
        }

        !trimmed
            .chars()
            .all(|ch| ch.is_ascii_digit() || ch == '.' || ch == '-' || ch.is_whitespace())
    }

    fn absolute_url(path: &str) -> String {
        if path.starts_with("http") {
            path.to_string()
        } else if path.starts_with('/') {
            format!("{BASE_URL}{path}")
        } else {
            format!("{BASE_URL}/rt/cgi/{path}")
        }
    }

    fn is_date_marker(text: &str) -> bool {
        let lower = text.to_lowercase();
        lower.contains("сегодня")
            || lower.contains("завтра")
            || Regex::new(r"\b\d{1,2}[./]\d{1,2}(?:[./]\d{2,4})?\b")
                .expect("valid regex")
                .is_match(text)
    }

    fn parse_prematch_start_time(
        date_marker: Option<&str>,
        time_text: &str,
    ) -> Option<DateTime<Utc>> {
        let time = time_text.trim();
        let time_parts: Vec<&str> = time.split(':').collect();
        if time_parts.len() != 2 {
            return None;
        }
        let hour = time_parts[0].parse::<u32>().ok()?;
        let minute = time_parts[1].parse::<u32>().ok()?;
        let moscow = FixedOffset::east_opt(3 * 3600)?;
        let now = Utc::now().with_timezone(&moscow);

        let base_date = match date_marker.map(|value| value.to_lowercase()) {
            Some(marker) if marker.contains("сегодня") => now.date_naive(),
            Some(marker) if marker.contains("завтра") => now.date_naive() + Duration::days(1),
            Some(marker) => Self::parse_explicit_date(&marker, now.year())?,
            None => now.date_naive(),
        };

        let naive = base_date.and_hms_opt(hour, minute, 0)?;
        moscow
            .from_local_datetime(&naive)
            .single()
            .map(|dt| dt.with_timezone(&Utc))
    }

    fn parse_explicit_date(marker: &str, default_year: i32) -> Option<NaiveDate> {
        let regex = Regex::new(r"(\d{1,2})[./](\d{1,2})(?:[./](\d{2,4}))?").expect("valid regex");
        let captures = regex.captures(marker)?;
        let day = captures.get(1)?.as_str().parse::<u32>().ok()?;
        let month = captures.get(2)?.as_str().parse::<u32>().ok()?;
        let year = captures
            .get(3)
            .and_then(|value| value.as_str().parse::<i32>().ok())
            .map(|value| if value < 100 { 2000 + value } else { value })
            .unwrap_or(default_year);
        NaiveDate::from_ymd_opt(year, month, day)
    }

    fn is_generic_live_filter_row(text: &str) -> bool {
        let lower = text.to_lowercase();
        lower.contains("выключить") || lower.contains("включить") || lower == "- все + все"
    }

    fn looks_like_market_label(text: &str) -> bool {
        matches!(
            Self::canonical_header(text).as_str(),
            "№" | "ДАТА"
                | "СОБЫТИЕ"
                | "П1"
                | "П2"
                | "X"
                | "Х"
                | "1X"
                | "12"
                | "2X"
                | "Ф1"
                | "Ф2"
                | "К1"
                | "К2"
                | "TM"
                | "ТМ"
                | "<"
                | ">"
                | "ДОП"
        )
    }

    fn detect_live_sport(league: &str, title: &str) -> Sport {
        let probe = format!("{} {}", league, title).to_lowercase();
        if probe.contains("настоль")
            || probe.contains("table tennis")
            || probe.contains("ping pong")
        {
            Sport::TableTennis
        } else if probe.contains("теннис") || probe.contains("tennis") {
            Sport::Tennis
        } else if probe.contains("кибер")
            || probe.contains("fifa")
            || probe.contains("esports")
            || probe.contains("cyber")
        {
            Sport::Esports
        } else if probe.contains("баскет") || probe.contains("basket") {
            Sport::Basketball
        } else if probe.contains("хоккей") || probe.contains("hockey") {
            Sport::Hockey
        } else if probe.contains("волей") || probe.contains("volley") {
            Sport::Volleyball
        } else if probe.contains("водное поло") || probe.contains("water polo") {
            Sport::WaterPolo
        } else if probe.contains("гандбол") || probe.contains("handball") {
            Sport::Handball
        } else if probe.contains("бейсбол") || probe.contains("baseball") {
            Sport::Baseball
        } else if probe.contains("футзал") || probe.contains("futsal") {
            Sport::Futsal
        } else if probe.contains("регби") || probe.contains("rugby") {
            Sport::Rugby
        } else if probe.contains("бокс") || probe.contains("boxing") {
            Sport::Boxing
        } else if probe.contains("футбол") || probe.contains("soccer") || probe.contains("football")
        {
            Sport::Football
        } else {
            Sport::Other
        }
    }

    pub(crate) async fn fetch_runtime_data(
        &self,
    ) -> Result<(Vec<Event>, Vec<Odd>), Box<dyn std::error::Error + Send + Sync>> {
        let result = self.fetch_all().await?;
        Ok((result.events, result.odds))
    }
}

#[async_trait]
impl BookmakerParser for TennisiParser {
    fn name(&self) -> &str {
        "Tennisi"
    }

    fn slug(&self) -> &str {
        BOOKMAKER_SLUG
    }

    fn is_enabled(&self) -> bool {
        false
    }

    async fn fetch_events(&self) -> Result<Vec<Event>, Box<dyn std::error::Error + Send + Sync>> {
        let (events, _) = self.fetch_runtime_data().await?;
        Ok(events)
    }

    async fn fetch_odds(
        &self,
        _event_id: &str,
    ) -> Result<Vec<Odd>, Box<dyn std::error::Error + Send + Sync>> {
        let (_, odds) = self.fetch_runtime_data().await?;
        Ok(odds)
    }

    async fn fetch_all(&self) -> Result<ParserResult, Box<dyn std::error::Error + Send + Sync>> {
        let started = std::time::Instant::now();
        let mut all_events = Vec::new();
        let mut all_odds = Vec::new();
        let mut seen_events = HashSet::new();
        let mut seen_odds = HashSet::new();
        let mut failed_sources = Vec::new();

        match self.fetch_live_runtime_data().await {
            Ok((events, odds)) => {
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
            }
            Err(error) => {
                warn!(error = %error, "Tennisi live fetch failed");
                failed_sources.push(format!("live: {error}"));
            }
        }

        let prematch_results = stream::iter(PREMATCH_PROBES.iter().copied())
            .map(|probe| async move { (probe, self.fetch_prematch_probe(probe).await) })
            .buffer_unordered(PREMATCH_FETCH_CONCURRENCY)
            .collect::<Vec<_>>()
            .await;

        for (probe, result) in prematch_results {
            match result {
                Ok((events, odds)) => {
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
                }
                Err(error) => {
                    warn!(error = %error, sport = probe.slug, "Tennisi prematch fetch failed");
                    failed_sources.push(format!("{}: {error}", probe.slug));
                }
            }
        }

        if all_events.is_empty() || all_odds.is_empty() {
            let failure_summary = if failed_sources.is_empty() {
                "all official live and prematch probes completed, but no actionable events with priced markets were returned".to_string()
            } else {
                format!(
                    "no actionable events with priced markets; feed errors: {}",
                    failed_sources.join("; ")
                )
            };
            return Err(std::io::Error::other(format!(
                "Tennisi direct feed is not runtime-ready: {failure_summary}"
            ))
            .into());
        }

        let elapsed = started.elapsed().as_millis() as u64;
        let live_count = all_events.iter().filter(|event| event.is_live).count();
        let prematch_count = all_events.len().saturating_sub(live_count);
        info!(
            events = all_events.len(),
            live = live_count,
            prematch = prematch_count,
            odds = all_odds.len(),
            time_ms = elapsed,
            "Tennisi fetch complete"
        );

        Ok(ParserResult::new(
            BOOKMAKER_SLUG,
            all_events,
            all_odds,
            elapsed,
        ))
    }

    fn base_url(&self) -> &str {
        BASE_URL
    }

    fn user_agent(&self) -> &str {
        "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36"
    }
}

#[cfg(test)]
mod tests {
    use super::{is_maintenance_page, TennisiParser, PREMATCH_PROBES};
    use serde_json::Value;
    use shared::OddsType;
    use shared::Sport;

    #[test]
    fn detects_current_tennisi_maintenance_page() {
        assert!(is_maintenance_page(
            "<title>Tennisi bet — скоро вернёмся</title>"
        ));
        assert!(is_maintenance_page(
            "<title>Tennisi bet — скоро вернемся</title>"
        ));
        assert!(!is_maintenance_page(
            "<title>Tennisi — спортивная линия</title>"
        ));
    }

    #[test]
    fn parses_prematch_fixture_with_primary_markets() {
        let html = include_str!("../tests/fixtures/tennisi_prematch_fixture.html");

        let (events, odds) =
            TennisiParser::parse_prematch_page(html, Sport::Football, "football", "137");

        assert_eq!(events.len(), 1);
        assert_eq!(events[0].id, "tennisi-2306692312");
        assert_eq!(events[0].league, "Футбол :: Синтетические матчи");
        assert_eq!(events[0].home_team, "Лацио");
        assert_eq!(events[0].away_team, "Лидс");
        assert!(!events[0].is_live);
        assert!(events[0].start_time.is_some());

        assert!(odds.iter().any(|odd| {
            odd.market == "1X2"
                && odd.selection == "1"
                && odd.odds_type == OddsType::Home
                && (odd.odds - 2.54).abs() < f64::EPSILON
        }));
        assert!(odds.iter().any(|odd| {
            odd.market == "Handicap"
                && odd.selection == "2"
                && odd.line == Some(0.0)
                && (odd.odds - 2.01).abs() < f64::EPSILON
        }));
        assert!(odds.iter().any(|odd| {
            odd.market == "Total"
                && odd.selection == "Under"
                && odd.line == Some(2.0)
                && (odd.odds - 1.76).abs() < f64::EPSILON
        }));
    }

    #[test]
    fn keeps_distinct_events_for_same_matchup_in_same_league() {
        let html = r##"
<html>
<body>
<table>
<tr><td>Футбол :: Синтетические матчи</td></tr>
<tr bgcolor="#FF8A4C">
<td>№</td><td>Дата</td><td>Событие</td><td>П 1</td><td>X</td><td>П 2</td><td></td><td>1X</td><td>12</td><td>2X</td><td></td><td>Ф 1</td><td>К 1</td><td>Ф 2</td><td>К 2</td><td></td><td>&lt;</td><td>TM</td><td>&gt;</td><td>Доп</td>
</tr>
<tr><td>Сегодня</td></tr>
<tr id="el2306692312" bgcolor="#FFF2C5">
<td>2155</td>
<td><a href="!rt_home.EventInfo?gameid=5&amp;eventid=2306692312&amp;more=allbets&amp;lang=rus">21:45</a></td>
<td><a id="evtl2306692312" href="!rt_home.EventInfo?gameid=5&amp;eventid=2306692312&amp;more=allbets&amp;lang=rus">Лацио - Лидс</a></td>
<td><a href="#">2.54</a></td>
<td><a href="#">2.74</a></td>
<td><a href="#">3.00</a></td>
<td></td>
<td><a href="#">1.34</a></td>
<td><a href="#">1.40</a></td>
<td><a href="#">1.46</a></td>
<td></td>
<td><b><a href="#">0</a></b></td>
<td><a href="#">1.71</a></td>
<td><b><a href="#">0</a></b></td>
<td><a href="#">2.01</a></td>
<td></td>
<td><a href="#">1.76</a></td>
<td><b>2</b></td>
<td><a href="#">1.95</a></td>
<td>+7</td>
</tr>
<tr id="el2306692313" bgcolor="#FFF2C5">
<td>2156</td>
<td><a href="!rt_home.EventInfo?gameid=5&amp;eventid=2306692313&amp;more=allbets&amp;lang=rus">22:15</a></td>
<td><a id="evtl2306692313" href="!rt_home.EventInfo?gameid=5&amp;eventid=2306692313&amp;more=allbets&amp;lang=rus">Лацио - Лидс</a></td>
<td><a href="#">2.40</a></td>
<td><a href="#">2.90</a></td>
<td><a href="#">3.15</a></td>
<td></td>
<td><a href="#">1.30</a></td>
<td><a href="#">1.38</a></td>
<td><a href="#">1.50</a></td>
<td></td>
<td><b><a href="#">0</a></b></td>
<td><a href="#">1.68</a></td>
<td><b><a href="#">0</a></b></td>
<td><a href="#">2.05</a></td>
<td></td>
<td><a href="#">1.80</a></td>
<td><b>2</b></td>
<td><a href="#">1.90</a></td>
<td>+7</td>
</tr>
</table>
</body>
</html>
"##;

        let (events, odds) =
            TennisiParser::parse_prematch_page(html, Sport::Football, "football", "137");

        assert_eq!(events.len(), 2);
        assert_eq!(events[0].id, "tennisi-2306692312");
        assert_eq!(events[1].id, "tennisi-2306692313");
        assert_eq!(
            events
                .iter()
                .filter(|event| event.home_team == "Лацио")
                .count(),
            2
        );
        assert_eq!(
            odds.iter()
                .filter(|odd| odd.event_id == "tennisi-2306692312")
                .count(),
            7
        );
        assert_eq!(
            odds.iter()
                .filter(|odd| odd.event_id == "tennisi-2306692313")
                .count(),
            7
        );
    }

    #[test]
    fn splits_titles_with_relaxed_dash_spacing() {
        assert_eq!(
            TennisiParser::split_match_title("Рома- Интер"),
            Some(("Рома".to_string(), "Интер".to_string()))
        );
        assert_eq!(
            TennisiParser::split_match_title("Рома -Интер"),
            Some(("Рома".to_string(), "Интер".to_string()))
        );
        assert_eq!(TennisiParser::split_match_title("Тампа-Бэй"), None);
    }

    #[test]
    fn falls_back_to_outright_event_for_two_way_rows_without_matchup_separator() {
        let html = r##"
<html>
<body>
<table>
<tr><td>Бейсбол :: Итоги</td></tr>
<tr bgcolor="#FF8A4C">
<td>№</td><td>Дата</td><td>Событие</td><td>П 1</td><td>П 2</td><td></td><td>Ф 1</td><td>К 1</td><td>Ф 2</td><td>К 2</td><td></td><td>&lt;</td><td>TM</td><td>&gt;</td>
</tr>
<tr><td>Сегодня</td></tr>
<tr id="el2319990001" bgcolor="#FFF2C5">
<td>101</td>
<td><a href="!rt_home.EventInfo?gameid=5&amp;eventid=2319990001&amp;more=allbets&amp;lang=rus">21:45</a></td>
<td><a id="evtl2319990001" href="!rt_home.EventInfo?gameid=5&amp;eventid=2319990001&amp;more=allbets&amp;lang=rus">Нью-Йорк Янкиз</a></td>
<td><a href="#">1.87</a></td>
<td><a href="#">1.93</a></td>
<td></td>
<td><b><a href="#">-1.5</a></b></td>
<td><a href="#">2.10</a></td>
<td><b><a href="#">1.5</a></b></td>
<td><a href="#">1.70</a></td>
<td></td>
<td><a href="#">1.95</a></td>
<td><b>8.5</b></td>
<td><a href="#">1.85</a></td>
</tr>
</table>
</body>
</html>
"##;

        let (events, odds) =
            TennisiParser::parse_prematch_page(html, Sport::Baseball, "baseball", "326835");

        assert_eq!(events.len(), 1);
        assert_eq!(events[0].home_team, "Нью-Йорк Янкиз");
        assert_eq!(events[0].away_team, "Field");
        assert_eq!(
            events[0]
                .extra
                .get("tennisi_event_kind")
                .and_then(Value::as_str),
            Some("outright")
        );
        assert!(odds.iter().any(|odd| {
            odd.market == "Moneyline"
                && odd.selection == "1"
                && odd.odds_type == OddsType::Home
                && (odd.odds - 1.87).abs() < f64::EPSILON
        }));
    }

    #[test]
    fn parses_live_fixture_and_detects_sport() {
        let html = include_str!("../tests/fixtures/tennisi_live_fixture.html");

        let (events, odds) = TennisiParser::parse_live_page(html);

        assert_eq!(events.len(), 1);
        assert_eq!(events[0].id, "tennisi-2308764195");
        assert_eq!(events[0].sport, Sport::Esports);
        assert_eq!(
            events[0].league,
            "11. Киберфутбол. FIFA 25. TCSL (2 по 6 минут)"
        );
        assert!(events[0].is_live);

        assert!(odds.iter().any(|odd| {
            odd.market == "1X2"
                && odd.selection == "X"
                && odd.odds_type == OddsType::Draw
                && (odd.odds - 5.85).abs() < f64::EPSILON
        }));
        assert!(odds.iter().any(|odd| {
            odd.market == "Handicap"
                && odd.selection == "1"
                && odd.line == Some(-1.5)
                && (odd.odds - 1.83).abs() < f64::EPSILON
        }));
        assert!(odds.iter().any(|odd| {
            odd.market == "Total"
                && odd.selection == "Over"
                && odd.line == Some(3.5)
                && (odd.odds - 1.70).abs() < f64::EPSILON
        }));
    }

    #[test]
    fn discovered_category_ids_take_priority_and_keep_legacy_fallback() {
        let ids = TennisiParser::merge_category_ids(
            vec![
                " 29010001 ".to_string(),
                "29010002".to_string(),
                "29010001".to_string(),
            ],
            Some("137"),
        );
        assert_eq!(ids, vec!["29010001", "29010002", "137"]);
    }

    #[test]
    fn legacy_category_id_is_used_when_discovery_is_empty() {
        let ids = TennisiParser::merge_category_ids(Vec::new(), Some("137"));
        assert_eq!(ids, vec!["137"]);
    }

    #[test]
    fn category_id_discovery_is_bounded_per_sport() {
        let discovered = (0..10).map(|id| id.to_string()).collect::<Vec<_>>();
        let ids = TennisiParser::merge_category_ids(discovered, Some("fallback"));
        assert_eq!(ids.len(), super::MAX_CATEGORY_IDS_PER_PROBE);
        assert_eq!(ids[0], "0");
    }

    #[test]
    fn preflight_horizons_cover_near_and_broad_windows() {
        for horizon in [None, Some("today"), Some("tomorrow"), Some("7"), Some("30")] {
            assert!(super::PREFLIGHT_CATEGORY_HORIZONS.contains(&horizon));
            assert!(super::CATEGORY_HORIZONS.contains(&horizon));
        }
    }

    #[test]
    fn remaining_horizons_exclude_preflight_windows() {
        let remaining = super::CATEGORY_HORIZONS
            .iter()
            .copied()
            .filter(|horizon| !super::PREFLIGHT_CATEGORY_HORIZONS.contains(horizon))
            .collect::<Vec<_>>();
        assert!(!remaining.contains(&None));
        assert!(!remaining.contains(&Some("today")));
        assert!(!remaining.contains(&Some("tomorrow")));
        assert!(!remaining.contains(&Some("7")));
        assert!(!remaining.contains(&Some("30")));
        assert!(!remaining.is_empty());
    }

    #[test]
    fn prematch_probe_slugs_are_unique() {
        let mut seen = std::collections::HashSet::new();
        for probe in PREMATCH_PROBES {
            assert!(
                seen.insert(probe.slug),
                "duplicate Tennisi prematch probe: {}",
                probe.slug
            );
        }
    }

    #[test]
    fn prematch_probes_pin_known_category_ids_for_core_sports() {
        let football = PREMATCH_PROBES
            .iter()
            .find(|probe| probe.slug == "football")
            .expect("football probe should exist");
        let basketball = PREMATCH_PROBES
            .iter()
            .find(|probe| probe.slug == "basketball")
            .expect("basketball probe should exist");
        let darts = PREMATCH_PROBES
            .iter()
            .find(|probe| probe.slug == "darts")
            .expect("darts probe should exist");
        let trends = PREMATCH_PROBES
            .iter()
            .find(|probe| probe.slug == "trends")
            .expect("trends probe should exist");

        assert_eq!(football.category_id, Some("137"));
        assert_eq!(basketball.category_id, Some("140"));
        assert_eq!(darts.category_id, Some("58446467"));
        assert_eq!(trends.category_id, Some("29010668"));
    }
}
