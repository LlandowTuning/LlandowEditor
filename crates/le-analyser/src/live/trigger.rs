//! A single-use capture starts at a fresh low-to-high crossing and closes
//! after recording the first low sample. Never re-arm after a loss.
use super::*;
use std::path::PathBuf;

pub(super) struct Trigger {
    pub(super) slot: usize,
    source: String,
    armed_at: f64,
    path: PathBuf,
    threshold: f64,
    previous: Option<(f64, bool)>,
}
impl Connections {
    pub fn armed(&self) -> bool {
        self.trigger.is_some() && self.rec.is_none()
    }

    pub fn arm(&mut self, path: PathBuf, log: &Log, slot: usize, threshold: f64) -> Result<(), String> {
        if self.rec.is_some() || self.trigger.is_some() {
            return Err("Stop the current recording or trigger first".into());
        }
        let ch = log.channels.get(slot).ok_or("Choose a trigger channel")?;
        let active = self
            .sources
            .iter()
            .filter(|s| {
                !s.run.is_empty()
                    && s.id == ch.source
                    && s.slots.get(&ch.id) == Some(&slot)
                    && s.catalogue.iter().any(|c| c.id == ch.id && c.numeric && c.unit == ch.unit)
            })
            .count();
        if active != 1 || !threshold.is_finite() {
            return Err("Choose a connected numeric channel and a finite threshold".into());
        }
        if path.exists() {
            return Err("Choose a new filename for the recording".into());
        }
        self.notice = None;
        self.trigger = Some(Trigger { slot, armed_at: self.now(), source: ch.source.clone(), path, threshold, previous: None });
        Ok(())
    }

    pub(super) fn interrupt_trigger(&mut self, source: &str, reason: &str) {
        if self.trigger.as_ref().is_some_and(|t| t.source == source) {
            self.stop_trigger(reason);
        }
    }

    pub(super) fn stop_trigger(&mut self, reason: &str) {
        let recording = self.rec.is_some();
        let result = self.finish();
        self.notice = Some(match result {
            Err(e) => e,
            Ok(()) if recording => format!("Recording saved · {reason}"),
            Ok(()) => format!("Trigger disarmed · {reason}"),
        });
    }

    pub(super) fn check_trigger(&mut self, log: &Log, now: f64) {
        let Some(tr) = self.trigger.as_mut() else { return };
        if let Some(rec) = &self.rec
            && rec.issue().is_some()
        {
            self.stop_trigger("recording error");
        } else if tr.previous.is_some_and(|(t, _)| now - t > log.channels[tr.slot].max_age()) {
            tr.previous = None;
            if self.rec.is_some() {
                self.stop_trigger("trigger signal stale");
            }
        }
    }

    /// Return true only on the falling edge so the caller includes the
    /// closing sample in the capture before finalising the file.
    pub(super) fn feed_trigger(&mut self, log: &Log, slot: usize, t: f64, value: Option<f64>, lost: bool) -> bool {
        let Some(tr) = self.trigger.as_mut().filter(|tr| tr.slot == slot) else { return false };
        if lost {
            self.stop_trigger("trigger samples lost");
            return false;
        }
        // Preserve loss handling even on a stale batch, but never let a queued
        // sample establish a baseline or satisfy a crossing.
        if !t.is_finite() || t < tr.armed_at {
            return false;
        }
        let Some(v) = value else {
            tr.previous = None;
            if self.rec.is_some() {
                self.stop_trigger("trigger signal unavailable");
            }
            return false;
        };
        let high = v >= tr.threshold;
        let prev = tr.previous.replace((t, high));
        if prev.is_some_and(|(old, _)| t - old > log.channels[slot].max_age()) {
            if self.rec.is_some() {
                self.stop_trigger("trigger signal stale");
            }
            return false;
        }
        if self.rec.is_some() {
            return !high;
        }
        if high && matches!(prev, Some((_, false))) {
            let path = tr.path.clone();
            if let Err(err) = self.start_recording_at(&path, log, t) {
                self.trigger = None;
                self.notice = Some(format!("Trigger disarmed · {err}"));
            } else {
                self.frozen.insert(log.channels[slot].key());
                self.notice = Some(format!("Triggered recording to {}", path.display()));
            }
        }
        false
    }
}

#[test]
fn queued_pre_arm_crossing_cannot_establish_a_baseline() {
    let mut conn = Connections::default();
    let log = Log { channels: vec![Channel::default()], ..Default::default() };
    conn.trigger = Some(Trigger { slot: 0, armed_at: 10., source: String::new(), path: PathBuf::new(), threshold: 0.5, previous: None });
    for (t, v) in [(9.95, 0.), (9.99, 1.)] {
        assert!(!conn.feed_trigger(&log, 0, t, Some(v), false));
    }
    assert!(conn.armed());
    assert_eq!(conn.trigger.as_ref().unwrap().previous, None);
    conn.feed_trigger(&log, 0, 10.01, Some(1.), false);
    assert!(conn.armed());
    conn.feed_trigger(&log, 0, 10.02, Some(0.), false);
    assert_eq!(conn.trigger.as_ref().unwrap().previous, Some((10.02, false)));
    conn.feed_trigger(&log, 0, 9.98, Some(1.), true);
    assert!(!conn.armed());
}
