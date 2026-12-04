//! The error-correcting envelope ("robust" link mode).
//!
//! A frame becomes `k` data packets and `m` parity packets:
//!
//! ```text
//! packet = tag(1) index(1) k(1) data(D) rs-parity(P)        (RS over the first 3 + D bytes)
//! data   = length(2, BE) frame crc32(4, BE) zero padding     (split into k rows of D bytes)
//! ```
//!
//! * The Reed-Solomon parity inside each packet corrects wrong bytes (bit
//!   errors), up to `P/2 - 1` of them, and finds packet boundaries again
//!   after bytes were lost: the receiver tries every offset until a window
//!   decodes.
//! * When the radio drops 1-5 bytes (a bit error in its block header), the
//!   gap before the next good packet is that much short of a packet. The
//!   receiver tries each place the bytes could be missing from and restores
//!   them from the same parity (as erasures, with fewer errors allowed). A
//!   bit error that makes or breaks an escape adds or drops one byte; both
//!   are handled the same way.
//! * The parity packets across packets replace whole packets that were
//!   lost or damaged beyond repair: any `k` of the `k + m` packets rebuild
//!   the frame.
//! * `tag` is taken from the frame's CRC-32, so a resent copy of the same
//!   frame adds its packets to what arrived before. Once a frame is
//!   complete, the rest of its packets are absorbed; a packet whose index
//!   was already seen starts a new copy, which is delivered again (an ARQ
//!   sender resends a block whose acknowledgement was lost).
//!
//! On the wire each packet is XORed with a fixed pseudo-random pattern
//! (zero padding and DDT2's zero fields would otherwise need escaping), then
//! the bytes radios and D-STAR reserve are escaped as `=` and the byte XOR
//! 0x40, so XON/XOFF never appear raw.

use std::collections::BTreeMap;

use crate::{crc32::crc32, erasure, rs};

/// Bytes before the data in each packet.
pub const HEAD: usize = 3;
/// Most bytes restored in a packet the radio shortened (one slow-data block).
pub const MAX_SLIP: usize = 5;
/// Received bytes this far apart belong to different transmissions.
pub const SILENCE_MS: i64 = 600;
/// Syndromes left unused by the corrector, so they check its answer.
pub const CHECK: usize = 2;
/// Bytes escaped on the wire: the D-RATS 0.4.x set, `=`, and JARL's 0x76.
pub const ESCAPED: &[u8] = &[
    0x11, 0x13, 0x1A, 0x00, 0x84, 0xE7, 0xFD, 0xFE, 0xFF, 0xC0, 0xDB, b'=', 0x76,
];
const ESCAPE: u8 = b'=';
/// Packet groups kept while incomplete.
const MAX_GROUPS: usize = 64;
/// A group is dropped this long after its last packet.
const GROUP_TTL_MS: i64 = 120_000;
/// Most subsets tried when a rebuilt frame fails its CRC.
const MAX_TRIES: usize = 16;

/// Packet geometry and how much parity to send.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Params {
    /// Data bytes per packet.
    pub data: usize,
    /// Reed-Solomon parity bytes per packet (at least 8).
    pub rs_parity: usize,
    /// Parity packets as a percentage of data packets (rounded up).
    pub parity_pct: usize,
    /// Fewest parity packets per frame.
    pub min_parity: usize,
}

impl Params {
    /// The default for DV slow data, chosen with the simulation in `sim`
    /// (docs/adr/0010-error-correcting-link.md): small packets, because a
    /// packet that loses two slow-data blocks is lost, and as many parity
    /// packets as data packets.
    pub const DEFAULT: Params = Params {
        data: 8,
        rs_parity: 10,
        parity_pct: 100,
        min_parity: 2,
    };

    pub fn packet_len(&self) -> usize {
        HEAD + self.data + self.rs_parity
    }

    /// Data and parity packets for a frame of `len` bytes.
    pub fn counts(&self, len: usize) -> (usize, usize) {
        let k = (len + 6).div_ceil(self.data).max(1);
        let m = (k * self.parity_pct).div_ceil(100).max(self.min_parity);
        (k, m)
    }
}

/// Largest frame that fits (`k + m <= 255`).
pub fn max_frame(p: &Params) -> usize {
    let fits = |len: usize| {
        let (k, m) = p.counts(len);
        k + m <= 255
    };
    // `counts` grows with the length: binary search the last that fits.
    let (mut lo, mut hi) = (0usize, 65_535usize);
    while lo < hi {
        let mid = (lo + hi).div_ceil(2);
        if fits(mid) {
            lo = mid;
        } else {
            hi = mid - 1;
        }
    }
    lo
}

/// Encode one frame into packets (not yet escaped).
pub fn packets(frame: &[u8], p: &Params) -> Vec<u8> {
    assert!(
        frame.len() <= max_frame(p),
        "frame too large for the envelope"
    );
    let crc = crc32(frame);
    let tag = (crc >> 24) as u8;
    let (k, m) = p.counts(frame.len());
    let mut data = Vec::with_capacity(k * p.data);
    data.extend_from_slice(&(frame.len() as u16).to_be_bytes());
    data.extend_from_slice(&crc.to_be_bytes());
    data.extend_from_slice(frame);
    data.resize(k * p.data, 0);
    let rows: Vec<&[u8]> = data.chunks(p.data).collect();
    let gen = rs::generator(p.rs_parity);
    let mut out = Vec::with_capacity((k + m) * p.packet_len());
    let mut push = |idx: usize, row: &[u8]| {
        let start = out.len();
        out.extend_from_slice(&[tag, idx as u8, k as u8]);
        out.extend_from_slice(row);
        let par = rs::parity(&out[start..], &gen);
        out.extend_from_slice(&par);
        whiten(&mut out[start..]);
    };
    for (i, row) in rows.iter().enumerate() {
        push(i, row);
    }
    for j in 0..m {
        push(k + j, &erasure::parity_row(&rows, j));
    }
    out
}

/// The (tag, data packet count) a frame's packets carry, which the
/// decoder groups them by.
pub fn group(frame: &[u8], p: &Params) -> (u8, usize) {
    ((crc32(frame) >> 24) as u8, p.counts(frame.len()).0)
}

/// XOR a packet with the whitening pattern (its own inverse).
fn whiten(pkt: &mut [u8]) {
    let mut x: u32 = 0xAE7E_D5A1;
    for b in pkt.iter_mut() {
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
        *b ^= (x >> 24) as u8;
    }
}

/// Escape for the wire.
pub fn escape(bytes: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(bytes.len() + bytes.len() / 16);
    for &b in bytes {
        if ESCAPED.contains(&b) {
            out.push(ESCAPE);
            out.push(b ^ 0x40);
        } else {
            out.push(b);
        }
    }
    out
}

/// Encode a frame for the wire.
pub fn encode(frame: &[u8], p: &Params) -> Vec<u8> {
    escape(&packets(frame, p))
}

/// Encode a frame for the wire, one escaped packet per entry, so a sender
/// can split a transmission between packets.
pub fn encode_packets(frame: &[u8], p: &Params) -> Vec<Vec<u8>> {
    packets(frame, p)
        .chunks(p.packet_len())
        .map(escape)
        .collect()
}

#[derive(Debug)]
struct Group {
    tag: u8,
    k: usize,
    rows: BTreeMap<u8, Vec<u8>>,
    last: i64,
    done: bool,
}

/// What the decoder has seen, for diagnostics.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Stats {
    /// Packets accepted, and how many of them needed correcting.
    pub packets: u64,
    pub corrected: u64,
    /// Packets restored after the radio dropped bytes from them.
    pub restored: u64,
    /// Frames rebuilt, and how many needed parity packets.
    pub frames: u64,
    pub rebuilt_with_parity: u64,
}

/// Streaming decoder: feed received bytes, get whole frames back.
#[derive(Debug)]
pub struct Decoder {
    data: usize,
    nsym: usize,
    esc: bool,
    /// Bytes since the end of the last good packet (or of the last silence).
    win: Vec<u8>,
    /// `win` starts at a packet boundary, so a short gap can be restored.
    aligned: bool,
    last_at: Option<i64>,
    groups: Vec<Group>,
    /// For the packet count of a frame ([`Params::counts`]).
    parity_pct: usize,
    min_parity: usize,
    /// Groups of frames this station sent (tag, k, when), which it may
    /// hear back from a repeater: never someone else's transmission.
    own: Vec<(u8, usize, i64)>,
    pub stats: Stats,
}

impl Decoder {
    pub fn new(p: &Params) -> Decoder {
        assert!(p.rs_parity >= 8 && p.packet_len() <= 255);
        Decoder {
            data: p.data,
            nsym: p.rs_parity,
            esc: false,
            win: Vec::new(),
            aligned: true,
            last_at: None,
            groups: Vec::new(),
            parity_pct: p.parity_pct,
            min_parity: p.min_parity,
            own: Vec::new(),
            stats: Stats::default(),
        }
    }

    /// This station is sending the frame of group (`tag`, `k`).
    pub fn mark_own(&mut self, tag: u8, k: usize, now: i64) {
        self.own.retain(|o| now - o.2 < GROUP_TTL_MS);
        self.own.push((tag, k, now));
    }

    /// Until when another station's transmission is expected to go on:
    /// packets of a frame arrived within `wait_ms`, but not its last
    /// packet (a sender sends them in index order, so the frame's later
    /// overs are still to come). `None` if nothing is pending.
    ///
    /// A frame can be rebuilt from its first over alone, so a receiver
    /// that answered at once could transmit over the sender's next over
    /// (forest test, 2026-12-04: a receipt lost this way).
    pub fn incoming_until(&self, now: i64, wait_ms: i64) -> Option<i64> {
        self.groups
            .iter()
            .filter(|g| now - g.last < wait_ms)
            .filter(|g| !self.own.iter().any(|o| o.0 == g.tag && o.1 == g.k))
            .filter(|g| {
                let m = (g.k * self.parity_pct).div_ceil(100).max(self.min_parity);
                let last = g.k + m - 1;
                u8::try_from(last).is_ok_and(|l| !g.rows.contains_key(&l))
            })
            .map(|g| g.last + wait_ms)
            .max()
    }

    fn packet_len(&self) -> usize {
        HEAD + self.data + self.nsym
    }

    /// Decode a whitened packet with bytes missing at `erasures`.
    fn decode(&self, raw: &[u8], erasures: &[usize]) -> Option<(Vec<u8>, usize)> {
        let mut cw = raw.to_vec();
        whiten(&mut cw);
        let d = erasures.len();
        let max_err = (self.nsym.checked_sub(d + CHECK)?) / 2;
        let e = rs::decode(&mut cw, self.nsym, erasures, max_err)?;
        (cw[2] != 0 && cw[1] != 255).then_some((cw, e))
    }

    /// Feed received bytes (`now_ms`: any monotonic clock in ms). Returns
    /// the frames completed by them.
    pub fn feed(&mut self, bytes: &[u8], now_ms: i64) -> Vec<Vec<u8>> {
        let mut out = self.tick(now_ms);
        if !bytes.is_empty() {
            self.last_at = Some(now_ms);
        }
        for &b in bytes {
            if self.esc {
                self.esc = false;
                self.win.push(b ^ 0x40);
            } else if b == ESCAPE {
                self.esc = true;
                continue;
            } else if b == 0x11 || b == 0x13 {
                // XON/XOFF from the radio; ours are always escaped.
                continue;
            } else {
                self.win.push(b);
            }
            self.step(now_ms, &mut out);
        }
        out
    }

    /// Call now and then (and before feeding after a pause): after
    /// [`SILENCE_MS`] without bytes, the last packet of a transmission is
    /// restored if the radio shortened it.
    pub fn tick(&mut self, now_ms: i64) -> Vec<Vec<u8>> {
        let mut out = Vec::new();
        if self.last_at.is_some_and(|t| now_ms - t > SILENCE_MS) {
            let gap = std::mem::take(&mut self.win);
            if self.aligned {
                let _ = self.restore_gap(&gap, now_ms, &mut out);
            }
            self.aligned = true;
            self.esc = false;
            self.last_at = None;
        }
        out
    }

    /// Accept `cw` (un-whitened, corrected) if it is a plausible packet.
    fn accept(&mut self, cw: &[u8], now: i64, out: &mut Vec<Vec<u8>>) -> bool {
        if cw[2] == 0 || cw[1] == 255 {
            return false;
        }
        self.stats.packets += 1;
        if let Some(f) = self.add(
            cw[0],
            cw[1],
            cw[2] as usize,
            &cw[HEAD..HEAD + self.data],
            now,
        ) {
            out.push(f);
        }
        true
    }

    fn step(&mut self, now: i64, out: &mut Vec<Vec<u8>>) {
        let n = self.packet_len();
        if self.win.len() < n {
            return;
        }
        let start = self.win.len() - n;
        let Some((cw, fixed)) = self.decode(&self.win[start..], &[]) else {
            // Bound the buffer; the gap is then too long to restore anyway.
            if self.win.len() > 3 * n {
                let drop = self.win.len() - 2 * n;
                self.win.drain(..drop);
                self.aligned = false;
            }
            return;
        };
        let mut borrowed = false;
        if self.aligned && start > 0 {
            // A packet that lost its first bytes decodes as soon as its
            // last byte arrives, taking a few bytes of the one before as
            // "errors": give those back to the gap.
            for e in 0..=fixed.min(MAX_SLIP) {
                let gap = self.win[..start + e].to_vec();
                if self.restore_gap(&gap, now, out) {
                    borrowed = e > 0;
                    break;
                }
            }
        }
        if borrowed {
            self.stats.restored += 1;
        } else if fixed > 0 {
            self.stats.corrected += 1;
        }
        self.accept(&cw, now, out);
        self.win.clear();
        self.aligned = true;
    }

    /// Bytes between two packet boundaries that didn't decode: one packet
    /// short by up to [`MAX_SLIP`] bytes or long by one, or two packets
    /// each short by up to [`MAX_SLIP`].
    fn restore_gap(&mut self, gap: &[u8], now: i64, out: &mut Vec<Vec<u8>>) -> bool {
        let n = self.packet_len();
        let g = gap.len();
        if g + MAX_SLIP >= n && g <= n + 1 {
            return self.restore_into(gap, now, out);
        }
        if g + 2 * MAX_SLIP >= 2 * n && g < 2 * n {
            // Two packets: try each split of the missing bytes.
            let missing = 2 * n - g;
            for d1 in missing.saturating_sub(MAX_SLIP)..=missing.min(MAX_SLIP) {
                let (a, b) = gap.split_at(n - d1);
                let mut found = Vec::new();
                let ok_a = self.restore_into(a, now, &mut found);
                let ok_b = self.restore_into(b, now, &mut found);
                if ok_a || ok_b {
                    out.extend(found);
                    return true;
                }
            }
        }
        false
    }

    /// Restore one packet from `part`: short by 1-5 bytes, one byte long,
    /// or whole (then just decode it).
    fn restore_into(&mut self, part: &[u8], now: i64, out: &mut Vec<Vec<u8>>) -> bool {
        let n = self.packet_len();
        if part.len() == n {
            return match self.decode(part, &[]) {
                Some((cw, _)) => self.accept(&cw, now, out),
                None => false,
            };
        }
        if part.len() == n + 1 {
            for q in 0..part.len() {
                let mut raw = part.to_vec();
                raw.remove(q);
                if let Some((cw, _)) = self.decode(&raw, &[]) {
                    self.stats.restored += 1;
                    return self.accept(&cw, now, out);
                }
            }
            return false;
        }
        if part.len() > n || part.len() + MAX_SLIP < n {
            return false;
        }
        let d = n - part.len();
        let mut pos = Vec::with_capacity(d);
        for q in 0..=part.len() {
            let mut raw = Vec::with_capacity(n);
            raw.extend_from_slice(&part[..q]);
            raw.resize(q + d, 0);
            raw.extend_from_slice(&part[q..]);
            pos.clear();
            pos.extend(q..q + d);
            if let Some((cw, _)) = self.decode(&raw, &pos) {
                self.stats.restored += 1;
                return self.accept(&cw, now, out);
            }
        }
        false
    }

    fn add(&mut self, tag: u8, idx: u8, k: usize, row: &[u8], now: i64) -> Option<Vec<u8>> {
        self.groups.retain(|g| now - g.last < GROUP_TTL_MS);
        let pos = match self.groups.iter().position(|g| g.tag == tag && g.k == k) {
            Some(p) => p,
            None => {
                if self.groups.len() >= MAX_GROUPS {
                    let oldest = (0..self.groups.len()).min_by_key(|&i| self.groups[i].last)?;
                    self.groups.remove(oldest);
                }
                self.groups.push(Group {
                    tag,
                    k,
                    rows: BTreeMap::new(),
                    last: now,
                    done: false,
                });
                self.groups.len() - 1
            }
        };
        let g = &mut self.groups[pos];
        g.last = now;
        if g.done {
            if let std::collections::btree_map::Entry::Vacant(e) = g.rows.entry(idx) {
                // The rest of the copy just delivered.
                e.insert(Vec::new());
                return None;
            }
            // An index seen before: a new copy of the frame.
            g.rows.clear();
            g.done = false;
        }
        g.rows.entry(idx).or_insert_with(|| row.to_vec());
        if g.rows.len() < k {
            return None;
        }
        let have: Vec<(usize, &[u8])> = g
            .rows
            .iter()
            .map(|(&i, r)| (i as usize, r.as_slice()))
            .collect();
        // Data rows first (BTreeMap order); on a CRC failure, swap one row
        // for an unused one at a time.
        let mut tries = vec![(0..k).collect::<Vec<_>>()];
        for drop in (0..k).rev() {
            for extra in k..have.len() {
                let mut t: Vec<usize> = (0..k).filter(|&i| i != drop).collect();
                t.push(extra);
                tries.push(t);
            }
        }
        for t in tries.into_iter().take(MAX_TRIES) {
            let rows: Vec<(usize, &[u8])> = t.iter().map(|&i| have[i]).collect();
            let Some(data) = erasure::rebuild(k, &rows) else {
                continue;
            };
            let data: Vec<u8> = data.concat();
            let len = u16::from_be_bytes([data[0], data[1]]) as usize;
            if len + 6 > data.len() {
                continue;
            }
            let crc = u32::from_be_bytes([data[2], data[3], data[4], data[5]]);
            let frame = &data[6..6 + len];
            if crc32(frame) == crc && (crc >> 24) as u8 == tag {
                g.done = true;
                self.stats.frames += 1;
                if rows.iter().any(|&(i, _)| i >= k) {
                    self.stats.rebuilt_with_parity += 1;
                }
                return Some(frame.to_vec());
            }
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame(n: usize) -> Vec<u8> {
        (0..n).map(|i| (i * 7 + 3) as u8).collect()
    }

    #[test]
    fn largest_frame_is_where_packets_run_out() {
        let p = Params::DEFAULT;
        let n = max_frame(&p);
        assert_eq!(n, 1_010);
        let (k, m) = p.counts(n);
        assert!(
            k + m <= 255 && {
                let (k, m) = p.counts(n + 1);
                k + m > 255
            }
        );
        assert_eq!(
            encode_packets(&frame(n), &p).concat(),
            encode(&frame(n), &p)
        );
    }

    #[test]
    fn a_frame_rebuilt_early_still_waits_for_the_senders_last_packet() {
        let p = Params::DEFAULT;
        let f = frame(50);
        let pk = encode_packets(&f, &p);
        let (k, m) = p.counts(f.len());
        assert_eq!(pk.len(), k + m);
        let mut d = Decoder::new(&p);
        // First over: enough packets to rebuild the frame.
        let first: Vec<u8> = pk[..k + 1].concat();
        assert_eq!(d.feed(&first, 1_000), vec![f.clone()]);
        assert_eq!(d.incoming_until(1_000, 30_000), Some(31_000));
        assert_eq!(
            d.incoming_until(31_000, 30_000),
            None,
            "gives up after the wait"
        );
        // Second over, 14 s later: the rest of the packets.
        let rest: Vec<u8> = pk[k + 1..].concat();
        assert!(d.feed(&rest, 15_000).is_empty(), "delivered once");
        let _ = d.tick(16_000);
        assert_eq!(d.incoming_until(16_000, 30_000), None);
    }

    #[test]
    fn own_frames_heard_back_are_not_waited_for() {
        let p = Params::DEFAULT;
        let f = frame(50);
        let pk = encode_packets(&f, &p);
        let mut d = Decoder::new(&p);
        let (tag, k) = group(&f, &p);
        d.mark_own(tag, k, 0);
        let _ = d.feed(&pk[..3].concat(), 1_000);
        assert_eq!(d.incoming_until(1_000, 30_000), None);
    }

    #[test]
    fn roundtrip_clean() {
        for n in [1, 10, 60, 150, max_frame(&Params::DEFAULT)] {
            let f = frame(n);
            let w = encode(&f, &Params::DEFAULT);
            assert!(w.iter().all(|b| ![0x11, 0x13, 0x00, 0xE7].contains(b)));
            let mut d = Decoder::new(&Params::DEFAULT);
            assert_eq!(d.feed(&w, 0), vec![f], "len {n}");
        }
    }

    #[test]
    fn survives_noise_around_and_between_frames() {
        let (a, b) = (frame(60), frame(200));
        let mut s = b"$GPGGA,noise[SOB]junk".to_vec();
        s.extend(encode(&a, &Params::DEFAULT));
        s.extend(b"more noise");
        s.extend(encode(&b, &Params::DEFAULT));
        let mut d = Decoder::new(&Params::DEFAULT);
        let mut got = Vec::new();
        for c in s.chunks(7) {
            got.extend(d.feed(c, 0));
        }
        assert_eq!(got, vec![a, b]);
    }

    #[test]
    fn packets_the_radio_shortened_are_restored_without_parity() {
        let f = frame(100);
        let p = Params::DEFAULT;
        let raw = packets(&f, &p);
        let n = p.packet_len();
        let (k, _) = p.counts(f.len());
        // Data packet 0 loses 5 bytes in the middle, packet 1 its first 2,
        // the last data packet 3 bytes at its end; parity packets are gone.
        let mut s = Vec::new();
        for (i, pkt) in raw.chunks(n).take(k).enumerate() {
            let mut pkt = pkt.to_vec();
            match i {
                0 => drop(pkt.drain(10..15)),
                1 => drop(pkt.drain(..2)),
                i if i == k - 1 => pkt.truncate(n - 3),
                _ => {}
            }
            s.extend(pkt);
        }
        let mut d = Decoder::new(&p);
        let mut got = d.feed(&escape(&s), 0);
        got.extend(d.tick(1_000));
        assert_eq!(got, vec![f]);
        assert_eq!(d.stats.restored, 3);
        assert_eq!(d.stats.rebuilt_with_parity, 0);
    }

    #[test]
    fn lost_packets_are_rebuilt_and_copies_combine() {
        let f = frame(100);
        let p = Params::DEFAULT;
        let raw = packets(&f, &p);
        let n = p.packet_len();
        let (k, m) = p.counts(f.len());
        assert_eq!(raw.len(), (k + m) * n);
        assert_eq!((k, m), (14, 14));
        // The first m packets are lost outright (half of them data), and
        // the next has two wrong bytes, corrected in place.
        let mut damaged = Vec::new();
        for (i, pkt) in raw.chunks(n).enumerate().skip(m) {
            let mut pkt = pkt.to_vec();
            if i == m {
                pkt[3] ^= 0x10;
                pkt[17] ^= 0x01;
            }
            damaged.extend(pkt);
        }
        let mut d = Decoder::new(&p);
        assert_eq!(d.feed(&escape(&damaged), 0), vec![f.clone()]);
        assert_eq!(d.stats.rebuilt_with_parity, 1);
        assert_eq!(d.stats.corrected, 1);
        // Two copies, each one packet short of enough, rebuild together.
        let mut d = Decoder::new(&p);
        let first: Vec<u8> = raw[..(k - 1) * n].to_vec();
        let second: Vec<u8> = raw[(m + 1) * n..].to_vec();
        assert!(d.feed(&escape(&first), 0).is_empty());
        assert_eq!(d.feed(&escape(&second), 1_000), vec![f.clone()]);
        // A whole new copy is delivered again (an ARQ resend), once,
        // though it holds enough packets for two.
        assert_eq!(d.feed(&escape(&raw), 2_000), vec![f.clone()]);
        assert_eq!(d.feed(&escape(&raw), 3_000), vec![f.clone()]);
        assert_eq!(d.stats.frames, 3);
    }

    #[test]
    fn a_byte_added_by_a_broken_escape_is_removed() {
        let f = frame(40);
        let p = Params::DEFAULT;
        let (k, _) = p.counts(f.len());
        let n = p.packet_len();
        let raw = packets(&f, &p);
        // Only the data packets, one of them with a stray byte inside.
        let mut s = raw[..k * n].to_vec();
        s.insert(n + 7, 0x42);
        let mut d = Decoder::new(&p);
        let mut got = d.feed(&escape(&s), 0);
        got.extend(d.tick(1_000));
        assert_eq!(got, vec![f]);
        assert_eq!(d.stats.restored, 1);
    }
}
