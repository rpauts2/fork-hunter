use shared::{Event, Odd, OddsType};
use std::collections::HashMap;

/// A middle is a pair of opposing total bets whose lines leave an interval
/// where both bets win. Probability-based EV is intentionally not fabricated:
/// expected_value and confidence_score stay zero until a calibrated model exists.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct MiddleOpportunity {
    pub event_id: String,
    pub sport: shared::Sport,
    pub bookmaker_a: String,
    pub bookmaker_b: String,
    pub market_a: String,
    pub market_b: String,
    pub odds_a: f64,
    pub odds_b: f64,
    pub win_win_scenario: Option<String>,
    pub loss_win_scenario: Option<String>,
    /// Net profit in the both-win interval, using a 1,000-unit combined stake.
    pub max_profit: f64,
    /// Worst net result outside the both-win interval, using the same stakes.
    pub max_loss: f64,
    /// Not estimated without a calibrated outcome-probability model.
    pub expected_value: f64,
    /// Not estimated without a calibrated outcome-probability model.
    pub confidence_score: f64,
}

#[derive(Debug, Clone)]
pub struct MiddleSearchResult {
    pub opportunities: Vec<MiddleOpportunity>,
    pub searched_events: usize,
    pub found_middles: usize,
    pub search_time_ms: u64,
}

pub struct MiddleDetector {
    min_profit_threshold: f64,
    max_loss_threshold: f64,
}

impl Default for MiddleDetector {
    fn default() -> Self {
        Self {
            min_profit_threshold: 0.02,
            max_loss_threshold: 0.5,
        }
    }
}

impl MiddleDetector {
    pub fn new(min_profit_threshold: f64, max_loss_threshold: f64) -> Self {
        Self {
            min_profit_threshold: min_profit_threshold.max(0.0),
            max_loss_threshold: max_loss_threshold.max(0.0),
        }
    }

    /// Finds conservative total middles across bookmaker-specific IDs for the same fixture.
    /// Handicap middles are withheld because the shared model does not yet encode
    /// canonical team-side orientation and settlement/push rules.
    pub fn find_middles(&self, events: &[Event], odds: &[Odd]) -> MiddleSearchResult {
        let start_time = std::time::Instant::now();
        let mut odds_by_event: HashMap<&str, Vec<&Odd>> = HashMap::new();
        for odd in odds {
            odds_by_event.entry(odd.event_id.as_str()).or_default().push(odd);
        }

        // A bookmaker-specific event ID is not a match identity. Build strict
        // cross-book groups from normalized fixture attributes, then require
        // kickoff timestamps to be present and within three hours.
        let mut events_by_match: HashMap<String, Vec<&Event>> = HashMap::new();
        for event in events {
            if event.start_time.is_some() && !event.league.trim().is_empty() {
                events_by_match
                    .entry(event_match_key(event))
                    .or_default()
                    .push(event);
            }
        }

        let mut opportunities = Vec::new();
        let mut seen = std::collections::HashSet::new();
        for event in events {
            let Some(kickoff) = event.start_time else {
                continue;
            };
            let Some(match_events) = events_by_match.get(&event_match_key(event)) else {
                continue;
            };

            let mut match_odds = Vec::new();
            for candidate in match_events {
                let Some(candidate_kickoff) = candidate.start_time else {
                    continue;
                };
                if (candidate_kickoff - kickoff).num_seconds().abs() > 3 * 60 * 60 {
                    continue;
                }
                if let Some(candidate_odds) = odds_by_event.get(candidate.id.as_str()) {
                    match_odds.extend(candidate_odds.iter().copied());
                }
            }

            for middle in self.find_event_total_middles(event, &match_odds) {
                let key = format!(
                    "{}|{}|{}|{}|{}|{:016x}|{:016x}",
                    middle.bookmaker_a,
                    middle.bookmaker_b,
                    middle.market_a,
                    middle.market_b,
                    middle.win_win_scenario.as_deref().unwrap_or_default(),
                    middle.odds_a.to_bits(),
                    middle.odds_b.to_bits()
                );
                if seen.insert(key) {
                    opportunities.push(middle);
                }
            }
        }

        MiddleSearchResult {
            found_middles: opportunities.len(),
            opportunities,
            searched_events: events.len(),
            search_time_ms: start_time.elapsed().as_millis() as u64,
        }
    }

    fn find_event_total_middles(&self, event: &Event, odds: &[&Odd]) -> Vec<MiddleOpportunity> {
        let mut opportunities = Vec::new();
        for (index, first) in odds.iter().enumerate() {
            for second in odds.iter().skip(index + 1) {
                if let Some(middle) = self.analyze_total_pair(event, first, second) {
                    opportunities.push(middle);
                }
            }
        }
        opportunities
    }

    fn analyze_total_pair(
        &self,
        event: &Event,
        first: &Odd,
        second: &Odd,
    ) -> Option<MiddleOpportunity> {
        if first.bookmaker_slug.eq_ignore_ascii_case(&second.bookmaker_slug)
            || !valid_decimal_odds(first.odds)
            || !valid_decimal_odds(second.odds)
            || !same_total_market(&first.market, &second.market)
        {
            return None;
        }

        let (over, under) = match (total_side(first)?, total_side(second)?) {
            (true, false) => (first, second),
            (false, true) => (second, first),
            _ => return None,
        };
        let over_line = over.line?;
        let under_line = under.line?;
        if !valid_half_line(over_line)
            || !valid_half_line(under_line)
            || over_line >= under_line
        {
            return None;
        }

        const TOTAL_STAKE: f64 = 1_000.0;
        // Equalize the two single-win payouts, minimizing the worst outside loss.
        let stake_over = TOTAL_STAKE * under.odds / (over.odds + under.odds);
        let stake_under = TOTAL_STAKE * over.odds / (over.odds + under.odds);
        let outside_return = stake_over * over.odds;
        let outside_net = outside_return - TOTAL_STAKE;
        let both_win_net = stake_over * over.odds + stake_under * under.odds - TOTAL_STAKE;
        let max_loss = outside_net.min(0.0);
        let profit_ratio = both_win_net / TOTAL_STAKE;
        let loss_ratio = -max_loss / TOTAL_STAKE;

        if !both_win_net.is_finite()
            || !max_loss.is_finite()
            || profit_ratio < self.min_profit_threshold
            || loss_ratio > self.max_loss_threshold
        {
            return None;
        }

        Some(MiddleOpportunity {
            event_id: event.id.clone(),
            sport: event.sport,
            bookmaker_a: over.bookmaker_slug.clone(),
            bookmaker_b: under.bookmaker_slug.clone(),
            market_a: over.market.clone(),
            market_b: under.market.clone(),
            odds_a: over.odds,
            odds_b: under.odds,
            win_win_scenario: Some(format!(
                "Тотал больше {over_line} и меньше {under_line}: обе ставки выигрывают"
            )),
            loss_win_scenario: Some(format!(
                "За пределами интервала одна ставка проигрывает; худший результат {max_loss:.2} при общем stake 1000"
            )),
            max_profit: both_win_net,
            max_loss,
            expected_value: 0.0,
            confidence_score: 0.0,
        })
    }
}

fn event_match_key(event: &Event) -> String {
    let normalize = |value: &str| {
        value
            .to_lowercase()
            .chars()
            .filter(|character| character.is_alphanumeric())
            .collect::<String>()
    };
    let mut teams = [
        normalize(&event.home_team),
        normalize(&event.away_team),
    ];
    teams.sort();
    format!(
        "{:?}|{}|{}|{}|{}",
        event.sport,
        normalize(&event.league),
        teams[0],
        teams[1],
        event.is_live
    )
}

fn total_side(odd: &Odd) -> Option<bool> {
    let selection = odd.selection.trim().to_lowercase();
    // Explicit text wins over a possibly misclassified parser OddsType.
    if selection.contains("under")
        || selection.contains("меньше")
        || selection.contains("тм")
    {
        return Some(false);
    }
    if selection.contains("over")
        || selection.contains("больше")
        || selection.contains("тб")
    {
        return Some(true);
    }
    match odd.odds_type {
        OddsType::Over => Some(true),
        OddsType::Under => Some(false),
        _ => None,
    }
}

fn valid_decimal_odds(odds: f64) -> bool {
    odds.is_finite() && odds > 1.0
}

fn valid_half_line(line: f64) -> bool {
    // Whole-number totals can push; quarter lines need split-settlement math.
    line.is_finite() && line >= 0.0 && (line - (line.floor() + 0.5)).abs() < 1e-8
}

fn same_total_market(first: &str, second: &str) -> bool {
    let normalize = |market: &str| {
        market
            .trim()
            .to_lowercase()
            .replace('_', " ")
            .replace('-', " ")
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
    };
    let first = normalize(first);
    let second = normalize(second);
    let has_explicit_scope = [
        "goal", "гол", "corner", "углов", "card", "карточ", "point", "очк",
        "game", "гейм", "set", "сет", "map", "карт", "round", "раунд",
        "run", "ран", "ace", "эйс", "shot", "брос", "kill", "убийств",
        "foul", "фол", "save", "сейв", "rebound", "подбор", "assist", "ассист",
    ]
    .iter()
    .any(|scope| first.contains(scope));

    !first.is_empty()
        && first == second
        && (first.contains("total") || first.contains("тотал"))
        && has_explicit_scope
        && !first.contains("individual")
        && !first.contains("team")
        && !first.contains("команд")
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::Utc;
    use shared::Sport;
    use std::collections::HashMap;

    fn event() -> Event {
        Event {
            id: "event-1".to_string(),
            sport: Sport::Football,
            league: "League".to_string(),
            home_team: "Home".to_string(),
            away_team: "Away".to_string(),
            start_time: Some(Utc::now()),
            is_live: false,
            bookmaker_slug: "book-a".to_string(),
            raw_url: None,
            extra: HashMap::new(),
        }
    }

    fn odd(bookmaker: &str, event_id: &str, side: OddsType, line: f64, odds: f64) -> Odd {
        Odd {
            id: format!("{bookmaker}-{line}-{side:?}"),
            event_id: event_id.to_string(),
            bookmaker_slug: bookmaker.to_string(),
            market: "Total Goals".to_string(),
            selection: format!("{side:?}"),
            odds,
            odds_type: side,
            line: Some(line),
            timestamp: Utc::now(),
        }
    }

    #[test]
    fn finds_total_middle_and_calculates_real_payoff_bounds() {
        let events = vec![event()];
        let odds = vec![
            odd("book-a", "event-1", OddsType::Over, 2.5, 2.0),
            odd("book-b", "event-1", OddsType::Under, 3.5, 2.0),
        ];
        let result = MiddleDetector::default().find_middles(&events, &odds);
        assert_eq!(result.found_middles, 1);
        let middle = &result.opportunities[0];
        assert!((middle.max_profit - 1_000.0).abs() < 1e-8);
        assert!((middle.max_loss - 0.0).abs() < 1e-8);
        assert_eq!(middle.expected_value, 0.0);
        assert_eq!(middle.confidence_score, 0.0);
    }

    #[test]
    fn matches_same_fixture_across_different_bookmaker_event_ids() {
        let first = event();
        let mut second = event();
        second.id = "book-b-event-77".to_string();
        second.bookmaker_slug = "book-b".to_string();
        let odds = vec![
            odd("book-a", "event-1", OddsType::Over, 2.5, 2.0),
            odd("book-b", "book-b-event-77", OddsType::Under, 3.5, 2.0),
        ];

        let result = MiddleDetector::default().find_middles(&[first, second], &odds);
        assert_eq!(result.found_middles, 1);
    }

    #[test]
    fn rejects_reversed_or_equal_total_lines() {
        let events = vec![event()];
        let reversed = vec![
            odd("book-a", "event-1", OddsType::Over, 3.5, 2.0),
            odd("book-b", "event-1", OddsType::Under, 2.5, 2.0),
        ];
        let equal = vec![
            odd("book-a", "event-1", OddsType::Over, 2.5, 2.0),
            odd("book-b", "event-1", OddsType::Under, 2.5, 2.0),
        ];
        let detector = MiddleDetector::default();
        assert!(detector.find_middles(&events, &reversed).opportunities.is_empty());
        assert!(detector.find_middles(&events, &equal).opportunities.is_empty());
    }

    #[test]
    fn rejects_same_bookmaker_invalid_odds_and_team_totals() {
        let events = vec![event()];
        let detector = MiddleDetector::default();
        let same_book = vec![
            odd("book-a", "event-1", OddsType::Over, 2.5, 2.0),
            odd("book-a", "event-1", OddsType::Under, 3.5, 2.0),
        ];
        assert!(detector.find_middles(&events, &same_book).opportunities.is_empty());

        let invalid = vec![
            odd("book-a", "event-1", OddsType::Over, 2.5, 1.0),
            odd("book-b", "event-1", OddsType::Under, 3.5, 2.0),
        ];
        assert!(detector.find_middles(&events, &invalid).opportunities.is_empty());

        let mut team_total = odd("book-a", "event-1", OddsType::Over, 2.5, 2.0);
        team_total.market = "Individual Team Total".to_string();
        let mut other = odd("book-b", "event-1", OddsType::Under, 3.5, 2.0);
        other.market = "Individual Team Total".to_string();
        assert!(detector.find_middles(&events, &[team_total, other]).opportunities.is_empty());
    }

    #[test]
    fn rejects_generic_total_without_a_market_scope() {
        let events = vec![event()];
        let mut over = odd("book-a", "event-1", OddsType::Over, 2.5, 2.0);
        let mut under = odd("book-b", "event-1", OddsType::Under, 3.5, 2.0);
        over.market = "Total".to_string();
        under.market = "Total".to_string();
        assert!(MiddleDetector::default()
            .find_middles(&events, &[over, under])
            .opportunities
            .is_empty());
    }

    #[test]
    fn explicit_under_selection_overrides_misclassified_odds_type() {
        let events = vec![event()];
        let mut first = odd("book-a", "event-1", OddsType::Over, 2.5, 2.0);
        first.selection = "Under 2.5".to_string();
        let second = odd("book-b", "event-1", OddsType::Under, 3.5, 2.0);
        assert!(MiddleDetector::default()
            .find_middles(&events, &[first, second])
            .opportunities
            .is_empty());
    }

    #[test]
    fn rejects_integer_totals_that_can_push() {
        let events = vec![event()];
        let odds = vec![
            odd("book-a", "event-1", OddsType::Over, 2.0, 2.0),
            odd("book-b", "event-1", OddsType::Under, 3.0, 2.0),
        ];
        assert!(MiddleDetector::default().find_middles(&events, &odds).opportunities.is_empty());
    }

    #[test]
    fn rejects_quarter_lines_until_split_settlement_is_supported() {
        let events = vec![event()];
        let odds = vec![
            odd("book-a", "event-1", OddsType::Over, 2.25, 2.0),
            odd("book-b", "event-1", OddsType::Under, 3.25, 2.0),
        ];
        assert!(MiddleDetector::default().find_middles(&events, &odds).opportunities.is_empty());
    }
}
