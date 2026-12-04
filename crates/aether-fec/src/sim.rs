//! A model of DV slow data between two radios, for testing and for
//! choosing the envelope's parameters.
//!
//! The sending radio packs the bytes it is given into slow-data blocks: a
//! mini-header `0x30 | length` and up to 5 bytes (docs/03 §1). Every bit on
//! the air flips with probability `ber`. The receiving radio passes a
//! block's bytes to its data port only if the mini-header still says user
//! data (`0x3_`), and then as many bytes as its length nibble says (none if
//! that is over 5). So a bit error in a data byte changes that byte, and
//! one in a mini-header drops or shortens a block: the two kinds of damage
//! seen on air through WX4GPB C (docs/bench-results.md, 2026-12-02/03).

/// xorshift64*: small, deterministic, good enough for a channel model.
#[derive(Debug, Clone)]
pub struct Rng(u64);

impl Rng {
    pub fn new(seed: u64) -> Rng {
        Rng(seed.max(1))
    }

    pub fn next_u64(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        self.0 = x;
        x.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }

    /// Uniform in [0, 1).
    pub fn unit(&mut self) -> f64 {
        (self.next_u64() >> 11) as f64 / (1u64 << 53) as f64
    }
}

fn flip(b: u8, ber: f64, rng: &mut Rng) -> u8 {
    let mut out = b;
    for bit in 0..8 {
        if rng.unit() < ber {
            out ^= 1 << bit;
        }
    }
    out
}

/// What the receiving radio's data port gives for `bytes` sent in one over.
pub fn slow_data_link(bytes: &[u8], ber: f64, rng: &mut Rng) -> Vec<u8> {
    let mut out = Vec::with_capacity(bytes.len());
    for chunk in bytes.chunks(5) {
        let header = flip(0x30 | chunk.len() as u8, ber, rng);
        let mut block = [0x66u8; 5];
        block[..chunk.len()].copy_from_slice(chunk);
        let block: Vec<u8> = block.iter().map(|&b| flip(b, ber, rng)).collect();
        let len = (header & 0x0F) as usize;
        if header >> 4 == 3 && len <= 5 {
            out.extend_from_slice(&block[..len]);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codec::{encode, max_frame, Decoder, Params};

    /// A chat frame as sent today (`[SOB]` … `[EOB]`, 60 bytes).
    const CHAT: usize = 60;

    fn rate(trials: usize, mut ok: impl FnMut(&mut Rng) -> bool) -> f64 {
        let mut rng = Rng::new(0xAE7E_0001);
        (0..trials).filter(|_| ok(&mut rng)).count() as f64 / trials as f64
    }

    fn legacy(ber: f64, trials: usize) -> f64 {
        let f = vec![0x41u8; CHAT];
        rate(trials, |r| slow_data_link(&f, ber, r) == f)
    }

    fn ecc(ber: f64, p: &Params, len: usize, copies: usize, trials: usize) -> f64 {
        let f: Vec<u8> = (0..len).map(|i| (i * 13) as u8).collect();
        let w = encode(&f, p);
        rate(trials, |r| {
            let mut d = Decoder::new(p);
            (0..copies).any(|c| {
                let t = c as i64 * 10_000;
                !d.feed(&slow_data_link(&w, ber, r), t).is_empty() || !d.tick(t + 1_000).is_empty()
            })
        })
    }

    /// At the on-air error rate (about 1 bad bit in 100-200), plain frames
    /// mostly fail and error-corrected ones mostly arrive.
    #[test]
    fn error_corrected_chat_survives_the_on_air_error_rate() {
        let p = Params::DEFAULT;
        let len = CHAT - 10; // the frame inside [SOB] … [EOB], unescaped
        assert!(legacy(0.005, 400) < 0.2);
        assert!(ecc(0.005, &p, len, 1, 300) > 0.97);
        assert!(ecc(0.01, &p, len, 1, 300) > 0.9);
        assert!(ecc(0.0, &p, max_frame(&p), 1, 3) == 1.0);
    }

    /// The table in docs/adr/0010. Slow: run with
    /// `cargo test -p aether-fec --release -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn success_rates_by_bit_error_rate() {
        let p = Params::DEFAULT;
        let len = CHAT - 10;
        println!(
            "BER     D-RATS  ECC     ECC x2   (chat: {} or {} bytes on air)",
            CHAT,
            encode(&vec![0u8; len], &p).len()
        );
        for ber in [0.001, 0.002, 0.005, 0.01, 0.015, 0.02] {
            println!(
                "{ber:<7} {:>6.0}% {:>6.0}% {:>8.0}%",
                100.0 * legacy(ber, 2_000),
                100.0 * ecc(ber, &p, len, 1, 2_000),
                100.0 * ecc(ber, &p, len, 2, 2_000)
            );
        }
    }

    /// Packet geometries compared (docs/adr/0010). Slow, like the table.
    #[test]
    #[ignore]
    fn geometry_comparison() {
        let len = 50;
        for (data, rs_parity) in [
            (24, 8),
            (16, 8),
            (12, 12),
            (8, 8),
            (8, 10),
            (8, 12),
            (6, 10),
        ] {
            for (pct, min) in [(50, 2), (100, 2)] {
                let p = Params {
                    data,
                    rs_parity,
                    parity_pct: pct,
                    min_parity: min,
                };
                let air = encode(&vec![0u8; len], &p).len();
                println!(
                    "D={data:<2} P={rs_parity:<2} parity {pct:>3}%: {air:>3} B  ok@0.5%={:>3.0}%  ok@1%={:>3.0}%  ok@1.5%={:>3.0}%  ok@2%={:>3.0}%",
                    100.0 * ecc(0.005, &p, len, 1, 2_000),
                    100.0 * ecc(0.01, &p, len, 1, 2_000),
                    100.0 * ecc(0.015, &p, len, 1, 2_000),
                    100.0 * ecc(0.02, &p, len, 1, 2_000)
                );
            }
        }
    }
}
