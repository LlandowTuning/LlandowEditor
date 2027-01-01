//! Requests one part of the map UI makes of another, handled later in the frame.

use std::mem::discriminant;

/// What the map list, manager and windows ask the app to do.
#[derive(Clone, PartialEq, Eq, Debug)]
pub(crate) enum MapsRequest {
    /// Open the common map detection window.
    Detect,
    /// Search again with the provider that owns the scanned set.
    Resync(String),
    /// Recognise the map being defined from the cursor.
    CursorScan,
    /// Open the image's saved diagnostic trouble codes.
    SavedDtc,
    /// Open the map list import, asked for by the empty sidebar.
    Import,
}

/// What a map window asks of the map UI.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum WindowRequest {
    /// Open the map's properties.
    Properties,
    /// Confirm (`true`) or dismiss (`false`) a potential map.
    Check { confirm: bool },
    /// The same, and show the pack's next potential map in the window.
    CheckNext { confirm: bool },
    /// Print the map as the window shows it.
    Print,
    /// Swap the rows and columns of the map's display, in its definition.
    Transpose,
    /// Flag the map, or take its flag off.
    Flag(Option<le_core::project::map_flags::Flag>),
}

/// Pending requests, one per kind: asking again replaces the earlier one.
/// Each handler takes its own kind where it runs, so order follows the handlers.
#[derive(Debug)]
pub(crate) struct Requests<T> {
    pending: Vec<T>,
}

impl<T> Default for Requests<T> {
    fn default() -> Self {
        Requests { pending: Vec::new() }
    }
}

impl<T> Requests<T> {
    /// Ask for something; a pending request of the same kind is replaced.
    pub(crate) fn request(&mut self, request: T) {
        self.cancel(&request);
        self.pending.push(request);
    }

    /// Withdraw the pending request of the same kind as `kind`, if any.
    pub(crate) fn cancel(&mut self, kind: &T) {
        self.pending.retain(|r| discriminant(r) != discriminant(kind));
    }

    /// Take the first pending request that `pick` accepts.
    pub(crate) fn take_if(&mut self, pick: impl Fn(&T) -> bool) -> Option<T> {
        let at = self.pending.iter().position(pick)?;
        Some(self.pending.remove(at))
    }

    /// Whether a request that `pick` accepts is pending; it stays pending.
    pub(crate) fn is_pending(&self, pick: impl Fn(&T) -> bool) -> bool {
        self.pending.iter().any(pick)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn asking_twice_runs_once() {
        let mut q = Requests::default();
        q.request(MapsRequest::Detect);
        q.request(MapsRequest::Detect);
        assert!(q.take_if(|r| *r == MapsRequest::Detect).is_some());
        assert!(q.take_if(|r| *r == MapsRequest::Detect).is_none());
    }

    #[test]
    fn the_last_payload_wins() {
        let mut q = Requests::default();
        q.request(MapsRequest::Resync("a".into()));
        q.request(MapsRequest::Resync("b".into()));
        assert_eq!(q.take_if(|r| matches!(r, MapsRequest::Resync(_))), Some(MapsRequest::Resync("b".into())));
        assert!(!q.is_pending(|r| matches!(r, MapsRequest::Resync(_))));
    }

    #[test]
    fn taking_one_kind_leaves_the_others() {
        let mut q = Requests::default();
        q.request(MapsRequest::SavedDtc);
        q.request(MapsRequest::CursorScan);
        assert!(q.take_if(|r| *r == MapsRequest::CursorScan).is_some());
        assert!(q.is_pending(|r| *r == MapsRequest::SavedDtc));
    }

    #[test]
    fn peeking_does_not_consume() {
        let mut q = Requests::default();
        q.request(WindowRequest::Properties);
        assert!(q.is_pending(|r| *r == WindowRequest::Properties));
        assert!(q.is_pending(|r| *r == WindowRequest::Properties));
        assert_eq!(q.take_if(|r| *r == WindowRequest::Properties), Some(WindowRequest::Properties));
        assert!(!q.is_pending(|r| *r == WindowRequest::Properties));
    }

    #[test]
    fn cancel_withdraws_only_that_kind() {
        let mut q = Requests::default();
        q.request(MapsRequest::Detect);
        q.request(MapsRequest::SavedDtc);
        q.cancel(&MapsRequest::Detect);
        assert!(!q.is_pending(|r| *r == MapsRequest::Detect));
        assert!(q.is_pending(|r| *r == MapsRequest::SavedDtc));
    }

    #[test]
    fn a_check_replaces_the_earlier_check() {
        let mut q = Requests::default();
        q.request(WindowRequest::Check { confirm: true });
        q.request(WindowRequest::Check { confirm: false });
        assert_eq!(q.take_if(|r| matches!(r, WindowRequest::Check { .. })), Some(WindowRequest::Check { confirm: false }));
        assert!(q.take_if(|r| matches!(r, WindowRequest::Check { .. })).is_none());
    }
}
