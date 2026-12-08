use chrono::Duration;
use engine::normalizer::Normalizer;
use shared::{CorridorOpportunity, Event, Odd};
use std::collections::HashMap;

pub struct CorridorCalculator;

impl CorridorCalculator {
    pub fn find_corridors(
        events: &[Event],
        all_odds: &[Odd],
        min_corridor_size: f64,
    ) -> Vec<CorridorOpportunity> {
        let events_by_id: HashMap<&str, &Event> = events
            .iter()
            .map(|event| (event.id.as_str(), event))
            .collect();
        let normalizer = Normalizer::new();
        let by_market = Self::group_by_market(all_odds);
        let mut corridors = Vec::new();

        for (market, odds) in &by_market {
            let over_odds: Vec<_> = odds
                .iter()
                .filter(|odd| Self::is_over(odd) && Self::is_valid_price(odd))
                .collect();
            let under_odds: Vec<_> = odds
                .iter()
                .filter(|odd| Self::is_under(odd) && Self::is_valid_price(odd))
                .collect();

            for &over in &over_odds {
                let Some(over_event) = events_by_id.get(over.event_id.as_str()).copied() else {
                    continue;
                };
                for &under in &under_odds {
                    if over
                        .bookmaker_slug
                        .eq_ignore_ascii_case(&under.bookmaker_slug)
                    {
                        continue;
                    }
                    let Some(under_event) = events_by_id.get(under.event_id.as_str()).copied()
                    else {
                        continue;
                    };
                    if !Self::same_event(&normalizer, over_event, under_event) {
                        continue;
                    }
                    let (Some(line_over), Some(line_under)) = (over.line, under.line) else {
                        continue;
                    };
                    if !line_over.is_finite() || !line_under.is_finite() || line_over <= line_under
                    {
                        continue;
                    }
                    let corridor_size = line_over - line_under;
                    if corridor_size < min_corridor_size {
                        continue;
                    }

                    corridors.push(Self::build_corridor(
                        over_event,
                        market,
                        over,
                        under,
                        line_over,
                        line_under,
                        corridor_size,
                    ));
                }
            }
        }

        corridors.sort_by(|left, right| {
            right
                .corridor_size
                .total_cmp(&left.corridor_size)
                .then_with(|| left.home_team.cmp(&right.home_team))
        });
        corridors
    }

    pub fn find_asian_handicap_corridors(
        events: &[Event],
        all_odds: &[Odd],
        min_corridor_size: f64,
    ) -> Vec<CorridorOpportunity> {
        let events_by_id: HashMap<&str, &Event> = events
            .iter()
            .map(|event| (event.id.as_str(), event))
            .collect();
        let normalizer = Normalizer::new();
        let by_market = Self::group_by_market(all_odds);
        let mut corridors = Vec::new();

        for (market, odds) in &by_market {
            if !market.contains("asian") && !market.contains("азиат") {
                continue;
            }
            let asian_odds: Vec<_> = odds
                .iter()
                .filter(|odd| Self::is_valid_price(odd))
                .collect();

            for (index, odd_a) in asian_odds.iter().enumerate() {
                let Some(event_a) = events_by_id.get(odd_a.event_id.as_str()).copied() else {
                    continue;
                };
                for odd_b in asian_odds.iter().skip(index + 1) {
                    if odd_a
                        .bookmaker_slug
                        .eq_ignore_ascii_case(&odd_b.bookmaker_slug)
                    {
                        continue;
                    }
                    let Some(event_b) = events_by_id.get(odd_b.event_id.as_str()).copied() else {
                        continue;
                    };
                    if !Self::same_event(&normalizer, event_a, event_b) {
                        continue;
                    }
                    let (Some(line_a), Some(line_b)) = (odd_a.line, odd_b.line) else {
                        continue;
                    };
                    let corridor_size = (line_a - line_b).abs();
                    if !corridor_size.is_finite()
                        || corridor_size < min_corridor_size
                        || corridor_size > 1.0
                    {
                        continue;
                    }

                    corridors.push(Self::build_corridor(
                        event_a,
                        market,
                        odd_a,
                        odd_b,
                        line_a,
                        line_b,
                        corridor_size,
                    ));
                }
            }
        }

        corridors
    }

    fn build_corridor(
        event: &Event,
        market: &str,
        over: &Odd,
        under: &Odd,
        line_over: f64,
        line_under: f64,
        corridor_size: f64,
    ) -> CorridorOpportunity {
        // The odds alone do not provide the probability that the final result
        // lands inside the corridor. Keep probability/expected ROI unset (zero)
        // rather than publishing a fabricated estimate from implied prices.
        CorridorOpportunity {
            id: uuid::Uuid::new_v4(),
            sport: event.sport.clone(),
            league: event.league.clone(),
            home_team: event.home_team.clone(),
            away_team: event.away_team.clone(),
            start_time: event.start_time,
            is_live: event.is_live,
            bookmaker_a: over.bookmaker_slug.clone(),
            bookmaker_b: under.bookmaker_slug.clone(),
            market: market.to_string(),
            line_a: line_over,
            odds_a: over.odds,
            line_b: line_under,
            odds_b: under.odds,
            corridor_size,
            double_win_probability: 0.0,
            expected_roi: 0.0,
            detected_at: chrono::Utc::now(),
        }
    }

    fn same_event(normalizer: &Normalizer, left: &Event, right: &Event) -> bool {
        if left.is_live != right.is_live || !normalizer.events_match(left, right) {
            return false;
        }

        let left_league = normalizer.normalize_league(&left.league);
        let right_league = normalizer.normalize_league(&right.league);
        if !left_league.is_empty()
            && !right_league.is_empty()
            && left_league != right_league
        {
            return false;
        }

        match (left.start_time, right.start_time) {
            (Some(left_time), Some(right_time)) => {
                (left_time - right_time).num_seconds().abs() <= Duration::hours(3).num_seconds()
            }
            // Without kickoff timestamps, repeated fixtures between the same
            // teams cannot be distinguished safely across bookmaker feeds.
            (None, None) => false
            // A missing kickoff cannot safely identify a repeated fixture.
            _ => false,
        }
    }

    fn group_by_market<'a>(all_odds: &'a [Odd]) -> HashMap<String, Vec<&'a Odd>> {
        let mut map: HashMap<String, Vec<&'a Odd>> = HashMap::new();
        for odd in all_odds {
            if odd.line.is_some() {
                map.entry(odd.market.trim().to_lowercase())
                    .or_default()
                    .push(odd);
            }
        }
        map
    }

    fn is_valid_price(odd: &Odd) -> bool {
        odd.odds.is_finite() && odd.odds > 1.0 && odd.line.is_some_and(f64::is_finite)
    }

    fn is_over(odd: &Odd) -> bool {
        let selection = odd.selection.to_lowercase();
        selection.contains("over") || selection.contains("больше") || selection.contains("тб")
    }

    fn is_under(odd: &Odd) -> bool {
        let selection = odd.selection.to_lowercase();
        selection.contains("under") || selection.contains("меньше") || selection.contains("тм")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::Utc;
    use shared::odds::OddsType;
    use shared::Sport;
    use std::collections::HashMap;

    fn make_event(id: &str, bookmaker: &str, home: &str, away: &str) -> Event {
        Event {
            id: id.into(),
            sport: Sport::Football,
            league: "Premier League".into(),
            home_team: home.into(),
            away_team: away.into(),
            start_time: Some(Utc::now()),
            is_live: false,
            bookmaker_slug: bookmaker.into(),
            raw_url: None,
            extra: HashMap::new(),
        }
    }

    fn make_odd(event_id: &str, bk: &str, sel: &str, odds: f64, line: f64) -> Odd {
        Odd {
            id: format!("{event_id}-{bk}-{sel}"),
            event_id: event_id.into(),
            bookmaker_slug: bk.into(),
            market: "Total".into(),
            selection: sel.into(),
            odds,
            odds_type: if sel.eq_ignore_ascii_case("over") {
                OddsType::Over
            } else {
                OddsType::Under
            },
            line: Some(line),
            timestamp: Utc::now(),
        }
    }

    #[test]
    fn finds_corridor_across_bookmaker_local_event_ids_and_populates_metadata() {
        let events = vec![
            make_event("bk1-e1", "bk1", "Team A", "Team B"),
            make_event("bk2-e9", "bk2", "Team A", "Team B"),
        ];
        let odds = vec![
            make_odd("bk1-e1", "bk1", "Over", 1.90, 3.5),
            make_odd("bk2-e9", "bk2", "Under", 1.90, 2.5),
        ];

        let corridors = CorridorCalculator::find_corridors(&events, &odds, 0.5);
        assert_eq!(corridors.len(), 1);
        assert_eq!(corridors[0].home_team, "Team A");
        assert_eq!(corridors[0].away_team, "Team B");
        assert_eq!(corridors[0].league, "Premier League");
        assert_eq!(corridors[0].corridor_size, 1.0);
    }

    #[test]
    fn never_combines_prices_from_different_fixtures() {
        let events = vec![
            make_event("bk1-e1", "bk1", "Team A", "Team B"),
            make_event("bk2-e9", "bk2", "Team C", "Team D"),
        ];
        let odds = vec![
            make_odd("bk1-e1", "bk1", "Over", 1.90, 3.5),
            make_odd("bk2-e9", "bk2", "Under", 1.90, 2.5),
        ];

        assert!(CorridorCalculator::find_corridors(&events, &odds, 0.5).is_empty());
    }

    #[test]
    fn rejects_same_teams_in_different_leagues() {
        let mut cup_event = make_event("bk1-e1", "bk1", "Team A", "Team B");
        cup_event.league = "National Cup".into();
        let league_event = make_event("bk2-e9", "bk2", "Team A", "Team B");
        let odds = vec![
            make_odd("bk1-e1", "bk1", "Over", 1.90, 3.5),
            make_odd("bk2-e9", "bk2", "Under", 1.90, 2.5),
        ];

        assert!(CorridorCalculator::find_corridors(&[cup_event, league_event], &odds, 0.5).is_empty());
    }

    #[test]
    fn rejects_cross_bookmaker_fixture_when_both_kickoff_times_are_missing() {
        let mut first = make_event("bk1-e1", "bk1", "Team A", "Team B");
        let mut second = make_event("bk2-e9", "bk2", "Team A", "Team B");
        first.start_time = None;
        second.start_time = None;
        let odds = vec![
            make_odd("bk1-e1", "bk1", "Over", 1.90, 3.5),
            make_odd("bk2-e9", "bk2", "Under", 1.90, 2.5),
        ];

        assert!(CorridorCalculator::find_corridors(&[first, second], &odds, 0.5).is_empty());
    }

    #[test]
    fn rejects_fixture_when_only_one_bookmaker_has_kickoff_time() {
        let mut timed = make_event("bk1-e1", "bk1", "Team A", "Team B");
        timed.start_time = Some(Utc::now());
        let mut untimed = make_event("bk2-e9", "bk2", "Team A", "Team B");
        untimed.start_time = None;
        let odds = vec![
            make_odd("bk1-e1", "bk1", "Over", 1.90, 3.5),
            make_odd("bk2-e9", "bk2", "Under", 1.90, 2.5),
        ];

        assert!(CorridorCalculator::find_corridors(&[timed, untimed], &odds, 0.5).is_empty());
    }

    #[test]
    fn rejects_same_teams_with_kickoffs_more_than_three_hours_apart() {
        let mut first = make_event("bk1-e1", "bk1", "Team A", "Team B");
        first.start_time = Some(Utc::now());
        let mut second = make_event("bk2-e9", "bk2", "Team A", "Team B");
        second.start_time = Some(Utc::now() + Duration::hours(4));
        let odds = vec![
            make_odd("bk1-e1", "bk1", "Over", 1.90, 3.5),
            make_odd("bk2-e9", "bk2", "Under", 1.90, 2.5),
        ];

        assert!(CorridorCalculator::find_corridors(&[first, second], &odds, 0.5).is_empty());
    }

    #[test]
    fn does_not_match_live_and_prematch_snapshots() {
        let mut live = make_event("bk1-e1", "bk1", "Team A", "Team B");
        live.is_live = true;
        let prematch = make_event("bk2-e9", "bk2", "Team A", "Team B");
        let odds = vec![
            make_odd("bk1-e1", "bk1", "Over", 1.90, 3.5),
            make_odd("bk2-e9", "bk2", "Under", 1.90, 2.5),
        ];

        assert!(CorridorCalculator::find_corridors(&[live, prematch], &odds, 0.5).is_empty());
    }
}
