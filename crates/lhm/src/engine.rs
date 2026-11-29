//! Background sensor polling, minimum/maximum tracking and value history.

use std::collections::{HashMap, VecDeque};
use std::sync::mpsc::{self, RecvTimeoutError, Sender};
use std::time::{Duration, Instant};

use lhm_core::{Group, Monitor, Options};
use serde::{Deserialize, Serialize};

/// Points kept per sensor; longer time windows are sampled more sparsely.
const HISTORY_POINTS: u64 = 1800;

pub enum PollerMsg {
    Options(Options),
    Interval(Duration),
}

/// Polls on its own thread: some queries (NVML counters, sleeping drives)
/// block for tens of milliseconds, which would make the gadget stutter.
pub fn spawn_poller(
    options: Options,
    interval: Duration,
    mut deliver: impl FnMut(Vec<Group>) -> bool + Send + 'static,
) -> Sender<PollerMsg> {
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let mut interval = interval;
        let mut monitor = Monitor::new(options);
        // Rates need two samples; take the first one right away.
        monitor.poll();
        let mut next = Instant::now() + Duration::from_millis(250);
        loop {
            match rx.recv_timeout(next.saturating_duration_since(Instant::now())) {
                Ok(PollerMsg::Options(options)) => {
                    monitor = Monitor::new(options);
                    monitor.poll();
                    next = Instant::now() + Duration::from_millis(250);
                }
                Ok(PollerMsg::Interval(new)) => {
                    interval = new;
                    next = next.min(Instant::now() + interval);
                }
                Err(RecvTimeoutError::Timeout) => {
                    if !deliver(monitor.poll()) {
                        return;
                    }
                    // Keep a steady pace, but do not try to catch up after a
                    // suspend or a slow poll.
                    next = (next + interval).max(Instant::now() + interval / 4);
                }
                Err(RecvTimeoutError::Disconnected) => return,
            }
        }
    });
    tx
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Snapshot {
    /// Seconds since the Unix epoch.
    pub time: f64,
    pub groups: Vec<Group>,
    /// (minimum, maximum) per sensor id.
    pub range: HashMap<String, (f64, f64)>,
}

/// (time, value) points per sensor id.
pub type History = HashMap<String, VecDeque<(f64, f32)>>;

#[derive(Default)]
pub struct Engine {
    pub snapshot: Snapshot,
    pub history: History,
    last_point: f64,
}

pub fn unix_time() -> f64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0.0, |d| d.as_secs_f64())
}

impl Engine {
    pub fn apply(&mut self, groups: Vec<Group>, time: f64, window_s: u64) {
        for sensor in groups.iter().flat_map(|g| &g.sensors) {
            let n = sensor.value.number();
            if n.is_finite() {
                let range = self.snapshot.range.entry(sensor.id.clone()).or_insert((n, n));
                *range = (range.0.min(n), range.1.max(n));
            }
        }
        push_history(&mut self.history, &mut self.last_point, &groups, time, window_s);
        self.snapshot.time = time;
        self.snapshot.groups = groups;
    }

    pub fn reset_range(&mut self) {
        self.snapshot.range = self
            .snapshot
            .groups
            .iter()
            .flat_map(|g| &g.sensors)
            .map(|s| (s.id.clone(), s.value.number()))
            .filter(|(_, n)| n.is_finite())
            .map(|(id, n)| (id, (n, n)))
            .collect();
    }

    pub fn reset_history(&mut self) {
        self.history.clear();
    }
}

/// Append the current values, thinning long windows and dropping old points.
pub fn push_history(
    history: &mut History,
    last_point: &mut f64,
    groups: &[Group],
    time: f64,
    window_s: u64,
) {
    let spacing = window_s as f64 / HISTORY_POINTS as f64;
    // The clock may also have been set back; start over in that case.
    if time < *last_point {
        history.clear();
    } else if time - *last_point < spacing {
        return;
    }
    *last_point = time;
    for sensor in groups.iter().flat_map(|g| &g.sensors) {
        let n = sensor.value.number();
        if n.is_finite() {
            history.entry(sensor.id.clone()).or_default().push_back((time, n as f32));
        }
    }
    let oldest = time - window_s as f64;
    history.retain(|_, points| {
        while points.front().is_some_and(|p| p.0 < oldest) {
            points.pop_front();
        }
        !points.is_empty()
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use lhm_core::{HardwareKind, Sensor, Value};

    fn groups(n: f32) -> Vec<Group> {
        let mut sensor = Sensor::new("t", Value::Temperature(n));
        sensor.id = "t".into();
        vec![Group { id: "g".into(), kind: HardwareKind::Cpu, name: "g".into(), sensors: vec![sensor] }]
    }

    #[test]
    fn range_and_reset() {
        let mut e = Engine::default();
        for (i, n) in [50.0, 40.0, 60.0, 55.0].into_iter().enumerate() {
            e.apply(groups(n), 1000.0 + i as f64, 600);
        }
        assert_eq!(e.snapshot.range["t"], (40.0, 60.0));
        e.reset_range();
        assert_eq!(e.snapshot.range["t"], (55.0, 55.0));
    }

    #[test]
    fn history_is_bounded() {
        let mut e = Engine::default();
        for i in 0..5000 {
            e.apply(groups(1.0), 1000.0 + i as f64, 60);
        }
        assert!(e.history["t"].len() <= 61);
        let mut e = Engine::default();
        for i in 0..100_000 {
            e.apply(groups(1.0), 1000.0 + i as f64, 86_400);
        }
        assert!(e.history["t"].len() <= HISTORY_POINTS as usize + 1);
        // Clock set back.
        e.apply(groups(1.0), 5.0, 86_400);
        assert_eq!(e.history["t"].len(), 1);
    }
}
