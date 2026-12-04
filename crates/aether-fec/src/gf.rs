//! Arithmetic in GF(2^8) with the primitive polynomial x^8+x^4+x^3+x^2+1
//! (0x11D) and generator 2, the field most Reed-Solomon codes use.

const fn tables() -> ([u8; 512], [u8; 256]) {
    let mut exp = [0u8; 512];
    let mut log = [0u8; 256];
    let mut x: u16 = 1;
    let mut i = 0;
    while i < 255 {
        exp[i] = x as u8;
        log[x as usize] = i as u8;
        x <<= 1;
        if x & 0x100 != 0 {
            x ^= 0x11D;
        }
        i += 1;
    }
    // Repeat so exp[a + b] needs no reduction for a, b < 255.
    while i < 512 {
        exp[i] = exp[i - 255];
        i += 1;
    }
    (exp, log)
}

const TABLES: ([u8; 512], [u8; 256]) = tables();
const EXP: [u8; 512] = TABLES.0;
const LOG: [u8; 256] = TABLES.1;

#[inline]
pub fn mul(a: u8, b: u8) -> u8 {
    if a == 0 || b == 0 {
        0
    } else {
        EXP[LOG[a as usize] as usize + LOG[b as usize] as usize]
    }
}

/// Multiplicative inverse. `a` must not be 0.
#[inline]
pub fn inv(a: u8) -> u8 {
    debug_assert!(a != 0);
    EXP[255 - LOG[a as usize] as usize]
}

#[inline]
pub fn div(a: u8, b: u8) -> u8 {
    mul(a, inv(b))
}

/// 2^e for any e (reduced mod 255).
#[inline]
pub fn alpha_pow(e: i32) -> u8 {
    EXP[e.rem_euclid(255) as usize]
}

/// Discrete log of a non-zero element.
#[inline]
pub fn log(a: u8) -> u8 {
    debug_assert!(a != 0);
    LOG[a as usize]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_nonzero_element_has_an_inverse() {
        for a in 1..=255u8 {
            assert_eq!(mul(a, inv(a)), 1, "{a}");
        }
    }

    #[test]
    fn multiplication_distributes_over_xor() {
        for a in [1u8, 2, 3, 0x53, 0xCA, 0xFF] {
            for b in [0u8, 7, 0x80, 0xFE] {
                for c in [1u8, 0x1D, 0x99] {
                    assert_eq!(mul(a, b ^ c), mul(a, b) ^ mul(a, c));
                }
            }
        }
    }
}
