//! What the editor is drawing with. The window is drawn through Direct3D 12 (or
//! the platform's equivalent). On a Windows computer whose graphics card has no
//! Direct3D 12 (a virtual machine, an older card) it is drawn with OpenGL
//! instead; with neither, a software renderer draws on the processor, which is
//! slow. The editor finds out at start, says so, and then redraws less often.

use std::time::Duration;

/// The graphics adapter the window is drawn with.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Drawing {
    /// The adapter's own name, such as "NVIDIA GeForce RTX 3060" or "Microsoft Basic Render Driver".
    pub adapter: String,
    /// The interface used, such as "Dx12".
    pub backend: String,
    /// Drawn on the processor: no working 3D graphics was found.
    pub software: bool,
}

/// The least time between two frames in low performance mode (which drawing in
/// software turns on unless the user said otherwise): about 30 a second. More
/// would only keep the processor busy.
pub const SOFTWARE_FRAME: Duration = Duration::from_millis(33);

/// Shown at start and in Help > About when the editor draws in software.
pub const SOFTWARE_NOTE: &str = "No working 3D graphics was found on this computer (neither Direct3D 12 nor OpenGL), so the editor draws in software \
     and will be slow. A newer graphics driver may help.";

impl Drawing {
    pub fn of(info: &eframe::wgpu::AdapterInfo) -> Self {
        Self::new(&info.name, &format!("{:?}", info.backend), info.device_type == eframe::wgpu::DeviceType::Cpu)
    }

    /// Drawn with OpenGL by the renderer of this name.
    pub fn of_gl(renderer: &str) -> Self {
        Self::new(renderer, OPENGL, gl_is_software(renderer))
    }

    pub fn new(adapter: &str, backend: &str, software: bool) -> Self {
        Self { adapter: adapter.trim().to_string(), backend: backend.to_string(), software }
    }

    /// Drawn with OpenGL rather than the usual renderer.
    pub fn is_opengl(&self) -> bool {
        self.backend == OPENGL
    }

    /// One line for Help > About.
    pub fn line(&self) -> String {
        let name = if self.adapter.is_empty() { "Unnamed adapter" } else { &self.adapter };
        if self.software { format!("In software ({name}, {})", self.backend) } else { format!("{name} ({})", self.backend) }
    }
}

const OPENGL: &str = "OpenGL";

/// Which renderer draws the window.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Route {
    /// The usual one: Direct3D 12 on Windows, the platform's own elsewhere.
    Usual,
    /// OpenGL: for a graphics card with no Direct3D 12, where the usual renderer
    /// would draw in software. In VMware (tried 2026-12-13) it used a few percent
    /// of the processor where software drawing used most of it.
    OpenGl,
}

/// Set to `d3d12` or `opengl` to choose the renderer by hand.
pub const ROUTE_VAR: &str = "LLANDOWEDITOR_DRAW";

/// The value of [`ROUTE_VAR`] that keeps the usual renderer.
pub const USUAL: &str = "d3d12";

/// The renderer to start with. `chosen` is [`ROUTE_VAR`]'s value, which decides when
/// it is set. Left unset, OpenGL is used only where no graphics card offers Direct3D 12.
#[cfg(any(windows, test))]
pub fn route_for(chosen: Option<&str>, d3d12_card: impl FnOnce() -> bool) -> Route {
    match chosen.map(|c| c.trim().to_ascii_lowercase()).as_deref() {
        Some("opengl") => Route::OpenGl,
        Some(c) if !c.is_empty() => Route::Usual,
        _ if d3d12_card() => Route::Usual,
        _ => Route::OpenGl,
    }
}

/// The renderer to start with on this computer.
pub fn route() -> Route {
    #[cfg(windows)]
    return route_for(std::env::var(ROUTE_VAR).ok().as_deref(), d3d12_card);
    #[cfg(not(windows))]
    Route::Usual
}

/// Whether a graphics card here offers Direct3D 12 (its software renderer does not count).
/// When that cannot be found out, the answer is yes: the usual renderer always starts.
#[cfg(windows)]
fn d3d12_card() -> bool {
    use eframe::wgpu;
    use std::future::Future as _;
    let instance = wgpu::Instance::new(wgpu::InstanceDescriptor {
        backends: wgpu::Backends::DX12,
        flags: Default::default(),
        memory_budget_thresholds: Default::default(),
        backend_options: Default::default(),
        display: None,
    });
    // Off the web the list is ready at once, so one poll gets it.
    let listing = std::pin::pin!(instance.enumerate_adapters(wgpu::Backends::DX12));
    match listing.poll(&mut std::task::Context::from_waker(std::task::Waker::noop())) {
        std::task::Poll::Ready(adapters) => adapters.iter().any(|a| a.get_info().device_type != wgpu::DeviceType::Cpu),
        std::task::Poll::Pending => true,
    }
}

/// Whether this point of the desktop, in screen pixels, is on a screen that is
/// connected now. A window kept on a screen since unplugged would open out of sight.
pub fn on_a_screen(point: [i32; 2]) -> bool {
    #[cfg(windows)]
    {
        #[repr(C)]
        struct Point {
            x: i32,
            y: i32,
        }
        #[link(name = "user32")]
        unsafe extern "system" {
            fn MonitorFromPoint(point: Point, flags: u32) -> isize;
        }
        const MONITOR_DEFAULTTONULL: u32 = 0;
        // SAFETY: a plain query taking its arguments by value.
        let screen = unsafe { MonitorFromPoint(Point { x: point[0], y: point[1] }, MONITOR_DEFAULTTONULL) };
        screen != 0
    }
    #[cfg(not(windows))]
    {
        let _ = point;
        true
    }
}

/// Makes every borderless window of the editor drawable with OpenGL. Call it once a
/// frame when drawing with OpenGL: it is cheap, and windows opened since are picked up.
///
/// For a window without a title bar, the windowing library moves the drawing area one
/// pixel down, past the bottom edge of the window, to keep the window's drop shadow.
/// Direct3D draws into that; VMware's OpenGL driver shows nothing at all, a black
/// window (found 2026-12-13). Here the drawing area is kept exactly on the window
/// instead, at the cost of the shadow.
pub fn fit_borderless_windows() {
    #[cfg(windows)]
    borderless::fit_all();
}

#[cfg(windows)]
mod borderless {
    use std::cell::RefCell;
    use std::collections::HashSet;

    type Hwnd = isize;
    type SubclassProc = unsafe extern "system" fn(Hwnd, u32, usize, isize, usize, usize) -> isize;

    #[link(name = "comctl32")]
    unsafe extern "system" {
        fn SetWindowSubclass(hwnd: Hwnd, proc_: SubclassProc, id: usize, data: usize) -> i32;
        fn RemoveWindowSubclass(hwnd: Hwnd, proc_: SubclassProc, id: usize) -> i32;
        fn DefSubclassProc(hwnd: Hwnd, msg: u32, w: usize, l: isize) -> isize;
    }
    #[link(name = "user32")]
    unsafe extern "system" {
        fn EnumThreadWindows(thread: u32, each: unsafe extern "system" fn(Hwnd, isize) -> i32, data: isize) -> i32;
        fn GetClassNameW(hwnd: Hwnd, name: *mut u16, max: i32) -> i32;
        fn GetWindowRect(hwnd: Hwnd, rect: *mut Rect) -> i32;
        fn GetClientRect(hwnd: Hwnd, rect: *mut Rect) -> i32;
        fn IsZoomed(hwnd: Hwnd) -> i32;
        fn IsIconic(hwnd: Hwnd) -> i32;
        fn SetWindowPos(hwnd: Hwnd, after: Hwnd, x: i32, y: i32, cx: i32, cy: i32, flags: u32) -> i32;
    }
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetCurrentThreadId() -> u32;
    }

    const WM_NCDESTROY: u32 = 0x0082;
    const WM_NCCALCSIZE: u32 = 0x0083;

    #[repr(C)]
    #[derive(Default)]
    struct Rect {
        left: i32,
        top: i32,
        right: i32,
        bottom: i32,
    }
    /// SWP_NOSIZE | SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED:
    /// nothing about the window changes but its frame is worked out again.
    const FRAME_ONLY: u32 = 0x0001 | 0x0002 | 0x0004 | 0x0010 | 0x0020;
    /// Names this subclass among any others on the window ("LE").
    const ID: usize = 0x4C45;
    /// The window class of every window the windowing library (winit) makes.
    const CLASS: &str = "Window Class";

    thread_local! {
        /// The windows already looked at, fitted or not. All windows belong to the main thread.
        static SEEN: RefCell<HashSet<Hwnd>> = RefCell::new(HashSet::new());
    }

    pub(super) fn fit_all() {
        let mut found: Vec<Hwnd> = Vec::new();
        // SAFETY: `each` only pushes onto `found`, which outlives the call; the call
        // does not return until every window has been visited.
        unsafe { EnumThreadWindows(GetCurrentThreadId(), each, &mut found as *mut Vec<Hwnd> as isize) };
        for hwnd in found {
            // SAFETY: asking a window's state has no conditions.
            // Maximised or minimised, a window's size says nothing about its borders, and
            // maximised it is drawn rightly as it is: look again once it is restored.
            if unsafe { IsZoomed(hwnd) != 0 || IsIconic(hwnd) != 0 } {
                continue;
            }
            if SEEN.with(|seen| seen.borrow_mut().insert(hwnd)) && borderless(hwnd) {
                // SAFETY: `hwnd` is a live window of this thread, and `fit` is a subclass
                // procedure that passes on everything it does not answer.
                unsafe {
                    if SetWindowSubclass(hwnd, fit, ID, 0) != 0 {
                        SetWindowPos(hwnd, 0, 0, 0, 0, 0, FRAME_ONLY);
                    }
                }
            }
        }
    }

    unsafe extern "system" fn each(hwnd: Hwnd, found: isize) -> i32 {
        // SAFETY: `found` is the vector `fit_all` passed, alive for the whole enumeration.
        unsafe { (*(found as *mut Vec<Hwnd>)).push(hwnd) };
        1
    }

    /// One of the editor's own windows, made without a title bar. The library keeps
    /// the title bar in such a window's style and takes it away by making the drawing
    /// area as large as the window, so the sizes tell, not the style.
    fn borderless(hwnd: Hwnd) -> bool {
        let mut name = [0u16; 64];
        let (mut window, mut client) = (Rect::default(), Rect::default());
        // SAFETY: the buffer is `name.len()` long, as said, and the two rectangles are ours.
        let (len, measured) = unsafe {
            let len = GetClassNameW(hwnd, name.as_mut_ptr(), name.len() as i32).max(0) as usize;
            (len, GetWindowRect(hwnd, &mut window) != 0 && GetClientRect(hwnd, &mut client) != 0)
        };
        String::from_utf16_lossy(&name[..len.min(name.len())]) == CLASS
            && measured
            && client.right - client.left == window.right - window.left
            && client.bottom - client.top == window.bottom - window.top
    }

    unsafe extern "system" fn fit(hwnd: Hwnd, msg: u32, w: usize, l: isize, _id: usize, _data: usize) -> isize {
        // SAFETY: called by Windows with the window's own message; everything not
        // answered here goes on to the window's usual procedure.
        unsafe {
            match msg {
                // Asked which part of the window is the drawing area: all of it, as
                // proposed. Maximised, the library's own answer (the work area) stands.
                WM_NCCALCSIZE if w != 0 && IsZoomed(hwnd) == 0 => 0,
                WM_NCDESTROY => {
                    // The number may be given to a later window, which must be fitted too.
                    let _ = SEEN.try_with(|seen| seen.try_borrow_mut().map(|mut s| s.remove(&hwnd)));
                    RemoveWindowSubclass(hwnd, fit, ID);
                    DefSubclassProc(hwnd, msg, w, l)
                }
                _ => DefSubclassProc(hwnd, msg, w, l),
            }
        }
    }
}

/// Whether an OpenGL renderer of this name draws on the processor.
pub fn gl_is_software(renderer: &str) -> bool {
    let r = renderer.to_ascii_lowercase();
    ["gdi generic", "llvmpipe", "softpipe", "swiftshader", "software"].iter().any(|s| r.contains(s))
}

/// How long to wait before the next frame may start, in low performance mode,
/// given how long ago the last one started.
pub fn software_wait(since_last_frame: Duration) -> Option<Duration> {
    SOFTWARE_FRAME.checked_sub(since_last_frame).filter(|d| !d.is_zero())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_card_is_named_and_software_drawing_says_so() {
        assert_eq!(Drawing::new("NVIDIA GeForce RTX 3060 ", "Dx12", false).line(), "NVIDIA GeForce RTX 3060 (Dx12)");
        assert_eq!(Drawing::new("Microsoft Basic Render Driver", "Dx12", true).line(), "In software (Microsoft Basic Render Driver, Dx12)");
        assert_eq!(Drawing::new("", "Dx12", true).line(), "In software (Unnamed adapter, Dx12)");
    }

    #[test]
    fn opengl_is_used_when_asked_for_or_when_no_card_has_direct3d_12() {
        let (card, no_card) = (|| true, || false);
        assert_eq!(route_for(None, card), Route::Usual);
        assert_eq!(route_for(None, no_card), Route::OpenGl);
        assert_eq!(route_for(Some(""), no_card), Route::OpenGl, "an empty setting is no setting");
        assert_eq!(route_for(Some(" OpenGL "), card), Route::OpenGl);
        assert_eq!(route_for(Some(USUAL), no_card), Route::Usual, "the setting wins over what was found");
        assert_eq!(route_for(Some("nonsense"), no_card), Route::Usual);
        assert_eq!(route_for(Some("opengl"), || unreachable!("not looked for when the setting decides")), Route::OpenGl);
    }

    #[test]
    fn opengl_without_a_card_counts_as_software() {
        assert!(Drawing::of_gl("GDI Generic").software);
        assert!(Drawing::of_gl("llvmpipe (LLVM 15.0.7, 256 bits)").software);
        assert!(!Drawing::of_gl("SVGA3D; build: RELEASE;  LLVM;").software);
        assert_eq!(Drawing::of_gl("SVGA3D").line(), "SVGA3D (OpenGL)");
        assert!(Drawing::of_gl("SVGA3D").is_opengl());
        assert!(!Drawing::new("NVIDIA GeForce RTX 3060", "Dx12", false).is_opengl());
    }

    #[test]
    fn software_frames_are_held_to_about_thirty_a_second() {
        assert_eq!(software_wait(Duration::from_millis(3)), Some(Duration::from_millis(30)));
        assert_eq!(software_wait(Duration::from_millis(33)), None);
        assert_eq!(software_wait(Duration::from_millis(200)), None, "a slow frame is not delayed further");
    }
}
