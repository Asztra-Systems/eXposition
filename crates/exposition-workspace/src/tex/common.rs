//! The longest common subsequence of two texts, 64 characters at a time.

use std::collections::HashMap;

/// The positions `(in a, in b)` of a longest common subsequence, in order.
///
/// Of several equally long ones, it is the one found by walking both texts
/// from the start: equal characters are paired at once, and otherwise a
/// character of `a` is passed over before one of `b`.
///
/// This fills the usual table of the lengths for every pair of endings
/// `a[i..]`, `b[j..]`. Along a row a length grows by one or not at all, so a
/// row is kept as bits and computed a word at a time (Crochemore and others,
/// 2001; Hyyrö, 2004).
pub fn common_subsequence(a: &[char], b: &[char]) -> Vec<(usize, usize)> {
    let words = b.len().div_ceil(64);
    // Bit `k` stands for the character `k` places before the end of `b`.
    let mut places: HashMap<char, Vec<u64>> = HashMap::new();
    for (k, c) in b.iter().rev().enumerate() {
        places.entry(*c).or_insert_with(|| vec![0; words])[k / 64] |= 1 << (k % 64);
    }
    // Row `i` belongs to `a[i..]`. A clear bit is a place where the length
    // grows by one.
    let mut rows = vec![u64::MAX; (a.len() + 1) * words];
    for (i, c) in a.iter().enumerate().rev() {
        let (row, next) = rows[i * words..(i + 2) * words].split_at_mut(words);
        let Some(places) = places.get(c) else {
            row.copy_from_slice(next);
            continue;
        };
        let mut carry = false;
        for ((bits, &next), &places) in row.iter_mut().zip(&*next).zip(places) {
            let (sum, over) = next.overflowing_add(next & places);
            let (sum, over_again) = sum.overflowing_add(u64::from(carry));
            carry = over || over_again;
            *bits = sum | (next & !places);
        }
    }
    // The length for `a[i..]` and the last `count` characters of `b`.
    let length = |i: usize, count: usize| {
        let row = &rows[i * words..(i + 1) * words];
        let whole: u32 = row[..count / 64].iter().map(|bits| bits.count_zeros()).sum();
        let rest = row.get(count / 64).map_or(0, |bits| (!bits & ((1 << (count % 64)) - 1)).count_ones());
        whole + rest
    };
    let mut remaining = length(0, b.len());
    let mut pairs = Vec::with_capacity(remaining as usize);
    let (mut i, mut j) = (0, 0);
    while remaining > 0 {
        if a[i] == b[j] {
            pairs.push((i, j));
            remaining -= 1;
            i += 1;
            j += 1;
        } else if length(i + 1, b.len() - j) == remaining {
            i += 1;
        } else {
            j += 1;
        }
    }
    pairs
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The same, one cell of the table at a time.
    fn cell_by_cell(a: &[char], b: &[char]) -> Vec<(usize, usize)> {
        let width = b.len() + 1;
        let mut table = vec![0u32; (a.len() + 1) * width];
        for i in (0..a.len()).rev() {
            for j in (0..b.len()).rev() {
                table[i * width + j] = if a[i] == b[j] {
                    table[(i + 1) * width + j + 1] + 1
                } else {
                    table[(i + 1) * width + j].max(table[i * width + j + 1])
                };
            }
        }
        let mut pairs = Vec::new();
        let (mut i, mut j) = (0, 0);
        while i < a.len() && j < b.len() {
            if a[i] == b[j] {
                pairs.push((i, j));
                i += 1;
                j += 1;
            } else if table[(i + 1) * width + j] >= table[i * width + j + 1] {
                i += 1;
            } else {
                j += 1;
            }
        }
        pairs
    }

    #[test]
    fn a_word_at_a_time_finds_the_same_pairs_as_a_cell_at_a_time() {
        let mut state = 20_261_225u64;
        let mut random = move |below: usize| {
            state = state.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
            (state >> 33) as usize % below
        };
        // Few different characters make many equally long answers; lengths
        // around 64 and 128 cross from one word to the next.
        for round in 0..1500 {
            let letters = [1, 2, 3, 5, 26][round % 5];
            let length = [3, 20, 63, 64, 65, 127, 128, 129, 200][round % 9];
            let a: Vec<char> = (0..random(length + 1)).map(|_| char::from(b'a' + random(letters) as u8)).collect();
            let b: Vec<char> = if round % 2 == 0 {
                (0..random(length + 1)).map(|_| char::from(b'a' + random(letters) as u8)).collect()
            } else {
                // The same text with a few characters lost and added, as a page
                // is to its source.
                let mut b = a.clone();
                for _ in 0..random(6) {
                    let at = random(b.len() + 1);
                    if random(2) == 0 && at < b.len() {
                        b.remove(at);
                    } else {
                        b.insert(at, 'é');
                    }
                }
                b
            };
            assert_eq!(common_subsequence(&a, &b), cell_by_cell(&a, &b), "{a:?} {b:?}");
        }
    }

    #[test]
    fn nothing_in_common_is_no_pairs() {
        assert_eq!(common_subsequence(&[], &[]), []);
        assert_eq!(common_subsequence(&['a'], &[]), []);
        assert_eq!(common_subsequence(&[], &['a']), []);
        assert_eq!(common_subsequence(&['a'], &['b']), []);
    }
}
