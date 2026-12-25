//! The Usage page: what every operator's agents spend, added up over the hosts whose usage may be read: tokens a
//! minute over the last hour, this week, month and year, and who spent what. A token counted is one written or sent
//! that wasn't read from a cache, on every figure, so they can be told against each other.

use std::collections::BTreeMap;

use baude_wire::{
    Integer,
    types::{TelemetryDay, TelemetryRead, TelemetryReadReply, TelemetryReadWhatItem, TelemetryUsage},
};
use jiff::civil::Date;

use crate::{copy::say, operators::{Person, Roster}};

/// How often the page asks again while it's open.
pub const REFRESH_S: u64 = 30;
/// The minutes the last hour's chart has.
pub const MINUTES: usize = 60;

/// Whose: None, not recorded (turns from before operators were, or a host too old to say).
pub type Whose = Option<String>;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub enum Period {
    #[default]
    Week,
    Month,
    Year,
}

impl Period {
    pub const ALL: [Period; 3] = [Period::Week, Period::Month, Period::Year];

    pub fn named(self) -> String {
        say(
            match self {
                Self::Week => "operators.this_week",
                Self::Month => "operators.this_month",
                Self::Year => "operators.this_year",
            },
            &[],
        )
    }

    /// Its first day: this week's Monday, this month's 1st, this year's.
    fn from(self, today: Date) -> Date {
        match self {
            Self::Week => today.saturating_sub(jiff::Span::new().days(i64::from(today.weekday().to_monday_zero_offset()))),
            Self::Month => today.first_of_month(),
            Self::Year => today.first_of_year(),
        }
    }
}

/// The hosts' answers, added up as they come.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Usage {
    hosts: BTreeMap<String, TelemetryUsage>,
}

/// One minute of the last hour, by whose.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Minute {
    /// Its start, in seconds since the epoch.
    pub at: f64,
    /// In the order of `Usage::people`.
    pub parts: Vec<(Whose, f64)>,
}

impl Minute {
    pub fn total(&self) -> f64 {
        self.parts.iter().map(|(_, n)| n).sum()
    }
}

/// One operator on the leaderboard.
#[derive(Clone, Debug, PartialEq)]
pub struct Place {
    pub whose: Whose,
    pub tokens: f64,
    pub turns: f64,
    /// Of the first one's, 0 to 1: how long its bar is.
    pub share: f64,
}

/// What a host is asked: its usage, all of it kept.
pub fn read_msg() -> TelemetryRead {
    TelemetryRead {
        op: Default::default(),
        req: None,
        trace: None,
        from: serde_json::Number::from(0),
        to: None,
        what: Some(vec![TelemetryReadWhatItem::Usage]),
        limit: None,
    }
}

fn number(n: &Integer) -> f64 {
    n.as_number().as_f64().unwrap_or(0.)
}

fn counted(day: &TelemetryDay) -> f64 {
    (number(&day.tokens) - number(&day.cache_read)).max(0.)
}

impl Usage {
    pub fn took(&mut self, host: &str, reply: TelemetryReadReply) {
        match reply.usage.flatten() {
            Some(usage) => self.hosts.insert(host.to_owned(), usage),
            None => self.hosts.remove(host),
        };
    }

    /// Only these hosts' kept: one gone, or no longer read, is out of every figure.
    pub fn keep(&mut self, hosts: &[String]) {
        self.hosts.retain(|h, _| hosts.contains(h));
    }

    pub fn is_empty(&self) -> bool {
        self.hosts.is_empty()
    }

    /// Every day of whose's on every host. A host that doesn't tell operators apart has its days as nobody's.
    fn days(&self) -> impl Iterator<Item = (Whose, &TelemetryDay)> {
        self.hosts.values().flat_map(|usage| -> Box<dyn Iterator<Item = (Whose, &TelemetryDay)>> {
            match &usage.operators {
                Some(operators) => Box::new(operators.iter().flat_map(|o| o.days.iter().map(|d| (o.operator.clone().flatten(), d)))),
                None => Box::new(usage.days.iter().map(|d| (None, d))),
            }
        })
    }

    /// The tokens of a period up to today.
    pub fn total(&self, period: Period, today: Date) -> f64 {
        self.leaders(period, today).iter().map(|p| p.tokens).sum()
    }

    /// Who spent the most over a period, the most first; those whose operator wasn't recorded last.
    pub fn leaders(&self, period: Period, today: Date) -> Vec<Place> {
        let (from, to) = (period.from(today).to_string(), today.to_string());
        let mut sums: BTreeMap<Whose, (f64, f64)> = BTreeMap::new();
        // (days are "YYYY-MM-DD": in order as they're written)
        for (whose, day) in self.days().filter(|(_, d)| d.day >= from && d.day <= to) {
            let sum = sums.entry(whose).or_default();
            sum.0 += counted(day);
            sum.1 += number(&day.turns);
        }
        let mut out: Vec<Place> = sums.into_iter().filter(|(_, s)| s.0 > 0.).map(|(whose, (tokens, turns))| Place { whose, tokens, turns, share: 0. }).collect();
        out.sort_by(|a, b| a.whose.is_none().cmp(&b.whose.is_none()).then(b.tokens.total_cmp(&a.tokens)));
        let most = out.iter().map(|p| p.tokens).fold(0., f64::max);
        for place in &mut out {
            place.share = place.tokens / most;
        }
        out
    }

    /// Everyone in the last hour, in an order that doesn't move as their figures do.
    pub fn people(&self) -> Vec<Whose> {
        let mut out: Vec<Whose> = self.hosts.values().flat_map(|u| u.rate.iter().flatten()).map(|r| r.operator.clone().flatten()).collect();
        out.sort_by(|a, b| a.is_none().cmp(&b.is_none()).then(a.cmp(b)));
        out.dedup();
        out
    }

    /// The last hour, a minute at a time, the earliest first: every minute there, one with nothing in it too.
    pub fn minutes(&self, now: f64) -> Vec<Minute> {
        let people = self.people();
        let last = (now / 60.).floor() as i64;
        let first = last - MINUTES as i64 + 1;
        let mut out: Vec<Minute> = (first..=last)
            .map(|m| Minute { at: m as f64 * 60., parts: people.iter().map(|p| (p.clone(), 0.)).collect() })
            .collect();
        for rate in self.hosts.values().flat_map(|u| u.rate.iter().flatten()) {
            let at = (rate.at.as_f64().unwrap_or(0.) / 60.).floor() as i64 - first;
            let whose = rate.operator.clone().flatten();
            if let Some(minute) = usize::try_from(at).ok().and_then(|i| out.get_mut(i))
                && let Some(part) = minute.parts.iter_mut().find(|(w, _)| *w == whose)
            {
                part.1 += number(&rate.tokens);
            }
        }
        out
    }

    /// Tokens a minute, over the last hour.
    pub fn burn(&self, now: f64) -> f64 {
        self.minutes(now).iter().map(Minute::total).sum::<f64>() / MINUTES as f64
    }
}

/// Whose, as they're drawn; None: Not recorded.
pub fn person(roster: &Roster, whose: &Whose) -> Option<Person> {
    whose.as_deref().map(|id| roster.person(id))
}

pub fn name(roster: &Roster, whose: &Whose) -> String {
    person(roster, whose).map_or_else(|| say("operators.unknown_operator", &[]), |p| p.name)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn day(day: &str, tokens: i64, cache_read: i64) -> serde_json::Value {
        json!({"day": day, "tokens": tokens, "turns": 2, "input": 0, "cache_write": 0, "cache_read": cache_read, "output": tokens - cache_read, "input_with_cache": 0})
    }

    fn usage() -> Usage {
        let mut usage = Usage::default();
        let mut host = |name: &str, u: serde_json::Value| {
            usage.hosts.insert(name.into(), serde_json::from_value(u).unwrap());
        };
        host("a", json!({"days": [], "models": [], "combos": [],
            "operators": [
                {"operator": "ada", "days": [day("2026-12-02", 900, 0), day("2026-12-23", 1100, 1000)]},
                {"operator": "sam", "days": [day("2026-12-24", 300, 0)]},
            ],
            "rate": [{"at": 6000, "operator": "ada", "tokens": 600}, {"at": 5940, "operator": "sam", "tokens": 60}]}));
        host("b", json!({"days": [], "models": [], "combos": [],
            "operators": [{"operator": "sam", "days": [day("2026-12-25", 50, 0)]}],
            "rate": [{"at": 6000, "operator": "sam", "tokens": 540}, {"at": 60, "operator": "sam", "tokens": 9999}]}));
        // (a host from before operators)
        host("c", json!({"days": [day("2026-12-25", 5000, 0)], "models": [], "combos": []}));
        usage
    }

    fn places(period: Period) -> Vec<(Whose, f64)> {
        usage().leaders(period, "2026-12-25".parse().unwrap()).into_iter().map(|p| (p.whose, p.tokens)).collect()
    }

    #[test]
    fn given_two_hosts_when_added_up_then_each_operators_tokens_are_theirs_from_both() {
        let sam = Some("sam".to_owned());
        let ada = Some("ada".to_owned());
        // (cache reads aren't counted: Ada's 1100 on the 23rd is 100; the week starts Monday the 21st)
        assert_eq!(places(Period::Week), [(sam.clone(), 350.), (ada.clone(), 100.), (None, 5000.)]);
        assert_eq!(places(Period::Month), [(ada, 1000.), (sam, 350.), (None, 5000.)]);
        assert_eq!(usage().total(Period::Week, "2026-12-25".parse().unwrap()), 5450.);
    }

    #[test]
    fn given_the_last_hour_when_drawn_then_every_minute_is_there_and_an_older_one_isnt() {
        let minutes = usage().minutes(6030.);
        assert_eq!(minutes.len(), MINUTES);
        assert_eq!(minutes.last().unwrap().parts, [(Some("ada".into()), 600.), (Some("sam".into()), 540.)]);
        assert_eq!(minutes[MINUTES - 2].total(), 60.);
        assert_eq!(usage().burn(6030.), 20.);
    }

    #[test]
    fn given_a_host_no_longer_read_when_the_page_asks_again_then_its_out_of_the_figures() {
        let mut usage = usage();
        usage.keep(&["a".into()]);
        assert_eq!(usage.total(Period::Week, "2026-12-25".parse().unwrap()), 400.);
    }
}
