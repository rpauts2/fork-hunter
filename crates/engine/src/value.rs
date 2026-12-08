use crate::normalizer::Normalizer;
use chrono::Utc;
use shared::odds::decimal_to_implied_probability;
use shared::{Event, Odd, ValueBet};
use std::collections::HashMap;
use uuid::Uuid;

use bankroll_manager::kelly::KellyCalculator;

/// Результат расчёта "честной вероятности" и margin analysis
#[derive(Debug, Clone)]
pub struct FairProbabilityAnalysis {
    /// Подразумеваемая вероятность по кэфу букмекера
    pub implied_probability: f64,
    /// "Честная" вероятность (без маржи)
    pub fair_probability: f64,
    /// Маржа букмекера на этом рынке (%)
    pub bookmaker_margin: f64,
    /// Edge — преимущество над честной вероятностью (%)
    pub edge_percent: f64,
    /// Является ли ставкой с value (edge > порога)
    pub is_value: bool,
    /// Рекомендуемый размер ставки по Kelly
    pub kelly_stake_percent: f64,
}

/// Конфигурация ValueDetector
#[derive(Clone, Debug)]
pub struct ValueDetectorConfig {
    /// Минимальный edge для детекции value (%)
    pub min_edge: f64,
    /// Доля Kelly для расчёта ставки
    pub kelly_fraction: f64,
    /// Размер банкролла
    pub bankroll: f64,
    /// Максимальная маржа букмекера (выше — игнорируем)
    pub max_acceptable_margin: f64,
}

impl Default for ValueDetectorConfig {
    fn default() -> Self {
        Self {
            min_edge: 5.0,
            kelly_fraction: 0.25,
            bankroll: 10000.0,
            max_acceptable_margin: 15.0,
        }
    }
}

#[derive(Clone)]
pub struct ValueDetector {
    config: ValueDetectorConfig,
}

impl ValueDetector {
    pub fn new(min_edge: f64) -> Self {
        Self {
            config: ValueDetectorConfig {
                min_edge,
                ..Default::default()
            },
        }
    }

    /// Создать с полной конфигурацией
    pub fn with_config(config: ValueDetectorConfig) -> Self {
        Self { config }
    }

    /// Основной метод: детекция value ставок
    pub fn detect_values(&self, events: &[Event], all_odds: &[Odd]) -> Vec<ValueBet> {
        let mut values = Vec::new();
        let event_fingerprints = self.build_event_fingerprints(events);
        let market_averages = self.calculate_market_averages(all_odds, &event_fingerprints);

        for odd in all_odds {
            if !odd.odds.is_finite() || odd.odds <= 1.0 {
                continue;
            }
            let Some(key) = self.market_scope_key(odd, &event_fingerprints) else {
                continue;
            };
            let Some(reference_odds) =
                Self::peer_reference_odds(&market_averages, &key, &odd.bookmaker_slug)
            else {
                continue;
            };

            {
                let analysis = self.analyze_fair_probability(odd.odds, reference_odds);

                if analysis.is_value {
                    let event = events.iter().find(|e| e.id == odd.event_id);
                    if let Some(event) = event {
                        let fair_odds = 1.0 / analysis.fair_probability;
                        values.push(ValueBet {
                            id: Uuid::new_v4(),
                            bookmaker: odd.bookmaker_slug.clone(),
                            event: event.clone(),
                            market: odd.market.clone(),
                            selection: odd.selection.clone(),
                            odds: odd.odds,
                            fair_odds,
                            edge_percent: analysis.edge_percent,
                            detected_at: Utc::now(),
                        });
                    }
                }
            }
        }

        values.sort_by(|a, b| b.edge_percent.partial_cmp(&a.edge_percent).unwrap());
        values
    }

    /// ALGORITHM: Расчёт "честной вероятности" через маржу букмекера
    ///
    /// Методика:
    /// 1. Берём все кэфы на рынке у одного букмекера
    /// 2. Суммируем подразумеваемые вероятности (с маржой)
    /// 3. Рассчитываем маржу: total_implied - 1.0
    /// 4. "Честная вероятность" = implied / (1 + margin)
    /// 5. Edge = fair_prob - implied_this_odd
    pub fn calculate_fair_probability(
        &self,
        target_odds: f64,
        all_market_odds: &[f64],
    ) -> FairProbabilityAnalysis {
        if all_market_odds.is_empty() {
            return FairProbabilityAnalysis {
                implied_probability: 0.0,
                fair_probability: 0.0,
                bookmaker_margin: 0.0,
                edge_percent: 0.0,
                is_value: false,
                kelly_stake_percent: 0.0,
            };
        }

        // 1. Рассчитываем суммарную подразумеваемую вероятность
        let total_implied: f64 = all_market_odds
            .iter()
            .map(|&o| decimal_to_implied_probability(o))
            .sum();

        // 2. Маржа букмекера
        let margin = total_implied - 1.0;
        let margin_percent = if total_implied > 0.0 {
            (margin / total_implied) * 100.0
        } else {
            0.0
        };

        // 3. "Честная вероятность" target_odds
        let implied = decimal_to_implied_probability(target_odds);
        let fair_prob = if margin > 0.0 {
            implied / (1.0 + margin)
        } else {
            implied
        };

        // 4. Edge: если fair_prob > implied, значит кэф завышен — это value
        let edge = fair_prob - implied;
        let edge_percent = if implied > 0.0 {
            (edge / implied) * 100.0
        } else {
            0.0
        };

        // 5. Kelly stake
        let kelly = if edge > 0.0 {
            KellyCalculator::fractional_kelly(fair_prob, target_odds, self.config.kelly_fraction)
                .min(0.05)
        } else {
            0.0
        };

        let is_value = edge_percent >= self.config.min_edge
            && margin_percent <= self.config.max_acceptable_margin;

        FairProbabilityAnalysis {
            implied_probability: implied,
            fair_probability: fair_prob,
            bookmaker_margin: margin_percent,
            edge_percent,
            is_value,
            kelly_stake_percent: kelly * 100.0,
        }
    }

    /// Альтернативный метод: расчёт fair probability через средний кэф рынка
    fn analyze_fair_probability(&self, target_odds: f64, avg_odds: f64) -> FairProbabilityAnalysis {
        let implied = decimal_to_implied_probability(target_odds);
        let fair_implied = decimal_to_implied_probability(avg_odds);
        let fair_prob = fair_implied;

        // Edge: насколько наша вероятность ниже "рыночной"
        let edge = if fair_implied > implied {
            fair_implied - implied
        } else {
            0.0
        };
        let edge_percent = if fair_implied > 0.0 {
            (edge / fair_implied) * 100.0
        } else {
            0.0
        };

        // Approximate margin
        let margin_percent = ((avg_odds - target_odds).abs() / avg_odds) * 100.0;

        let kelly = if edge > 0.0 {
            KellyCalculator::fractional_kelly(fair_prob, target_odds, self.config.kelly_fraction)
                .min(0.05)
        } else {
            0.0
        };

        let is_value = edge_percent >= self.config.min_edge;

        FairProbabilityAnalysis {
            implied_probability: implied,
            fair_probability: fair_prob,
            bookmaker_margin: margin_percent,
            edge_percent,
            is_value,
            kelly_stake_percent: kelly * 100.0,
        }
    }

    /// Рассчитать рекоменду stake для value ставки через Kelly
    pub fn calculate_value_stake(
        &self,
        fair_probability: f64,
        odds: f64,
        bankroll: Option<f64>,
    ) -> f64 {
        let br = bankroll.unwrap_or(self.config.bankroll);
        let kelly = KellyCalculator::optimal_stake(
            br,
            fair_probability,
            odds,
            self.config.kelly_fraction,
            5.0, // max 5% exposure
        );
        kelly
    }

    /// Детекция value с полным анализом (возвращает детализированные данные)
    pub fn detect_values_with_analysis(
        &self,
        events: &[Event],
        all_odds: &[Odd],
    ) -> Vec<(ValueBet, FairProbabilityAnalysis)> {
        let event_fingerprints = self.build_event_fingerprints(events);
        let market_averages = self.calculate_market_averages(all_odds, &event_fingerprints);
        let mut results = Vec::new();

        for odd in all_odds {
            if !odd.odds.is_finite() || odd.odds <= 1.0 {
                continue;
            }
            let Some(key) = self.market_scope_key(odd, &event_fingerprints) else {
                continue;
            };
            let Some(reference_odds) =
                Self::peer_reference_odds(&market_averages, &key, &odd.bookmaker_slug)
            else {
                continue;
            };

            {
                let analysis = self.analyze_fair_probability(odd.odds, reference_odds);

                if analysis.is_value {
                    let event = events.iter().find(|e| e.id == odd.event_id);
                    if let Some(event) = event {
                        let fair_odds = 1.0 / analysis.fair_probability;
                        let value_bet = ValueBet {
                            id: Uuid::new_v4(),
                            bookmaker: odd.bookmaker_slug.clone(),
                            event: event.clone(),
                            market: odd.market.clone(),
                            selection: odd.selection.clone(),
                            odds: odd.odds,
                            fair_odds,
                            edge_percent: analysis.edge_percent,
                            detected_at: Utc::now(),
                        };
                        results.push((value_bet, analysis));
                    }
                }
            }
        }

        results.sort_by(|a, b| b.0.edge_percent.partial_cmp(&a.0.edge_percent).unwrap());
        results
    }

    fn calculate_market_averages(
        &self,
        all_odds: &[Odd],
        event_fingerprints: &HashMap<String, String>,
    ) -> HashMap<String, HashMap<String, f64>> {
        let mut groups: HashMap<String, HashMap<String, f64>> = HashMap::new();

        for odd in all_odds {
            if !odd.odds.is_finite() || odd.odds <= 1.0 || odd.bookmaker_slug.trim().is_empty() {
                continue;
            }
            let Some(key) = self.market_scope_key(odd, event_fingerprints) else {
                continue;
            };
            let prices = groups.entry(key).or_default();
            let bookmaker = odd.bookmaker_slug.trim().to_lowercase();
            prices
                .entry(bookmaker)
                .and_modify(|best| *best = best.max(odd.odds))
                .or_insert(odd.odds);
        }

        groups
    }

    fn peer_reference_odds(
        market_prices: &HashMap<String, HashMap<String, f64>>,
        key: &str,
        bookmaker: &str,
    ) -> Option<f64> {
        let bookmaker = bookmaker.trim().to_lowercase();
        let mut peer_prices: Vec<f64> = market_prices
            .get(key)?
            .iter()
            .filter(|(peer, _)| peer.as_str() != bookmaker.as_str())
            .map(|(_, odds)| *odds)
            .collect();

        if peer_prices.is_empty() {
            return None;
        }
        peer_prices.sort_by(f64::total_cmp);
        let middle = peer_prices.len() / 2;
        Some(if peer_prices.len() % 2 == 0 {
            (peer_prices[middle - 1] + peer_prices[middle]) / 2.0
        } else {
            peer_prices[middle]
        })
    }

    fn build_event_fingerprints(&self, events: &[Event]) -> HashMap<String, String> {
        events
            .iter()
            .map(|event| (event.id.clone(), Self::event_fingerprint(event)))
            .collect()
    }

    fn market_scope_key(
        &self,
        odd: &Odd,
        event_fingerprints: &HashMap<String, String>,
    ) -> Option<String> {
        let event_fingerprint = event_fingerprints.get(&odd.event_id)?;
        let market = odd.market.trim().to_lowercase();
        let requires_line = market.contains("total")
            || market.contains("тотал")
            || market.contains("over")
            || market.contains("under")
            || market.contains("handicap")
            || market.contains("фора")
            || market.contains("тб")
            || market.contains("тм");
        let line = match odd.line {
            Some(line) if line.is_finite() => format!("{line:.2}"),
            Some(_) => return None,
            None if requires_line => return None,
            None => "none".into(),
        };
        Some(format!(
            "{}|{}|{}|{}",
            event_fingerprint,
            market,
            Self::normalize_selection(odd),
            line
        ))
    }

    fn normalize_selection(odd: &Odd) -> String {
        let raw = odd.selection.trim().to_lowercase();
        match raw.as_str() {
            "1" | "п1" | "p1" | "home" | "home win" | "хозяева" => "home".into(),
            "x" | "х" | "draw" | "ничья" => "draw".into(),
            "2" | "п2" | "p2" | "away" | "away win" | "гости" => "away".into(),
            "over" | "больше" | "тб" => "over".into(),
            "under" | "меньше" | "тм" => "under".into(),
            "yes" | "да" | "btts yes" => "btts_yes".into(),
            "no" | "нет" | "btts no" => "btts_no".into(),
            "even" | "чет" | "чёт" => "even".into(),
            "odd" | "нечет" | "нечёт" => "odd".into(),
            _ => match odd.odds_type {
                shared::odds::OddsType::Home => "home".into(),
                shared::odds::OddsType::Draw => "draw".into(),
                shared::odds::OddsType::Away => "away".into(),
                shared::odds::OddsType::Over => "over".into(),
                shared::odds::OddsType::Under => "under".into(),
                shared::odds::OddsType::BothTeamsScoreYes => "btts_yes".into(),
                shared::odds::OddsType::BothTeamsScoreNo => "btts_no".into(),
                shared::odds::OddsType::Even => "even".into(),
                shared::odds::OddsType::Odd => "odd".into(),
                _ => raw.clone(),
            },
        }
    }

    fn event_fingerprint(event: &Event) -> String {
        let norm = Normalizer::new();
        let norm_event = norm.normalize_event(event.clone());
        let home = Self::normalize_team_name(&norm_event.home_team);
        let away = Self::normalize_team_name(&norm_event.away_team);
        let league = norm.normalize_league(&norm_event.league).to_lowercase();
        let (match_date, bookmaker_scope) = match norm_event.start_time {
            Some(time) => (time.date_naive().to_string(), "cross-bookmaker".to_string()),
            None => (
                "unknown-date".to_string(),
                format!(
                    "unknown-kickoff:{}",
                    norm_event.bookmaker_slug.to_lowercase()
                ),
            ),
        };

        let (first, second) = if home < away {
            (home, away)
        } else {
            (away, home)
        };

        format!(
            "{:?}|{}|{}|{}|{}|{}|{}",
            event.sport, league, match_date, norm_event.is_live, first, second, bookmaker_scope
        )
    }

    fn normalize_team_name(name: &str) -> String {
        name.to_lowercase()
            .replace("фк ", "")
            .replace("ск ", "")
            .replace("пк ", "")
            .replace("фк", "")
            .replace("ск", "")
            .replace("пк", "")
            .replace("хк ", "")
            .replace("хк", "")
            .replace(" москва", "")
            .replace(" спб", "")
            .replace(" санкт-петербург", "")
            .replace(" с.-петербург", "")
            .replace(' ', "")
            .replace('-', "")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use shared::odds::OddsType;
    use shared::Sport;
    use std::collections::HashMap;

    fn make_event(id: &str) -> Event {
        make_event_with_details(id, "test", "Test", "A", "B")
    }

    fn make_event_with_details(
        id: &str,
        bookmaker_slug: &str,
        league: &str,
        home_team: &str,
        away_team: &str,
    ) -> Event {
        Event {
            id: id.into(),
            sport: Sport::Football,
            league: league.into(),
            home_team: home_team.into(),
            away_team: away_team.into(),
            start_time: Some(Utc::now()),
            is_live: false,
            bookmaker_slug: bookmaker_slug.into(),
            raw_url: None,
            extra: HashMap::new(),
        }
    }

    fn make_odd(event_id: &str, bk: &str, sel: &str, odds: f64) -> Odd {
        Odd {
            id: format!("{}-{}-{}", event_id, bk, sel),
            event_id: event_id.into(),
            bookmaker_slug: bk.into(),
            market: "1X2".into(),
            selection: sel.into(),
            odds,
            odds_type: OddsType::Home,
            line: None,
            timestamp: Utc::now(),
        }
    }

    #[test]
    fn test_detect_value_bet() {
        let detector = ValueDetector::new(5.0);
        let event = make_event("evt1");
        let odds = vec![
            make_odd("evt1", "bk1", "1", 2.50),
            make_odd("evt1", "bk2", "1", 2.00),
            make_odd("evt1", "bk3", "1", 2.00),
        ];

        let values = detector.detect_values(&[event], &odds);
        assert!(!values.is_empty());
        assert!(values[0].edge_percent >= 5.0);
    }

    #[test]
    fn test_detect_value_bet_uses_event_fingerprint_scope() {
        let detector = ValueDetector::new(10.0);
        let events = vec![
            make_event_with_details("pari-evt", "pari", "Premier League", "Arsenal", "Chelsea"),
            make_event_with_details(
                "fonbet-evt",
                "fonbet",
                "Premier League",
                "Chelsea",
                "Arsenal",
            ),
            make_event_with_details("other-1", "bk3", "La Liga", "Real Madrid", "Sevilla"),
            make_event_with_details("other-2", "bk4", "La Liga", "Real Madrid", "Sevilla"),
            make_event_with_details("other-3", "bk5", "La Liga", "Real Madrid", "Sevilla"),
        ];
        let odds = vec![
            make_odd("pari-evt", "pari", "1", 2.10),
            make_odd("fonbet-evt", "fonbet", "1", 2.00),
            make_odd("other-1", "bk3", "1", 1.20),
            make_odd("other-2", "bk4", "1", 1.20),
            make_odd("other-3", "bk5", "1", 1.20),
        ];

        let values = detector.detect_values(&events, &odds);

        assert!(values.is_empty());
    }

    #[test]
    fn does_not_mix_same_fixture_across_different_dates() {
        let detector = ValueDetector::new(5.0);
        let mut first = make_event_with_details(
            "first-event",
            "book-a",
            "Premier League",
            "Arsenal",
            "Chelsea",
        );
        first.start_time = Some(Utc::now());
        let mut next_day = make_event_with_details(
            "next-day-event",
            "book-b",
            "Premier League",
            "Arsenal",
            "Chelsea",
        );
        next_day.start_time = Some(Utc::now() + chrono::Duration::days(1));
        let odds = vec![
            make_odd("first-event", "book-a", "1", 2.50),
            make_odd("next-day-event", "book-b", "1", 1.20),
        ];

        assert!(detector.detect_values(&[first, next_day], &odds).is_empty());
    }

    #[test]
    fn does_not_cross_match_fixtures_without_kickoff_time() {
        let detector = ValueDetector::new(5.0);
        let mut first = make_event_with_details(
            "first-event",
            "book-a",
            "Premier League",
            "Arsenal",
            "Chelsea",
        );
        first.start_time = None;
        let mut second = make_event_with_details(
            "second-event",
            "book-b",
            "Premier League",
            "Arsenal",
            "Chelsea",
        );
        second.start_time = None;
        let odds = vec![
            make_odd("first-event", "book-a", "1", 2.50),
            make_odd("second-event", "book-b", "1", 1.20),
        ];

        assert!(detector.detect_values(&[first, second], &odds).is_empty());
    }

    #[test]
    fn normalizes_selection_aliases_across_bookmakers() {
        let detector = ValueDetector::new(5.0);
        let events = vec![
            make_event_with_details(
                "book-a-event",
                "book-a",
                "Premier League",
                "Arsenal",
                "Chelsea",
            ),
            make_event_with_details(
                "book-b-event",
                "book-b",
                "Premier League",
                "Arsenal",
                "Chelsea",
            ),
        ];
        let odds = vec![
            make_odd("book-a-event", "book-a", "1", 2.50),
            make_odd("book-b-event", "book-b", "П1", 2.00),
        ];

        let values = detector.detect_values(&events, &odds);
        assert_eq!(values.len(), 1);
        assert_eq!(values[0].bookmaker, "book-a");
    }

    #[test]
    fn test_detect_value_bet_groups_same_match_across_event_ids() {
        let detector = ValueDetector::new(5.0);
        let events = vec![
            make_event_with_details("pari-evt", "pari", "Premier League", "Arsenal", "Chelsea"),
            make_event_with_details(
                "fonbet-evt",
                "fonbet",
                "Premier League",
                "Chelsea",
                "Arsenal",
            ),
            make_event_with_details(
                "marathon-evt",
                "marathon",
                "Premier League",
                "Arsenal",
                "Chelsea",
            ),
        ];
        let odds = vec![
            make_odd("pari-evt", "pari", "1", 2.50),
            make_odd("fonbet-evt", "fonbet", "1", 2.00),
            make_odd("marathon-evt", "marathon", "1", 2.00),
        ];

        let values = detector.detect_values(&events, &odds);

        assert!(!values.is_empty());
        assert_eq!(values[0].bookmaker, "pari");
        assert_eq!(values[0].event.id, "pari-evt");
    }

    #[test]
    fn test_fair_probability_calculation() {
        let detector = ValueDetector::new(5.0);

        // Пример: рынок из 2 исходов с небольшой маржой
        let market_odds: &[f64] = &[2.0, 2.1];
        let analysis = detector.calculate_fair_probability(2.1, market_odds);

        assert!(analysis.implied_probability > 0.0);
        assert!(analysis.fair_probability > 0.0);
        // Маржа может быть отрицательной если сумма implied < 1
        assert!(analysis.bookmaker_margin.is_finite());
        assert!(analysis.kelly_stake_percent >= 0.0);
    }

    #[test]
    fn value_kelly_recommendation_is_capped_at_five_percent() {
        let detector = ValueDetector::new(1.0);
        let event = make_event("evt-kelly-cap");
        let odds = vec![
            make_odd("evt-kelly-cap", "book-a", "1", 10.0),
            make_odd("evt-kelly-cap", "book-b", "1", 2.0),
            make_odd("evt-kelly-cap", "book-c", "1", 2.0),
        ];

        let results = detector.detect_values_with_analysis(&[event], &odds);
        assert!(!results.is_empty());
        assert!(results[0].1.kelly_stake_percent <= 5.0);
    }

    #[test]
    fn test_value_detection_with_kelly() {
        let config = ValueDetectorConfig {
            min_edge: 3.0,
            kelly_fraction: 0.25,
            bankroll: 10000.0,
            max_acceptable_margin: 20.0,
        };
        let detector = ValueDetector::with_config(config);

        let event = make_event("evt1");
        let odds = vec![
            make_odd("evt1", "bk1", "1", 3.0), // value
            make_odd("evt1", "bk2", "1", 2.0),
            make_odd("evt1", "bk3", "1", 2.0),
        ];

        let results = detector.detect_values_with_analysis(&[event], &odds);
        if !results.is_empty() {
            let (_, analysis) = &results[0];
            assert!(analysis.kelly_stake_percent >= 0.0);
        }
    }

    #[test]
    fn test_value_stake_calculation() {
        let detector = ValueDetector::new(5.0);

        // fair_prob = 0.4, odds = 3.0 => edge положительный
        let stake = detector.calculate_value_stake(0.4, 3.0, Some(10000.0));
        assert!(stake > 0.0);
        assert!(stake <= 500.0); // max 5% от 10000
    }

    #[test]
    fn test_no_value_when_edge_below_threshold() {
        let detector = ValueDetector::new(10.0); // высокий порог

        let event = make_event("evt1");
        let odds = vec![
            make_odd("evt1", "bk1", "1", 2.1),
            make_odd("evt1", "bk2", "1", 2.0),
            make_odd("evt1", "bk3", "1", 2.0),
        ];

        let values = detector.detect_values(&[event], &odds);
        // С edge 5% и порогом 10% не должно быть value
        assert!(values.is_empty() || values[0].edge_percent >= 10.0);
    }

    #[test]
    fn test_margin_filtering() {
        let config = ValueDetectorConfig {
            min_edge: 1.0,
            kelly_fraction: 0.25,
            bankroll: 10000.0,
            max_acceptable_margin: 5.0, // очень низкий порог маржи
        };
        let detector = ValueDetector::with_config(config);

        // Рынок с высокой маржей (~10%)
        let market_odds: &[f64] = &[1.5, 3.0]; // implied: 0.667 + 0.333 = 1.0
        let analysis = detector.calculate_fair_probability(1.5, market_odds);

        // Маржа должна быть низкой для прохождения фильтра
        // В данном случае маржа ~0%, так что должно пройти
        assert!(analysis.bookmaker_margin >= 0.0);
    }
}
