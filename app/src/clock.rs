//! Countdown, stopwatch and focus timer. One runs at a time.
use std::time::{Duration, Instant};

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Kind {
    Timer,
    Stopwatch,
    Focus,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Event {
    TimerDone,
    BreakStarts,
    FocusStarts,
}

pub const PRESETS: [u64; 4] = [5, 15, 25, 45];
const ROUNDS: u32 = 4;

pub struct Clock {
    /// The one being looked at, which need not be the one running.
    pub view: Kind,
    pub minutes: u64,
    active: Option<Kind>,
    since: Option<Instant>,
    banked: Duration,
    total: Duration,
    round: u32,
    resting: bool,
}

fn minutes(n: u64) -> Duration {
    Duration::from_secs(n * 60)
}

/// Rounded up, so a countdown shows 0:01 until it really ends.
fn whole(d: Duration) -> f64 {
    d.as_secs_f64().ceil()
}

impl Clock {
    pub fn new() -> Clock {
        Clock { view: Kind::Timer, minutes: 10, active: None, since: None, banked: Duration::ZERO, total: Duration::ZERO, round: 1, resting: false }
    }

    fn begin(&mut self, kind: Kind, total: Duration, now: Instant) {
        (self.active, self.since, self.banked, self.total) = (Some(kind), Some(now), Duration::ZERO, total);
    }

    fn elapsed(&self, now: Instant) -> Duration {
        self.banked + self.since.map_or(Duration::ZERO, |s| now.saturating_duration_since(s))
    }

    /// The clock on view has been started (it may be paused).
    pub fn started(&self) -> bool {
        self.active == Some(self.view)
    }

    pub fn running(&self) -> bool {
        self.started() && self.since.is_some()
    }

    /// Start, pause or resume the clock on view.
    pub fn toggle(&mut self, now: Instant) {
        if !self.started() {
            (self.round, self.resting) = (1, false);
            let total = match self.view {
                Kind::Timer => minutes(self.minutes),
                Kind::Stopwatch => Duration::ZERO,
                Kind::Focus => minutes(25),
            };
            self.begin(self.view, total, now);
        } else if self.since.is_some() {
            self.banked = self.elapsed(now);
            self.since = None;
        } else {
            self.since = Some(now);
        }
    }

    pub fn preset(&mut self, n: u64, now: Instant) {
        self.minutes = n;
        self.begin(Kind::Timer, minutes(n), now);
    }

    pub fn adjust(&mut self, up: bool) {
        if self.view == Kind::Timer && !self.started() {
            self.minutes = if up { self.minutes + 1 } else { self.minutes.saturating_sub(1) }.clamp(1, 180);
        }
    }

    pub fn reset(&mut self) {
        if self.started() {
            (self.active, self.since, self.banked) = (None, None, Duration::ZERO);
        }
    }

    /// Reports the moment a countdown ends. Focus moves on to the next stage by itself.
    pub fn poll(&mut self, now: Instant) -> Option<Event> {
        let kind = self.active.filter(|k| *k != Kind::Stopwatch)?;
        if self.since.is_none() || self.elapsed(now) < self.total {
            return None;
        }
        if kind == Kind::Timer {
            (self.active, self.since, self.banked) = (None, None, Duration::ZERO);
            return Some(Event::TimerDone);
        }
        if self.resting {
            self.round = self.round % ROUNDS + 1;
            self.resting = false;
            self.begin(Kind::Focus, minutes(25), now);
            Some(Event::FocusStarts)
        } else {
            self.resting = true;
            self.begin(Kind::Focus, minutes(if self.round == ROUNDS { 15 } else { 5 }), now);
            Some(Event::BreakStarts)
        }
    }

    /// Big digits for the page, as seconds.
    pub fn digits(&self, now: Instant) -> f64 {
        match (self.started(), self.view) {
            (true, Kind::Stopwatch) => self.elapsed(now).as_secs_f64(),
            (true, _) => whole(self.total.saturating_sub(self.elapsed(now))),
            (false, Kind::Timer) => self.minutes as f64 * 60.0,
            (false, Kind::Stopwatch) => 0.0,
            (false, Kind::Focus) => 1500.0,
        }
    }

    pub fn caption(&self) -> String {
        match self.view {
            Kind::Timer if self.started() => String::new(),
            Kind::Timer => "Scroll to change the minutes".into(),
            Kind::Stopwatch => String::new(),
            Kind::Focus if !self.started() => "25 minutes of focus, then a 5 minute break".into(),
            Kind::Focus if self.resting => format!("Break after round {} of {ROUNDS}", self.round),
            Kind::Focus => format!("Focus round {} of {ROUNDS}", self.round),
        }
    }

    /// (seconds, still running) for the closed island.
    pub fn pill(&self, now: Instant) -> Option<(f64, bool)> {
        let kind = self.active?;
        let seconds = if kind == Kind::Stopwatch { self.elapsed(now).as_secs_f64() } else { whole(self.total.saturating_sub(self.elapsed(now))) };
        Some((seconds, self.since.is_some()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn countdown_pauses_and_ends_once() {
        let t = Instant::now();
        let mut c = Clock::new();
        c.preset(5, t);
        assert_eq!(c.digits(t + minutes(1)), 240.0);
        c.toggle(t + minutes(1));
        assert_eq!(c.poll(t + minutes(30)), None, "paused");
        assert_eq!(c.digits(t + minutes(30)), 240.0);
        c.toggle(t + minutes(30));
        assert_eq!(c.poll(t + minutes(33)), None);
        assert_eq!(c.poll(t + minutes(34)), Some(Event::TimerDone));
        assert_eq!(c.poll(t + minutes(35)), None);
        assert!(c.pill(t + minutes(35)).is_none());
    }

    #[test]
    fn stopwatch_keeps_time_across_a_pause() {
        let t = Instant::now();
        let mut c = Clock::new();
        c.view = Kind::Stopwatch;
        c.toggle(t);
        c.toggle(t + Duration::from_secs(10));
        c.toggle(t + Duration::from_secs(50));
        assert_eq!(c.digits(t + Duration::from_secs(55)), 15.0);
        assert_eq!(c.poll(t + minutes(500)), None);
        c.reset();
        assert_eq!(c.digits(t + minutes(1)), 0.0);
    }

    #[test]
    fn focus_runs_four_rounds_with_a_long_last_break() {
        let mut t = Instant::now();
        let mut c = Clock::new();
        c.view = Kind::Focus;
        c.toggle(t);
        for round in 1..=4 {
            assert_eq!(c.caption(), format!("Focus round {round} of 4"));
            t += minutes(25);
            assert_eq!(c.poll(t), Some(Event::BreakStarts));
            let rest = if round == 4 { 15 } else { 5 };
            assert_eq!(c.digits(t), rest as f64 * 60.0);
            t += minutes(rest);
            assert_eq!(c.poll(t), Some(Event::FocusStarts));
        }
        assert_eq!(c.caption(), "Focus round 1 of 4");
    }

    #[test]
    fn minutes_stay_in_range() {
        let mut c = Clock::new();
        (0..300).for_each(|_| c.adjust(false));
        assert_eq!(c.minutes, 1);
        (0..300).for_each(|_| c.adjust(true));
        assert_eq!(c.minutes, 180);
    }
}
