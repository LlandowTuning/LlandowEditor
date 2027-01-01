use super::{
    Import, Layout, Options, TimeUnit,
    detect::{Plan, is_time, key, label, reader},
};
use csv::StringRecord;
use le_telemetry::{Channel, Gap, Mark, Quality, Sample};
use std::collections::{HashMap, HashSet};
use time::{OffsetDateTime, format_description::well_known::Rfc3339};

pub(crate) fn number(s: &str, comma: bool) -> Option<f64> {
    let n = if comma && s.contains(',') { s.replace(',', ".").parse::<f64>().ok()? } else { s.parse::<f64>().ok()? };
    n.is_finite().then_some(n)
}
pub(crate) fn utc(s: &str) -> Option<f64> {
    let date = OffsetDateTime::parse(s, &Rfc3339).ok()?;
    Some(date.unix_timestamp() as f64 + date.nanosecond() as f64 / 1e9)
}
fn seconds(s: &str, p: &Plan) -> Option<f64> {
    if let Some(val) = number(s, p.info.decimal_comma) {
        let scale = match p.info.time_unit {
            TimeUnit::Milliseconds => 1e-3,
            TimeUnit::Microseconds => 1e-6,
            TimeUnit::Nanoseconds => 1e-9,
            _ => 1.,
        };
        return Some(val * scale).filter(|v| v.abs() < 1e12);
    }
    if s.contains('T')
        && let Some(t) = utc(s)
    {
        return Some(t);
    }
    let clock = s.split_whitespace().find(|part| part.contains(':'))?;
    let mut parts = clock.rsplit(':');
    let sec = number(parts.next()?, p.info.decimal_comma)?;
    let min = parts.next()?.parse::<u32>().ok()?;
    let hr = parts.next().unwrap_or("0").parse::<u32>().ok()?;
    if parts.next().is_some() || !(0.0..60.0).contains(&sec) || min >= 60 && hr > 0 {
        return None;
    }
    Some(hr as f64 * 3600. + min as f64 * 60. + sec)
}

fn measurement(t: f64, field: &str, quality: &str, comma: bool) -> Sample {
    let mut s = Sample { t, ..Default::default() };
    if !quality.is_empty() && !quality.eq_ignore_ascii_case("good") && !quality.eq_ignore_ascii_case("ok") {
        s.quality = if quality.eq_ignore_ascii_case("unavailable") { Quality::Unavailable } else { Quality::Error };
    }
    if let Some(value) = number(field, comma) {
        s.value = Some(value)
    } else if matches!(field, "" | "-" | "---" | "--") || field.eq_ignore_ascii_case("n/a") || field.eq_ignore_ascii_case("null") {
        if s.quality == Quality::Good {
            s.quality = Quality::Unavailable
        }
    } else if field.parse::<f64>().is_ok() {
        s.quality = Quality::Error;
    } else {
        s.text = Some(field.to_owned());
        if field.eq_ignore_ascii_case("true") || field.eq_ignore_ascii_case("on") {
            s.value = Some(1.)
        }
        if field.eq_ignore_ascii_case("false") || field.eq_ignore_ascii_case("off") {
            s.value = Some(0.)
        }
    }
    s
}

type Column = Option<usize>;
fn val(row: &StringRecord, col: Column) -> &str {
    col.and_then(|i| row.get(i)).unwrap_or_default()
}

pub(crate) struct Fields {
    id: Column,
    name: Column,
    unit: Column,
    value: Column,
    text: Column,
    raw: Column,
    quality: Column,
    dropped: Column,
    source: Column,
    detail: Column,
}
impl Fields {
    pub fn new(headers: &[String], o: &Options) -> Self {
        let names: Vec<_> = headers.iter().map(|s| key(s)).collect();
        let col = |opts: &[&str]| opts.iter().find_map(|&needle| names.iter().position(|s| s == needle));
        Self {
            id: o.channel_column.or_else(|| col(&["channelid", "channelkey", "id", "channel", "signal", "name"])),
            name: col(&["name", "channel", "signal"]),
            unit: o.unit_column.or_else(|| col(&["unit", "units"])),
            value: o.value_column.or_else(|| col(&["engineeringvalue", "value"])),
            text: col(&["textvalue", "text"]),
            raw: col(&["raw", "rawvalue"]),
            quality: col(&["quality", "status"]),
            dropped: col(&["missingsequencecount", "dropped"]),
            source: col(&["providerid", "provider", "source", "sourceid"]),
            detail: col(&["detail"]),
        }
    }
    fn channel(&self, row: &StringRecord, base: &str) -> Channel {
        let id = val(row, self.id);
        let name = val(row, self.name);
        let source = val(row, self.source);
        Channel {
            id: id.into(),
            name: if name.is_empty() { id } else { name }.into(),
            unit: val(row, self.unit).into(),
            source: if source.is_empty() { base } else { source }.into(),
            ..Default::default()
        }
    }
    pub fn register(&self, import: &mut Import, row: &StringRecord) -> Result<(), String> {
        let c = self.channel(row, &import.log.format);
        if !c.id.is_empty() && !import.log.channels.iter().any(|ch| ch.id == c.id) {
            import.channel(c)?;
        }
        Ok(())
    }
}

fn long(import: &mut Import, plan: &Plan, content: &str, options: &Options, has_marks: bool) -> Result<(f64, f64), String> {
    let f = Fields::new(&plan.info.headers, options);
    if f.value.is_none_or(|v| v >= plan.info.headers.len()) || f.id.is_none_or(|v| v >= plan.info.headers.len()) {
        return Err("Long layout requires a channel ID and a value column.".into());
    }
    let header = |needle: &str| plan.info.headers.iter().position(|s| key(s) == needle);
    let run = header("runid");
    let base_utc = header("startutcunix");
    let timed = header("timeutc");
    let mut channels: HashMap<String, usize> = import.log.channels.iter().enumerate().map(|(i, c)| (c.id.clone(), i)).collect();
    let nexus = plan.info.format == "LT Nexus";
    let dyno = plan.info.format == super::DYNO_CSV;
    let mut first = f64::INFINITY;
    let mut last = f64::NEG_INFINITY;
    let mut mark_level = false;
    let mut rdr = reader(content, plan.info.delimiter);
    let mut row = StringRecord::new();
    let mut n = 0;
    while rdr.read_record(&mut row).map_err(|e| e.to_string())? {
        n += 1;
        if n <= plan.skip {
            continue;
        }
        let id = val(&row, f.id);
        let stamp = val(&row, Some(plan.info.time_column));
        if id.is_empty() || (nexus || dyno) && row.len() != plan.info.headers.len() {
            import.skipped += 1;
            continue;
        }
        let Some(t) = (if nexus { utc(stamp) } else { seconds(stamp, plan) }) else {
            import.skipped += 1;
            continue;
        };
        if !first.is_finite() {
            import.absolute = nexus || utc(stamp).is_some()
        }
        first = first.min(t);
        last = last.max(t);
        if dyno {
            check_run(import, val(&row, run))?;
            if import.log.start_utc.is_none() {
                import.log.start_utc = utc(val(&row, timed)).map(|v| v - t);
            }
        }
        if base_utc.is_some() && import.log.start_utc.is_none() {
            import.log.start_utc = number(val(&row, base_utc), false);
        }
        let source = val(&row, f.source);
        // A long export may interleave multiple publishers with the same ID.
        let key = if !dyno && !nexus && f.source.is_some() { format!("{}:{source}{id}", source.len()) } else { id.to_owned() };
        let idx = match channels.get(&key) {
            Some(&idx) => idx,
            None => {
                let idx = import.channel(f.channel(&row, &plan.info.format))?;
                channels.insert(key, idx);
                idx
            }
        };
        let unit = val(&row, f.unit);
        let channel = &mut import.log.channels[idx];
        if !unit.is_empty() && channel.unit.is_empty() {
            channel.unit = unit.into()
        }
        if !unit.is_empty() && channel.unit != unit {
            return Err(format!("Channel {id} changes unit at record {n}. Split the recording before import."));
        }
        let mut s = measurement(t, val(&row, f.value), val(&row, f.quality), plan.info.decimal_comma);
        s.raw = val(&row, f.raw).parse().ok();
        let txt = val(&row, f.text);
        if !txt.is_empty() {
            s.text = Some(txt.into());
            if val(&row, f.quality).eq_ignore_ascii_case("good") || val(&row, f.quality).is_empty() {
                s.quality = Quality::Good;
            }
        } else if s.quality != Quality::Good && !val(&row, f.detail).is_empty() {
            s.text = Some(val(&row, f.detail).into());
        }
        import.log.dropped = import.log.dropped.saturating_add(val(&row, f.dropped).parse::<u64>().unwrap_or(0));
        if !has_marks && id == "user.mark" {
            let high = s.number().is_some_and(|v| v >= 1.);
            if high && !mark_level {
                import.log.marks.push(Mark { t, label: format!("Mark {} (event {})", import.log.marks.len() + 1, val(&row, f.value)) })
            }
            mark_level = high;
        }
        if s.quality != Quality::Good {
            import.bad += 1
        }
        import.add(idx, s)?;
    }
    Ok((first, last))
}

fn dyno_unit(name: &str) -> &str {
    match name {
        "speedkmh" => "km/h",
        "rpm" => "rpm",
        "powerkw" | "effectivepowerkw" => "kW",
        "torquenm" | "effectivetorquenm" => "Nm",
        "forcen" => "N",
        "accelerationkmhpersecond" => "km/h/s",
        _ => "",
    }
}

fn wide(import: &mut Import, plan: &Plan, content: &str) -> Result<(f64, f64), String> {
    let p = &plan.info;
    let dyno = p.format == super::DYNO_CSV;
    let vcds = p.format == "VCDS";
    let race = p.format == "RaceChrono";
    let names: Vec<_> = p.headers.iter().map(|h| key(h)).collect();
    let col = |name: &str| names.iter().position(|s| s == name);
    let marker = col("marker").or(col("mark"));
    let run = col("runid");
    let utc_col = col("timestamputc").or(col("timeutc"));
    let mut ids = HashSet::new();
    let mut clock = p.time_column;
    let mut clocks = vec![p.time_column];
    let mut fields = Vec::new();
    for (i, header) in p.headers.iter().enumerate() {
        if i == p.time_column || vcds && is_time(header) {
            clock = i;
            if i != p.time_column {
                clocks.push(i)
            }
            continue;
        }
        if Some(i) == marker
            || (dyno
                && matches!(
                    names[i].as_str(),
                    "runid"
                        | "resultid"
                        | "sequence"
                        | "timestamputc"
                        | "timeutc"
                        | "monotonicticks"
                        | "source"
                        | "graphpowerunit"
                        | "graphtorqueunit"
                        | "graphspeedunit"
                        | "graphreciperevision"
                        | "graphbasis"
                        | "deletedfromeditedgraph"
                ))
        {
            continue;
        }
        if p.format == "Tactrix CSV" && names[i] == "sample" {
            continue;
        }
        let desc = plan.names.get(i).map(String::as_str).filter(|s| !s.is_empty()).unwrap_or(header);
        if desc.is_empty() {
            continue;
        }
        let (name, inline_unit) = if p.format == "Haltech raw counts" { (desc, "raw") } else { label(desc) };
        let unit = plan.units.get(i).map(String::as_str).filter(|s| !s.is_empty()).unwrap_or(inline_unit);
        let unit = if dyno && unit.is_empty() { dyno_unit(&names[i]) } else { unit };
        let id = if header.is_empty() { name } else { header };
        let mut id = id.to_owned();
        let source = plan.sources.get(i).filter(|s| !s.is_empty()).unwrap_or(&p.format).clone();
        while !ids.insert((source.clone(), id.clone())) {
            id.push_str(&format!(" #{}", i + 1))
        }
        let idx = import.channel(Channel { source, id, name: name.into(), unit: unit.into(), ..Default::default() })?;
        fields.push((i, clock, idx));
    }
    let mut times = vec![None; p.headers.len()];
    let mut previous: Option<f64> = None;
    let mut first = f64::INFINITY;
    let mut last = f64::NEG_INFINITY;
    let mut shift = 0.;
    let mut previous_marker = String::new();
    let mut reader = reader(content, p.delimiter);
    let mut r = StringRecord::new();
    let mut n = 0;
    let mut reset_count = 0;
    while reader.read_record(&mut r).map_err(|e| e.to_string())? {
        n += 1;
        if n <= plan.skip {
            continue;
        }
        if r.get(0).is_some_and(|s| s.starts_with("MARK")) {
            if let Some(t) = previous {
                import.log.marks.push(Mark { t, label: r.iter().collect::<Vec<_>>().join(" ") })
            }
            continue;
        }
        if r.len() > p.headers.len() && r.iter().skip(p.headers.len()).any(|s| !s.is_empty()) {
            import.skipped += 1;
            continue;
        }
        for &clock in &clocks {
            times[clock] = r.get(clock).and_then(|s| seconds(s, plan));
        }
        let Some(raw) = clocks.iter().find_map(|&c| times[c]) else {
            import.skipped += 1;
            continue;
        };
        let stamp = val(&r, Some(p.time_column));
        if !first.is_finite() {
            import.absolute = race && names[p.time_column] == "timestamp" || utc(stamp).is_some();
            if dyno {
                import.log.start_utc = utc(val(&r, utc_col)).map(|t| t - raw);
            }
        }
        if dyno {
            check_run(import, val(&r, run))?
        }
        if let Some(prev) = previous
            && !import.absolute
            && raw + shift < prev
        {
            if stamp.contains(':') && (prev - raw - shift) > 43200. {
                shift += 86400.;
            } else if !dyno && !vcds {
                // Keep reset sections disjoint without claiming a real duration.
                let boundary = prev + 0.001;
                shift = boundary - raw;
                import.log.gaps.push(Gap { start: prev, end: boundary, reason: "Time reset (duration unknown)".into() });
                reset_count += 1;
            }
        }
        let t = raw + shift;
        previous = Some(t);
        first = first.min(t);
        last = last.max(t);
        let mark = val(&r, marker);
        if !mark.is_empty() && mark != "0" && mark != previous_marker {
            import.log.marks.push(Mark { t, label: format!("Mark {mark}") });
        }
        if mark != previous_marker {
            previous_marker = mark.to_owned()
        }
        for &(i, clock, idx) in &fields {
            let Some(at) = times[clock] else { continue };
            let field = r.get(i).unwrap_or_default();
            let mut s = measurement(at + shift, field, "", p.decimal_comma);
            if p.format == "Haltech raw counts" {
                s.raw = field.parse().ok()
            }
            if s.quality == Quality::Error {
                import.bad += 1
            }
            import.add(idx, s)?;
        }
    }
    if reset_count > 0 {
        import.log.warnings.push(format!("{reset_count} clock resets. Sections separated by a 1 ms boundary of unknown real duration."))
    }
    Ok((first, last))
}

pub(crate) fn check_run(import: &mut Import, id: &str) -> Result<(), String> {
    if id.is_empty() {
        return Ok(());
    }
    if let Some(current) = &import.run_id {
        if current != id {
            return Err("Dynamometer CSV files refer to different runs.".into());
        }
    } else {
        import.run_id = Some(id.into())
    }
    Ok(())
}

pub(crate) fn parse(import: &mut Import, plan: &Plan, content: &str, options: &Options, has_marks: bool) -> Result<(f64, f64), String> {
    import.log.warnings.extend(plan.warnings.iter().cloned());
    if plan.info.layout == Layout::Long { long(import, plan, content, options, has_marks) } else { wide(import, plan, content) }
}
