//! Hold a key to look at the Original, or at the difference, for as long as
//! the key is down. Nothing the toggles set is changed: the view that has the
//! keyboard asks every frame, shows something else while the answer is `Some`,
//! and its own view again after.
//!
//! A peek starts only on a fresh press of its key with exactly its modifiers,
//! so the `Shift+O` toggle followed by letting go of Shift first starts none.
//! It ends when the key comes up, when a modifier changes, when the window
//! loses the keyboard, and when a text field takes it.

use eframe::egui::{self, Event, Key};
use le_core::view::Show;

use crate::keymap::{self, Action, Keymap};

/// The keys that act while held, and what each shows.
const PEEKS: [(Action, Show); 2] = [(Action::PeekOriginal, Show::Original), (Action::PeekDifference, Show::Difference)];

/// A peek key that went down and is still down.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Held {
    action: Action,
    show: Show,
    /// The key as it arrived: with Shift, a digit key arrives as its symbol.
    key: Key,
    physical: Option<Key>,
    /// The frame that asked last. A peek nobody asked about for a frame is
    /// forgotten, so that it cannot come back without a fresh press.
    frame: u64,
}

/// What a held peek key shows in this window now, if one is held.
/// Do not call from inside `ctx.input`.
pub(crate) fn held(ctx: &egui::Context) -> Option<Show> {
    let keys = keymap::get(ctx);
    let typing = ctx.text_edit_focused();
    // Each native window has its own keys down.
    let id = egui::Id::unique(("peek", ctx.viewport_id()));
    let frame = ctx.cumulative_frame_nr();
    let before = ctx.data(|d| d.get_temp::<Held>(id)).filter(|h| frame.saturating_sub(h.frame) <= 1);
    let now = ctx.input(|i| if typing { None } else { step(&keys, before, i) }).map(|h| Held { frame, ..h });
    ctx.data_mut(|d| match now {
        Some(h) => {
            d.insert_temp(id, h);
        }
        None => d.remove::<Held>(id),
    });
    now.map(|h| h.show)
}

/// The peek after this frame's events. Asking twice in a frame gives the same answer.
fn step(keys: &Keymap, before: Option<Held>, i: &egui::InputState) -> Option<Held> {
    if !i.focused {
        return None;
    }
    let mut held = before;
    for e in &i.events {
        // A repeat of a key that is already down starts nothing: it may have gone down with other modifiers.
        if let Event::Key { key, physical_key, pressed: true, repeat: false, modifiers } = e
            && let Some(&(action, show)) = PEEKS.iter().find(|(a, _)| keys.is_key_of(*a, *key, *physical_key, *modifiers))
        {
            held = Some(Held { action, show, key: *key, physical: *physical_key, frame: 0 });
        }
    }
    held.filter(|h| i.key_down(h.key) && keys.is_key_of(h.action, h.key, h.physical, i.modifiers))
}

#[cfg(test)]
mod tests {
    use super::*;
    use eframe::egui::{Modifiers, RawInput};

    fn frame(ctx: &egui::Context, events: Vec<Event>, focused: bool) -> Option<Show> {
        let mut shown = None;
        ctx.run_ui(RawInput { events, focused, ..Default::default() }, |ui| shown = held(ui.ctx())).textures_delta.clear();
        shown
    }

    fn key(key: Key, pressed: bool, modifiers: Modifiers) -> Event {
        Event::Key { key, physical_key: Some(key), pressed, repeat: false, modifiers }
    }

    #[test]
    fn a_peek_lasts_while_its_key_is_down_and_ends_on_release_and_on_focus_loss() {
        let ctx = egui::Context::default();
        let none = Modifiers::NONE;
        assert_eq!(frame(&ctx, vec![], true), None);
        assert_eq!(frame(&ctx, vec![key(Key::O, true, none), Event::Text("o".into())], true), Some(Show::Original));
        // Held, with the key repeating.
        assert_eq!(frame(&ctx, vec![], true), Some(Show::Original));
        assert_eq!(frame(&ctx, vec![key(Key::O, true, none), Event::Text("o".into())], true), Some(Show::Original));
        assert_eq!(frame(&ctx, vec![key(Key::O, false, none)], true), None);
        assert_eq!(frame(&ctx, vec![], true), None);

        // The other key shows the difference.
        assert_eq!(frame(&ctx, vec![key(Key::C, true, none)], true), Some(Show::Difference));
        // The window loses the keyboard with the key down, and no release ever arrives.
        assert_eq!(frame(&ctx, vec![Event::WindowFocused(false)], false), None);
        assert_eq!(frame(&ctx, vec![Event::WindowFocused(true)], true), None);
        assert_eq!(frame(&ctx, vec![], true), None);

        // The Shift+O toggle, then Shift let go first: O is down alone, and that is no peek.
        let shift = Modifiers::SHIFT;
        assert_eq!(frame(&ctx, vec![Event::ModifiersChanged(shift), key(Key::O, true, shift)], true), None);
        assert_eq!(frame(&ctx, vec![Event::ModifiersChanged(none)], true), None);
        assert_eq!(frame(&ctx, vec![key(Key::O, true, none)], true), None, "a repeat, not a fresh press");
        assert_eq!(frame(&ctx, vec![key(Key::O, false, none)], true), None);
        // A modifier pressed during a peek ends it.
        assert_eq!(frame(&ctx, vec![key(Key::O, true, none)], true), Some(Show::Original));
        assert_eq!(frame(&ctx, vec![Event::ModifiersChanged(shift)], true), None);
        assert_eq!(frame(&ctx, vec![Event::ModifiersChanged(none)], true), None);
    }
}
