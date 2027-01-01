//! Paste in the joined map window: over the place where one part ends and
//! the next begins, and what is refused.

use super::joined::two_halves;

#[test]
fn a_paste_over_the_boundary_is_one_step_and_one_undo_takes_it_back() {
    let mut h = two_halves(false);
    let s = h.state_mut();
    let before = s.grid.image.data().to_vec();
    // From the last row of the upper part on: the second pasted row lies in the lower part.
    let win = s.maps.joined.window(0);
    win.cursor = (1, 0);
    win.paste(&mut s.grid, "50\t51\t52\r\n60\t61\t62\r\n");
    assert_eq!(win.note, None);
    let mut expected = before.clone();
    expected[0x103..0x106].copy_from_slice(&[50, 51, 52]);
    expected[0x300..0x303].copy_from_slice(&[60, 61, 62]);
    assert_eq!(s.grid.image.data(), &expected, "the six cells pasted over, and no other byte");
    assert_eq!(s.grid.changes.len(), 1, "one undo step for both parts");
    s.grid.undo();
    assert_eq!(s.grid.image.data(), &before);
}

#[test]
fn a_paste_of_the_wrong_size_or_with_axis_headings_is_refused_and_nothing_changes() {
    let mut h = two_halves(false);
    let s = h.state_mut();
    let before = s.grid.image.data().to_vec();
    let win = s.maps.joined.window(0);
    // Three values onto a block of two by two, over the boundary.
    (win.anchor, win.cursor) = (Some((1, 0)), (2, 1));
    win.paste(&mut s.grid, "7\t8\t9");
    assert!(win.note.as_deref().is_some_and(|note| note.contains("the selection is 2 × 2")), "{:?}", win.note);
    // More rows than the table has left below the cursor.
    (win.anchor, win.cursor) = (None, (3, 0));
    win.paste(&mut s.grid, "7\n8");
    assert!(win.note.as_deref().is_some_and(|note| note.contains("run past the map's edge")), "{:?}", win.note);
    // A block copied with its axes: the breakpoints belong to the parts.
    (win.anchor, win.cursor) = (None, (1, 0));
    win.paste(&mut s.grid, "\t0\t1\t2\n1\t50\t51\t52\n2\t60\t61\t62\n");
    assert!(win.note.as_deref().is_some_and(|note| note.contains("axis headings")), "{:?}", win.note);
    assert_eq!(s.grid.image.data(), &before);
    assert!(!s.grid.changes.can_undo());
}

#[test]
fn a_paste_that_would_clip_waits_for_apply_anyway() {
    let mut h = two_halves(false);
    let s = h.state_mut();
    let before = s.grid.image.data().to_vec();
    let win = s.maps.joined.window(0);
    win.cursor = (2, 0);
    win.paste(&mut s.grid, "300");
    assert!(win.note.as_deref().is_some_and(|note| note.contains("1 cells would be clipped")), "{:?}", win.note);
    assert_eq!(s.grid.image.data(), &before, "nothing is written before it is allowed");
    win.apply_pending(&mut s.grid);
    assert_eq!(s.grid.image.data()[0x300], 255);
    assert_eq!(s.grid.changes.len(), 1);
}
