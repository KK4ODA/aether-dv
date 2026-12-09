//! flmsg's ICS-213 on the air (design note 14 §4; the format is recorded
//! from flmsg's source in `docs/research-notes/fldigi-flmsg.md` §3).
//!
//! A message goes as text: a `[WRAP:beg]` envelope around a list of
//! length-prefixed fields, closed by a CRC-16. Aether DV writes and reads
//! it itself, so stations running flmsg read Aether DV's messages and
//! Aether DV reads theirs, with no flmsg here.

/// The flmsg version written in `<flmsg>`. A receiver applies its oldest
/// escaping rules only to versions before 1.1.23A, so this says "the
/// current format".
pub const FORMAT_VERSION: &str = "4.0.24";

/// Our ICS-213 field ids (D-RATS's) and flmsg's tags, in flmsg's order
/// (flmsg `src/ics/ics213.cxx:112-149`). flmsg's `:p3:`, `:s2:` and `:p4:`
/// (approver's position, replied by, responder's position) have no field
/// in the D-RATS form and are not used.
pub const TAGS: &[(&str, &str)] = &[
    ("incident", ":inc:"),
    ("recip", ":to:"),
    ("to_pos", ":p1:"),
    ("sender", ":fm:"),
    ("from_pos", ":p2:"),
    ("date", ":d1:"),
    ("time", ":t1:"),
    ("subject", ":sb:"),
    ("sig", ":s1:"),
    ("date_reply", ":d2:"),
    ("time_reply", ":t2:"),
    ("message", ":mg:"),
    ("reply", ":rp:"),
];

/// flmsg's CRC-16 as 4 upper-case hex digits (flmsg `src/include/crc16.h`):
/// CRC-16/MODBUS for ASCII. `signed` copies flmsg built where `char` is
/// signed (x86), which differs from MODBUS for bytes 0x80 and above.
pub fn crc16(bytes: &[u8], signed: bool) -> String {
    let mut crc: u32 = 0xFFFF;
    for &b in bytes {
        crc ^= if signed && b >= 0x80 {
            b as i8 as i32 as u32
        } else {
            u32::from(b)
        };
        for _ in 0..8 {
            crc = if crc & 1 == 1 {
                (crc >> 1) ^ 0xA001
            } else {
                crc >> 1
            };
        }
    }
    // snprintf("%04X") into five bytes keeps the first four digits.
    format!("{crc:04X}").chars().take(4).collect()
}

/// Text MT63 and every flmsg carry alike: line feeds and printable ASCII.
/// Common typographic characters become their ASCII forms, the rest `?`.
/// Returns the text and whether anything changed.
pub fn ascii(s: &str) -> (String, bool) {
    let mut out = String::with_capacity(s.len());
    let mut changed = false;
    let s = s.replace("\r\n", "\n");
    for c in s.chars() {
        let r = match c {
            '\n' => '\n',
            ' '..='~' => c,
            '\u{2018}' | '\u{2019}' | '\u{2032}' => '\'',
            '\u{201C}' | '\u{201D}' | '\u{2033}' => '"',
            '\u{2013}' | '\u{2014}' | '\u{2212}' => '-',
            '\t' => ' ',
            '\u{00A0}' => ' ',
            '\r' => {
                changed = true;
                continue;
            }
            _ => '?',
        };
        changed |= r != c;
        out.push(r);
    }
    (out, changed)
}

fn lineout(out: &mut String, tag: &str, value: &str) {
    if value.is_empty() {
        return;
    }
    out.push_str(tag);
    out.push_str(&value.len().to_string());
    out.push(' ');
    out.push_str(value);
    out.push('\n');
}

/// One ICS-213 for the air: the file name and the text to transmit.
pub struct Outgoing {
    pub filename: String,
    pub text: String,
    /// Some field held characters MT63 cannot carry; they were replaced.
    pub replaced: bool,
}

fn ymdhms(unix_secs: i64) -> (i64, u32, u32, i64, i64, i64) {
    let (y, m, d) = aether_forms::utc_ymd(unix_secs);
    let t = unix_secs.rem_euclid(86_400);
    (y, m, d, t / 3600, t / 60 % 60, t % 60)
}

/// An ICS-213 as flmsg sends it (AutoSend, `src/utils/wrap.cxx:675-699`),
/// from `call` at `unix_secs`, numbered `serial` that day.
pub fn encode_ics213(
    call: &str,
    fields: &[(String, String)],
    unix_secs: i64,
    serial: u32,
) -> Outgoing {
    let (y, mo, d, h, mi, s) = ymdhms(unix_secs);
    // flmsg's header date is year, day, month (`%Y%d%m`), then the time.
    let hdr = format!("\n{call} {y:04}{d:02}{mo:02}{h:02}{mi:02}{s:02}");
    let filename = format!("{call}-{y:04}{mo:02}{d:02}-{h:02}{mi:02}{s:02}Z-{serial}.213");
    let mut replaced = false;
    let mut body = format!("<flmsg>{FORMAT_VERSION}\n");
    lineout(&mut body, ":hdr_fm:", &hdr);
    lineout(&mut body, ":hdr_ed:", &hdr);
    body.push_str("<ics213>\n");
    for (id, tag) in TAGS {
        let v = fields
            .iter()
            .find(|(k, _)| k == id)
            .map(|(_, v)| v.as_str())
            .unwrap_or("");
        let (v, r) = ascii(v);
        replaced |= r;
        lineout(&mut body, tag, &v);
    }
    let payload = format!("[WRAP:fn {filename}]{body}");
    let check = crc16(payload.as_bytes(), false);
    let text = format!(
        "\n\n\n... start\n[WRAP:beg][WRAP:lf]{payload}[WRAP:chksum {check}][WRAP:end]\n... end\n\n\n"
    );
    Outgoing {
        filename,
        text,
        replaced,
    }
}

/// A wrapped file found in received text.
#[derive(Debug, Clone, PartialEq)]
pub struct Wrapped {
    pub filename: String,
    pub body: String,
}

/// Check one envelope's inside (between `[WRAP:beg]` and `[WRAP:end]`),
/// as flmsg's `unwrapfile()` does (`src/utils/wrap.cxx:442-594`).
pub fn unwrap(inner: &str) -> Result<Wrapped, String> {
    let rest = inner
        .strip_prefix("[WRAP:lf]")
        .or_else(|| inner.strip_prefix("[WRAP:crlf]"))
        .ok_or("no [WRAP:lf] or [WRAP:crlf]")?;
    let at = rest.rfind("[WRAP:chksum ").ok_or("no checksum")?;
    let (payload, tail) = rest.split_at(at);
    let check = tail["[WRAP:chksum ".len()..]
        .split(']')
        .next()
        .unwrap_or("")
        .trim()
        .to_ascii_uppercase();
    let ok = |p: &str| {
        [false, true]
            .iter()
            .any(|&s| crc16(p.as_bytes(), s) == check)
    };
    let payload = if ok(payload) {
        payload.to_string()
    } else {
        let lf = payload.replace("\r\n", "\n");
        if !ok(&lf) {
            return Err(format!("checksum {check} does not match"));
        }
        lf
    };
    let named = payload.strip_prefix("[WRAP:fn ").ok_or("no file name")?;
    let end = named.find(']').ok_or("no file name")?;
    let filename = named[..end].trim().to_string();
    if filename.is_empty()
        || filename == "."
        || filename == ".."
        || filename.contains(['/', '\\', ':'])
    {
        return Err(format!("the file name {filename:?} is not allowed"));
    }
    let body = named[end + 1..].to_string();
    if body.contains("[b64:start]")
        || body.contains("[b128:start]")
        || body.contains("[b256:start]")
    {
        return Err("the message is compressed, which Aether DV does not read yet".into());
    }
    Ok(Wrapped { filename, body })
}

/// The value of `tag` in an flmsg field list: the first occurrence, its
/// length, one space, that many bytes (flmsg's `findstr`).
fn field<'a>(body: &'a str, tag: &str) -> Option<&'a str> {
    let at = body.find(tag)? + tag.len();
    let rest = &body[at..];
    let digits = rest.chars().take_while(char::is_ascii_digit).count();
    let n: usize = rest[..digits].parse().ok()?;
    let v = rest[digits..].strip_prefix(' ')?;
    v.get(..n)
}

/// A received ICS-213.
#[derive(Debug, Clone, PartialEq)]
pub struct Ics213 {
    /// Our field ids and values.
    pub fields: Vec<(String, String)>,
    /// The station that sent it, from its header or its file name.
    pub from: Option<String>,
}

/// The ICS-213 in a wrapped file's body; `None` for another form.
pub fn read_ics213(w: &Wrapped) -> Option<Ics213> {
    let body = &w.body;
    if !body.contains("<ics213>") {
        return None;
    }
    let fields = TAGS
        .iter()
        .filter_map(|(id, tag)| field(body, tag).map(|v| (id.to_string(), v.to_string())))
        .collect();
    // The header's last line is "CALL datetime"; else the file name.
    let from = field(body, ":hdr_fm:")
        .and_then(|h| h.lines().rev().find(|l| !l.trim().is_empty()))
        .and_then(|l| l.split_whitespace().next())
        .map(str::to_ascii_uppercase)
        .or_else(|| {
            w.filename
                .split("-20")
                .next()
                .filter(|c| !c.is_empty())
                .map(str::to_ascii_uppercase)
        });
    Some(Ics213 { fields, from })
}

/// What the scanner found in received text.
#[derive(Debug, Clone, PartialEq)]
pub enum Found {
    /// A line of text outside any envelope.
    Line(String),
    /// An envelope, checked or not.
    Wrap(Result<Wrapped, String>),
}

/// Most text kept while waiting for an envelope's end.
const MAX_BUF: usize = 64 * 1024;

/// Finds lines and envelopes in a stream of received text. MT63 decodes
/// noise as characters when squelch is open, so anything may surround
/// them.
#[derive(Default)]
pub struct Scanner {
    buf: String,
}

impl Scanner {
    pub fn feed(&mut self, bytes: &[u8]) -> Vec<Found> {
        self.buf.push_str(&String::from_utf8_lossy(bytes));
        let mut out = Vec::new();
        loop {
            match self.buf.find("[WRAP:beg]") {
                Some(beg) => {
                    let before: String = self.buf[..beg].to_string();
                    lines(&before, true, &mut out);
                    self.buf.replace_range(..beg, "");
                    let Some(end) = self.buf.find("[WRAP:end]") else {
                        if self.buf.len() > MAX_BUF {
                            out.push(Found::Wrap(Err("an envelope with no end".into())));
                            self.buf.clear();
                        }
                        break;
                    };
                    let inner = self.buf["[WRAP:beg]".len()..end].to_string();
                    self.buf.replace_range(..end + "[WRAP:end]".len(), "");
                    out.push(Found::Wrap(unwrap(&inner)));
                }
                None => {
                    // Keep a partial line, and anything that could be the
                    // start of "[WRAP:beg]".
                    let keep = match self.buf.rfind('\n') {
                        Some(i) => i + 1,
                        None => 0,
                    };
                    let done: String = self.buf[..keep].to_string();
                    lines(&done, false, &mut out);
                    self.buf.replace_range(..keep, "");
                    if self.buf.len() > MAX_BUF {
                        let all = std::mem::take(&mut self.buf);
                        lines(&all, true, &mut out);
                    }
                    break;
                }
            }
        }
        out
    }
}

fn lines(text: &str, include_last: bool, out: &mut Vec<Found>) {
    let mut parts: Vec<&str> = text.split('\n').collect();
    if !include_last {
        parts.pop();
    }
    for l in parts {
        let l = l.trim_matches(|c: char| c == '\r' || c.is_whitespace());
        if l.is_empty() || l == "... start" || l == "... end" {
            continue;
        }
        out.push(Found::Line(l.to_string()));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_checksum_is_modbus_for_ascii_and_has_flmsgs_x86_variant() {
        assert_eq!(crc16(b"123456789", false), "4B37");
        assert_eq!(crc16(b"123456789", true), "4B37");
        // The research note's model: UTF-8 "café".
        assert_eq!(crc16("café".as_bytes(), false), "658F");
        assert_eq!(crc16("café".as_bytes(), true), "FF25");
    }

    /// The research note's example (`fldigi-flmsg.md` §3), built from
    /// flmsg's source: checksum 7414.
    #[test]
    fn the_example_envelope_checks_and_reads() {
        let text = "\n\n\n... start\n[WRAP:beg][WRAP:lf][WRAP:fn N0CALL-20261209-153000L-1.213]<flmsg>4.0.24\n:hdr_fm:22 \nN0CALL 20260912153000\n:hdr_ed:22 \nN0CALL 20260912152500\n<ics213>\n:inc:12 WINTER STORM\n:to:15 SHELTER MANAGER\n:p1:18 LINCOLN HS SHELTER\n:fm:13 EOC LOGISTICS\n:p2:15 LOGISTICS CHIEF\n:d1:10 2026-12-09\n:t1:5 1530L\n:sb:17 COTS AND BLANKETS\n:mg:69 20 cots and 40 blankets leave EOC at 1600L.\nConfirm receipt by radio.\n[WRAP:chksum 7414][WRAP:end]\n... end\n\n\n";
        let mut s = Scanner::default();
        // In pieces, with noise around it.
        let noisy = format!("e8t tnn{text}CQ de W4DRS\n");
        let mut found = Vec::new();
        for chunk in noisy.as_bytes().chunks(37) {
            found.extend(s.feed(chunk));
        }
        let wrap = found
            .iter()
            .find_map(|f| match f {
                Found::Wrap(w) => Some(w.clone().unwrap()),
                _ => None,
            })
            .unwrap();
        assert_eq!(wrap.filename, "N0CALL-20261209-153000L-1.213");
        let m = read_ics213(&wrap).unwrap();
        assert_eq!(m.from.as_deref(), Some("N0CALL"));
        let get = |k: &str| {
            m.fields
                .iter()
                .find(|(id, _)| id == k)
                .map(|(_, v)| v.as_str())
        };
        assert_eq!(get("subject"), Some("COTS AND BLANKETS"));
        assert_eq!(
            get("message"),
            Some("20 cots and 40 blankets leave EOC at 1600L.\nConfirm receipt by radio.")
        );
        assert_eq!(get("time"), Some("1530L"));
        assert!(found.contains(&Found::Line("e8t tnn".into())));
        assert!(found.contains(&Found::Line("CQ de W4DRS".into())));
    }

    #[test]
    fn our_messages_round_trip_and_damage_is_caught() {
        let fields = vec![
            ("subject".to_string(), "Water “potable”".to_string()),
            (
                "message".to_string(),
                "Line one\r\nLine two — done".to_string(),
            ),
            ("sender".to_string(), "EOC".to_string()),
        ];
        // 2026-12-09 15:30:00 UTC.
        let out = encode_ics213("KK4ODA", &fields, 1_796_830_200, 1);
        assert!(out.replaced);
        assert_eq!(out.filename, "KK4ODA-20261209-153000Z-1.213");
        assert!(out.text.is_ascii());
        assert!(out.text.contains(":hdr_fm:22 \nKK4ODA 20260912153000\n"));
        let mut s = Scanner::default();
        let found = s.feed(out.text.as_bytes());
        let w = match &found[0] {
            Found::Wrap(Ok(w)) => w.clone(),
            other => panic!("{other:?}"),
        };
        let m = read_ics213(&w).unwrap();
        assert_eq!(m.from.as_deref(), Some("KK4ODA"));
        assert!(m
            .fields
            .contains(&("subject".into(), "Water \"potable\"".into())));
        assert!(m
            .fields
            .contains(&("message".into(), "Line one\nLine two - done".into())));
        // One character changed on the air.
        let bad = out.text.replacen("Water", "Wafer", 1);
        let found = Scanner::default().feed(bad.as_bytes());
        assert!(matches!(&found[0], Found::Wrap(Err(e)) if e.contains("checksum")));
    }
}
