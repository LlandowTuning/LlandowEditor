//! Native project recordings (.ltlog v1).
//!
//! The envelope is LTLOG + NUL, a little-endian u16 version, the SHA-256
//! of the remaining bytes, then a single gzip member. The payload follows
//! write_body in order, with little-endian integers and IEEE-754 doubles,
//! u32 lengths for lists and UTF-8 strings, and 0/1 flags for optional
//! metadata. Sample flags pack the quality (low two bits) and the presence
//! of a value, raw count and text. Changes to this layout need a new version.
//!
//! Decode the original measurements directly. Never normalise a second time,
//! convert units, drop unpaired readings or rebase timestamps on project open.
use crate::{Channel, Gap, Log, Mark, Quality, Sample};
use flate2::{Compression, bufread::GzDecoder, write::GzEncoder};
use sha2::{Digest, Sha256};
use std::{
    fs::File,
    io::{self, BufReader, BufWriter, Read, Write},
    path::Path,
};

const MAGIC: &[u8; 6] = b"LTLOG\0";
const VERSION: u16 = 1;
const HEADER: usize = 8 + 32;
/// Maximum project attachment size including the native header.
pub const MAX_ENCODED_BYTES: usize = 256 << 20;
const BODY_LIMIT: u64 = 448 << 20;
const TEXT_LIMIT: usize = 256 << 20;
const STRING_LIMIT: usize = 16 << 20;
const CHANNELS: usize = 4096;
const SAMPLES: usize = 5_000_000;
const STATES: usize = 262_144;
const ANNOTATIONS: usize = 100_000;

const VALUE: u8 = 4;
const RAW: u8 = 8;
const TEXT: u8 = 16;

fn invalid(message: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message)
}

fn check(log: &Log) -> io::Result<()> {
    if log.channels.len() > CHANNELS || log.channels.iter().all(|c| c.samples.is_empty()) {
        return Err(invalid("A project recording needs timed samples and at most 4,096 channels"));
    }
    if log.marks.len().max(log.gaps.len()).max(log.warnings.len()) > ANNOTATIONS {
        return Err(invalid("Too many marks, gaps or warnings"));
    }
    if log.start_utc.is_some_and(|utc| !utc.is_finite())
        || !log.marks.iter().all(|m| m.t.is_finite())
        || !log.marks.is_sorted_by(|a, b| a.t <= b.t)
        || !log.gaps.iter().all(|g| g.start.is_finite() && g.end.is_finite() && g.start < g.end)
        || !log.gaps.is_sorted_by(|a, b| a.end <= b.start)
    {
        return Err(invalid("Invalid project recording timeline"));
    }
    let mut samples = SAMPLES;
    let mut states = STATES;
    for c in &log.channels {
        if c.samples.len() > samples || c.states.len() > states {
            return Err(invalid("Too many channel samples or states"));
        }
        samples -= c.samples.len();
        states -= c.states.len();
        if c.rate_hz.is_some_and(|r| !r.is_finite() || r < 0.)
            || c.states.iter().any(|(v, _)| !v.is_finite())
            || !c.samples.is_sorted_by(|a, b| a.t <= b.t)
            || c.samples.iter().any(|s| !s.t.is_finite() || s.value.is_some_and(|v| !v.is_finite()))
        {
            return Err(invalid("Invalid channel values, sample order or rate"));
        }
    }
    Ok(())
}

// Buffered writes avoid a compressor call for every scalar. Limit both
// string sizes and the aggregate so anything we write can be opened again.
struct Output<W> {
    writer: W,
    text_left: usize,
}

impl<W: Write> Output<W> {
    fn put<const N: usize>(&mut self, bytes: [u8; N]) -> io::Result<()> {
        self.writer.write_all(&bytes)
    }
    fn count(&mut self, len: usize) -> io::Result<()> {
        self.put((len as u32).to_le_bytes())
    }
    fn text(&mut self, text: &str) -> io::Result<()> {
        if text.len() > self.text_left.min(STRING_LIMIT) {
            return Err(invalid("Project recording contains too much text"));
        }
        self.text_left -= text.len();
        self.count(text.len())?;
        self.writer.write_all(text.as_bytes())
    }
    fn optional<const N: usize>(&mut self, bytes: Option<[u8; N]>) -> io::Result<()> {
        self.put([u8::from(bytes.is_some())])?;
        if let Some(value) = bytes {
            self.put(value)?;
        }
        Ok(())
    }
    fn write_body(&mut self, log: &Log) -> io::Result<()> {
        self.text(&log.name)?;
        self.text(&log.format)?;
        self.optional(log.start_utc.map(f64::to_le_bytes))?;
        self.put(log.dropped.to_le_bytes())?;
        self.count(log.warnings.len())?;
        for text in &log.warnings {
            self.text(text)?;
        }
        self.count(log.marks.len())?;
        for mark in &log.marks {
            self.put(mark.t.to_le_bytes())?;
            self.text(&mark.label)?;
        }
        self.count(log.gaps.len())?;
        for gap in &log.gaps {
            self.put(gap.start.to_le_bytes())?;
            self.put(gap.end.to_le_bytes())?;
            self.text(&gap.reason)?;
        }
        self.count(log.channels.len())?;
        for channel in &log.channels {
            self.text(&channel.source)?;
            self.text(&channel.id)?;
            self.text(&channel.name)?;
            self.text(&channel.unit)?;
            self.optional(channel.priority.map(u16::to_le_bytes))?;
            self.optional(channel.rate_hz.map(f64::to_le_bytes))?;
            self.count(channel.states.len())?;
            for (value, label) in &channel.states {
                self.put(value.to_le_bytes())?;
                self.text(label)?;
            }
            self.count(channel.samples.len())?;
            for s in &channel.samples {
                let mut flags = match s.quality {
                    Quality::Good => 0,
                    Quality::Unavailable => 1,
                    Quality::Error => 2,
                };
                if s.value.is_some() {
                    flags |= VALUE;
                }
                if s.raw.is_some() {
                    flags |= RAW;
                }
                if s.text.is_some() {
                    flags |= TEXT;
                }
                self.put(s.t.to_le_bytes())?;
                self.put([flags])?;
                if let Some(v) = s.value {
                    self.put(v.to_le_bytes())?;
                }
                if let Some(raw) = s.raw {
                    self.put(raw.to_le_bytes())?;
                }
                if let Some(text) = &s.text {
                    self.text(text)?;
                }
            }
        }
        Ok(())
    }
}

struct Input<R> {
    reader: R,
    text_left: usize,
}

impl<R: Read> Input<R> {
    fn get<const N: usize>(&mut self) -> io::Result<[u8; N]> {
        let mut bytes = [0; N];
        self.reader.read_exact(&mut bytes)?;
        Ok(bytes)
    }
    fn count(&mut self, max: usize) -> io::Result<usize> {
        let n = u32::from_le_bytes(self.get()?) as usize;
        if n > max {
            return Err(invalid("Recording count or field exceeds the native log limit"));
        }
        Ok(n)
    }
    fn text(&mut self) -> io::Result<String> {
        let len = self.count(self.text_left.min(STRING_LIMIT))?;
        self.text_left -= len;
        let mut bytes = vec![0; len];
        self.reader.read_exact(&mut bytes)?;
        String::from_utf8(bytes).map_err(|_| invalid("Invalid UTF-8 in project recording"))
    }
    fn optional<const N: usize>(&mut self) -> io::Result<Option<[u8; N]>> {
        match self.get()? {
            [0] => Ok(None),
            [1] => self.get().map(Some),
            _ => Err(invalid("Unknown field tag in project recording")),
        }
    }
    fn number(&mut self) -> io::Result<f64> {
        self.get().map(f64::from_le_bytes)
    }
    fn sample(&mut self) -> io::Result<Sample> {
        let t = self.number()?;
        let [flags] = self.get()?;
        let quality = match flags & !(VALUE | RAW | TEXT) {
            0 => Quality::Good,
            1 => Quality::Unavailable,
            2 => Quality::Error,
            _ => return Err(invalid("Unknown sample flags in project recording")),
        };
        let value = (flags & VALUE != 0).then(|| self.number()).transpose()?;
        let raw = (flags & RAW != 0).then(|| self.get().map(i64::from_le_bytes)).transpose()?;
        let text = (flags & TEXT != 0).then(|| self.text()).transpose()?;
        Ok(Sample { t, quality, value, raw, text })
    }
    fn read_body(&mut self) -> io::Result<Log> {
        let mut log = Log {
            name: self.text()?,
            format: self.text()?,
            start_utc: self.optional()?.map(f64::from_le_bytes),
            dropped: u64::from_le_bytes(self.get()?),
            ..Log::default()
        };
        for _ in 0..self.count(ANNOTATIONS)? {
            log.warnings.push(self.text()?);
        }
        for _ in 0..self.count(ANNOTATIONS)? {
            log.marks.push(Mark { t: self.number()?, label: self.text()? });
        }
        for _ in 0..self.count(ANNOTATIONS)? {
            log.gaps.push(Gap { start: self.number()?, end: self.number()?, reason: self.text()? });
        }
        let mut samples = SAMPLES;
        let mut states = STATES;
        for _ in 0..self.count(CHANNELS)? {
            let mut c = Channel {
                source: self.text()?,
                id: self.text()?,
                name: self.text()?,
                unit: self.text()?,
                priority: self.optional()?.map(u16::from_le_bytes),
                rate_hz: self.optional()?.map(f64::from_le_bytes),
                ..Channel::default()
            };
            let labels = self.count(states)?;
            states -= labels;
            for _ in 0..labels {
                c.states.push((self.number()?, self.text()?));
            }
            let n = self.count(samples)?;
            samples -= n;
            for _ in 0..n {
                // The count comes from the file, so make room only as samples
                // arrive: a short file cannot claim hundreds of megabytes.
                let held = c.samples.len();
                if held == c.samples.capacity() {
                    let more = (n - held).min(held.max(4096));
                    c.samples.try_reserve_exact(more).map_err(|_| invalid("Insufficient memory for recording"))?;
                }
                c.samples.push(self.sample()?);
            }
            log.channels.push(c);
        }
        Ok(log)
    }
}

// Reject an oversized compressed attachment while streaming, before it can
// consume memory for an additional full copy of the recording.
struct Encoded(Vec<u8>);

impl Write for Encoded {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        if bytes.len() > MAX_ENCODED_BYTES - self.0.len() {
            return Err(invalid("Compressed recording exceeds 256 MiB"));
        }
        self.0.extend_from_slice(bytes);
        Ok(bytes.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

fn write_recording(log: &Log) -> io::Result<Vec<u8>> {
    check(log)?;
    let encoder = GzEncoder::new(Encoded(vec![0; HEADER]), Compression::fast());
    let mut out = Output { writer: BufWriter::with_capacity(64 << 10, encoder), text_left: TEXT_LIMIT };
    out.write_body(log)?;
    let Encoded(mut bytes) = out.writer.into_inner().map_err(|e| e.into_error())?.finish()?;
    let (header, payload) = bytes.split_at_mut(HEADER);
    header[..6].copy_from_slice(MAGIC);
    header[6..8].copy_from_slice(&VERSION.to_le_bytes());
    header[8..].copy_from_slice(&Sha256::digest(payload));
    Ok(bytes)
}

/// Store the normalised recording, preserving its original name and format.
pub fn encode(log: &Log) -> Result<Vec<u8>, String> {
    write_recording(log).map_err(|e| format!("Cannot store native log. {e}"))
}

fn read_recording(bytes: &[u8]) -> io::Result<Log> {
    if bytes.len() > MAX_ENCODED_BYTES {
        return Err(invalid("Recording exceeds 256 MiB"));
    }
    if bytes.len() < HEADER || !bytes.starts_with(MAGIC) {
        return Err(invalid("Missing native log header"));
    }
    if bytes[6..8] != VERSION.to_le_bytes() {
        return Err(invalid("Unsupported native log version"));
    }
    let mut payload = &bytes[HEADER..];
    if Sha256::digest(payload)[..] != bytes[8..HEADER] {
        return Err(invalid("Native log checksum mismatch"));
    }
    // v1 writes no optional gzip header fields (filenames, comments or extra data).
    if payload.get(3) != Some(&0) {
        return Err(invalid("Invalid native compression header"));
    }
    let gzip = GzDecoder::new(&mut payload).take(BODY_LIMIT + 1);
    let mut input = Input { reader: BufReader::with_capacity(64 << 10, gzip), text_left: TEXT_LIMIT };
    let log = input.read_body()?;
    // Reading past the last field also verifies the gzip trailer. Neither
    // another member nor any extra bytes inside or outside it are valid.
    if input.reader.read(&mut [0])? != 0 || input.reader.get_ref().limit() == 0 || !payload.is_empty() {
        return Err(invalid("Excess data in native log"));
    }
    check(&log)?;
    Ok(log)
}

/// Decode exactly one complete .ltlog recording.
pub fn decode(bytes: &[u8]) -> Result<Log, String> {
    read_recording(bytes).map_err(|e| format!("Cannot open native log. {e}"))
}

fn read_file(path: &Path) -> io::Result<Vec<u8>> {
    let mut file = File::open(path)?;
    let meta = file.metadata()?;
    if !meta.is_file() || meta.len() > MAX_ENCODED_BYTES as u64 {
        return Err(invalid("Select a recording file up to 256 MiB"));
    }
    let mut bytes = vec![0; meta.len() as usize];
    file.read_exact(&mut bytes)?;
    if file.read(&mut [0])? != 0 {
        return Err(invalid("Recording changed while opening"));
    }
    Ok(bytes)
}

pub fn load(path: &Path) -> Result<Log, String> {
    decode(&read_file(path).map_err(|e| e.to_string())?)
}

/// Compare the entire file against its project receipt before decoding the
/// same bytes, avoiding a second open if someone replaces the attachment.
pub fn load_verified(path: &Path, sha256: &str) -> Result<Log, String> {
    let bytes = read_file(path).map_err(|e| e.to_string())?;
    if !format!("{:x}", Sha256::digest(&bytes)).eq_ignore_ascii_case(sha256) {
        return Err("Recording differs from the saved project attachment.".into());
    }
    decode(&bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn recording() -> Log {
        Log {
            name: "Banc d’essai".into(),
            format: "LTN capture".into(),
            dropped: 3,
            start_utc: Some(1_782_026_560.123456),
            marks: vec![Mark { t: 0.012345678901234567, label: "Trigger".into() }],
            warnings: vec!["Recovered capture".into()],
            gaps: vec![Gap { start: 0.05, end: 0.10, reason: "Disconnected".into() }],
            channels: vec![
                Channel {
                    source: "Bench".into(),
                    id: "1".into(),
                    name: "Engine".into(),
                    unit: "°C".into(),
                    priority: Some(u16::MAX),
                    rate_hz: Some(50.),
                    states: vec![(1.2345678901234567, "Active".into())],
                    samples: vec![
                        Sample { t: 0., value: Some(-0.), raw: Some(i64::MIN), text: Some("Start".into()), quality: Quality::Good },
                        Sample { t: 0., value: None, raw: Some(i64::MAX), text: Some("Bad".into()), quality: Quality::Error },
                        Sample { t: 0.012345678901234567, quality: Quality::Unavailable, ..Sample::default() },
                        Sample { t: 0.10, value: Some(f64::from_bits(1)), ..Sample::default() },
                    ],
                },
                Channel { id: "2".into(), ..Channel::default() },
            ],
        }
    }

    #[test]
    fn native_file_preserves_bits_metadata_and_verified_identity() {
        let log = recording();
        let bytes = encode(&log).unwrap();
        let recovered = decode(&bytes).unwrap();
        assert_eq!(recovered, log);
        assert_eq!(recovered.channels[0].samples[0].value.unwrap().to_bits(), (-0_f64).to_bits());
        assert_eq!(encode(&recovered).unwrap(), bytes);

        let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
        let path = std::env::temp_dir().join(format!("native-{}-{stamp}.ltlog", std::process::id()));
        File::create_new(&path).unwrap().write_all(&bytes).unwrap();
        assert_eq!(load(&path).unwrap(), log);
        let hash = format!("{:x}", Sha256::digest(&bytes));
        assert_eq!(load_verified(&path, &hash).unwrap(), log);
        let revised = Log { name: "Other recording".into(), ..log };
        std::fs::write(&path, encode(&revised).unwrap()).unwrap();
        assert!(load_verified(&path, &hash).is_err());
        std::fs::remove_file(path).unwrap();
    }

    fn wrap(payload: &[u8]) -> Vec<u8> {
        let mut bytes = Vec::from(MAGIC.as_slice());
        bytes.extend(VERSION.to_le_bytes());
        bytes.extend(Sha256::digest(payload));
        bytes.extend(payload);
        bytes
    }

    fn compressed(data: &[u8]) -> Vec<u8> {
        let mut writer = GzEncoder::new(Vec::new(), Compression::fast());
        writer.write_all(data).unwrap();
        wrap(&writer.finish().unwrap())
    }

    #[test]
    fn frozen_v1_payload_can_still_be_read() {
        // Independent wire fixture catches an encoder and decoder changing
        // together. One rpm sample, with both engineering value and raw count.
        let v1 = b"\x01\0\0\0A\x03\0\0\0CSV\0\
                   \0\0\0\0\0\0\0\0\
                   \0\0\0\0\0\0\0\0\0\0\0\0\
                   \x01\0\0\0\
                   \x01\0\0\0S\x01\0\0\0I\x03\0\0\0RPM\x03\0\0\0rpm\
                   \0\0\0\0\0\0\x01\0\0\0\
                   \0\0\0\0\0\0\xe0\x3f\x0c\
                   \0\0\0\0\0\xc0\x92\x40\x60\x09\0\0\0\0\0\0";
        let log = decode(&compressed(v1)).unwrap();
        assert_eq!(log.name, "A");
        assert_eq!(log.format, "CSV");
        assert_eq!(log.channels[0].unit, "rpm");
        assert_eq!(log.channels[0].samples, [Sample { t: 0.5, value: Some(1200.), raw: Some(2400), ..Sample::default() }]);
        let mut output = Output { writer: Vec::new(), text_left: TEXT_LIMIT };
        output.write_body(&log).unwrap();
        assert_eq!(output.writer, v1);
    }
    #[test]
    fn rejects_corruption_uncommitted_tail_and_multiple_gzip_members() {
        let mut bytes = encode(&recording()).unwrap();
        for n in 0..bytes.len() {
            assert!(decode(&bytes[..n]).is_err());
        }
        let payload = &bytes[HEADER..];
        assert!(decode(&wrap(&payload[..payload.len() - 1])).is_err());
        assert!(decode(&wrap(&[payload, payload].concat())).is_err());
        let mut body = Vec::new();
        GzDecoder::new(payload).read_to_end(&mut body).unwrap();
        body.push(42);
        assert!(decode(&compressed(&body)).is_err());
        bytes[6] = 2;
        assert!(decode(&bytes).unwrap_err().contains("version"));
        bytes[6] = 1;
        bytes[HEADER + 12] ^= 1;
        assert!(decode(&bytes).unwrap_err().contains("checksum"));
    }

    #[test]
    fn rejects_invalid_samples_and_unbounded_allocations() {
        assert!(decode(&compressed(&u32::MAX.to_le_bytes())).unwrap_err().contains("limit"));
        assert!(encode(&Log::default()).is_err());
        let mut log = recording();
        log.channels[0].samples[1].t = 30.;
        assert!(encode(&log).is_err());
        let mut unchecked = Output { writer: Vec::new(), text_left: TEXT_LIMIT };
        unchecked.write_body(&log).unwrap();
        assert!(decode(&compressed(&unchecked.writer)).is_err());
        log.channels[0].samples[1].t = f64::NAN;
        assert!(encode(&log).is_err());
    }

    #[test]
    fn repeated_signals_are_compressed_and_cross_buffer_boundaries() {
        let mut log = recording();
        log.channels[0].samples =
            (0..100_000).map(|i| Sample { t: f64::from(i) / 100., value: Some(1200.), ..Sample::default() }).collect();
        let bytes = encode(&log).unwrap();
        assert!(bytes.len() < 1_000_000);
        assert_eq!(decode(&bytes).unwrap(), log);
    }
}
