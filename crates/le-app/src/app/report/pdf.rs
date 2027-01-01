//! Single-font, fixed A4 vector pages. Project strings never become PDF
//! syntax. Only measured glyph IDs are emitted in the text operators.
use std::{collections::BTreeMap, fmt::Write as _};
use ttf_parser::{Face, GlyphId};

const FONT: &[u8] = epaint_default_fonts::UBUNTU_LIGHT;
pub(super) const INK: &str = "0.08 0.16 0.25";
pub(super) const GREY: &str = "0.30 0.38 0.46";
pub(super) const TEAL: &str = "0.00 0.40 0.39";
pub(super) const RED: &str = "0.70 0.19 0.08";
const PAPER: &str = "0.94 0.96 0.97";

pub(super) struct Pdf {
    face: Face<'static>,
    glyphs: BTreeMap<u16, char>,
    pages: Vec<String>,
    date: String,
    /// What the foot of every page says the document is.
    footer: String,
    pub y: i32,
}
impl Pdf {
    pub fn new(date: String) -> Self {
        Self::titled(date, "Calibration change report     /     Working image")
    }
    /// A document whose pages say `footer` at their foot.
    pub fn titled(date: String, footer: &str) -> Self {
        let face = Face::parse(FONT, 0).expect("bundled Ubuntu Light");
        let mut pdf = Self { face, glyphs: BTreeMap::new(), pages: vec![], date, footer: footer.into(), y: 0 };
        pdf.page();
        pdf
    }
    /// Start a new page now.
    pub fn page(&mut self) {
        self.pages.push(String::with_capacity(8192));
        self.rect(0, 833, 595, 9, TEAL);
        self.text(40, 801, 11, TEAL, "LLANDOW   /   EDITOR", 240);
        self.text(430, 801, 10, GREY, &self.date.clone(), 125);
        self.rect(40, 46, 515, 1, PAPER);
        self.text(40, 28, 9, GREY, &self.footer.clone(), 409);
        self.text(502, 28, 9, GREY, &format!("Page {}", self.pages.len()), 53);
        self.y = 760;
    }
    pub fn room(&mut self, needed: i32) {
        if self.y - needed < 59 {
            self.page();
        }
    }
    fn cmd(&mut self, line: String) {
        let pg = self.pages.last_mut().unwrap();
        pg.push_str(&line);
        pg.push('\n');
    }
    pub fn rect(&mut self, x: i32, y: i32, w: i32, h: i32, colour: &str) {
        self.cmd(format!("{colour} rg {x} {y} {w} {h} re f"));
    }
    pub fn text(&mut self, x: i32, y: i32, size: i32, colour: &str, s: &str, max: i32) {
        let mut glyphs = String::new();
        let mut length = 0;
        let scale = self.face.units_per_em() as i32;
        let limit = max * scale;
        let mut iter = s.chars().peekable();
        while let Some(ch) = iter.next() {
            let ch = if ch.is_control() { ' ' } else { ch };
            let (mut glyph, mut ch) = self.face.glyph_index(ch).map_or_else(|| (self.face.glyph_index('?').unwrap(), '?'), |v| (v, ch));
            length += size * i32::from(self.face.glyph_hor_advance(glyph).unwrap_or(0));
            let clipped = length > limit || (iter.peek().is_some() && length + size * scale > limit);
            if clipped {
                ch = '…';
                glyph = self.face.glyph_index(ch).unwrap_or(GlyphId(0));
            }
            self.glyphs.insert(glyph.0, ch);
            write!(glyphs, "{:04X}", glyph.0).unwrap();
            if clipped {
                break;
            }
        }
        self.cmd(format!("BT /F1 {size} Tf {colour} rg {x} {y} Td <{glyphs}> Tj ET"));
    }
    /// The width of `s` in points, rounded up.
    pub fn width(&self, size: i32, s: &str) -> i32 {
        let fallback = self.face.glyph_index('?').unwrap_or(GlyphId(0));
        let units: i32 =
            s.chars().map(|c| i32::from(self.face.glyph_hor_advance(self.face.glyph_index(c).unwrap_or(fallback)).unwrap_or(0))).sum();
        let scale = i32::from(self.face.units_per_em());
        (units * size + scale - 1) / scale
    }
    /// Text that ends at `right`, cut short if it is wider than `max`.
    pub fn text_right(&mut self, right: i32, y: i32, size: i32, colour: &str, s: &str, max: i32) {
        let width = self.width(size, s).min(max);
        // The cut looks a whole letter ahead: leave it that room.
        self.text(right - width, y, size, colour, s, max + size);
    }
    pub fn line(&mut self, s: &str, size: i32, colour: &str) {
        self.room(size + 7);
        self.text(40, self.y, size, colour, s, 515);
        self.y -= size + 7;
    }
    pub fn heading(&mut self, s: &str) {
        self.room(66);
        self.y -= 6;
        self.line(s, 15, INK);
    }
    pub fn pair(&mut self, label: &str, value: &str) {
        self.room(18);
        self.text(40, self.y, 10, GREY, label, 112);
        self.text(156, self.y, 10, INK, value, 399);
        self.y -= 17;
    }
    pub fn chart(&mut self, points: &[(u32, u32)]) {
        if points.is_empty() {
            return;
        }
        let min = points.iter().map(|&(a, b)| a.min(b)).min().unwrap();
        let max = points.iter().map(|&(a, b)| a.max(b)).max().unwrap();
        let bottom = self.y - 57;
        self.rect(40, bottom, 515, 62, PAPER);
        let x = |n: usize| 51. + 490. * n as f64 / (points.len() - 1).max(1) as f64;
        let y = |v: u32| bottom as f64 + 6. + 50. * (v - min) as f64 / (max - min).max(1) as f64;
        for (before, ink) in [(true, GREY), (false, TEAL)] {
            let mut cmd = format!("q {ink} RG 1.4 w 1 j ");
            if before {
                cmd.push_str("[3 2] 0 d ");
            }
            for (n, &(a, b)) in points.iter().enumerate() {
                let op = if n == 0 { "m" } else { "l" };
                write!(cmd, "{:.1} {:.1} {op} ", x(n), y(if before { a } else { b })).unwrap();
            }
            if points.len() == 1 {
                write!(cmd, "541 {:.1} l ", y(if before { points[0].0 } else { points[0].1 })).unwrap();
            }
            cmd.push_str("S Q");
            self.cmd(cmd);
        }
        self.y = bottom - 14;
        self.line(&format!("Raw field range {min} to {max}     /     dashed grey   Original      solid teal   Working"), 9, GREY);
    }
    pub fn finish(self) -> Vec<u8> {
        let mut parts = vec![b"<< /Type /Catalog /Pages 2 0 R >>".to_vec()];
        let ids = (0..self.pages.len()).map(|i| format!("{} 0 R", 9 + 2 * i)).collect::<Vec<_>>().join(" ");
        parts.push(format!("<< /Type /Pages /Count {} /Kids [{ids}] >>", self.pages.len()).into_bytes());
        parts.push(
            b"<< /Type /Font /Subtype /Type0 /BaseFont /Ubuntu-Light /Encoding /Identity-H /DescendantFonts [4 0 R] /ToUnicode 7 0 R >>"
                .to_vec(),
        );
        let units = self.face.units_per_em() as f32;
        let scale = |n: f32| (1000. * n / units).round() as i32;
        let mut widths = String::new();
        let mut cmap = String::from(
            "/CIDInit /ProcSet findresource begin\n12 dict begin\nbegincmap\n/CIDSystemInfo << /Registry (Adobe) /Ordering (UCS) /Supplement 0 >> def\n/CMapName /Llandow def\n/CMapType 2 def\n1 begincodespacerange\n<0000> <FFFF>\nendcodespacerange\n",
        );
        for group in self.glyphs.into_iter().collect::<Vec<_>>().chunks(96) {
            writeln!(cmap, "{} beginbfchar", group.len()).unwrap();
            for &(id, c) in group {
                let w = scale(self.face.glyph_hor_advance(GlyphId(id)).unwrap_or(0) as f32);
                write!(widths, "{id} [{w}] ").unwrap();
                write!(cmap, "<{id:04X}> <").unwrap();
                for code in c.encode_utf16(&mut [0; 2]) {
                    write!(cmap, "{code:04X}").unwrap();
                }
                cmap.push_str(">\n");
            }
            cmap.push_str("endbfchar\n");
        }
        cmap.push_str("endcmap\nCMapName currentdict /CMap defineresource pop\nend end\n");
        parts.push(format!("<< /Type /Font /Subtype /CIDFontType2 /BaseFont /Ubuntu-Light /CIDSystemInfo << /Registry (Adobe) /Ordering (Identity) /Supplement 0 >> /FontDescriptor 5 0 R /CIDToGIDMap /Identity /W [{widths}] >>").into_bytes());
        let b = self.face.global_bounding_box();
        let bbox = [b.x_min, b.y_min, b.x_max, b.y_max].map(|x| scale(x as f32)).map(|x| x.to_string()).join(" ");
        parts.push(format!("<< /Type /FontDescriptor /FontName /Ubuntu-Light /Flags 32 /FontBBox [{bbox}] /ItalicAngle 0 /Ascent {} /Descent {} /CapHeight 700 /StemV 80 /FontFile2 6 0 R >>",scale(self.face.ascender() as f32),scale(self.face.descender() as f32)).into_bytes());
        parts.push(stream(FONT, &format!("/Length1 {}", FONT.len())));
        parts.push(stream(cmap.as_bytes(), ""));
        // First page has object number 9. Share one resource dictionary.
        parts.push(b"<< /Font << /F1 3 0 R >> >>".to_vec());
        for page in self.pages {
            let content = parts.len() + 2;
            parts.push(
                format!("<< /Type /Page /Parent 2 0 R /MediaBox [0 0 595 842] /Resources 8 0 R /Contents {content} 0 R >>").into_bytes(),
            );
            parts.push(stream(page.as_bytes(), ""));
        }
        let mut out = b"%PDF-1.7\n%\xE2\xE3\xCF\xD3\n".to_vec();
        let n = parts.len() + 1;
        let mut xref = format!("xref\n0 {n}\n0000000000 65535 f \n");
        for (i, part) in parts.into_iter().enumerate() {
            writeln!(xref, "{:010} 00000 n ", out.len()).unwrap();
            out.extend(format!("{} 0 obj\n", i + 1).as_bytes());
            out.extend(part);
            out.extend(b"\nendobj\n");
        }
        let at = out.len();
        out.extend(format!("{xref}trailer\n<< /Size {n} /Root 1 0 R >>\nstartxref\n{at}\n%%EOF\n").as_bytes());
        out
    }
}
fn stream(bytes: &[u8], extra: &str) -> Vec<u8> {
    let mut out = format!("<< /Length {} {extra} >>\nstream\n", bytes.len()).into_bytes();
    out.extend(bytes);
    out.extend(b"\nendstream");
    out
}
