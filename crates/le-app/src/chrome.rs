//! Editor commands for the shared Llandow title bar, ribbon and File view.
//! Each control returns the same [`Cmd`] as its keyboard shortcut.

use eframe::egui::{self, Align2, CornerRadius, FontId, Pos2, Rect, Role, Sense, Stroke, Vec2, WidgetInfo};
use le_core::selection::Mode as SelMode;
use le_core::view::{Base, DataView, Show};
use le_ui::ribbon::{self, ink, ribbon_h, small_h};
pub(crate) use le_ui::ribbon::{Ico, flat, group, icon, icon_colour, large, semibold, small, stack};

mod availability;
mod plugin_gallery;
mod quick_access;
mod window_colour;
pub(crate) use plugin_gallery::Gallery;
pub(crate) use window_colour::WindowColour;

pub(crate) use availability::Availability;

use crate::grid::{DiffStep, RightPane};
use crate::keymap::{self, Action};
use crate::theme::pal;

/// Capture the active bindings once for a toolbar or ribbon group. Leave
/// unbound actions without a shortcut badge.
pub(crate) fn key_hints(ui: &egui::Ui) -> impl Fn(Action, &str) -> String + use<> {
    let keys = keymap::get(ui.ctx());
    move |action, text| {
        let shortcut = keys.shortcut(action);
        if shortcut.is_empty() { text.to_owned() } else { format!("{text}  ({shortcut})") }
    }
}

/// The scale the title bar, ribbon and toolbars are drawn at: 1.0 at the
/// normal text size. What is painted by hand here multiplies its sizes by it.
fn k() -> f32 {
    ribbon::scale()
}

/// The Open folder tooltip names the system's file manager.
#[cfg(windows)]
const OPEN_FOLDER_TIP: &str = "Show the project's folder in Explorer";
#[cfg(target_os = "macos")]
const OPEN_FOLDER_TIP: &str = "Show the project's folder in Finder";
#[cfg(all(unix, not(target_os = "macos")))]
const OPEN_FOLDER_TIP: &str = "Show the project's folder in the file manager";

/// What a ribbon or backstage button asks the editor to do.
#[derive(Clone, Debug, PartialEq)]
pub enum Cmd {
    Projects,
    OpenFolder,
    ZoomIn,
    ZoomOut,
    ZoomReset,
    PlotZoomIn,
    PlotZoomOut,
    PlotWhole,
    SyncPosition,
    SyncOffset(i64),
    NewProject,
    NewChips,
    ImportProject,
    ImportFile,
    ProjectProperties,
    /// Ask the identifiers of plugins and extensions what ECU the open project's file is.
    IdentifyLocally,
    /// Close the open project and go back to the project list.
    CloseProject,
    /// Another window, for another project.
    NewWindow,
    Help,
    Shortcuts,
    /// The change list of released versions.
    WhatsNew,
    /// Help > What leaves this computer.
    Outgoing,
    /// The About window, on its About or Licence page.
    About(crate::about_ui::Page),
    /// The feedback window, on a bug report, a problem, a feature request or other feedback.
    Feedback(le_services::feedback::Kind),
    /// Panic on purpose, to try the crash report (dev-tools builds only).
    #[cfg(feature = "dev-tools")]
    TestCrash,
    /// The Colours page of the Preferences window.
    Colours,
    /// The Backup page of the Preferences window.
    Backup,
    /// The Plugins window (SPEC3 EXT-2).
    Plugins,
    Agent,
    ShowPlugin(crate::services::plugins::PluginKey),
    PluginTool(crate::services::plugins::CommandKey),
    InstallPlugin,
    RescanPlugins,
    DetectMaps,
    ScanSettings,
    /// The Preferences window.
    Preferences,
    /// The command palette (`Ctrl+Shift+P`).
    Palette,
    /// Open a project from the recent list.
    OpenRecent(std::path::PathBuf),
    Exit,
    Undo,
    Redo,
    Copy,
    Paste,
    Change,
    EditBytes,
    GoTo,
    Find,
    /// Show or hide the Text strings window.
    TextStrings,
    FindSelection,
    DiffList,
    /// Show only the hex view's rows that hold a difference.
    DiffRows,
    /// Every row again, whatever filtered them.
    AllRows,
    Diff(DiffStep),
    /// The difference steps stop at differences from the Original only (`true`), or from the reference in use.
    StepsOriginalOnly(bool),
    /// Hide the differences from the reference for a while (`true`), or show them again.
    PauseReference(bool),
    /// Cell width in bytes, and whether it is a float.
    Width(usize, bool),
    HiLo(bool),
    Signed,
    Base(Base),
    Show(Show),
    ViewProperties,
    Columns(usize),
    ResetOrigin,
    RightPane(RightPane),
    BarsFit,
    /// Draw likely program code paler, or as the rest.
    FadeCode,
    /// Tint the cells by value, or not.
    ShadeValues,
    /// Draw what the checksum blocks cover, or not.
    ChecksumCoverage,
    Plot,
    PlotFit,
    /// Show the file twice, one pane above the other, or once again.
    SplitView,
    /// Make the other pane of the split view the active one.
    OtherPane,
    /// Show or hide the Overview window.
    Overview,
    /// Show or hide the data inspector panel.
    DataInspector,
    /// Show or hide the History window: the undo steps, and a jump to any of them.
    History,
    MapList,
    /// The Item summary window: every map's place, stored and shown value.
    ItemSummary,
    /// The Patches window: definition patches to apply or remove.
    Patches,
    /// The Map manager: packs, languages and definitions on their own.
    MapManager,
    Analyser,
    OpenLog,
    DefineMap,
    /// Look at the selected bytes as a table and its graphs.
    PreviewSelection,
    ImportMapList,
    /// Projects of the library whose Original is close to this one's, to take their maps from.
    SimilarProjectMaps,
    /// Definitions of the definitions folder that were made for this project's file.
    FileDefinitions,
    SaveVersion,
    Versions,
    /// The "Compare with…" window: a version of this or another project.
    CompareWith,
    /// The table of maps across two to eight versions or projects.
    CompareSeveral,
    /// Move the working copy to this version (by ID), keeping the place,
    /// the view and the open maps.
    WorkFromVersion(String),
    /// Open this version in its own hex window, or focus the existing one.
    OpenVersionWindow(String),
    /// Compare side by side with this version of this project (by ID).
    CompareVersion(String),
    /// Stop the comparison this window is in: against the Original again.
    StopComparing,
    /// The maps view of the comparison.
    CompareMaps,
    /// Show the compare window again.
    CompareWindow,
    ExportFile,
    /// Write the whole project as one `.ltpack` file, to send to someone.
    SaveAsOneFile,
    /// The Checksums window: blocks, Verify and Correct.
    Checksums,
    /// Read the saved report for the active working image without a service.
    SavedDtcTable,
    /// The Change report window: a PDF of what changed from the Original.
    ChangeReport,
    /// The rows or the selection of the hex view, to the printer or a PDF.
    PrintHex,
    /// The Memory explorer: every memory, its regions and mirror ranges.
    MemoryExplorer,
    /// Choose what is pinned to the project's own toolbar.
    ProjectToolbar,
    /// Check the working image before it is exported or saved.
    Preflight,
    /// The Memory explorer on its mirror ranges.
    MirrorReview,
    /// The Workspace's saved window sessions.
    Sessions,
    /// The online DTC tables window.
    DtcTables,
    /// Turn a flash container into binaries, online.
    OpenContainer,
    SelectionMode(SelMode),
    SelectChanges,
    ClearSelection,
    SaveSelection,
    LoadSelection,
    /// Show or hide the notes list.
    Notes,
    /// A note at the cursor or over the selection.
    AddNote,
    /// Set or clear a bookmark at the cursor.
    Bookmark,
    /// Show or hide the bookmarks list.
    Bookmarks,
    /// The next (`true`) or previous bookmark.
    BookmarkStep(bool),
    /// The next (`true`) or previous map.
    Map(bool),
    FollowPointer,
    /// Switch the address column between file offsets and logical addresses.
    LogicalAddresses,
    /// A selection tool of the map window in use.
    MapTable(crate::maps_ui::TableCommand),
}

/// What the chrome shows of the editor, read fresh each frame.
pub struct State {
    /// The window title: the project's name, or the app's.
    pub title: String,
    /// The editor is showing (not the launch check, start window or project list).
    pub editor: bool,
    pub managed: bool,
    pub sync_position: bool,
    pub sync_offset: i64,
    pub can_sync: bool,
    pub availability: Availability,
    pub undo: Option<String>,
    pub redo: Option<String>,
    pub view: DataView,
    pub right: RightPane,
    pub bars_fit: bool,
    pub shading: crate::grid::HexShading,
    /// The hex view shows only some of its rows.
    pub row_filter: bool,
    /// The difference steps stop at differences from the Original only.
    pub steps_original_only: bool,
    /// The reference is paused: no differences are shown.
    pub reference_paused: bool,
    pub show_plot: bool,
    pub plot_fit: bool,
    /// The file is shown twice (Split view).
    pub split: bool,
    pub map_list: bool,
    pub item_summary: bool,
    pub patches: bool,
    pub map_manager: bool,
    /// The Overview window is open.
    pub overview: bool,
    /// The data inspector panel is shown.
    pub data_inspector: bool,
    /// The History window is open.
    pub history: bool,
    pub selection: SelMode,
    pub columns: usize,
    /// Rows start somewhere other than a multiple of the row: the start, to reset it.
    pub origin: Option<usize>,
    /// Shown small on the title bar's right: read-only, identification.
    pub notes: Vec<(String, bool)>,
    /// The hex view's zoom, 1.0 = normal.
    pub zoom: f32,
    /// The 2D view shows the whole file.
    pub plot_all: bool,
    /// The project's versions, oldest first.
    pub versions: Vec<VersionRow>,
    pub gallery: Gallery,
    /// The account extension offering online tools, by name; `None` hides them.
    pub online_services: Option<String>,
}

/// One version as the Project tab lists it.
#[derive(Clone, Debug, Default)]
pub struct VersionRow {
    pub id: String,
    pub name: String,
    pub created: String,
    pub notes: String,
    /// It is the Original that differences are measured against.
    pub original: bool,
    /// The working copy sits on it.
    pub base: bool,
    /// The compare workspace shows it beside the working copy.
    pub compared: bool,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash)]
pub enum Tab {
    Project,
    OtherProjects,
    Plugins,
    PluginTools,
    View,
    Maps,
    Compare,
    Help,
}

// The same tabs in the same order however the editor was opened. A Workspace
// editor leaves out only Other projects: Workspace owns project navigation.
const TABS: [(Tab, &str); 8] = [
    (Tab::Project, "Project"),
    (Tab::View, "Hex view"),
    (Tab::OtherProjects, "Other projects"),
    (Tab::Maps, "Maps"),
    (Tab::Compare, "Compare"),
    (Tab::Plugins, "Plugins"),
    (Tab::PluginTools, "Plugin tools"),
    (Tab::Help, "Help"),
];

pub struct Chrome {
    pub(crate) window_colour: WindowColour,
    pub tab: Tab,
    /// Only the tabs show; a tab click brings the ribbon back.
    pub collapsed: bool,
    /// File is open: the backstage covers the editor.
    pub backstage: bool,
    /// Offer plugin management on unlocked start and browser screens.
    pub show_management: bool,
    /// Projects opened lately, newest first, for the backstage.
    pub recent: Vec<std::path::PathBuf>,
}

impl Default for Chrome {
    fn default() -> Self {
        Self {
            window_colour: WindowColour::default(),
            tab: Tab::View,
            collapsed: false,
            backstage: false,
            show_management: false,
            recent: Vec::new(),
        }
    }
}

/// The byte order as one toggle: the HL and LH icons side by side, the one in
/// use filled, and its name after them. A click swaps to the other.
pub(crate) fn byte_order(ui: &mut egui::Ui, hilo: bool, enabled: bool) -> bool {
    let hint = key_hints(ui);
    let tip = if hilo {
        "HiLo: Motorola, high byte first. Click for LoHi (Intel)"
    } else {
        "LoHi: Intel, low byte first. Click for HiLo (Motorola)"
    };
    pair_toggle(ui, "Byte order", ["HL", "LH"], hilo, ["HiLo", "LoHi"], &hint(Action::SwapByteOrder, tip), enabled)
}

/// What a click on the Current or Original toggle shows next. From a
/// difference view it is the current values, which is what its label reads.
pub(crate) fn after_current_original(show: Show) -> Show {
    if show == Show::Current { Show::Original } else { Show::Current }
}

/// Current and Original as one toggle, as WinOLS has it: the values shown are
/// either the working copy's or the original file's, and a click swaps them.
/// Neither badge is lit while a difference view is showing.
pub(crate) fn current_original(ui: &mut egui::Ui, show: Show, enabled: bool) -> bool {
    let hint = key_hints(ui);
    let original = show == Show::Original;
    let lit = matches!(show, Show::Current | Show::Original);
    let tip = match show {
        Show::Original => "Showing the original file's values. Click for the current values",
        Show::Current => "Showing the current values. Click for the original file's values",
        _ => "Showing differences. Click for the current values",
    };
    let mut tip = hint(Action::ShowOriginal, tip);
    // The keys that show something else only while they are held.
    let keys = keymap::get(ui.ctx());
    for (action, what) in [(Action::PeekOriginal, "the original"), (Action::PeekDifference, "the difference")] {
        let key = keys.shortcut(action);
        if !key.is_empty() {
            tip.push_str(&format!("\nHold {key} to look at {what}"));
        }
    }
    pair_toggle_lit(ui, "Current or original", ["C", "O"], !original, lit, ["Current", "Original"], &tip, enabled)
}

/// Two badges side by side, the one in use filled, and its label after them.
fn pair_toggle(ui: &mut egui::Ui, name: &str, badges: [&str; 2], first: bool, labels: [&str; 2], tip: &str, enabled: bool) -> bool {
    pair_toggle_lit(ui, name, badges, first, true, labels, tip, enabled)
}

#[allow(clippy::too_many_arguments)]
fn pair_toggle_lit(
    ui: &mut egui::Ui,
    name: &str,
    badges: [&str; 2],
    first: bool,
    any_lit: bool,
    labels: [&str; 2],
    tip: &str,
    enabled: bool,
) -> bool {
    let k = k();
    let font = FontId::proportional(10.5 * k);
    let label = if first { labels[0] } else { labels[1] };
    let text_w = labels.iter().map(|l| ui.painter().layout_no_wrap(l.to_string(), font.clone(), pal().ink).size().x).fold(0.0, f32::max);
    let (resp, rect) = flat(ui, Vec2::new(text_w + 44.0 * k, small_h()), false, enabled, name);
    let p = ui.painter();
    for (i, (badge, on)) in [(badges[0], first && any_lit), (badges[1], !first && any_lit)].into_iter().enumerate() {
        let r =
            Rect::from_center_size(rect.left_center() + Vec2::new((10.0 + i as f32 * 17.0) * k, 0.0), Vec2::new(16.0 * k, small_h() - 1.0));
        let lit = on && enabled;
        if lit {
            p.rect_filled(r, CornerRadius::same(3), pal().accent);
        } else {
            p.rect_stroke(r, CornerRadius::same(3), Stroke::new(1.0, pal().line), egui::StrokeKind::Inside);
        }
        let colour = if lit { pal().on_accent } else { pal().muted.gamma_multiply(if enabled { 1.0 } else { 0.6 }) };
        p.text(r.center(), Align2::CENTER_CENTER, badge, semibold(8.5 * k), colour);
    }
    p.text(rect.left_center() + Vec2::new(39.0 * k, 0.0), Align2::LEFT_CENTER, label, font, ink(enabled));
    resp.on_hover_text(tip).clicked()
}

// Take the command once so the enabled state and click always refer to
// the same action, even when a ribbon group is rearranged.
impl State {
    fn large(&self, ui: &mut egui::Ui, out: &mut Vec<Cmd>, cmd: Cmd, glyph: char, label: &str, tip: &str, checked: bool) {
        let enabled = self.availability.allows(&cmd);
        if large(ui, glyph, label, tip, checked, enabled) && enabled {
            out.push(cmd);
        }
    }

    fn small(&self, ui: &mut egui::Ui, out: &mut Vec<Cmd>, cmd: Cmd, glyph: char, label: &str, tip: &str, checked: bool) {
        let enabled = self.availability.allows(&cmd);
        if small(ui, glyph, label, tip, checked, enabled) && enabled {
            out.push(cmd);
        }
    }

    fn tool(&self, ui: &mut egui::Ui, out: &mut Vec<Cmd>, cmd: Cmd, glyph: char, name: &str, tip: &str) {
        let enabled = self.availability.allows(&cmd);
        let (resp, rect) = flat(ui, Vec2::new(26.0, 22.0) * k(), false, enabled, name);
        ribbon::paint_icon(ui, rect.center(), glyph, 12.0 * k(), icon_colour(enabled));
        if resp.on_hover_text(tip).clicked() && enabled {
            out.push(cmd);
        }
    }
}

/// Toolbar pictures the icon font has no glyph for.
#[derive(Clone, Copy)]
enum Drawn {
    /// The magnifier over a marked run of cells.
    FindSelection,
    /// A chevron against a bar: the first or last of a list.
    First,
    Last,
    Text(&'static str),
    /// A page marker: a ribbon with a notch cut into its foot.
    Bookmark,
}

impl State {
    fn tool_drawn(&self, ui: &mut egui::Ui, out: &mut Vec<Cmd>, cmd: Cmd, picture: Drawn, name: &str, tip: &str) {
        let enabled = self.availability.allows(&cmd);
        let k = k();
        let (resp, rect) = flat(ui, Vec2::new(26.0, 22.0) * k, false, enabled, name);
        let colour = icon_colour(enabled);
        let c = rect.center();
        match picture {
            Drawn::Text(text) => {
                ui.painter().text(c, Align2::CENTER_CENTER, text, semibold(12.0 * k), colour);
            }
            Drawn::Bookmark => {
                let (w, h) = (4.5 * k, 6.5 * k);
                let outline = [(-w, -h), (w, -h), (w, h), (0.0, h - 3.5 * k), (-w, h)].map(|(x, y)| c + Vec2::new(x, y));
                ui.painter().add(egui::Shape::closed_line(outline.to_vec(), Stroke::new(1.3, colour)));
            }
            Drawn::FindSelection => {
                let frame = Rect::from_center_size(c, Vec2::new(18.0, 14.0) * k);
                ui.painter().rect_stroke(
                    frame,
                    CornerRadius::same(2),
                    Stroke::new(1.0, colour.gamma_multiply(0.6)),
                    egui::StrokeKind::Inside,
                );
                ribbon::paint_icon(ui, c, icon::FIND, 9.0 * k, colour);
            }
            Drawn::First | Drawn::Last => {
                let first = matches!(picture, Drawn::First);
                let (glyph, shift) = if first { (icon::UP, 1.5 * k) } else { (icon::DOWN, -1.5 * k) };
                ribbon::paint_icon(ui, c + Vec2::new(0.0, shift), glyph, 11.0 * k, colour);
                ui.painter().hline((c.x - 5.0 * k)..=(c.x + 5.0 * k), c.y - shift * 4.5, Stroke::new(1.5, colour));
            }
        }
        if resp.on_hover_text(tip).clicked() && enabled {
            out.push(cmd);
        }
    }
}

fn tool_gap(ui: &mut egui::Ui) {
    ui.add_space(4.0);
    let (r, _) = ui.allocate_exact_size(Vec2::new(1.0, 22.0 * k()), Sense::hover());
    ui.painter().vline(r.center().x, (r.top() + 4.0)..=(r.bottom() - 4.0), Stroke::new(1.0, pal().line));
    ui.add_space(4.0);
}

/// A muted caption before a group of tools, where the window has room for it.
fn tool_caption(ui: &mut egui::Ui, show: bool, text: &str) {
    if show {
        // Painted, not a label: a caption is not something to click or to find by name.
        let galley = ui.painter().layout_no_wrap(text.to_owned(), FontId::proportional(10.5 * k()), pal().muted);
        let (rect, _) = ui.allocate_exact_size(Vec2::new(galley.size().x + 5.0, 22.0 * k()), Sense::hover());
        ui.painter().galley(Pos2::new(rect.left() + 2.0, rect.center().y - galley.size().y / 2.0), galley, pal().muted);
    }
}

/// The toolbar under the hex view: what one reaches for while editing the
/// bytes, so the ribbon can stay on another tab. Undo and Redo are on the
/// title bar.
pub fn hex_toolbar(ui: &mut egui::Ui, st: &State) -> Vec<Cmd> {
    let hint = key_hints(ui);
    let mut out = Vec::new();
    egui::Panel::bottom("hex-tools")
        .resizable(false)
        .frame(egui::Frame::new().fill(pal().band).inner_margin(egui::Margin::symmetric(6, 2)))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing = Vec2::new(1.0, 0.0);
                // The title bar keeps these actions even in a small window.
                // Larger text needs the same room in proportion.
                let room_for_shortcuts = ui.available_width() >= 720.0 * k();
                let captions = ui.available_width() >= 900.0 * k();
                tool_caption(ui, captions, "Edit");
                st.tool(ui, &mut out, Cmd::EditBytes, icon::EDIT, "Edit bytes", "Type over bytes in 8-bit hex  (Enter)");
                st.tool(
                    ui,
                    &mut out,
                    Cmd::Change,
                    icon::CALC,
                    "Change",
                    &hint(Action::ChangeSet, "Set, add, change by percent, round or limit the selection or cursor cell"),
                );
                tool_gap(ui);
                tool_caption(ui, captions, "Go");
                if room_for_shortcuts {
                    st.tool(ui, &mut out, Cmd::GoTo, icon::GOTO, "Go to", &hint(Action::GoTo, "Go to an address"));
                    st.tool(ui, &mut out, Cmd::Find, icon::FIND, "Find", &hint(Action::Find, "Find and replace"));
                }
                st.tool_drawn(
                    ui,
                    &mut out,
                    Cmd::FindSelection,
                    Drawn::FindSelection,
                    "Find selection",
                    &hint(Action::FindSelection, "Find the selected bytes"),
                );
                if room_for_shortcuts {
                    st.tool_drawn(
                        ui,
                        &mut out,
                        Cmd::TextStrings,
                        Drawn::Text("Aa"),
                        "Text strings",
                        "List every run of readable text in this memory",
                    );
                }
                st.tool(
                    ui,
                    &mut out,
                    Cmd::FollowPointer,
                    icon::OPEN,
                    "Follow pointer",
                    "Go to the address in the cursor cell (16 or 32-bit)  (F12)",
                );
                st.tool_drawn(
                    ui,
                    &mut out,
                    Cmd::LogicalAddresses,
                    Drawn::Text("@"),
                    "Logical addresses",
                    "Show logical addresses or file offsets in the address column  (Ctrl+Shift+A)",
                );
                tool_gap(ui);
                tool_caption(ui, captions, "Maps");
                st.tool(ui, &mut out, Cmd::Map(false), icon::UP, "Previous map", "Previous map  (Alt+↑)");
                st.tool(ui, &mut out, Cmd::Map(true), icon::DOWN, "Next map", "Next map  (Alt+↓)");
                tool_gap(ui);
                tool_caption(ui, true, "Differences");
                st.tool_drawn(
                    ui,
                    &mut out,
                    Cmd::Diff(DiffStep::First),
                    Drawn::First,
                    "First difference",
                    &hint(Action::DiffFirst, "First difference"),
                );
                st.tool(
                    ui,
                    &mut out,
                    Cmd::Diff(DiffStep::Prev),
                    icon::BACK,
                    "Previous difference",
                    &hint(Action::DiffPrevious, "Previous difference"),
                );
                st.tool(ui, &mut out, Cmd::Diff(DiffStep::Next), icon::NEXT, "Next difference", &hint(Action::DiffNext, "Next difference"));
                st.tool_drawn(
                    ui,
                    &mut out,
                    Cmd::Diff(DiffStep::Last),
                    Drawn::Last,
                    "Last difference",
                    &hint(Action::DiffLast, "Last difference"),
                );
                reference::steps_tool(ui, st, &mut out);
                st.tool(ui, &mut out, Cmd::DiffList, icon::DIFF, "Differences list", &hint(Action::Differences, "Every change"));
                if st.row_filter {
                    st.tool(
                        ui,
                        &mut out,
                        Cmd::AllRows,
                        icon::LIST,
                        "Show all rows",
                        "The hex view shows only some rows. Click for every row",
                    );
                } else {
                    st.tool(
                        ui,
                        &mut out,
                        Cmd::DiffRows,
                        icon::TABLE,
                        "Only rows with differences",
                        "Show only the rows that differ from the original, or from the reference in use",
                    );
                }
                tool_gap(ui);
                tool_caption(ui, captions, "Notes");
                st.tool(ui, &mut out, Cmd::Notes, icon::DOCUMENT, "Notes", "Every note and marker  (Ctrl+Shift+L)");
                st.tool(ui, &mut out, Cmd::AddNote, icon::ADD, "Add note", "A note at the cursor or over the selection  (Ctrl+Shift+N)");
                if captions {
                    st.tool_drawn(
                        ui,
                        &mut out,
                        Cmd::Bookmark,
                        Drawn::Bookmark,
                        "Bookmark",
                        "Set or clear a bookmark at the cursor  (Ctrl+F2)",
                    );
                    st.tool(
                        ui,
                        &mut out,
                        Cmd::Bookmarks,
                        icon::LIST,
                        "Bookmarks",
                        "Every bookmark: go to it, rename it, delete it  (Ctrl+Shift+B)",
                    );
                }
                tool_gap(ui);
                reference::pause_tool(ui, st, &mut out);
                if current_original(ui, st.view.show, true) {
                    out.push(Cmd::Show(after_current_original(st.view.show)));
                }
            });
        });
    out
}

/// A cell-width command drawn as what it does, with no label: the bit count
/// over four byte boxes, joined into one cell per 1, 2 or 4 bytes. Float has
/// one 4-byte cell under a decimal number. `name` is for screen readers and tests.
pub(crate) fn width_button(ui: &mut egui::Ui, name: &str, bytes: usize, float: bool, tip: &str, checked: bool, enabled: bool) -> bool {
    let k = k();
    let (resp, rect) = flat(ui, Vec2::new(if float { 38.0 } else { 30.0 } * k, ribbon_h()), checked, enabled, name);
    let colour = icon_colour(enabled);
    let p = ui.painter();
    let number = if float { "Float".to_string() } else { (bytes * 8).to_string() };
    p.text(rect.center_top() + Vec2::new(0.0, 13.0 * k), Align2::CENTER_CENTER, number, semibold(11.5 * k), ink(enabled));
    // Four bytes, 5 px each at the normal size, under the number.
    let (bw, bh, gap) = (5.0 * k, 7.0 * k, 1.5 * k);
    let total = 4.0 * bw + 3.0 * gap;
    let top = rect.top() + 24.0 * k;
    let left = rect.center().x - total / 2.0;
    for cell in 0..(4 / bytes) {
        let x0 = left + (cell * bytes) as f32 * (bw + gap);
        let w = bytes as f32 * bw + (bytes - 1) as f32 * gap;
        let r = Rect::from_min_size(Pos2::new(x0, top), Vec2::new(w, bh));
        p.rect_filled(r, CornerRadius::ZERO, colour.gamma_multiply(if checked { 0.45 } else { 0.25 }));
        p.rect_stroke(r, CornerRadius::ZERO, Stroke::new(1.0, colour), egui::StrokeKind::Inside);
        // Faint lines where the bytes of one cell meet.
        for b in 1..bytes {
            let x = x0 + b as f32 * (bw + gap) - gap / 2.0;
            p.vline(x, (top + 2.0)..=(top + bh - 2.0), Stroke::new(1.0, colour.gamma_multiply(0.45)));
        }
    }
    resp.on_hover_text(tip).clicked()
}

impl Chrome {
    /// Group the editor's commands inside the common title bar and ribbon.
    pub fn show(&mut self, ui: &mut egui::Ui, st: &State) -> Vec<Cmd> {
        let mut out = Vec::new();
        let band = if st.editor { self.window_colour.band() } else { pal().band };
        let bottom = ribbon::chrome_with_band(ui, band, |ui| {
            if st.editor {
                self.window_colour.stripe(ui, ui.available_rect_before_wrap());
            }
            ribbon::title_bar(ui, &st.title, &st.notes, |ui, width, title_width| {
                if st.editor {
                    let room = if st.managed {
                        let start = ui.cursor().left();
                        let clicked = if width >= 880. * k() {
                            crate::kit::command(ui, icon::WINDOWS, "Workspace", false, true).clicked()
                        } else {
                            ribbon::quick(ui, icon::WINDOWS, "Workspace", "Show LlandowEditor Workspace", true)
                        };
                        if clicked {
                            out.push(Cmd::Projects);
                        }
                        crate::kit::divider(ui);
                        width - (ui.cursor().left() - start) * 2.
                    } else {
                        width
                    };
                    quick_access::show(ui, st, room, title_width, &mut out);
                } else if self.show_management {
                    ui.menu_button("Help", |ui| {
                        if ui.button("Plugins…").clicked() {
                            out.push(Cmd::Plugins);
                            ui.close();
                        }
                    });
                }
            });
            if st.managed {
                self.backstage = false;
                if self.tab == Tab::OtherProjects {
                    self.tab = Tab::View;
                }
            }
            if st.editor && !self.backstage {
                if self.tab == Tab::PluginTools && !st.gallery.has_tools {
                    self.tab = Tab::Plugins;
                }
                let tabs: Vec<_> = TABS
                    .iter()
                    .copied()
                    .filter(|(tab, _)| (*tab != Tab::PluginTools || st.gallery.has_tools) && (*tab != Tab::OtherProjects || !st.managed))
                    .collect();
                self.backstage = ribbon::show(ui, &mut self.tab, &mut self.collapsed, &tabs, !st.managed, |ui, tab| match tab {
                    Tab::Project => project(ui, st, &mut out),
                    Tab::OtherProjects => other_projects(ui, st, &mut out),
                    Tab::Plugins => plugins(ui, st, &mut out),
                    Tab::PluginTools => plugin_gallery::tools(ui, &st.gallery, st.availability.has_selection, &mut out),
                    Tab::View => view(ui, st, &mut out),
                    Tab::Maps => maps(ui, st, &mut out),
                    Tab::Compare => compare(ui, st, &mut out),
                    Tab::Help => help(ui, st, &mut out),
                });
            }
        });
        crate::app::placing::set_chrome_bottom(ui.ctx(), bottom);
        out
    }

    /// File: the backstage, over the whole editor below the title bar.
    pub fn backstage(&mut self, ui: &mut egui::Ui, st: &State) -> Vec<Cmd> {
        let mut out = Vec::new();
        let items: [(char, &str, Option<Cmd>); 12] = [
            (icon::BACK, "Back", None),
            (icon::PROJECT, "Projects", Some(Cmd::Projects)),
            (icon::NEW_PROJECT, "New from a file", Some(Cmd::NewProject)),
            (icon::DUAL_CHIP, "New from LOW/HIGH…", Some(Cmd::NewChips)),
            (icon::IMPORT_PROJECT, "Import project", Some(Cmd::ImportProject)),
            (icon::IMPORT, "Import file…", Some(Cmd::ImportFile)),
            (icon::INFO, "Properties", Some(Cmd::ProjectProperties)),
            (icon::CLOSE, if st.managed { "Close editor" } else { "Close project" }, Some(Cmd::CloseProject)),
            (icon::KEYBOARD, "Shortcuts", Some(Cmd::Shortcuts)),
            (icon::SETTINGS, "Preferences", Some(Cmd::Preferences)),
            (icon::SETTINGS, "", None),
            (icon::EXIT, if st.managed { "Exit LlandowEditor" } else { "Exit" }, Some(Cmd::Exit)),
        ];
        out.extend(ribbon::backstage(
            ui,
            &mut self.backstage,
            items,
            |c| st.availability.allows(c),
            |ui| {
                ribbon::backstage_info(ui, &st.title, &st.notes);
                ui.label(
                    egui::RichText::new(
                        "Draft edits are kept automatically. Save version creates a new version and leaves its parent unchanged.",
                    )
                    .color(pal().muted),
                );
                if !self.recent.is_empty() {
                    ui.add_space(24.0);
                    ui.label(egui::RichText::new("Recent").font(semibold(18.0 * k())).color(pal().ink));
                    ui.add_space(6.0);
                    for path in &self.recent {
                        let name = path.file_stem().map_or_else(|| path.display().to_string(), |s| s.to_string_lossy().into_owned());
                        let r = ui
                            .add(egui::Button::new(egui::RichText::new(&name).size(14.0 * k())).frame(false))
                            .on_hover_text(path.display().to_string());
                        if r.clicked() {
                            return Some(Cmd::OpenRecent(path.clone()));
                        }
                    }
                }
                None
            },
        ));
        out
    }
}

fn other_projects(ui: &mut egui::Ui, st: &State, out: &mut Vec<Cmd>) {
    group(ui, "Open", |ui| {
        if large(ui, icon::PROJECT, "Projects", "Browse and search all projects", false, true) {
            out.push(Cmd::Projects);
        }
        if large(ui, icon::NEW_WINDOW, "New window", "Open another project alongside this one", false, true) {
            out.push(Cmd::NewWindow);
        }
    });
    group(ui, "Create and import", |ui| {
        if large(ui, icon::NEW_PROJECT, "New from a file", "Make a new project from an ECU file", false, true) {
            out.push(Cmd::NewProject);
        }
        if large(ui, icon::DUAL_CHIP, "LOW/HIGH…", "Start a project from two raw chip files", false, true) {
            out.push(Cmd::NewChips);
        }
        if large(ui, icon::IMPORT_PROJECT, "Import project", "Bring an existing project folder into your projects list", false, true) {
            out.push(Cmd::ImportProject);
        }
        if let Some(name) = &st.online_services {
            st.large(
                ui,
                out,
                Cmd::OpenContainer,
                icon::OPEN,
                "Open container…",
                &format!("Extract files from a container with {name} to create a new project"),
                false,
            );
        }
    });
}

fn plugins(ui: &mut egui::Ui, st: &State, out: &mut Vec<Cmd>) {
    plugin_gallery::installed(ui, &st.gallery, out);
    if !st.managed {
        group(ui, "Manage", |ui| {
            if large(ui, icon::PLUGINS, "Manage plugins", "Review permissions, connect your account and run plugin commands", false, true) {
                out.push(Cmd::Plugins);
            }
            if large(ui, icon::IMPORT, "Install package…", "Choose a .ltplugin package to review before installation", false, true) {
                out.push(Cmd::InstallPlugin);
            }
            if large(ui, icon::REFRESH, "Rescan", "Read the plugins folder again", false, true) {
                out.push(Cmd::RescanPlugins);
            }
        });
    }
    group(ui, "Current file", |ui| {
        st.large(ui, out, Cmd::Agent, icon::PERSON, "Agent (MCP)", "Connect a local AI client to this project and review its edits", false);
        st.large(
            ui,
            out,
            Cmd::IdentifyLocally,
            icon::INFO,
            "Identify locally",
            "Ask installed local identifiers about the original file",
            false,
        );
    });
}

fn project(ui: &mut egui::Ui, st: &State, out: &mut Vec<Cmd>) {
    group(ui, "Project", |ui| {
        st.large(ui, out, Cmd::ProjectProperties, icon::INFO, "Properties", "Name, vehicle, engine, ECU, client and notes", false);
        stack(ui, |ui| {
            st.small(ui, out, Cmd::OpenFolder, icon::FOLDER_OPEN, "Open folder", OPEN_FOLDER_TIP, false);
            let (label, tip) = if st.managed {
                ("Close editor", "Close this window and choose what to do with any unsaved edits")
            } else {
                ("Close project", "Close this project and go back to the project list")
            };
            st.small(ui, out, Cmd::CloseProject, icon::CLOSE, label, tip, false);
        });
    });
    group(ui, "Files", |ui| {
        st.large(
            ui,
            out,
            Cmd::ImportFile,
            icon::IMPORT,
            "Import file…",
            "Use an available converter to review the file and add it as a version of the active memory",
            false,
        );
        st.large(ui, out, Cmd::ExportFile, icon::DOCUMENT, "Export file…", "Write the working copy as .bin, Intel HEX or S-record", false);
        st.large(
            ui,
            out,
            Cmd::SaveAsOneFile,
            icon::ATTACH,
            "Save as one file…",
            "Write the whole project as one .ltpack file, to send to someone or to keep",
            false,
        );
    });
    group(ui, "Versions", |ui| {
        version_menu(ui, st, out);
        st.large(
            ui,
            out,
            Cmd::SaveVersion,
            icon::SAVE,
            "Save version",
            &key_hints(ui)(Action::SaveVersion, "Create a new named version. The current saved version stays unchanged."),
            false,
        );
        st.large(
            ui,
            out,
            Cmd::Versions,
            icon::VERSIONS,
            "Versions…",
            "Open a version, compare, set as Original or import a file as a version",
            false,
        );
    });
    group(ui, "Integrity", |ui| {
        st.large(ui, out, Cmd::Checksums, icon::CHECK, "Checksums", "Checksum blocks: define, verify and correct", false);
        st.large(ui, out, Cmd::SavedDtcTable, icon::TABLE, "Saved DTC table", "View diagnostic codes saved for this image offline", false);
        if let Some(name) = &st.online_services {
            st.large(
                ui,
                out,
                Cmd::DtcTables,
                icon::WARNING,
                "DTC tables…",
                &format!("Find the DTC tables of this file and switch codes off, with {name}"),
                false,
            );
        }
    });
    group(ui, "Review", |ui| {
        st.large(
            ui,
            out,
            Cmd::ChangeReport,
            icon::NOTE,
            "Change report…",
            "Write a PDF of what changed from the Original, for the whole file or the selected ranges",
            false,
        );
        st.large(
            ui,
            out,
            Cmd::PrintHex,
            icon::NOTE,
            "Print hex view…",
            "The rows in view or the selection, to the printer or a PDF file",
            false,
        );
        st.large(
            ui,
            out,
            Cmd::MemoryExplorer,
            icon::CHIP,
            "Memory explorer…",
            "Every memory of the project, its named regions and mirror ranges",
            false,
        );
        st.large(
            ui,
            out,
            Cmd::ProjectToolbar,
            icon::ATTACH,
            "Project toolbar…",
            "Pin reviews and saved edit sequences to a toolbar kept with this project",
            false,
        );
        stack(ui, |ui| {
            st.small(
                ui,
                out,
                Cmd::Preflight,
                icon::CHECK,
                "Preflight",
                "Check the working image and its checksums before it is exported",
                false,
            );
            st.small(ui, out, Cmd::MirrorReview, icon::SWITCH, "Mirror review", "The mirror ranges of this project's memories", false);
        });
    });
}

/// One text action in a version's row. `name` says which version it is for.
fn version_action(ui: &mut egui::Ui, glyph: char, label: &str, name: String, tip: &str, enabled: bool) -> bool {
    let k = k();
    let font = FontId::proportional(11.5 * k);
    let width = ui.painter().layout_no_wrap(label.to_owned(), font.clone(), pal().ink).size().x + 26.0 * k;
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(width, 22.0 * k), if enabled { Sense::click() } else { Sense::hover() });
    resp.widget_info(|| WidgetInfo::labeled(Role::Button, enabled, &name));
    if enabled && resp.hovered() {
        ui.painter().rect_filled(rect, 3.0, pal().hover_flat);
    }
    ribbon::paint_icon(ui, rect.left_center() + Vec2::new(10.0 * k, 0.0), glyph, 10.0 * k, icon_colour(enabled));
    ui.painter().text(rect.left_center() + Vec2::new(20.0 * k, 0.0), Align2::LEFT_CENTER, label, font, ink(enabled));
    enabled && resp.on_hover_text(tip).clicked()
}

/// The working version as one button. Its menu lists every version, newest
/// first, with what can be done with each written out.
fn version_menu(ui: &mut egui::Ui, st: &State, out: &mut Vec<Cmd>) {
    let has_versions = st.availability.has_project && !st.versions.is_empty();
    let writable = st.availability.writable;
    let current = st.versions.iter().find(|v| v.base).map_or("No versions", |v| v.name.as_str());
    let k = k();
    let (resp, rect) = flat(ui, Vec2::new(176.0 * k, ribbon_h()), false, has_versions, "Working version");
    let p = ui.painter();
    p.text(rect.left_top() + Vec2::new(8.0, 5.0 * k), Align2::LEFT_TOP, "Working version", FontId::proportional(10.5 * k), pal().muted);
    p.with_clip_rect(rect.shrink2(Vec2::new(8.0, 0.0)).with_max_x(rect.right() - 22.0)).text(
        rect.left_top() + Vec2::new(8.0, 20.0 * k),
        Align2::LEFT_TOP,
        current,
        semibold(12.5 * k),
        ink(has_versions),
    );
    ribbon::paint_icon(ui, rect.right_center() + Vec2::new(-12.0, 6.0 * k), icon::DOWN, 8.0 * k, icon_colour(has_versions));
    let resp = resp.on_hover_text("Every version of this project: switch to one, compare with it or open it in its own window");
    if !has_versions {
        return;
    }
    egui::Popup::menu(&resp).show(|ui| {
        ui.set_min_width(380.0 * k);
        ui.spacing_mut().item_spacing.y = 1.0;
        for v in st.versions.iter().rev() {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 2.0;
                let mut tags = Vec::new();
                if v.original {
                    tags.push("Original");
                }
                if v.base {
                    tags.push("working");
                }
                if v.compared {
                    tags.push("compared");
                }
                let name = egui::RichText::new(&v.name).size(12.5 * k);
                let tip = if v.notes.is_empty() {
                    format!("{}\n{}", v.name, v.created)
                } else {
                    format!("{}\n{}\n{}", v.name, v.created, v.notes)
                };
                ui.add(egui::Label::new(if v.base { name.strong() } else { name }).truncate()).on_hover_text(tip);
                if !tags.is_empty() {
                    ui.label(egui::RichText::new(tags.join(" · ")).size(11.0 * k).color(pal().accent));
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if st.managed
                        && version_action(
                            ui,
                            icon::NEW_WINDOW,
                            "Open window",
                            format!("Open or show in a hex window: {}", v.name),
                            "Open this version in its own hex window, or show the one it has",
                            !v.base,
                        )
                    {
                        out.push(Cmd::OpenVersionWindow(v.id.clone()));
                    }
                    if version_action(
                        ui,
                        icon::DIFF,
                        "Compare",
                        format!("Compare with this version, side by side: {}", v.name),
                        "Compare with this version, side by side",
                        !v.compared,
                    ) {
                        out.push(Cmd::CompareVersion(v.id.clone()));
                    }
                    let switch_tip = if v.base {
                        "The working copy is on this version"
                    } else if !writable {
                        "The project is open read-only"
                    } else {
                        "Switch to this version: the working copy moves to it; the place, the view and the open maps stay"
                    };
                    if version_action(
                        ui,
                        icon::SWITCH,
                        "Switch",
                        format!("Switch to this version: {}", v.name),
                        switch_tip,
                        writable && !v.base,
                    ) {
                        out.push(Cmd::WorkFromVersion(v.id.clone()));
                    }
                });
            });
        }
    });
    ui.add_space(4.0);
}

pub(crate) mod hex_view;
pub(crate) mod reference;

fn view(ui: &mut egui::Ui, st: &State, out: &mut Vec<Cmd>) {
    let hint = key_hints(ui);
    hex_view::zoom_controls(ui, st.zoom, st.show_plot, st.plot_all, out);
    hex_view::format_controls(ui, &st.view, hex_view::Host::Editor, out);
    group(ui, "Layout", |ui| {
        ui.vertical(|ui| {
            let mut columns = st.columns;
            let columns_tip = [
                hint(Action::MoreColumns, "More columns"),
                hint(Action::FewerColumns, "Fewer columns"),
                hint(Action::DefaultLayout, "Reset to 16 columns"),
                "You can also drag the line to the right of the cells.".to_owned(),
            ]
            .join("\n");
            if crate::spin::columns(ui, &mut columns).on_hover_text(columns_tip).changed() {
                out.push(Cmd::Columns(columns));
            }
            if let Some(origin) = st.origin
                && small(
                    ui,
                    icon::SYNC,
                    &format!("Rows start at {origin:X}"),
                    &hint(Action::OriginHere, "Click to reset. Ctrl+←/→ moves the start. Set it at the cursor"),
                    true,
                    true,
                )
            {
                out.push(Cmd::ResetOrigin);
            }
        });
        stack(ui, |ui| {
            for (pane, label) in [(RightPane::Ascii, "Text"), (RightPane::Bars, "Bars"), (RightPane::None, "Nothing")] {
                if small(ui, icon::LIST, label, "What shows right of the cells", st.right == pane, true) {
                    out.push(Cmd::RightPane(pane));
                }
            }
        });
        if st.right == RightPane::Bars {
            stack(ui, |ui| {
                if small(ui, icon::CHART, "Bars fit", "Scale the bars to the values on screen", st.bars_fit, true) {
                    out.push(Cmd::BarsFit);
                }
            });
        }
    });
    if st.can_sync || st.sync_position {
        group(ui, "Windows", |ui| {
            let mut sync = st.sync_position;
            ui.vertical(|ui| {
                use crate::workspace::{SYNC_LABEL, SYNC_TIP};
                let size = 11.5 * k();
                let width = ui.painter().layout_no_wrap(SYNC_LABEL.into(), FontId::proportional(size), pal().ink).size().x;
                ui.set_width((width + 28.).max(128. * k()));
                ui.spacing_mut().item_spacing.y = 1.;
                ui.spacing_mut().interact_size.y = 18. * k();
                if ui.checkbox(&mut sync, egui::RichText::new(SYNC_LABEL).size(size)).on_hover_text(SYNC_TIP).changed() {
                    out.push(Cmd::SyncPosition);
                }
                ui.horizontal(|ui| {
                    ui.label(egui::RichText::new("Offset").size(size));
                    if let Some(offset) = crate::kit::sync_offset_field(ui, st.sync_offset) {
                        out.push(Cmd::SyncOffset(offset));
                    }
                });
            });
        });
    }
    selection(ui, st, out);
    group(ui, "Panes", |ui| {
        stack(ui, |ui| {
            if small(ui, icon::CHART, "2D view", &hint(Action::Plot, "Show or hide the 2D view"), st.show_plot, true) {
                out.push(Cmd::Plot);
            }
            st.small(ui, out, Cmd::MapList, icon::MAP, "Map list", "Show or hide the map list", st.map_list);
            if small(ui, icon::GRID, "Overview", "Show or hide a picture of the whole file, coloured by what is where", st.overview, true) {
                out.push(Cmd::Overview);
            }
        });
        stack(ui, |ui| {
            st.small(ui, out, Cmd::DataInspector, icon::TABLE, "Data inspector", crate::inspector::TIP, st.data_inspector);
            if small(ui, icon::CHART, "Fit values", "Scale the 2D view to the values in its window", st.plot_fit, st.show_plot) {
                out.push(Cmd::PlotFit);
            }
            if small(
                ui,
                icon::HISTORY,
                "History",
                "Show or hide the list of undo steps. Click a step to go back or forward to it",
                st.history,
                true,
            ) {
                out.push(Cmd::History);
            }
        });
        stack(ui, |ui| {
            let tip = "Show the file twice, one pane above the other. Each pane has its own place, selection and data view; an edit shows in both";
            if small(ui, icon::COLUMNS, "Split view", tip, st.split, true) {
                out.push(Cmd::SplitView);
            }
            if small(
                ui,
                icon::SWITCH,
                "Other pane",
                &hint(Action::OtherPane, "Make the other pane of the split view the active one"),
                false,
                st.split,
            ) {
                out.push(Cmd::OtherPane);
            }
        });
    });
    group(ui, "Shading", |ui| {
        use crate::dataview_ui::{COVERAGE, COVERAGE_TIP, FADE_CODE, FADE_CODE_TIP, SHADE_VALUES, SHADE_VALUES_TIP};
        stack(ui, |ui| {
            st.small(ui, out, Cmd::FadeCode, icon::GRID, FADE_CODE, FADE_CODE_TIP, st.shading.fade_code);
            st.small(ui, out, Cmd::ShadeValues, icon::CHART, SHADE_VALUES, SHADE_VALUES_TIP, st.shading.shade_values);
            st.small(ui, out, Cmd::ChecksumCoverage, icon::LIST, COVERAGE, COVERAGE_TIP, st.shading.checksum_coverage);
        });
    });
    reference::controls(ui, st, out);
}

/// A selection mode drawn as the cells it takes from a three by three block.
fn mode_button(ui: &mut egui::Ui, mode: SelMode, tip: &str, checked: bool) -> bool {
    let k = k();
    let font = FontId::proportional(10.5 * k);
    let label = mode.label();
    let text_w = ui.painter().layout_no_wrap(label.to_string(), font.clone(), pal().ink).size().x;
    let (resp, rect) = flat(ui, Vec2::new(text_w + 26.0 * k, small_h()), checked, true, label);
    let colour = icon_colour(true);
    let origin = rect.left_center() + Vec2::new(4.0, -5.5) * k;
    for row in 0..3 {
        for col in 0..3 {
            let on = match mode {
                SelMode::Consecutive => (row == 0 && col > 0) || row == 1 || (row == 2 && col == 0),
                SelMode::Rectangle => row > 0 && col > 0,
                SelMode::Rows => row == 1,
                SelMode::Columns => col == 1,
            };
            let cell = Rect::from_min_size(origin + Vec2::new(col as f32 * 4.0, row as f32 * 4.0) * k, Vec2::splat(3.0 * k));
            ui.painter().rect_filled(cell, CornerRadius::ZERO, if on { colour } else { colour.gamma_multiply(0.25) });
        }
    }
    ui.painter().text(rect.left_center() + Vec2::new(21.0 * k, 0.0), Align2::LEFT_CENTER, label, font, ink(true));
    resp.on_hover_text(tip).clicked()
}

fn selection(ui: &mut egui::Ui, st: &State, out: &mut Vec<Cmd>) {
    let hint = key_hints(ui);
    group(ui, "Selection", |ui| {
        for pair in [
            [(SelMode::Consecutive, "Every cell from one corner to the other"), (SelMode::Rectangle, "A block of rows and columns")],
            [(SelMode::Rows, "Whole rows"), (SelMode::Columns, "Whole columns")],
        ] {
            stack(ui, |ui| {
                for (mode, tip) in pair {
                    let tip = hint(Action::SelectionMode, &format!("{tip}. Cycle selection modes"));
                    if mode_button(ui, mode, &tip, st.selection == mode) {
                        out.push(Cmd::SelectionMode(mode));
                    }
                }
            });
        }
        stack(ui, |ui| {
            if small(
                ui,
                icon::DIFF,
                "Select changes",
                &hint(Action::SelectChanges, "Select changed cells. Repeat for increases, then decreases."),
                false,
                true,
            ) {
                out.push(Cmd::SelectChanges);
            }
            st.small(ui, out, Cmd::ClearSelection, icon::CLOSE, "Clear", &hint(Action::ClearSelection, "Clear the selection"), false);
        });
        stack(ui, |ui| {
            st.small(ui, out, Cmd::SaveSelection, icon::SAVE, "Save…", &hint(Action::SaveSelection, "Save the selection to a file"), false);
            if small(ui, icon::OPEN, "Load…", &hint(Action::LoadSelection, "Load a saved selection"), false, true) {
                out.push(Cmd::LoadSelection);
            }
        });
    });
}

fn maps(ui: &mut egui::Ui, st: &State, out: &mut Vec<Cmd>) {
    let hint = key_hints(ui);
    group(ui, "Maps", |ui| {
        st.large(
            ui,
            out,
            Cmd::DefineMap,
            icon::ADD,
            "Define map",
            &hint(Action::DefineMap, "Define a map at the cursor or from the selection"),
            false,
        );
        st.large(
            ui,
            out,
            Cmd::PreviewSelection,
            icon::TABLE,
            "Preview selection",
            "See the selected bytes as a table, in 2D, 3D and slices, without defining a map",
            false,
        );
        st.large(
            ui,
            out,
            Cmd::ItemSummary,
            icon::TABLE,
            "Item summary",
            "Every map in one list: where it is, its stored and shown value, as TunerPro's item summary",
            st.item_summary,
        );
        st.large(
            ui,
            out,
            Cmd::Patches,
            icon::EDIT,
            "Patches",
            "Named byte patches kept in a pack: apply or remove them, or make one from your changes",
            st.patches,
        );
        st.large(
            ui,
            out,
            Cmd::MapManager,
            icon::FOLDER,
            "Map manager",
            "Every pack and map definition on its own: files, languages and online translation, and each definition as stored",
            st.map_manager,
        );
    });
    group(ui, "Data", |ui| {
        st.large(ui, out, Cmd::Analyser, icon::CHART, "Analyser", "Link open maps to Llandow Analyser for playback or live data", false);
        st.large(
            ui,
            out,
            Cmd::OpenLog,
            icon::OPEN,
            "Data logs…",
            "Browse project recordings, add a tested run or open a log locally",
            false,
        );
    });
    group(ui, "Import", |ui| {
        st.large(ui, out, Cmd::DetectMaps, icon::FIND_MAPS, "Find maps", crate::maps_ui::DETECT_TIP, false);
        st.large(
            ui,
            out,
            Cmd::ScanSettings,
            icon::FIND,
            "Structural scan…",
            "Search by structure, cursor, address table or related maps",
            false,
        );
        st.large(ui, out, Cmd::ImportMapList, icon::OPEN, "Import map list…", "Read LTDef directly or choose an available converter for other map lists and patches. Import or refresh the complete source pack.", false);
        st.large(
            ui,
            out,
            Cmd::SimilarProjectMaps,
            icon::IMPORT,
            "Maps from similar projects…",
            "Look in your library for projects whose Original is the same file or nearly the same, and review their maps for this project",
            false,
        );
        st.large(
            ui,
            out,
            Cmd::FileDefinitions,
            icon::IMPORT,
            "Definitions for this file…",
            "Look in your definitions folder for definitions made for this project's file, and review one before anything is added",
            false,
        );
    });
}

/// Starting and ending a comparison. The comparison itself, with its connect
/// bar, is in the compare window.
fn compare(ui: &mut egui::Ui, st: &State, out: &mut Vec<Cmd>) {
    group(ui, "Compare", |ui| {
        st.large(
            ui,
            out,
            Cmd::CompareWith,
            icon::DIFF,
            "Compare with…",
            "Choose what to compare with: a version of this project, another open project, or a version of another project",
            false,
        );
        st.large(
            ui,
            out,
            Cmd::CompareSeveral,
            icon::TABLE,
            "Compare several…",
            "One table of the maps across two to eight versions of this project or of others",
            false,
        );
        st.large(
            ui,
            out,
            Cmd::CompareWindow,
            icon::TABLE,
            "Compare window",
            "Show the compare window: both files, stacked or side by side, with the connect bar between them",
            false,
        );
        st.large(
            ui,
            out,
            Cmd::CompareMaps,
            icon::LIST,
            "Compare maps",
            "The maps of the comparison: which changed, where each is in the other file; tick maps for Import changes",
            false,
        );
        st.large(ui, out, Cmd::StopComparing, icon::CLOSE, "Stop comparing", "End the comparison", false);
    });
}

fn help(ui: &mut egui::Ui, st: &State, out: &mut Vec<Cmd>) {
    let hint = key_hints(ui);
    // A Workspace editor opens these on the Workspace's own pages.
    let place = if st.managed { " (in Workspace)" } else { "" };
    group(ui, "Help", |ui| {
        if large(ui, icon::INFO, "Help pages", &hint(Action::Help, "How to use the editor, with a search"), false, true) {
            out.push(Cmd::Help);
        }
        if large(ui, icon::KEYBOARD, "Shortcuts", &hint(Action::Shortcuts, "Every keyboard shortcut"), false, true) {
            out.push(Cmd::Shortcuts);
        }
        if large(ui, icon::FIND, "Command palette", &hint(Action::Palette, "Find any command by name"), false, true) {
            out.push(Cmd::Palette);
        }
    });
    group(ui, "Settings", |ui| {
        if large(
            ui,
            icon::SETTINGS,
            "Preferences…",
            &hint(Action::Preferences, &format!("Theme, text size, keys, colours and defaults{place}")),
            false,
            true,
        ) {
            out.push(Cmd::Preferences);
        }
        stack(ui, |ui| {
            if small(ui, icon::EDIT, "Colours…", "Change the hex view and 2D view colours", false, true) {
                out.push(Cmd::Colours);
            }
            if small(
                ui,
                icon::PLUGINS,
                "Plugins…",
                &format!("Your plugins: what each may do, run one, preview what it proposes{place}"),
                false,
                true,
            ) {
                out.push(Cmd::Plugins);
            }
        });
    });
    group(ui, "About", |ui| {
        use crate::about_ui::Page;
        if large(ui, icon::INFO, "What's new", "What changed in each released version", false, true) {
            out.push(Cmd::WhatsNew);
        }
        if large(ui, icon::INFO, "About", "Which build this is and who makes it", false, true) {
            out.push(Cmd::About(Page::About));
        }
        if large(ui, icon::DOCUMENT, "Licence", "The terms LlandowEditor is used under, and its open-source components", false, true) {
            out.push(Cmd::About(Page::Licence));
        }
        // The name is too long for a large button, which keeps its label on one line.
        stack(ui, |ui| {
            let tip = "Every case in which the editor contacts a server or sends data, and how to switch each off";
            if small(ui, icon::INFO, crate::outgoing_ui::TITLE, tip, false, true) {
                out.push(Cmd::Outgoing);
            }
        });
    });
    group(ui, "Feedback", |ui| {
        use le_services::feedback::Kind;
        if large(ui, icon::NOTE, "Send feedback…", "Report a bug or a problem, request a feature, or tell us anything else", false, true)
        {
            out.push(Cmd::Feedback(Kind::Bug));
        }
    });
}

#[cfg(test)]
mod tests;
