# Llandow Analyser

Open the companion directly to work with recordings and live measurements. Start it from **Maps → Analyser** in Llandow Editor to link the two windows. **Maps → Open log…** also starts the linked analyser. Keep the two executables in the same directory. A standalone window is independent of any linked window.

## Ribbon and appearance

The applications share the same native title bar, File view, tabs, ribbon and theme controls. In the analyser the **Recording** tab contains the file, live, calculation and workspace commands. Use the chevron or double-click a tab to collapse the ribbon. Quick access at the left of the title bar still lets you open logs, connect sources, add marks and change preferences.

**Preferences** offers **Light**, **Dark** and **High contrast**, with text sizes from 9 to 24 points. A linked analyser follows changes in the editor immediately. A standalone analyser uses the editor's saved appearance at startup until you choose an independent setting. To restore the default, enable **Use Llandow Editor appearance**. Linking leaves any standalone preference intact.

## First run

Choose **Try example data**. The two synthetic pulls have pressure peaks at 6 and 18 seconds, with an intentional signal gap between 9.7 and 10.6 seconds.

1. In **Map coverage** choose **Mean error** to see measured pressure minus requested pressure in kPa. Choose **Dwell (s)** for time in each cell.
2. Click a visited cell to jump to its next visit. Use the time buttons beneath the grid to inspect individual visits. Compare the two peaks with **Previous** and **Next**.
3. Drag the plot or slider to 10 seconds. The invalid interval has no estimated operating point. Press **Space** to play or pause. Use **+** to zoom in and **Fit** to restore the full range. **Use visible time** fixes map calculations to the current zoomed interval until you select another interval or **Use whole log**.
4. Click a channel to toggle it, or right-click to move it to the top. **XY scatter** plots the first two selected channels. Click a point to jump to its time. **Statistics** lists valid observations and shows a time distribution for the first channel. Click a bar to see its first visit. The sample mean weights each observation equally. The histogram mean weights by valid duration.

Under **Saved layouts**, use **Save visible channels** to remember trace order, source, channel ID and unit. When multiple readings match, choose each trace before loading. Unavailable traces are listed.

In a recorded session, enable **XY scatter → Linear fit · full log** for the slope, intercept, root mean square error and counts of paired and excluded observations. Each valid X observation is paired with the most recent fresh Y value at that time, respecting gaps. Zoom changes the visible points. The fitted line always uses the whole recording. **Residuals (Y − fit)** plots the signed difference from the prediction. A constant X or fewer than two usable pairs leaves the fit unavailable.

## Keep recordings with a project

For a dyno run, open the exported sheet with its matching CSV files. A project can also contain [links to remote recordings](PROJECT-FORMAT.md#links-to-remote-dyno-runs). These links require access to the original provider.

Choose the project in **Projects**. **Data logs** lists the local recordings, including their tested version, memory, binary fingerprint, channel count and duration. Select a version to bring its recordings to the top. Use **Only** beside the version name to hide other runs.

1. Select **Add log…** and choose the main recording. Keep matching logger metadata beside the file. If you are already editing the project, use **Maps → Data logs…** or **Versions → Files → Add log…**. You can also drop a recording onto the editor or the selected project. For CSV, choose the log option.
2. Review the channel count, duration and any warnings. Choose the **saved version** and **memory** actually tested. If you have the exact raw file, choose **Match binary file…** to narrow the choices by file length and SHA-256. Confirm a unique match or select from identical saved binaries. A mismatch prevents saving until you choose a matching file or clear the file check. The editor reads the file without adding it as a version. If the tested data exists only as working edits, save those edits to a new version first. **Copy hash** copies the full SHA-256 of the saved binary.
3. Select **Add to project**. The editor converts the recording locally and writes one compressed native `.ltlog` inside the project. The source stays in place. **Open only** allows temporary inspection without adding a recording.
4. Select **Analyse** beside any project log. Projects can launch a recording without a hex editor. The analyser shows the tested project, version, memory and fingerprint. From an editor, the existing map link is used only when the active version, memory and image match the recording’s tested binary at open time. Otherwise the log opens separately and the working draft is left alone.

**Change binary…** corrects a mistaken association without changing the measurements. If a saved version has been overwritten with different bytes, the old fingerprint remains and verification fails. Check which binary was actually tested before updating the association. Use **Versions → Files** to export the native log or remove the project copy. Reassign or remove a version’s recordings before deleting that version.

The project folder already contains the log library. For example, two runs with the same source name can live at `Car.ltproj/attachments/<id>/pull.ltlog` under different IDs. The attachment index records the tested binary hash and a separate hash of the log. Copy the entire `.ltproj` folder to take the runs with you. [Project storage](PROJECT-FORMAT.md#recordings-linked-to-saved-binaries) describes compatibility with older editors.

### Existing files and custom logger profiles

- An older generic attachment stays intact until you choose **Convert…**. That action adds a native recording and keeps the existing linked source. Companion files must be attached at the same scope. Ordinary document attachments can also have a CSV or TXT extension, so the editor asks before conversion.
- For a customised delimited file, open it with the analyser’s import settings first. Choose **Save native log…** from File or Recording and then add that file to the project. The saved log includes measured channels, quality, gaps and the current marks. Calculated channels and local setup preferences stay separate.
- Live logging writes a recoverable `.ltcapture`. Stop recording before adding the finished capture to the project. A capture without an end record is available for recovery playback only.

## Open your own recordings

Use **Open log**, Ctrl+O or drop one recording onto the analyser. Keep companion files next to the original with matching stems. Check **Session details** for import notes, clock changes and losses. **Import settings…** previews delimited data and lets you save a profile for recurring exports. Check the header row, decimal separator, time column, time unit and long or wide layout. A wide row has several channel values. A long row has one channel and value.

| Input | What to open |
| --- | --- |
| LTNexus Datalog | Original seven or eight column CSV with its `.meta.json` when available. Keep raw fields, statuses, marks and breaks in the recording. |
| Dyno sheet | The main CSV with any matching `.manifest.csv`, `.channels.csv` and `.source.csv`. Original timed readings are preferred where provided. |
| Text exports | CSV, TSV, delimited TXT and LOG, TunerStudio MSL and text MaxxECU logs (`.maxxlog`, `.MaxxECU-log`). Extract ZIP packages first. |
| Vendor exports | Examples include RomRaider, VCDS, HP Tuners, MHD, ECUMaster, Torque Pro, RaceChrono, Tactrix, OBDLink and Woolich. Variants may need a saved profile. Haltech NSP raw counts need external scaling. |
| MegaLogViewer | Binary MLG v1 and v2. Bitfields appear as masks. |
| ASAM MDF | Timed numeric channels in MDF 3 and MDF 4, including supported compressed MF4 groups. Export decoded signals for raw bus frames, arrays or untimed groups. |
| Llandow native recording | Open or compare a verified `.ltlog` directly. |
| Llandow live capture | Open a `.ltcapture` file directly. A partial last record is ignored after an interruption. Read any recovery notes. |

The general importer accepts files up to 256 MiB, 4,096 channels and five million observations across channels. An observation is one reading on one channel. Use a decoded text export for unsupported proprietary binaries, including AiM, Link and MoTeC. An example export from a product does not establish support for every logger version.

## Compare and calculate channels

**Timeline → Shared scale** converts compatible channels to the first selected channel's unit. Right-click the desired reference in the left panel to move it first. Click to hide or show individual channels. The legend lists the source, ID, name, original unit and value at the common cursor. Incompatible and unlabelled traces stay off the shared scale. Return to **Lanes** to see independent scales. Both views break the line at invalid, expired or missing observations.

**Compare…** adds a dashed B trace. The analyser pairs a channel automatically only for one exact match on source, channel ID and unit. In **Timeline**, use **Choose a B source…** for a different publisher, channel ID or compatible unit. Channel numbers distinguish identical inputs. The dashed trace, cursor and A − B difference use the same conversion. For example, a 1.2 bar absolute reading matches 120 kPa absolute. Opposite pressure references are excluded. Where the reference is unclear, check both signals and use **Confirm same reference** only when they agree. **Automatic** clears a manual choice. Replacing or removing the comparison also clears the pairing. Adjust the time offset or align the first marks.

**Timeline → Overlay pulls…** compares up to ten marked events on one channel at a time.

1. Choose a visible primary channel, a mark in A or B and the number of seconds before and after the event. For B, first check the pairing in the timeline. Enter the calibration version or use the saved version label for A.
2. Choose **Pin pull**. Each trace keeps its original times, event, peak and source. Add more marks, or use **Compare…** to replace B and pin an event from another recording. The chart aligns each mark at zero. Gaps stay blank and do not contribute to the peak spread.
3. Choose **Clear pulls** to change the channel or section. Pins last until you replace A. Each section accepts up to 500,000 readings.

**Timeline → Freeze lane** holds a copy of a primary trace, including its original time range, units and gaps. Hover over the lane to inspect it as the rolling buffer advances. Other lanes, the current readings and live recording continue. Use **Frozen lanes → Resume** for one trace or **Resume all lanes**. Each frozen lane holds up to 250,000 readings. Zoom in to inspect longer high-rate traces.

**Calculate…** offers a quick two-channel calculation on recordings using A's timestamps and optional B delay. Division and percentage error require compatible ratio scales and a nonzero denominator. Use subtraction to compare absolute temperatures. A difference of 10 Δ°C converts to 18 Δ°F.

For a reusable calculation on recorded or live data, open **New saved calculation**. Give the output a unique name and unit. Add one to eight labelled input channels and choose the unit to use for each. For example, convert three pressure inputs to kPa and enter `(A + B) / 2 - C`. The expression accepts decimal numbers, parentheses and `+ - * /`. Compatible operands and results convert automatically. A pressure average in bar can use inputs in bar and kPa. For a ratio in percent, enter `A / B`. The conversion includes the factor of 100. Subtracting °C from °F gives a temperature difference, for example Δ°C. Mixing RPM with pressure in a sum is refused.

Custom products and unknown units remain view-only until you verify their numeric meaning and output unit in the calculation editor. Editing the expression clears that confirmation. Use **Edit copy** to review an older formula if automatic conversions would change its existing arithmetic.

Choose **Save and use** and save the visible channels as a layout. A calculation also appears under **Calculate…** for use on its own. Use **Edit copy** to create a different calculation without changing existing layouts. The stored input identities include publisher, channel ID and unit, so reordering a catalogue is safe. Each observation updates the result using the latest fresh values of all inputs. Missing, ambiguous, stale, invalid or unlabelled inputs, gaps and division by zero leave the result unavailable. Live calculations subscribe to their inputs. The recording keeps the published channels so the expression can be run again.

### Use setup values for each recording

Open **Calculate… → Recording setup** on a recorded session. Enter a calibration version and up to 32 named values with units. For example, add a constant called **Gear ratio**, enter 3.5 and use the unit **ratio**. Choose **Save setup and recalculate**.

In **New saved calculation** select a measured wheel speed as A. Use **Add setup constant** to select the gear ratio as B, then enter `A * B` with output unit rpm. The eight-input limit includes setup values. A saved calculation retains the constant name and required unit. Opening a different recording requires its own matching setup value. Compatible units convert automatically. A missing or incompatible value prevents calculation.

Setup values live in the local preferences and follow a fingerprint of the recorded data. Changing the filename leaves the setup intact. Revising a setup refreshes its active saved calculations and clears dependent quick results for recalculation. A worksheet sent to the editor includes the setup.

## Export CSV

**All timestamped samples…** writes the primary session's long sample rows, including independent timestamps, identities, quality and raw fields when available. **Export selected interval…** writes one column for each selected primary channel in selection order. Choose two marks, edit inclusive times in seconds or use the visible interval. Elapsed seconds start at the recording origin. UTC Unix seconds require a recorded wall clock.

The wide table uses the union of selected observation times. The final observation at each identical channel timestamp wins. A field stays blank when there was no observation at exactly that time, a gap covers it or its quality was invalid. There is no interpolation or holding the last value. Keep the source recording for marks, gaps and other metadata. Marking a file in the viewer leaves the original unchanged.

## Estimate power from recorded runs

Open a recorded run, optionally add a second with **Compare…**, then choose **Analysis → Power estimate…**. Select a continuous acceleration interval in each recording's own clock. Choose labelled road speed and engine RPM, plus the recorded gear if available. Enter the actual laden mass, overall engine-to-wheel ratio including final drive, rolling circumference, estimated drivetrain loss, rolling resistance coefficient, aerodynamic drag area and time window. The initial values are examples shared by both runs. Use the same vehicle and gear for the comparison.

**Estimate curves** plots estimated engine power in kW or torque in N·m against engine RPM and reports both estimated peaks. Each full window uses change in road speed over elapsed time. The estimate multiplies average speed by inertial force plus rolling resistance and aerodynamic drag, then divides by the retained drivetrain fraction. Torque uses the corresponding engine angular velocity. The model assumes level ground, still air, air density of 1.225 kg/m³ and no wheel slip. These results are estimates and remain separate from measured dyno data.

Gaps, incomplete or stale channels, a gear change, speed and RPM differing by more than 5% from the assumed total gearing, non-accelerating windows and fewer than three complete windows prevent a curve. Without a gear channel only the ratio check detects changes. Verify channel alignment, tyre size and gearing before comparing peaks.

## Inspect a map in Llandow Editor

1. Open the calibration version that was tested, open a map and launch the analyser from **Maps**. Use [Data logs](#keep-recordings-with-a-project) to associate the recording with that version and choose **Analyse**. Check the tested binary label and current working changes before interpreting the overlay.
2. In **Map coverage**, select a map and assign each varying axis to the exact measured quantity. Check the units, load definition and whether pressures are absolute or relative. A row or column index needs an index signal. Unlabelled axes use unscaled numbers for coverage only. **Save bindings** remembers the assignments for this project, version, pack and map on this computer.
3. In **Error and filter settings**, select measured and target channels. Positive delay uses a later measurement. Use **Include** and **Add condition** to limit the analysis to readings inside all the specified ranges. Equal lower and upper bounds match a single state. Set **Step ≥** in channel units and **±** in milliseconds to exclude a window before and after an abrupt change between consecutive valid readings. Zero disables that exclusion. Use **Save bindings** on an editor map to keep all the conditions. With no target selected, an editor map uses its interpolated value. A standalone **New grid…** has no reference table and needs a measured and a target channel for error.
4. **Log overlay** in the editor shows the estimated operating point, trail and relative dwell. **Find visits** jumps to the selected cell's next recorded visit. Enable **Follow cell** to do that when the selection changes. The editor also provides play, pause, previous and next mark and live following. These share the analyser's clock.

Coverage normally assigns time to the nearest breakpoint on each axis. In **Error and filter settings**, enable **Distribute evidence by interpolation weight** to share time and error among the actual lookup cells. References use the physical breakpoints, including uneven or descending axes. The overlay estimates which cells contributed. It cannot establish which strategy the ECU executed.

**Samples** counts distinct observations that contribute positive time. Hover over a cell to compare that count with the raw readings and dwell. A duplicated timestamp or a final observation with zero duration cannot by itself qualify a cell. With no measurement, the analyser uses the first bound axis for observation counts. **Error SD** is the duration-weighted standard deviation of the signed error. Check paired, missing, excluded and outside durations before interpreting a result.

To isolate steady operation, set **Stable ±** in milliseconds and a maximum rate per second on the condition channel. For example, 500 ms requires usable data for half a second on each side of an observation. Gaps and the edges of the recording cannot qualify. Recent live data waits for the later half of the window. Refreshing an edited map recalculates the evidence for the same selected interval. Opening another recording clears the selection.

### Compare learned values

Open **Learned values · compare snapshots**, select a recorded adaptation channel and choose **Freeze A**. Repeat with **Freeze B** for another interval or recording. Each slot retains the latest observed value at each nearest breakpoint with its time and count. Compare the same channel on the same grid with compatible units. Empty cells remain blank. These read-only snapshots last for the analyser session and use actual readings only.

### Review measured adjustments

A missing or incompatible measurement or reference unit leaves the paired error, spread and paired sample count unavailable. Visits and dwell remain visible. Supply missing logger units beside **Measured** and **Target** in **Error and filter settings**, or complete the map unit in the editor. The measured overlay compares directly with the table using the table's unit.

For a linked map with labelled physical axes, select a recorded interval, check the channels, delay and filters and choose **Review adjustments in editor…**. The analyser sends the source description and paired counts, mean errors and standard deviations in display order. It sends no storage offsets or write commands.

Open **Recording and filter details** to inspect the recording fingerprint, channel bindings, conditions and setup. A worksheet requires a current analyser with paired durations and recording details. If the evidence exceeds the link limit of 16 MiB, reduce the covered area or use a smaller map.

Check the sign and confirm how the measurement relates to this map. The editor adds the chosen signed percentage of the duration-weighted mean error to each eligible value. Use minimum samples and maximum spread to exclude weak evidence. **Scale by evidence** reduces the gain according to the smaller of the count and dwell fractions, then reduces it further for spread relative to the mean error. **Max movement** caps the change in displayed units including rounding. Zero disables the cap. **Lock** excludes individual cells. Changing a rule clears the selection and keeps those locks.

Select cells or choose **Select eligible**. Check the representable values and predicted residuals. The editor applies the encoded changes to the recorded lookup weights to calculate a new mean signed error. One observation shared between cells cannot identify separate errors for all of them. For a separate logged target the projection assumes the table change offsets the measurement error. Verify the actual response with another run.

Choose **Review changes** to check storage, locks, bounds, checksum locations and document identity. **Accept reviewed edit** rechecks the proposal and sends it through the usual checks as one undo step. **Cancel** leaves the calibration unchanged. Send fresh evidence after changing the map, display units or working image.

The project stores accepted proposals in `measurement-reviews/<sha256>.json`. Each record includes the table snapshot, recording fingerprint, interval, settings, evidence, rules, selected and protected cells, proposed byte changes and residuals. The undo entry carries the first twelve characters of the record ID. A record can remain if a later check cancels the edit or you undo it. Use the version history to verify what was saved.

## Stream and record LTN

1. Enable publishing in LTNexus Datalog. On a trusted local network, open **LTN sources** and connect to `host:50423` for TCP or `ws://host:50422/ltnexus/live` for WebSocket. The default TCP address points to this computer. **Discover** sends a UDP request to the displayed address on port 50421. Discovery is optional. LTN traffic is unencrypted and unauthenticated.
2. Select channels in the source window or sidebar. Use one connection per publisher. The analyser subscribes to displayed channels, active map inputs and `user.mark` when available. High priority channels appear first. Check clock warnings before comparing publishers. Where timestamps disagree, the analyser may align a stream on first receipt.
3. Choose **Record…** to start a new `.ltcapture`. This locks in the selected channels for the recording. Hiding a trace keeps it recorded. Start another file to change the recorded set. **F9** adds a local mark and incoming Datalog marks are recognised.
4. Pause to inspect the rolling buffer while collection continues. **Go live** returns to the newest readings. Stop recording before disconnecting the last source. Disconnect all sources to open a different primary log.

For one automatic capture, open **Trigger recording** in the sources window. Choose a numeric channel, set the threshold, then choose a new destination with **Arm to file…**. The analyser waits for a fresh below-threshold observation sampled after arming, then starts at the next rising crossing. Earlier samples queued for delivery cannot establish either side of the crossing. Recording includes that reading and the first one below the threshold, then disarms. A lost trigger connection cancels the arm or closes the active recording with a status message. A new recording requires a new arm and destination.

Open **Live minimum and maximum** to see minimum, current and maximum values for each live numeric channel. **Since (s)** shows the reset time on the session clock. Stale readings leave the current value blank. **Reset** clears one row and **Reset all channels** clears every row. New readings start a new range without changing the recorded log or the rolling traces.

A trigger uses the sampled edge as its start, preserving the spacing of delayed readings and marks. A second connection advertising the same publisher is excluded before it can change the active stream. Remove the duplicate endpoint. A stale or out-of-order packet is excluded from display and replay and counts towards dropped readings. During recording, rejected packets for selected channels are retained separately with their original timestamps for diagnostics.

New captures use format version 2 to store the session clock and rejected packets. Version 1 files, from an older analyser, are refused with a message.

Up to 16 sources can be connected. The display retains up to five minutes and approximately two million readings shared across active channels. The separate recorder stops at five million samples or 100,000 marks per file. It writes complete newline-delimited JSON records. An interrupted recording can lose its buffered tail. The analyser reports loss and recording errors in its status area.

## Build and check

```sh
cargo build --locked --release -p le-app -p le-analyser
cargo run --locked --release -p le-analyser -- --example
cargo run --locked --release -p le-analyser -- ./run.csv
cargo run --locked --release -p le-analyser -- --ltn 127.0.0.1:50423
cargo test --locked -p le-ui -p le-analyser -p le-telemetry -p le-log-import -p le-ltn -p le-files
cargo test --locked -p le-app --lib maps_ui::analysis
```

The native executable is `llandowanalyser` (with `.exe` on Windows). The editor starts a private child with inherited pipes. Closing the editor clears its map snapshots while the analyser can continue independently. No background service is required. Profiles, layouts and bindings are stored in `LlandowAnalyser/preferences.json` under the user's configuration directory, such as `%APPDATA%` on Windows. A file that cannot be read is kept beside it as `preferences.json.unreadable-<hash>.bak`, the same rule the editor uses for its own per-user files.

Both executables use `le-ui` for the ribbon, theme, fonts and icons, and `le-files` for crash-safe writes and per-user files. The shared `le-telemetry` crate provides timing, channel, coverage and IPC code. The analyser uses `le-log-import` for offline input and `le-ltn` for subscriptions. The latter uses a pinned revision of the [LTN protocol](https://github.com/llandowtuning/ltn-protocol). Use `--features le-analyser/render-tests` when running the analyser tests on a machine with a graphics adapter to render the native views. Set `LT_RENDER_DIR` to an existing output directory for the images.
