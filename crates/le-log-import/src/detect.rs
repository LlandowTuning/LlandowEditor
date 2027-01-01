use super::{Layout, MAX_COLUMNS, Options, Preview, TimeUnit, text::number};
use csv::StringRecord;
use std::path::Path;

pub(crate) struct Plan {
    pub info: Preview,
    pub skip: usize,
    pub units: Vec<String>,
    pub names: Vec<String>,
    pub sources: Vec<String>,
    pub warnings: Vec<String>,
}

pub(crate) fn reader(text: &str, delimiter: u8) -> csv::Reader<&[u8]> {
    csv::ReaderBuilder::new().delimiter(delimiter).has_headers(false).trim(csv::Trim::All).flexible(true).from_reader(text.as_bytes())
}

pub(crate) fn key(s: &str) -> String {
    s.chars().filter(char::is_ascii_alphanumeric).map(|c| c.to_ascii_lowercase()).collect()
}

pub(crate) fn label(s: &str) -> (&str, &str) {
    for (open, close) in [('(', ')'), ('[', ']')] {
        if let Some((name, unit)) = s.strip_suffix(close).and_then(|a| a.rsplit_once(open))
            && !name.trim().is_empty()
        {
            return (name.trim(), unit.trim());
        }
    }
    (s, "")
}

pub(crate) fn is_time(s: &str) -> bool {
    matches!(
        key(label(s).0).as_str(),
        "time"
            | "timestamp"
            | "timestamputc"
            | "elapsed"
            | "elapsedseconds"
            | "elapsedtime"
            | "seconds"
            | "sec"
            | "logtime"
            | "runtime"
            | "duration"
            | "devicetime"
            | "offset"
            | "timems"
            | "timeus"
            | "timens"
            | "sampletime"
            | "datetime"
            | "unixtime"
            | "timeutc"
            | "stamp"
            | "timeofs"
            | "zeit"
            | "temps"
            | "zeitstempel"
    )
}

fn unit(s: &str) -> Option<TimeUnit> {
    match key(&s.replace(['μ', 'µ'], "u")).as_str() {
        "ms" | "msec" | "msecs" | "millisecond" | "milliseconds" | "timems" => Some(TimeUnit::Milliseconds),
        "us" | "usec" | "microsecond" | "microseconds" | "timeus" => Some(TimeUnit::Microseconds),
        "ns" | "nsec" | "nanosecond" | "nanoseconds" | "timens" => Some(TimeUnit::Nanoseconds),
        "s" | "sec" | "secs" | "second" | "seconds" | "elapsedseconds" | "unixtime" | "utc" | "timestamputc" => Some(TimeUnit::Seconds),
        _ => None,
    }
}

fn format(path: &Path, prefix: &str, h: &[String], delim: u8) -> &'static str {
    let has = |name: &str| h.iter().any(|s| s == name);
    let ext = path.extension().and_then(|s| s.to_str()).unwrap_or_default();
    let first = h.first().map(String::as_str).unwrap_or_default();
    if has("startutcunix") && has("channelid") && has("source") {
        "Llandow CSV"
    } else if has("timestamputc") && has("channelid") && has("value") {
        "LT Nexus"
    } else if (has("runid") && (has("elapsedseconds") || has("channelkey")))
        || (has("sequence") && has("elapsedtime") && (has("enginespeed") || has("channelkey")))
    {
        super::DYNO_CSV
    } else if has("stamp") || has("zeitstempel") || (has("marker") && h.iter().filter(|s| *s == "time").count() > 1) {
        "VCDS"
    } else if prefix.contains("RaceChrono") && has("fragmentid") {
        "RaceChrono"
    } else if prefix.contains("#Ecu CALID") || prefix.contains("#Ecu PRGID") {
        "MHD"
    } else if prefix.contains("BlueDriver Data Log") {
        "BlueDriver"
    } else if prefix.contains("HP Tuners") || prefix.contains("[Channel Information]") {
        "HP Tuners"
    } else if prefix.contains("MoTeC") {
        "MoTeC CSV"
    } else if prefix.contains("Tune Datalog export") {
        "Tune Datalog"
    } else if prefix.contains("VehiCAL") {
        "VehiCAL"
    } else if has("marker") && !has("syncstatus") {
        "CSV with markers"
    } else if has("devicetime") && has("gpstime") {
        "Torque Pro"
    } else if has("sample") && has("time") && first == "sample" {
        "Tactrix CSV"
    } else if first == "logtime" && has("clutchin") {
        "Woolich"
    } else if has("syncstatus") && has("lostsynccount") {
        "ME Tuner"
    } else if first == "runtime" && has("blm") {
        "DynamicEFI"
    } else if ext.eq_ignore_ascii_case("maxxlog") || ext.eq_ignore_ascii_case("MaxxECU-log") {
        "MaxxECU"
    } else if ext.eq_ignore_ascii_case("msl") || (delim == b'\t' && has("secl")) {
        "TunerStudio MSL"
    } else if delim != b',' && prefix.contains("engine/rpm") {
        "ECUMaster"
    } else if prefix.to_ascii_lowercase().contains("time (msec)") {
        "RomRaider CSV"
    } else {
        "Delimited text"
    }
}

fn find_header(text: &str, options: &Options) -> Result<(u8, usize, Vec<StringRecord>), String> {
    let mut best = None;
    let mut best_score = 0;
    let limit = options.header_row.unwrap_or(128);
    if limit > 4096 {
        return Err("The header must be in the first 4,097 records".into());
    }
    let delims = *b",;\t|";
    let choices = options.delimiter.as_slice();
    for &delim in if choices.is_empty() { &delims[..] } else { choices } {
        if matches!(delim, b'\r' | b'\n' | b'"' | 0) {
            return Err("Invalid delimiter".into());
        }
        let rows: Vec<_> = reader(text, delim).records().take(limit + 12).collect::<Result<_, _>>().map_err(|e| e.to_string())?;
        let mut candidate = None;
        for (n, r) in rows.iter().enumerate().take(limit + 1) {
            if r.len() < 2 || r.len() > MAX_COLUMNS || options.header_row.is_some_and(|idx| n != idx) {
                continue;
            }
            let timed = r.iter().any(is_time);
            if !timed && options.time_column.is_none() && options.header_row.is_none() {
                continue;
            }
            if !r.iter().any(|s| s.chars().any(char::is_alphabetic)) {
                continue;
            }
            let same = rows.iter().skip(n + 1).take(5).filter(|next| next.len() == r.len()).count();
            let score = 1
                + usize::from(timed) * 100
                + same * 5
                + r.len().min(32)
                + usize::from(r.iter().any(|s| s.eq_ignore_ascii_case("STAMP"))) * 80;
            if score > best_score {
                best_score = score;
                candidate = Some(n)
            }
        }
        if let Some(n) = candidate {
            best = Some((delim, n, rows))
        }
    }
    best.ok_or_else(|| "Could not identify a delimited log. Select the header row and time column, or export the recording as CSV.".into())
}

fn strings(r: &StringRecord) -> Vec<String> {
    r.iter().map(str::to_owned).collect()
}

/// NSP's %DataLog% is a list of channel descriptors followed by raw
/// counts. It is not a flat export in the user's configured display units.
fn haltech(prefix: &str) -> Result<Plan, String> {
    let mut headers = vec!["Time".to_string()];
    let mut names = vec!["Time".to_string()];
    let mut skip = None;
    let mut example = Vec::new();
    for (n, result) in reader(prefix, b',').into_records().enumerate() {
        let r = result.map_err(|e| e.to_string())?;
        let first = r.get(0).unwrap_or_default();
        if skip.is_some() || first.matches(':').count() == 2 && first.as_bytes().first().is_some_and(u8::is_ascii_digit) {
            if skip.is_none() && r.len() != headers.len() {
                return Err("Haltech channel count disagrees with the data.".into());
            }
            skip.get_or_insert(n);
            example.push(strings(&r));
            if example.len() == 5 {
                break;
            }
        } else if let Some((k, v)) = first.split_once(':') {
            if k.trim() == "Channel" {
                if headers.len() >= MAX_COLUMNS {
                    return Err("Too many Haltech channels".into());
                }
                let name = r.iter().skip(1).fold(v.trim().to_string(), |a, b| format!("{a}, {b}"));
                names.push(format!("Raw {name}"));
                headers.push(name);
            } else if k.trim() == "ID" && headers.len() > 1 {
                *headers.last_mut().unwrap() = format!("ID {}", v.trim());
            }
        }
    }
    let skip = skip.ok_or("No Haltech data rows found after the channel descriptors.")?;
    let units = vec!["raw".to_string(); headers.len()];
    let info = Preview {
        headers,
        rows: example,
        format: "Haltech raw counts".into(),
        delimiter: b',',
        layout: Layout::Wide,
        time_unit: TimeUnit::Seconds,
        ..Default::default()
    };
    Ok(Plan {
        info,
        skip,
        units,
        names,
        sources: vec![],
        warnings: vec!["Haltech raw counts only. Export engineering units in NSP before comparing values with a calibration.".into()],
    })
}

pub(crate) fn detect(path: &Path, text: &str, options: &Options) -> Result<Plan, String> {
    // Only a prefix is needed to resolve the schema. Bound work even for wide files.
    let prefix = &text[..text.floor_char_boundary((512 * 1024).min(text.len()))];
    if prefix.starts_with("%DataLog%") {
        return haltech(prefix);
    }
    let (delimiter, n, rows) = find_header(prefix, options)?;
    let headers = strings(&rows[n]);
    let h: Vec<_> = headers.iter().map(|s| key(label(s).0)).collect();
    let find = |name: &str| h.iter().position(|s| s == name);
    let format = format(path, prefix.lines().take(132).collect::<Vec<_>>().join("\n").as_str(), &h, delimiter);
    let idx = options
        .time_column
        .or_else(|| find("elapsedseconds"))
        .or_else(|| if format == super::DYNO_CSV { find("elapsedtime") } else { None })
        .or_else(|| find("devicetime"))
        .or_else(|| headers.iter().position(|s| is_time(s)))
        .ok_or("Select a column containing elapsed time or a timestamp")?;
    if idx >= headers.len() {
        return Err("Time column is outside the selected header".into());
    }
    let layout = match options.layout {
        Layout::Auto
            if (find("value").is_some() || find("engineeringvalue").is_some() || options.value_column.is_some())
                && (["channelid", "channelkey", "channel", "signal", "name", "id"].iter().any(|s| find(s).is_some())
                    || options.channel_column.is_some()) =>
        {
            Layout::Long
        }
        Layout::Auto => Layout::Wide,
        l => l,
    };
    let mut skip = n + 1;
    let mut names = Vec::new();
    let mut units = Vec::new();
    let mut sources = Vec::new();
    let mut warnings = Vec::new();
    let next = |i: usize| rows.get(i).map(strings).unwrap_or_default();
    let data_start = rows.iter().enumerate().skip(n + 1).take(6).find_map(|(i, r)| {
        let t = r.get(idx)?;
        (number(t, true).is_some() || t.contains(':') && t.chars().any(|c| c.is_ascii_digit())).then_some(i)
    });
    if let Some(first) = data_start {
        if format == "VCDS" {
            // Classic VCDS combines TIME and STAMP on two lines. UDS logs
            // place the identifiers, descriptions and units on separate rows.
            if first >= n + 3 {
                names = next(n + 1)
            }
            if first >= n + 2 {
                units = next(first - 1)
            }
            if first == n + 2 && units.iter().any(|u| u.eq_ignore_ascii_case("STAMP")) {
                names = std::mem::take(&mut units);
            }
            skip = first;
        } else if format == "HP Tuners" && first >= n + 2 {
            units = next(n + 1);
            skip = first;
        } else if format == "RaceChrono" && first >= n + 3 {
            units = next(n + 1);
            sources = next(n + 2);
            skip = n + 3;
        } else if first > n + 1 {
            let pre = &rows[n + 1..first];
            // Only consume text-only header lines. Never discard a sample
            // because its timestamp is invalid or its columns are incomplete.
            let header_like = |r: &StringRecord| r.len() >= 2 && !r.iter().any(|s| number(s, true).is_some());
            if pre.iter().all(header_like) {
                if pre.len() > 1 {
                    names = strings(&pre[0]);
                }
                units = strings(&pre[pre.len() - 1]);
                skip = first;
            }
        }
    }
    if format == "VCDS" && names.is_empty() && n > 0 {
        let previous = &rows[n - 1];
        if previous.len() == headers.len() && previous.iter().any(|s| s.eq_ignore_ascii_case("TIME")) {
            names = headers.clone();
        }
    }
    let decimal_comma = options
        .decimal_comma
        .unwrap_or_else(|| rows.iter().skip(skip).take(6).any(|r| r.iter().any(|s| s.contains(',') && number(s, true).is_some())));
    let time_unit = match options.time_unit {
        TimeUnit::Auto => unit(label(&headers[idx]).1)
            .or_else(|| unit(&headers[idx]))
            .or_else(|| units.get(idx).and_then(|s| unit(s)))
            .unwrap_or_else(|| {
                if format == "Delimited text" && rows.get(skip).and_then(|r| r.get(idx)).is_some_and(|s| !s.contains(':')) {
                    warnings.push("No time unit in the header. Assuming seconds. Use the import settings to override.".into())
                }
                TimeUnit::Seconds
            }),
        unit => unit,
    };
    Ok(Plan {
        info: Preview {
            headers,
            rows: rows.iter().skip(skip).take(5).map(strings).collect(),
            format: format.into(),
            header_row: n,
            delimiter,
            decimal_comma,
            time_column: idx,
            time_unit,
            layout,
        },
        skip,
        units,
        names,
        sources,
        warnings,
    })
}
