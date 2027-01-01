//! New document windows start on the monitor of the window opening them.
//! Leave existing windows alone, including after a move to a different monitor.
use eframe::egui::{self, Context, Rect, Vec2, ViewportBuilder, ViewportClass, ViewportCommand, ViewportId, vec2};

pub(crate) fn show_native(
    ctx: &Context,
    id: ViewportId,
    mut builder: ViewportBuilder,
    desired: Vec2,
    minimum: Vec2,
    mut draw: impl FnMut(&mut egui::Ui, ViewportClass),
) {
    let opening = ctx.input(|i| !i.raw.viewports.contains_key(&id));
    let mut placement = None;
    if opening {
        let scale = ctx.pixels_per_point();
        let (parent, monitor) = ctx.input(|i| {
            let v = i.viewport();
            (v.outer_rect.or(v.inner_rect).filter(|r| r.is_finite() && r.is_positive()), v.monitor_size)
        });
        let work = work_area(parent, scale).or(parent);
        let mut size = desired;
        if let Some(work) = work {
            let child = fit(parent, work, desired, minimum, builder.decorations != Some(false));
            builder = builder.with_position(child.min);
            size = child.size();
            placement = Some((child, scale));
        } else if let Some(screen) = monitor {
            size = desired.min(screen * 0.9);
        }
        builder = builder.with_inner_size(size).with_min_inner_size(minimum.min(size));
    }
    ctx.show_viewport_immediate(id, builder, |ui, class| {
        // winit can initially use the primary monitor's DPI for a new window.
        // Correct the destination in physical pixels once, before the user moves it.
        if class != ViewportClass::EmbeddedWindow
            && let Some((child, scale)) = placement.take()
        {
            let ratio = scale / ui.ctx().pixels_per_point();
            if (ratio - 1.0).abs() > 0.001 {
                ui.ctx().send_viewport_cmd(ViewportCommand::OuterPosition(child.min * ratio));
                ui.ctx().send_viewport_cmd(ViewportCommand::InnerSize(child.size() * ratio));
            }
        }
        draw(ui, class);
    });
}

fn fit(parent: Option<Rect>, work: Rect, desired: Vec2, minimum: Vec2, decorated: bool) -> Rect {
    // Native title bar and resize borders occupy space outside the requested client area.
    let frame = if decorated { vec2(20., 48.) } else { Vec2::ZERO };
    let free = (work.size() - frame).max(Vec2::splat(1.));
    let inset = ((free - minimum) * 0.5).clamp(Vec2::ZERO, Vec2::splat(12.));
    let size = desired.max(minimum).min(free - inset * 2.);
    let at = parent.unwrap_or(work).center() - (size + frame) * 0.5;
    let low = work.min + inset;
    let high = (work.max - inset - size - frame).max(low);
    Rect::from_min_size(at.clamp(low, high), size)
}

#[cfg(not(windows))]
fn work_area(_: Option<Rect>, _: f32) -> Option<Rect> {
    None
}

#[cfg(windows)]
fn work_area(parent: Option<Rect>, scale: f32) -> Option<Rect> {
    #[repr(C)]
    #[derive(Default)]
    struct Bounds {
        left: i32,
        top: i32,
        right: i32,
        bottom: i32,
    }
    #[repr(C)]
    #[derive(Default)]
    struct MonitorInfo {
        size: u32,
        monitor: Bounds,
        work: Bounds,
        flags: u32,
    }
    #[link(name = "user32")]
    unsafe extern "system" {
        fn MonitorFromRect(rect: *const Bounds, flags: u32) -> isize;
        fn GetMonitorInfoW(monitor: isize, info: *mut MonitorInfo) -> i32;
    }
    const MONITOR_DEFAULTTONEAREST: u32 = 2;
    let rect = parent.unwrap_or(Rect::from_min_size(egui::Pos2::ZERO, Vec2::splat(1.)));
    let px = |v: f32| (v * scale).round() as i32;
    let bounds = Bounds { left: px(rect.left()), top: px(rect.top()), right: px(rect.right()), bottom: px(rect.bottom()) };
    let mut info = MonitorInfo { size: size_of::<MonitorInfo>() as u32, ..Default::default() };
    // SAFETY: RECT and MONITORINFO have the Win32 C layout. Both buffers live for the calls.
    unsafe {
        let monitor = MonitorFromRect(&bounds, MONITOR_DEFAULTTONEAREST);
        if monitor == 0 || GetMonitorInfoW(monitor, &mut info) == 0 {
            return None;
        }
    }
    let b = info.work;
    let point = |x, y| egui::pos2(x as f32 / scale, y as f32 / scale);
    let area = Rect::from_min_max(point(b.left, b.top), point(b.right, b.bottom));
    (area.is_finite() && area.is_positive()).then_some(area)
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::pos2;

    fn editor(parent: Rect, work: Rect) -> Rect {
        fit(Some(parent), work, vec2(1280., 800.), vec2(640., 360.), false)
    }

    #[test]
    fn scaled_desktop_with_taskbar_fits_even_when_workspace_is_maximised() {
        let work = Rect::from_min_size(pos2(0., 0.), vec2(1920., 1152.) / 1.5);
        assert_eq!(editor(work.expand(8.), work), work.shrink(12.));
    }

    #[test]
    fn offset_monitor_and_partly_offscreen_workspace() {
        let work = Rect::from_min_size(pos2(-2016., -80.), vec2(2016., 1200.));
        let parent = Rect::from_min_size(pos2(-2240., -200.), vec2(1100., 800.));
        let child = editor(parent, work);
        assert_eq!(child.min, work.min + vec2(12., 12.));
        assert_eq!(child.size(), vec2(1280., 800.));
        assert_eq!(editor(work, work).center(), work.center());
    }

    #[test]
    fn a_small_work_area_limits_even_the_minimum_and_leaves_space_for_native_borders() {
        let work = Rect::from_min_size(pos2(2560., 42.), vec2(600., 360.));
        assert_eq!(editor(work, work), work);
        let child = fit(None, work, vec2(1000., 800.), vec2(420., 250.), true);
        assert!(work.contains_rect(child));
        assert!(child.bottom() + 48. <= work.bottom());
    }
}
