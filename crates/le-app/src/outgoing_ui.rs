//! Help > What leaves this computer: one window that lists every case in
//! which the editor contacts a server, or hands the user's data to a part that
//! can, with what is sent, when, and how to switch it off.
//!
//! Each paragraph says only what the code does, and the comment beside it
//! names the files it was checked against. Whoever changes one of those files
//! changes its paragraph in the same commit. Extensions live outside this
//! repository: the page says what the editor hands to one and leaves the rest
//! to "the installed extension decides". It makes no promise about what any
//! service keeps.

use eframe::egui;
use le_ui::dialog;

pub(crate) const TITLE: &str = "What leaves this computer";

const SENT: &str = "What is sent";
const WHEN: &str = "When";
const OFF: &str = "Switching it off";

#[derive(Clone, Copy)]
enum Par {
    Text(&'static str),
    /// A paragraph under a short label: what is sent, when, how to switch it off.
    Under(&'static str, &'static str),
    /// One of a list.
    Item(&'static str),
}

struct Case {
    title: &'static str,
    pars: &'static [Par],
}

// crates/le-app/src/updates/catalogue.rs, services/reporting.rs, proxy.rs (the Test button), le-ext/src/net.rs
// and le-mcp/src/http.rs are the only places in the editor that open a connection; everything else below goes through an extension.
const INTRO: &str = "LlandowEditor works on files on this computer. This page lists every case in which it contacts a server, or hands your data to a part that can: what is sent, when, and how to switch it off. Whatever is not listed here works offline.";

const PAGE: &[Case] = &[
    Case {
        title: "Update check when the editor starts",
        pars: &[
            // updates/catalogue.rs (ROOT, Client::get, Catalogue::fetch), updates/companion.rs (discover), docs/UPDATES.md
            Par::Under(
                SENT,
                "A request for the signed list of releases on llandoweditor.tuning.wales and, on Windows, for its list of extensions. The requests name nothing of yours: no project, no file, no account, no list of your plugins and no identifier of this computer. Like any web request, they show the site your internet address.",
            ),
            // updates.rs (bring_up_to_date, Session::check), updates/companion.rs (sync), docs/UPDATES.md
            Par::Text(
                "When a list names a newer editor, a newer version of a plugin you have installed, or an extension made for this editor, that file is downloaded. The request for it shows the site which file was fetched.",
            ),
            // updates.rs (DEVELOPMENT, before_opening, Session::start)
            Par::Under(WHEN, "Each time a released build of the editor starts. Development builds do not check."),
            // docs/UPDATES.md ("there is no setting that turns it off"), updates.rs (bring_up_to_date: an unread list continues)
            Par::Under(OFF, "There is no setting for it. Without a connection the lists cannot be read and the editor opens as it is."),
        ],
    },
    Case {
        title: "Extensions: sign-in and online services",
        pars: &[
            // le-services/src/lib.rs (OnlineServices: no network code here), services/extensions.rs, updates/native.rs, docs/UPDATES.md
            Par::Text(
                "The editor has no sign-in and no online services of its own. An extension adds them: program code from the publisher's signed list, downloaded with the update check on Windows, or built into the program. Downloading an extension signs nobody in and sends no file.",
            ),
            // services/extensions.rs ("The editor knows no extension by name"), services::extensions::permissions (disclosures)
            Par::Text(
                "An extension makes its own connections. This page says what the editor hands to it, and when. Which server it talks to and what it transmits, the installed extension decides, and what a service keeps is a matter for that service's own terms. Plugins shows what each extension declares.",
            ),
            // services::extensions::permissions (show_startup_login), services/extensions.rs (Relaunch::start, offer_connection),
            // le-services/src/ui.rs (HostContext, UseKind)
            Par::Under(
                "Sign-in",
                "While an account extension is enabled, the editor starts with its Sign in screen until you are signed in. What signing in sends, the installed extension decides. The editor tells an extension where the editor's settings folder is and which version the editor is. It hands over this installation's serial number, or an identifier of this computer made for that one extension, only when the extension declares that it reads them, and such an extension is not started until you choose Enable in Review extension.",
            ),
            Par::Under("Without a click", "While you are signed in, the editor hands these to the extension by itself:"),
            // project/identity.rs (identify_on_open), project/new.rs (Running::start), services/ident.rs (queue_project,
            // queue_version), le-services/src/identify.rs (module text), le-services/src/queue.rs
            Par::Item(
                "ECU identification. When a project with no saved identification is opened, when a file is chosen in New project, and when a file is imported as a version of the first memory, the extension is asked which ECU the file is from and is handed the file's bytes. The agreement for this automatic step is that a fingerprint of the file, its length and the memory's ID are transmitted, not the file. What is transmitted in fact, the installed extension decides. A request that cannot be made yet is kept on this computer, without the file, and made later.",
            ),
            // project/new.rs (look_up_vin), project/file_hints.rs (tokens), le-services/src/vin.rs
            Par::Item(
                "VIN lookup. When New project starts from a file, a VIN found in the name of the file or of its two parent folders is handed to the extension to be looked up.",
            ),
            // services/converting.rs (Incoming::files, Incoming::show: start, one_route), project/glue.rs (start_import,
            // begin_reviewed_incoming), le-services/src/project_import.rs (Request), docs/IMPORTS.md
            Par::Item(
                "File scan. An image file you choose or drop for a new project or a new version is handed to the extension whole, at once, when no plugin offers to read it, and the editor says the service may store it. For a new version, the version it is based on can go with it so that the two can be aligned. A WinOLS project chosen with Import file as a new version of the open project goes the same way. When there is something to choose first, such as the Original among several files or between the extension and a plugin, the scan waits for your click on Scan. An LTDef among the files stays on this computer.",
            ),
            Par::Under("After your click", "Files and their contents go to the extension from these commands, and only when you use them:"),
            // services/converting/confirm.rs (Confirm::show, Rights), project/winols.rs, project/glue.rs (import_ols_projects), docs/IMPORTS.md
            Par::Item(
                "Import WinOLS and Import WinOLS folder, and WinOLS projects or a folder dropped on the editor. A screen shows how many files and how much data would go. Nothing is handed over until you tick that you have the right to send the files and press Start. A folder is read on this computer first.",
            ),
            // services/hosted_import.rs (Route::Account, LtDefRequest, import_legacy_kp), docs/IMPORTS.md
            Par::Item(
                "Import map list, Convert. The definition file you chose and the project's original. For a KP file with the older converter selected, the agreement is that the KP file and the original's ID, length and hash are transmitted, not the original.",
            ),
            // services/plugins/detection.rs (start_next, launch_scan), services/ident.rs (Running::with_maps), le-services/src/lib.rs
            // (identification_upload_notice, identify_with_maps)
            Par::Item(
                "Find maps, Retry in its review, and Structural scan. The working image of the active memory goes to each ready map provider. A provider that belongs to an extension may send it to its service.",
            ),
            // compare/maps.rs (match_maps), maps_ui/batch.rs (related_maps), le-services/src/matching.rs (Request, Banks)
            Par::Item(
                "Match maps in Compare, and Find related maps. The images being compared and their map definitions; for related maps, one image, the chosen map and the memory's enabled maps.",
            ),
            // services/online.rs (DtcWindow: dtc_tables, dtc_off, upload_context)
            Par::Item("DTC tables: Find DTC tables and switching codes off. The working copy, including unsaved edits."),
            // services/online.rs (ExportCheck::show), le-services/src/export.rs (ChecksumPreview::check)
            Par::Item("Export file, Checksum check, Check checksums. The project's original and the file about to be exported."),
            // services/online.rs (ContainerWindow: extract_container, NAME_MAX), browser/toolbar.rs
            Par::Item("Flash container. The container file you chose and its file name."),
            // project/identity.rs (start_local_identification), services/ident.rs (LocalRun::start)
            Par::Item(
                "Identify locally. The project's first file and its file name go to the identifiers that plugins and extensions offer.",
            ),
            // maps_ui/manager.rs (translate)
            Par::Item(
                "Map manager, Translate missing online. The names and descriptions of the maps that have no text in the chosen language.",
            ),
            // services/online.rs (upload_context, describe_context), le-services/src/online.rs (UploadContext::details_from)
            Par::Text(
                "A file handed over for DTC tables or a checksum check is accompanied by what it is (the original, a modified version of it, or unknown) and by the vehicle, engine and ECU details of the project. The customer fields of the project are not handed over.",
            ),
            // services::extensions::permissions (show_startup_login: Disable extension, Alt+D; show_controls: Disable),
            // services/extensions.rs (disable)
            Par::Under(
                OFF,
                "Choose Disable extension on the Sign in screen (Alt+D), which takes effect at once, or Disable under the extension in Plugins, where an extension that is already running keeps running until the editor is restarted. With no extension enabled, none of this section happens and the editor reads raw, Intel HEX and S-record images itself.",
            ),
        ],
    },
    Case {
        title: "Feedback you write",
        pars: &[
            // services/feedback.rs (window, draft), le-services/src/feedback.rs (Report, Report::preview)
            Par::Under(
                SENT,
                "The summary and details you type, whether you may be emailed about it, the editor's version, your operating system and processor type, whether a project is open, how long the editor has been running, and a feedback identifier for this computer. Your files and map data are not part of it. What will be sent, in the same window, shows the exact text.",
            ),
            // services/feedback.rs (pump: send_feedback through the signed-in services; status)
            Par::Under(
                WHEN,
                "When you press Send in Help > Send feedback, and not before. Feedback needs sign-in and travels through the account extension. Until it can go it waits on this computer and is tried again every minute while the editor is open.",
            ),
        ],
    },
    Case {
        title: "Crash reports",
        pars: &[
            // services/feedback.rs (crash_prompt), le-services/src/feedback.rs (Crash), services/reporting.rs (crash, fingerprint)
            Par::Under(
                SENT,
                "The error, where in the program it happened, the thread and the trace of calls, the editor's version, your operating system and processor type, a note if you write one, and a crash identifier for this computer that stays the same after a reinstall. Error text and traces can contain the paths of folders on this computer. Your files and map data are not part of it.",
            ),
            // services/feedback.rs (FeedbackUi::new, crash_prompt: Send report, Don't send), services/reporting.rs (API, post)
            Par::Under(
                WHEN,
                "After the editor stopped with an error or did not close normally, the next start shows the report and asks: Send report or Don't send. It goes to tuning.wales, without sign-in, only when you choose Send report or have ticked Always send crash reports without asking.",
            ),
            // app/settings.rs (send_crash_reports: false), services/feedback.rs (window: Optional reporting to tuning.wales)
            Par::Under(
                OFF,
                "Choose Don't send. Sending without asking is off unless you turn it on, and is turned off again in Help > Send feedback, under Optional reporting to tuning.wales.",
            ),
        ],
    },
    Case {
        title: "Usage counts",
        pars: &[
            // services/reporting.rs (record_usage, report_run, event)
            Par::Under(
                SENT,
                "Two counts to tuning.wales: the first use of each installed build, and each time the editor opens. Each carries the editor's version, your operating system and processor type, and a usage identifier for this computer that stays the same after a reinstall. No account and no project data.",
            ),
            // app/settings.rs (share_usage: false), services/feedback.rs (FeedbackUi::new, window)
            Par::Under(WHEN, "Only while Share installation and app opening counts is ticked. It is off unless you turn it on."),
            Par::Under(OFF, "Untick it in Help > Send feedback, under Optional reporting to tuning.wales."),
        ],
    },
    Case {
        title: "Plugins",
        pars: &[
            // le-ext/src/lib.rs (module text), le-ext/src/manifest.rs (Capability), le-ext/src/net.rs (rules 1 to 11),
            // project/identity.rs (identify_on_open, start_local_identification)
            Par::Text(
                "A plugin runs in a sandbox on this computer. It cannot open files or start programs. Its only way out is the network permission: HTTPS requests to the hosts its package lists, which you accept together with its other permissions before it runs. A plugin with that permission can send what the editor gave it: the image and maps a command of it may read, a file you asked it to convert, or, for a plugin that identifies ECUs, the first file of a project when the project is opened. It gets the installation's serial number or an identifier of this computer only with the permission for it.",
            ),
            // services/plugins/account.rs (SignInAnswer::Pending: open_url), le-ext/src/lib.rs (secrets)
            Par::Text(
                "A plugin that offers an account opens its sign-in page in your web browser and keeps its session in the operating system's credential store.",
            ),
            // le-ext/src/lib.rs (trust, lock)
            Par::Under(
                OFF,
                "Disable it in Plugins. Nothing of a plugin runs before you have enabled it, and nothing is sent while the editor is locked.",
            ),
        ],
    },
    Case {
        title: "Through a proxy",
        pars: &[
            // proxy.rs (plan, agent, test), proxy/system.rs, updates/catalogue.rs (client), services/reporting.rs (post)
            Par::Text(
                "When a proxy is set in Preferences > General > Network, or in the system setting the editor follows there, the update check and the reports above go through it. The proxy sees the same requests the site would: which site is asked and how much is sent, not the encrypted content. The editor sends the proxy no user name and no password. Test in Preferences makes the update check's request for the list of releases once.",
            ),
            // le-ext/src/net.rs (HttpsNet: no proxy), le-services/src/lib.rs (an extension makes its own connections)
            Par::Text("A plugin's requests and an extension's own connections do not use this setting."),
        ],
    },
    Case {
        title: "On this computer only",
        pars: &[
            // app/agent.rs (panel, Link::start), le-mcp/src/http.rs (bind to 127.0.0.1, token), docs/MCP.md
            Par::Item(
                "Agent (MCP) is off until you choose Start read-only in Plugins > Agent (MCP). It then answers only on this computer (127.0.0.1), to a client that has the session's token. That client can read the working copy's maps, ECU details and selection, and may send them to an AI provider: that is the client's doing. Stop ends it, and so does changing version, closing the project or locking the editor.",
            ),
            // le-telemetry/src/link.rs (inherited pipes), maps_ui/analysis.rs
            Par::Item(
                "Llandow Analyser is a separate program. The editor talks to it through a private pipe on this computer, without the network. Live data sources are started in Analyser, not in the editor.",
            ),
            // app/report/output.rs (print_file, system)
            Par::Item(
                "Print writes a PDF to the system's temporary folder and asks the system to print it. Such files older than a day are removed the next time you print.",
            ),
            // about_ui.rs, workspace/welcome.rs (hyperlinks)
            Par::Item("Web links in About and on the Welcome screen open in your web browser when you click them."),
            // le-ext/src/identity.rs (serial), about_ui.rs (AboutUi::serial)
            Par::Item("The serial number shown in About is made at random and kept on this computer. The editor itself sends it nowhere."),
        ],
    },
];

/// The whole page as plain text, for the clipboard.
fn text() -> String {
    let mut out = format!("{TITLE}\n\n{INTRO}\n");
    for case in PAGE {
        out.push_str(&format!("\n{}\n", case.title));
        for par in case.pars {
            match par {
                Par::Text(text) => out.push_str(&format!("{text}\n")),
                Par::Under(label, text) => out.push_str(&format!("{label}: {text}\n")),
                Par::Item(text) => out.push_str(&format!("- {text}\n")),
            }
        }
    }
    out
}

/// Where a link elsewhere in this window leaves its request to open the page.
fn asked(ctx: &egui::Context) -> egui::Id {
    egui::Id::unique(("what-leaves-asked", ctx.viewport_id()))
}

/// A link to this page, for a screen that grants a permission or sends something.
/// The page opens in the same editor window. Not for a modal screen: the page
/// would open behind it.
pub(crate) fn link(ui: &mut egui::Ui) {
    if ui.link(TITLE).on_hover_text("Every case in which the editor contacts a server or sends data").clicked() {
        let id = asked(ui.ctx());
        ui.data_mut(|d| d.insert_temp(id, true));
    }
}

#[derive(Default)]
pub(crate) struct Outgoing {
    open: bool,
}

impl Outgoing {
    pub(crate) fn open(&mut self) {
        self.open = true;
    }

    pub(crate) fn show(&mut self, ctx: &egui::Context) {
        // The ID is read first: the context cannot be asked for it while its data is held.
        let asked = asked(ctx);
        if ctx.data_mut(|d| d.remove_temp::<bool>(asked)).is_some() {
            self.open = true;
        }
        if !self.open {
            return;
        }
        let mut open = true;
        dialog::window(ctx, TITLE).open(&mut open).resizable(false).collapsible(false).default_width(620.).show(ctx, |ui| {
            let screen = ctx.content_rect().size();
            ui.set_width((screen.x - 48.).clamp(240., 620.));
            let height = (screen.y - 170.).clamp(120., 620.);
            egui::ScrollArea::vertical().id_salt("what-leaves").max_height(height).auto_shrink([false, true]).show(ui, page);
            ui.add_space(4.);
            dialog::actions(ui, |ui| {
                if dialog::secondary(ui, "Copy text", true).on_hover_text("Copy this page as plain text").clicked() {
                    ctx.copy_text(text());
                }
            });
        });
        self.open = open;
    }
}

fn page(ui: &mut egui::Ui) {
    ui.spacing_mut().item_spacing.y = 5.;
    ui.add(egui::Label::new(INTRO).wrap());
    for case in PAGE {
        ui.add_space(8.);
        let size = egui::TextStyle::Body.resolve(ui.style()).size + 2.;
        ui.label(egui::RichText::new(case.title).font(dialog::emphasis(ui.ctx(), size)).color(crate::theme::pal().ink));
        for par in case.pars {
            match *par {
                Par::Text(text) => {
                    ui.add(egui::Label::new(text).wrap());
                }
                Par::Under(label, text) => {
                    dialog::heading(ui, label);
                    ui.add(egui::Label::new(text).wrap());
                }
                Par::Item(text) => {
                    ui.horizontal_top(|ui| {
                        ui.label("•");
                        ui.add(egui::Label::new(text).wrap());
                    });
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui_kittest::kittest::Queryable;

    #[test]
    fn a_link_on_another_screen_opens_the_page_with_every_case_and_its_switch() {
        let mut h =
            egui_kittest::Harness::builder().with_size(egui::vec2(900.0, 900.0)).with_context_setup(crate::theme::apply).build_ui_state(
                |ui, window: &mut Outgoing| {
                    link(ui);
                    window.show(ui.ctx());
                },
                Outgoing::default(),
            );
        h.step();
        assert!(h.query_by_label("Update check when the editor starts").is_none(), "closed until it is asked for");
        h.get_by_label(TITLE).click();
        h.step();
        h.step();
        for case in PAGE {
            h.get_by_label(case.title);
        }
        h.get_by_label_contains("There is no setting for it.");
        h.get_by_label_contains("What is transmitted in fact, the installed extension decides.");
        let text = text();
        for case in PAGE {
            assert!(text.contains(case.title), "{}", case.title);
        }
        assert!(text.contains("Switching it off: Choose Disable extension on the Sign in screen (Alt+D)"), "{text}");
    }
}
