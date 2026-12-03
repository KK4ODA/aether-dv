//! Systematic Reed-Solomon code over GF(256) for short packets.
//!
//! A codeword is the message followed by `nsym` parity bytes; as a
//! polynomial its first byte is the highest power. The generator's roots are
//! 2^0 … 2^(nsym-1), so every codeword evaluates to 0 there.
//!
//! [`decode`] corrects `e` unknown byte errors and `d` bytes at known
//! positions (erasures) while `2e + d <= nsym`, using Berlekamp-Massey on
//! the erasure-adjusted (Forney) syndromes, a Chien search, and Forney's
//! formula. The caller passes a lower error limit than the code allows, so
//! the unused syndromes check the result: a window of noise or a misaligned
//! packet then passes as a codeword only rarely.

use crate::gf;

/// Generator polynomial for `nsym` parity bytes, highest power first.
pub fn generator(nsym: usize) -> Vec<u8> {
    let mut g = vec![1u8];
    for j in 0..nsym {
        // g(x) * (x + 2^j)
        let r = gf::alpha_pow(j as i32);
        let mut next = vec![0u8; g.len() + 1];
        for (i, &c) in g.iter().enumerate() {
            next[i] ^= c;
            next[i + 1] ^= gf::mul(c, r);
        }
        g = next;
    }
    g
}

/// Parity bytes for `msg`, given the generator from [`generator`].
pub fn parity(msg: &[u8], gen: &[u8]) -> Vec<u8> {
    let nsym = gen.len() - 1;
    let mut rem = vec![0u8; nsym];
    for &b in msg {
        let f = b ^ rem[0];
        rem.rotate_left(1);
        rem[nsym - 1] = 0;
        if f != 0 {
            for j in 0..nsym {
                rem[j] ^= gf::mul(gen[j + 1], f);
            }
        }
    }
    rem
}

fn syndromes(cw: &[u8], nsym: usize) -> Vec<u8> {
    (0..nsym)
        .map(|j| {
            let x = gf::alpha_pow(j as i32);
            cw.iter().fold(0u8, |acc, &c| gf::mul(acc, x) ^ c)
        })
        .collect()
}

/// Evaluate a polynomial stored lowest power first.
fn eval(p: &[u8], x: u8) -> u8 {
    p.iter().rev().fold(0u8, |acc, &c| gf::mul(acc, x) ^ c)
}

/// Product of two polynomials stored lowest power first.
fn poly_mul(a: &[u8], b: &[u8]) -> Vec<u8> {
    let mut out = vec![0u8; a.len() + b.len() - 1];
    for (i, &x) in a.iter().enumerate() {
        if x != 0 {
            for (j, &y) in b.iter().enumerate() {
                out[i + j] ^= gf::mul(x, y);
            }
        }
    }
    out
}

/// Berlekamp-Massey: the shortest LFSR (connection polynomial, lowest power
/// first) that generates `s`, and its length.
fn berlekamp_massey(s: &[u8]) -> (Vec<u8>, usize) {
    let mut c = vec![1u8];
    let mut b = vec![1u8];
    let (mut l, mut m, mut bd) = (0usize, 1usize, 1u8);
    for n in 0..s.len() {
        let mut d = s[n];
        for i in 1..=l.min(c.len() - 1) {
            d ^= gf::mul(c[i], s[n - i]);
        }
        if d == 0 {
            m += 1;
            continue;
        }
        let f = gf::div(d, bd);
        let prev = c.clone();
        if c.len() < b.len() + m {
            c.resize(b.len() + m, 0);
        }
        for (i, &x) in b.iter().enumerate() {
            c[i + m] ^= gf::mul(f, x);
        }
        if 2 * l <= n {
            l = n + 1 - l;
            b = prev;
            bd = d;
            m = 1;
        } else {
            m += 1;
        }
    }
    c.truncate(l + 1);
    (c, l)
}

/// Correct `cw` in place: the bytes at `erasures` (any value) plus up to
/// `max_err` unknown byte errors. Returns the number of errors corrected
/// (erasures not counted), or `None`, leaving `cw` unchanged, if no
/// codeword is within that reach. Needs `2 * max_err + erasures.len() <=
/// nsym`; a lower `max_err` leaves syndromes to check the answer.
pub fn decode(cw: &mut [u8], nsym: usize, erasures: &[usize], max_err: usize) -> Option<usize> {
    let n = cw.len();
    let d = erasures.len();
    if d > nsym || n > 255 {
        return None;
    }
    let max_err = max_err.min((nsym - d) / 2);
    let s = syndromes(cw, nsym);
    if s.iter().all(|&x| x == 0) {
        return Some(0);
    }
    // Locator of byte i: X = 2^(n-1-i).
    let x_of = |i: usize| gf::alpha_pow((n - 1 - i) as i32);
    // Erasure locator Γ(x) = Π (1 + X x).
    let mut gamma = vec![1u8];
    for &i in erasures {
        gamma = poly_mul(&gamma, &[1, x_of(i)]);
    }
    // Γ·S mod x^nsym; its coefficients from d up are syndromes of the
    // errors alone (with scaled magnitudes).
    let gs = poly_mul(&gamma, &s);
    let (mut sigma, e) = berlekamp_massey(&gs[d..nsym]);
    while sigma.len() > 1 && sigma[sigma.len() - 1] == 0 {
        sigma.pop();
    }
    if e > max_err || sigma.len() != e + 1 {
        return None;
    }
    let lambda = poly_mul(&gamma, &sigma);
    // Chien search over the positions inside the codeword.
    let mut fixes = Vec::with_capacity(e + d);
    for i in 0..n {
        let x = x_of(i);
        if eval(&lambda, gf::inv(x)) == 0 {
            fixes.push((i, x));
        }
    }
    if fixes.len() != lambda.len() - 1 {
        return None;
    }
    // Ω = S·Λ mod x^nsym; Forney (first root 2^0): Y = X Ω(1/X) / Λ'(1/X).
    let mut omega = poly_mul(&s, &lambda);
    omega.truncate(nsym);
    let dlambda: Vec<u8> = (1..lambda.len())
        .map(|i| if i % 2 == 1 { lambda[i] } else { 0 })
        .collect();
    let mut ys = Vec::with_capacity(fixes.len());
    for &(_, x) in &fixes {
        let xi = gf::inv(x);
        let den = eval(&dlambda, xi);
        if den == 0 {
            return None;
        }
        ys.push(gf::mul(x, gf::div(eval(&omega, xi), den)));
    }
    let before = cw.to_vec();
    for (&(i, _), &y) in fixes.iter().zip(&ys) {
        cw[i] ^= y;
    }
    if syndromes(cw, nsym).iter().all(|&x| x == 0) {
        Some(e)
    } else {
        cw.copy_from_slice(&before);
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn codeword(msg: &[u8], nsym: usize) -> Vec<u8> {
        let g = generator(nsym);
        let mut cw = msg.to_vec();
        cw.extend(parity(msg, &g));
        cw
    }

    struct Xs(u32);
    impl Xs {
        fn next(&mut self) -> u32 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 17;
            self.0 ^= self.0 << 5;
            self.0
        }
    }

    #[test]
    fn codewords_have_zero_syndromes() {
        let cw = codeword(b"Aether DV packet!!!", 8);
        assert!(syndromes(&cw, 8).iter().all(|&s| s == 0));
    }

    #[test]
    fn corrects_every_single_and_double_error() {
        let msg: Vec<u8> = (0..19u8).map(|i| i.wrapping_mul(37) ^ 0x5A).collect();
        let good = codeword(&msg, 6);
        for i in 0..good.len() {
            for v in [1u8, 0x80, 0xFF, 0x33] {
                let mut cw = good.clone();
                cw[i] ^= v;
                assert_eq!(decode(&mut cw, 6, &[], 2), Some(1), "single at {i}");
                assert_eq!(cw, good);
            }
            for j in i + 1..good.len() {
                let mut cw = good.clone();
                cw[i] ^= 0x41;
                cw[j] ^= 0x9C;
                assert_eq!(decode(&mut cw, 6, &[], 2), Some(2), "double at {i},{j}");
                assert_eq!(cw, good);
            }
        }
    }

    #[test]
    fn corrects_random_mixes_of_errors_and_erasures() {
        let mut r = Xs(0xC0FFEE);
        for nsym in [8usize, 12, 16] {
            for _ in 0..3_000 {
                let len = 10 + (r.next() % 30) as usize;
                let msg: Vec<u8> = (0..len).map(|_| r.next() as u8).collect();
                let good = codeword(&msg, nsym);
                let d = (r.next() as usize) % (nsym + 1);
                let e = (nsym - d) / 2;
                let mut idx: Vec<usize> = (0..good.len()).collect();
                for i in 0..idx.len() {
                    let j = i + (r.next() as usize) % (idx.len() - i);
                    idx.swap(i, j);
                }
                let (era, err) = idx.split_at(d);
                let mut cw = good.clone();
                for &i in era {
                    cw[i] = r.next() as u8;
                }
                for &i in &err[..e] {
                    cw[i] ^= 1 + (r.next() % 255) as u8;
                }
                assert_eq!(
                    decode(&mut cw, nsym, era, e),
                    Some(e),
                    "nsym {nsym} d {d} e {e}"
                );
                assert_eq!(cw, good);
            }
        }
    }

    #[test]
    fn errors_past_the_limit_are_refused_and_left_alone() {
        let msg: Vec<u8> = (0..19u8).collect();
        let good = codeword(&msg, 16);
        let mut r = Xs(99);
        for _ in 0..2_000 {
            let mut cw = good.clone();
            for _ in 0..7 {
                let i = r.next() as usize % cw.len();
                cw[i] ^= 1 + (r.next() % 255) as u8;
            }
            let damaged = cw.clone();
            match decode(&mut cw, 16, &[], 5) {
                Some(_) => assert_eq!(cw, good),
                None => assert_eq!(cw, damaged),
            }
        }
    }

    #[test]
    fn random_windows_are_rejected() {
        let mut r = Xs(12345);
        let mut accepted = 0;
        for _ in 0..20_000 {
            let mut w = [0u8; 35];
            for b in w.iter_mut() {
                *b = r.next() as u8;
            }
            if decode(&mut w, 16, &[], 7).is_some() {
                accepted += 1;
            }
        }
        assert_eq!(accepted, 0);
    }
}
