use dashmap::DashMap;
use parking_lot::RwLock;
use shared::{CorridorOpportunity, Event, Odd};
use std::collections::HashSet;
use std::sync::Arc;

use super::calculator::CorridorCalculator;

#[derive(Clone)]
pub struct CorridorScanner {
    min_corridor_size: f64,
    recent_corridors: Arc<DashMap<String, CorridorOpportunity>>,
    seen_keys: Arc<RwLock<Vec<String>>>,
}

impl CorridorScanner {
    pub fn new(min_corridor_size: f64) -> Self {
        Self {
            min_corridor_size,
            recent_corridors: Arc::new(DashMap::new()),
            seen_keys: Arc::new(RwLock::new(Vec::new())),
        }
    }

    pub fn scan(&self, events: &[Event], all_odds: &[Odd]) -> Vec<CorridorOpportunity> {
        let mut corridors =
            CorridorCalculator::find_corridors(events, all_odds, self.min_corridor_size);

        // Asian handicap corridors stay disabled until the shared opportunity
        // model carries canonical team-side orientation. Pairing raw signed
        // handicap lines without that context can emit false corridors.

        let mut active_keys = HashSet::with_capacity(corridors.len());
        let mut newly_detected = Vec::new();

        for corridor in corridors {
            let key = self.corridor_key(&corridor);
            active_keys.insert(key.clone());

            // Refresh the cached price snapshot even when the corridor key was
            // seen in an earlier cycle. Otherwise the API serves stale odds.
            self.recent_corridors.insert(key.clone(), corridor.clone());

            let mut seen = self.seen_keys.write();
            if !seen.contains(&key) {
                seen.push(key);
                newly_detected.push(corridor);
            }
            if seen.len() > 10000 {
                seen.drain(..5000);
            }
        }

        // Remove opportunities that disappeared from the latest scan so old
        // corridors cannot remain visible indefinitely after a market closes.
        self.recent_corridors
            .retain(|key, _| active_keys.contains(key));
        // A corridor that disappears and later returns is a new actionable
        // signal; do not let an old seen-key entry suppress its rediscovery.
        self.seen_keys
            .write()
            .retain(|key| active_keys.contains(key));

        newly_detected
    }

    pub fn get_recent(&self, limit: usize) -> Vec<CorridorOpportunity> {
        let mut recent: Vec<CorridorOpportunity> = self
            .recent_corridors
            .iter()
            .map(|entry| entry.value().clone())
            .collect();
        recent.sort_by(|left, right| {
            right
                .corridor_size
                .total_cmp(&left.corridor_size)
                .then_with(|| right.detected_at.cmp(&left.detected_at))
        });
        recent.truncate(limit);
        recent
    }

    fn corridor_key(&self, c: &CorridorOpportunity) -> String {
        let mut teams = [
            c.home_team.trim().to_lowercase(),
            c.away_team.trim().to_lowercase(),
        ];
        teams.sort();

        // The same corridor can be discovered from either feed's home/away
        // orientation. Sort bookmaker/line legs so a feed-order change does
        // not create a duplicate cache entry.
        let mut legs = [
            format!(
                "{}|{:016x}",
                c.bookmaker_a.trim().to_lowercase(),
                c.line_a.to_bits()
            ),
            format!(
                "{}|{:016x}",
                c.bookmaker_b.trim().to_lowercase(),
                c.line_b.to_bits()
            ),
        ];
        legs.sort();

        format!(
            "{:?}|{}|{}|{}|{}|{}|{}|{}",
            c.sport,
            c.league.trim().to_lowercase(),
            c.market.trim().to_lowercase(),
            c.is_live,
            c.start_time
                .map(|time| time.date_naive().to_string())
                .unwrap_or_else(|| "unknown-date".into()),
            teams[0],
            teams[1],
            legs.join("::")
        )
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
            id: format!("{}-{}-{}", event_id, bk, sel),
            event_id: event_id.into(),
            bookmaker_slug: bk.into(),
            market: "Total".into(),
            selection: sel.into(),
            odds,
            odds_type: OddsType::Over,
            line: Some(line),
            timestamp: Utc::now(),
        }
    }

    #[test]
    fn refreshes_prices_for_previously_seen_corridors() {
        let scanner = CorridorScanner::new(0.5);
        let events = vec![
            make_event("bk1-e1", "bk1", "Team A", "Team B"),
            make_event("bk2-e9", "bk2", "Team A", "Team B"),
        ];
        let first = vec![
            make_odd("bk1-e1", "bk1", "Over", 1.90, 3.5),
            make_odd("bk2-e9", "bk2", "Under", 1.90, 2.5),
        ];
        let second = vec![
            make_odd("bk1-e1", "bk1", "Over", 2.05, 3.5),
            make_odd("bk2-e9", "bk2", "Under", 1.95, 2.5),
        ];

        assert_eq!(scanner.scan(&events, &first).len(), 1);
        assert!(scanner.scan(&events, &second).is_empty());

        let cached = scanner.get_recent(10);
        assert_eq!(cached.len(), 1);
        assert_eq!(cached[0].odds_a, 2.05);
        assert_eq!(cached[0].odds_b, 1.95);
    }

    #[test]
    fn deduplicates_corridor_when_bookmaker_home_away_orientation_reverses() {
        let scanner = CorridorScanner::new(0.5);
        let events = vec![
            make_event("bk1-e1", "bk1", "Team A", "Team B"),
            make_event("bk2-e9", "bk2", "Team B", "Team A"),
        ];
        let first = vec![
            make_odd("bk1-e1", "bk1", "Over", 1.90, 3.5),
            make_odd("bk2-e9", "bk2", "Under", 1.90, 2.5),
        ];
        let reversed_events = vec![
            make_event("bk1-e1", "bk1", "Team B", "Team A"),
            make_event("bk2-e9", "bk2", "Team A", "Team B"),
        ];

        assert_eq!(scanner.scan(&events, &first).len(), 1);
        assert!(scanner.scan(&reversed_events, &first).is_empty());
        assert_eq!(scanner.get_recent(10).len(), 1);
    }

    #[test]
    fn redetects_corridor_after_it_disappears_and_returns() {
        let scanner = CorridorScanner::new(0.5);
        let events = vec![
            make_event("bk1-e1", "bk1", "Team A", "Team B"),
            make_event("bk2-e9", "bk2", "Team A", "Team B"),
        ];
        let odds = vec![
            make_odd("bk1-e1", "bk1", "Over", 1.90, 3.5),
            make_odd("bk2-e9", "bk2", "Under", 1.90, 2.5),
        ];

        assert_eq!(scanner.scan(&events, &odds).len(), 1);
        assert!(scanner.scan(&events, &[]).is_empty());
        assert_eq!(scanner.scan(&events, &odds).len(), 1);
    }

    #[test]
    fn removes_corridors_that_disappear_from_the_latest_snapshot() {
        let scanner = CorridorScanner::new(0.5);
        let events = vec![
            make_event("bk1-e1", "bk1", "Team A", "Team B"),
            make_event("bk2-e9", "bk2", "Team A", "Team B"),
        ];
        let odds = vec![
            make_odd("bk1-e1", "bk1", "Over", 1.90, 3.5),
            make_odd("bk2-e9", "bk2", "Under", 1.90, 2.5),
        ];

        scanner.scan(&events, &odds);
        assert_eq!(scanner.get_recent(10).len(), 1);
        scanner.scan(&events, &[]);
        assert!(scanner.get_recent(10).is_empty());
    }

    #[test]
    fn test_scan_corridors() {
        let scanner = CorridorScanner::new(0.5);
        // The same fixture has different bookmaker-local event IDs.
        let events = vec![
            make_event("bk1-e1", "bk1", "Team A", "Team B"),
            make_event("bk2-e9", "bk2", "Team A", "Team B"),
        ];
        let odds = vec![
            make_odd("bk1-e1", "bk1", "Over", 1.90, 3.5),
            make_odd("bk2-e9", "bk2", "Under", 1.90, 2.5),
        ];
        let corridors = scanner.scan(&events, &odds);
        assert_eq!(corridors.len(), 1);
        assert_eq!(corridors[0].home_team, "Team A");
    }
}
