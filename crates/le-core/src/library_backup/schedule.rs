//! When a backup is due. Times are seconds since 1970 (UTC).

use serde::{Deserialize, Serialize};

const DAY: i64 = 86_400;

/// How often the library is backed up by itself.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, Default, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum When {
    /// Each time the editor closes.
    OnClose,
    Daily,
    Weekly,
    /// Only when the user asks. Anything unknown reads as this.
    #[default]
    #[serde(other)]
    Off,
}

impl When {
    pub const ALL: [When; 4] = [When::Off, When::OnClose, When::Daily, When::Weekly];

    pub fn label(self) -> &'static str {
        match self {
            When::Off => "Only when I ask",
            When::OnClose => "When the editor closes",
            When::Daily => "Every day",
            When::Weekly => "Every week",
        }
    }

    /// The longest a good backup may be old before the next is due.
    fn interval(self) -> Option<i64> {
        match self {
            When::Daily => Some(DAY),
            When::Weekly => Some(7 * DAY),
            When::Off | When::OnClose => None,
        }
    }

    /// How old the last good backup may get before the status says so.
    fn patience(self) -> Option<i64> {
        match self {
            When::Off => None,
            When::Daily => Some(3 * DAY),
            When::OnClose => Some(7 * DAY),
            When::Weekly => Some(14 * DAY),
        }
    }
}

/// A backup is due while the editor runs: the schedule is daily or weekly and
/// the last good one, at `last_good`, is at least that old (or there is none).
pub fn due_now(when: When, last_good: Option<i64>, now: i64) -> bool {
    when.interval().is_some_and(|interval| last_good.is_none_or(|at| now.saturating_sub(at) >= interval))
}

/// A backup is due as the editor closes: always when that is the schedule,
/// and for a daily or weekly one when it is due anyway.
pub fn due_at_close(when: When, last_good: Option<i64>, now: i64) -> bool {
    when == When::OnClose || due_now(when, last_good, now)
}

/// The whole days since the last good backup, when that is clearly longer
/// than the schedule allows: three days for a daily one, a week for one at
/// every close, two weeks for a weekly one. `None` when backups are off, when
/// none has been made yet, and while the last one is recent enough.
pub fn overdue_days(when: When, last_good: Option<i64>, now: i64) -> Option<i64> {
    let age = now.saturating_sub(last_good?);
    (age > when.patience()?).then_some(age / DAY)
}
