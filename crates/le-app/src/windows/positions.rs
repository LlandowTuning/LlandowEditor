//! Global editor sync shares a byte position, scroll anchor and selection
//! highlights. Each window displays them with its own signed offset.
//! A connected comparison takes precedence and keeps its own offset.
use super::{EditorWindow, HexGrid, Windows, viewport_of};
use crate::app::document::ImageSession;
use le_core::selection::{Layout, merge};
use std::collections::HashMap;
use std::ops::Range;
use std::sync::Arc;

#[derive(Clone, Copy)]
struct Position {
    cursor: usize,
    top: usize,
    visible: bool,
}

impl Position {
    fn read(grid: &HexGrid) -> Self {
        Self { cursor: grid.cursor, top: grid.top_offset(), visible: grid.cursor_visible() }
    }
}

#[derive(Clone, Copy)]
struct Member {
    session: ImageSession,
    position: Position,
    layout: Layout,
    visible_rows: usize,
    offset: i64,
    deferred: bool,
}

impl Member {
    fn view_changed(&self, grid: &HexGrid) -> bool {
        self.layout != grid.layout() || self.visible_rows != grid.visible_rows()
    }
}

// The shared coordinate may precede byte zero. Use enough signed range for
// a byte address minus one editor's offset plus any other editor's offset.
#[derive(Clone, Copy)]
struct GlobalPosition {
    cursor: i128,
    top: i128,
    visible: bool,
}

impl GlobalPosition {
    fn from_leader(app: &EditorWindow, previous: Option<Member>, current: Option<Self>) -> Self {
        let local = Position::read(&app.grid);
        let offset = i128::from(app.session.sync_offset);
        let mut next = Self { cursor: local.cursor as i128 - offset, top: local.top as i128 - offset, visible: local.visible };
        if let Some((old, shared)) = previous.zip(current) {
            // Scrolling a shorter file must not broadcast its clamped cursor.
            // Likewise a cursor step must not broadcast a rounded row start.
            if local.cursor == old.position.cursor {
                next.cursor = shared.cursor;
            }
            if local.top == old.position.top {
                next.top = shared.top;
            }
        }
        next
    }

    fn follow(self, app: &mut EditorWindow) {
        let offset = i128::from(app.session.sync_offset);
        let grid = &mut app.grid;
        let cursor = (self.cursor + offset).clamp(grid.first_cell() as i128, grid.last_cell() as i128) as usize;
        let top = (self.top + offset).clamp(0, grid.image.len().saturating_sub(1) as i128) as usize;
        // The grid applies its own cell alignment, row origin and scroll limits.
        grid.follow_position(cursor, top, self.visible);
    }
}

#[derive(Default)]
pub(super) struct Positions {
    seen: HashMap<u64, Member>,
    current: Option<GlobalPosition>,
    selections: Vec<EditorSelection>,
}

/// Only the local selection contributes. The grid paints echoes in the
/// hex and plot views, but never includes them in edit or copy targets.
#[derive(PartialEq)]
struct EditorSelection {
    id: u64,
    session: ImageSession,
    offset: i64,
    layout: Layout,
    ranges: Option<Arc<[Range<usize>]>>,
}

impl EditorSelection {
    fn read(id: u64, app: &EditorWindow) -> Self {
        Self {
            id,
            session: app.grid.session,
            offset: app.session.sync_offset,
            layout: app.grid.layout(),
            ranges: app.grid.has_selection().then(|| app.grid.selected_ranges()),
        }
    }

    fn echoes(&self, group: &[Self]) -> Vec<Range<usize>> {
        let Layout { pad, width, len, .. } = self.layout;
        let first = (width - pad % width) % width;
        let end = first + len.saturating_sub(first) / width * width;
        let mut ranges = Vec::new();
        for other in group.iter().filter(|s| s.id != self.id) {
            let Some(source) = &other.ranges else { continue };
            let delta = i128::from(self.offset) - i128::from(other.offset);
            for r in source.iter() {
                // Clip before rounding out to whole display cells. A range
                // entirely outside this file must not light up an edge cell.
                let lo = (r.start as i128 + delta).max(first as i128);
                let hi = (r.end as i128 + delta).min(end as i128);
                if lo < hi {
                    let start = first + (lo as usize - first) / width * width;
                    let stop = first + (hi as usize - first).div_ceil(width) * width;
                    ranges.push(start..stop);
                }
            }
        }
        merge(ranges)
    }
}

impl Positions {
    fn update_echo(&self, id: u64, app: &mut EditorWindow, next: Vec<Range<usize>>) {
        if app.grid.echo == next {
            return;
        }
        // Do not clear or replace a comparison's highlight when it takes over.
        if !app.grid.echo.is_empty()
            && !self
                .selections
                .iter()
                .any(|old| old.id == id && old.session == app.grid.session && old.echoes(&self.selections) == app.grid.echo)
        {
            return;
        }
        app.grid.echo = next;
        app.ctx.request_repaint_of(viewport_of(id));
    }

    fn sync_selections(&mut self, members: &mut [(u64, &mut EditorWindow, bool)]) {
        let next: Vec<_> = members.iter().map(|(id, app, _)| EditorSelection::read(*id, app)).collect();
        // Selected ranges are cached by the grid. Translate only on changes,
        // including a stationary clear, a layout change or a joining window.
        if self.selections != next {
            for ((id, app, _), target) in members.iter_mut().zip(&next) {
                self.update_echo(*id, app, target.echoes(&next));
            }
            self.selections = next;
        }
    }
}

fn participating(app: &EditorWindow) -> bool {
    app.session.sync_position
        && (app.session.document.is_some() || app.project.is_some())
        && app.session.pending_project.is_none()
        && !app.grid.row_filter_active()
}

pub(super) fn position_busy(app: &EditorWindow) -> bool {
    app.session.paste.is_some() || app.tools.change.open || app.grid.has_pending_input()
}

impl Windows {
    /// Compare expresses B relative to A. Both directions must fit a signed offset.
    pub(super) fn sync_delta(&mut self, pair: [u64; 2]) -> Option<i64> {
        let [a, b] = pair.map(|id| {
            let app = self.app(id)?;
            participating(app).then_some(app.session.sync_offset)
        });
        b?.checked_sub(a?).filter(|delta| *delta != i64::MIN)
    }

    /// Called once after all native windows have processed their input.
    pub(super) fn sync_positions(&mut self) {
        let connected = self.link.as_ref().filter(|link| link.connect).map(|link| link.windows);
        let others = self.others.iter_mut().map(|o| (o.id, &mut o.app, o.hovered, o.closing));
        let mut members: Vec<_> = std::iter::once((0, &mut self.first, self.first_hovered, false))
            .chain(others)
            .filter_map(|(id, app, hovered, closing)| {
                if !closing && participating(app) && !connected.is_some_and(|pair| pair.contains(&id)) {
                    Some((id, app, hovered))
                } else {
                    // A close request can be cancelled. Clear our highlights
                    // before dropping the record of which ones we own.
                    self.positions.update_echo(id, app, Vec::new());
                    None
                }
            })
            .collect();
        if members.is_empty() {
            self.positions.seen.clear();
            self.positions.current = None;
            self.positions.selections.clear();
            return;
        }

        // A newly checked editor joins at the existing group's last position.
        // Of simultaneous moves, prefer a cursor move and the active editor.
        let previous = |id: u64, grid: &HexGrid| self.positions.seen.get(&id).filter(|old| old.session == grid.session).copied();
        let mut returning = false;
        let mut movement = None;
        let mut initial = 0;
        for (index, (id, app, hovered)) in members.iter().enumerate() {
            let focused = self.last_active == Some(*id);
            if focused {
                initial = index;
            }
            let Some(old) = previous(*id, &app.grid) else { continue };
            returning = true;
            let grid = &app.grid;
            let cursor_changed = old.position.cursor != grid.cursor;
            // A local layout change can round the cursor down to a cell and
            // move the first row. Only an actual jump should lead the group.
            if old.view_changed(grid) && (!cursor_changed || grid.cursor == grid.align(old.position.cursor).min(grid.last_cell())) {
                continue;
            }
            if cursor_changed || (old.offset == app.session.sync_offset && old.position.top != grid.top_offset()) {
                let rank = (cursor_changed, focused, *hovered);
                if movement.is_none_or(|(best, _)| rank > best) {
                    movement = Some((rank, index));
                }
            }
        }
        let leader = movement.map(|(_, index)| index).or_else(|| (!returning).then_some(initial));
        if let Some(index) = leader {
            let (id, app, _) = &members[index];
            self.positions.current = Some(GlobalPosition::from_leader(app, previous(*id, &app.grid), self.positions.current));
        }
        let mut deferred = Vec::new();
        if let Some(target) = self.positions.current {
            for (index, (id, app, _)) in members.iter_mut().enumerate() {
                let settled = previous(*id, &app.grid)
                    .is_some_and(|old| old.offset == app.session.sync_offset && !old.deferred && !old.view_changed(&app.grid));
                if Some(index) == leader || (leader.is_none() && settled) {
                    continue;
                }
                // Keep tracking these editors so finishing a typed byte can
                // advance the group. Never move them halfway through an edit.
                if position_busy(app) {
                    deferred.push(*id);
                    continue;
                }
                let before = Position::read(&app.grid);
                target.follow(app);
                if before.cursor != app.grid.cursor || before.top != app.grid.top_offset() {
                    if let Some(document) = &mut app.session.document {
                        document.offset = app.grid.cursor;
                    }
                    app.ctx.request_repaint_of(viewport_of(*id));
                }
            }
        }
        self.positions.sync_selections(&mut members);
        // Record the actual cell and row after alignment. A follower on a
        // narrower monitor must never feed its adjusted scroll back to the others.
        self.positions.seen.clear();
        self.positions.seen.extend(members.into_iter().map(|(id, app, _)| {
            (
                id,
                Member {
                    session: app.grid.session,
                    position: Position::read(&app.grid),
                    layout: app.grid.layout(),
                    visible_rows: app.grid.visible_rows(),
                    offset: app.session.sync_offset,
                    deferred: deferred.contains(&id),
                },
            )
        }));
    }
}

#[cfg(test)]
mod tests;
