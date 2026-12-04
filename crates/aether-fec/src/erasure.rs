//! Systematic erasure code across packets: `k` data rows plus any number of
//! parity rows, from which any `k` distinct rows rebuild the data.
//!
//! Parity row `j` is `sum_i c(j, i) * data_i` with the Cauchy coefficient
//! `c(j, i) = 1 / (x_j + y_i)`, `x_j = 255 - j`, `y_i = i`. Every square
//! submatrix of a Cauchy matrix is invertible, so any `k` rows of
//! `[identity; Cauchy]` are, as long as `k + parity rows <= 256`. The
//! receiver needs only `k` and each row's index, so the sender may choose
//! how many parity rows to send.

use crate::gf;

/// Coefficient of data row `i` in parity row `j`.
pub fn coeff(j: usize, i: usize) -> u8 {
    debug_assert!(j + i < 255 || (255 - j) != i);
    gf::inv((255 - j) as u8 ^ i as u8)
}

/// Parity row `j` over equal-length data rows.
pub fn parity_row(data: &[&[u8]], j: usize) -> Vec<u8> {
    let len = data.first().map_or(0, |d| d.len());
    let mut out = vec![0u8; len];
    for (i, row) in data.iter().enumerate() {
        let c = coeff(j, i);
        for (o, &b) in out.iter_mut().zip(row.iter()) {
            *o ^= gf::mul(c, b);
        }
    }
    out
}

/// Rebuild the `k` data rows from exactly `k` received rows, each given as
/// (row index, bytes): index < k is a data row, k + j is parity row j.
pub fn rebuild(k: usize, rows: &[(usize, &[u8])]) -> Option<Vec<Vec<u8>>> {
    if rows.len() != k || k == 0 {
        return None;
    }
    let len = rows[0].1.len();
    // Augmented matrix: k coefficient columns, then the row's bytes.
    let mut m: Vec<Vec<u8>> = rows
        .iter()
        .map(|&(idx, bytes)| {
            let mut r = vec![0u8; k + len];
            if idx < k {
                r[idx] = 1;
            } else {
                for (i, c) in r.iter_mut().take(k).enumerate() {
                    *c = coeff(idx - k, i);
                }
            }
            r[k..].copy_from_slice(bytes);
            r
        })
        .collect();
    // Gauss-Jordan elimination.
    for col in 0..k {
        let pivot = (col..k).find(|&r| m[r][col] != 0)?;
        m.swap(col, pivot);
        let inv = gf::inv(m[col][col]);
        for x in m[col].iter_mut() {
            *x = gf::mul(*x, inv);
        }
        let prow = m[col].clone();
        for (r, row) in m.iter_mut().enumerate() {
            if r != col && row[col] != 0 {
                let f = row[col];
                for (x, &p) in row.iter_mut().zip(prow.iter()) {
                    *x ^= gf::mul(f, p);
                }
            }
        }
    }
    Some(m.into_iter().map(|r| r[k..].to_vec()).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn any_k_rows_rebuild_the_data() {
        let k = 5;
        let data: Vec<Vec<u8>> = (0..k)
            .map(|i| {
                (0..16u8)
                    .map(|b| b.wrapping_mul(7) ^ (i as u8 * 31))
                    .collect()
            })
            .collect();
        let refs: Vec<&[u8]> = data.iter().map(|d| d.as_slice()).collect();
        let parity: Vec<Vec<u8>> = (0..4).map(|j| parity_row(&refs, j)).collect();
        let all: Vec<(usize, &[u8])> = (0..k)
            .map(|i| (i, data[i].as_slice()))
            .chain((0..4).map(|j| (k + j, parity[j].as_slice())))
            .collect();
        // Every choice of 5 rows out of 9.
        for mask in 0u32..(1 << 9) {
            if mask.count_ones() as usize != k {
                continue;
            }
            let pick: Vec<(usize, &[u8])> = all
                .iter()
                .enumerate()
                .filter(|(n, _)| mask & (1 << n) != 0)
                .map(|(_, r)| *r)
                .collect();
            assert_eq!(rebuild(k, &pick).unwrap(), data, "mask {mask:09b}");
        }
    }
}
