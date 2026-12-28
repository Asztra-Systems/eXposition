//! The lines of two texts side by side: which went, which came and which stayed.

/// A line of either text, by its number from zero.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Row {
    Same(usize, usize),
    /// Only in the earlier text.
    Removed(usize),
    /// Only in the later one.
    Added(usize),
}

/// Beyond so many differences the texts are told apart as a whole.
const MOST: usize = 1200;

/// The lines of both, in their order. What was replaced comes before what took
/// its place.
pub fn lines(before: &[&str], after: &[&str]) -> Vec<Row> {
    let start = before.iter().zip(after).take_while(|(a, b)| a == b).count();
    let (left, right) = (&before[start..], &after[start..]);
    let end = left.iter().rev().zip(right.iter().rev()).take_while(|(a, b)| a == b).count();
    let (left, right) = (&left[..left.len() - end], &right[..right.len() - end]);

    let mut rows: Vec<Row> = (0..start).map(|line| Row::Same(line, line)).collect();
    match shortest(left, right) {
        Some(middle) => rows.extend(middle.into_iter().map(|row| match row {
            Row::Same(a, b) => Row::Same(a + start, b + start),
            Row::Removed(a) => Row::Removed(a + start),
            Row::Added(b) => Row::Added(b + start),
        })),
        None => {
            rows.extend((start..start + left.len()).map(Row::Removed));
            rows.extend((start..start + right.len()).map(Row::Added));
        }
    }
    rows.extend((0..end).map(|line| Row::Same(before.len() - end + line, after.len() - end + line)));
    gather(rows)
}

/// The fewest lines to take away and to add, after Myers.
fn shortest(before: &[&str], after: &[&str]) -> Option<Vec<Row>> {
    let (n, m) = (before.len() as isize, after.len() as isize);
    let most = (before.len() + after.len()).min(MOST) as isize;
    let at = |k: isize| (k + most + 1) as usize;
    let mut ends = vec![0isize; 2 * most as usize + 3];
    let mut steps: Vec<Vec<isize>> = Vec::new();
    let mut found = None;
    'search: for d in 0..=most {
        steps.push(ends[at(-d - 1)..=at(d + 1)].to_vec());
        for k in (-d..=d).step_by(2) {
            let is_down = k == -d || k != d && ends[at(k - 1)] < ends[at(k + 1)];
            let mut x = if is_down { ends[at(k + 1)] } else { ends[at(k - 1)] + 1 };
            while x < n && x - k < m && before[x as usize] == after[(x - k) as usize] {
                x += 1;
            }
            ends[at(k)] = x;
            if x >= n && x - k >= m {
                found = Some(d);
                break 'search;
            }
        }
    }
    let (mut x, mut y) = (n, m);
    let mut rows = Vec::new();
    for d in (0..=found?).rev() {
        let ends = |k: isize| steps[d as usize][(k + d + 1) as usize];
        let k = x - y;
        let is_down = k == -d || k != d && ends(k - 1) < ends(k + 1);
        let from = if is_down { k + 1 } else { k - 1 };
        let (old_x, old_y) = (ends(from), ends(from) - from);
        while x > old_x && y > old_y {
            (x, y) = (x - 1, y - 1);
            rows.push(Row::Same(x as usize, y as usize));
        }
        if d > 0 {
            rows.push(if is_down { Row::Added(old_y as usize) } else { Row::Removed(old_x as usize) });
        }
        (x, y) = (old_x, old_y);
    }
    rows.reverse();
    Some(rows)
}

/// Within one place, first all that went and then all that came.
fn gather(rows: Vec<Row>) -> Vec<Row> {
    let mut gathered = Vec::with_capacity(rows.len());
    let mut came = Vec::new();
    for row in rows {
        match row {
            Row::Added(_) => came.push(row),
            Row::Removed(_) => gathered.push(row),
            Row::Same(..) => {
                gathered.append(&mut came);
                gathered.push(row);
            }
        }
    }
    gathered.append(&mut came);
    gathered
}

#[cfg(test)]
mod tests {
    use super::Row::*;
    use super::*;

    fn of(before: &str, after: &str) -> Vec<Row> {
        let split = |text: &'static str| text.split_terminator('/').collect::<Vec<_>>();
        lines(&split(before.to_owned().leak()), &split(after.to_owned().leak()))
    }

    #[test]
    fn a_changed_line_goes_before_what_took_its_place() {
        assert_eq!(of("a/b/c", "a/x/c"), [Same(0, 0), Removed(1), Added(1), Same(2, 2)]);
        assert_eq!(of("a/b", "a/b/c/d"), [Same(0, 0), Same(1, 1), Added(2), Added(3)]);
        assert_eq!(of("", "a"), [Added(0)]);
        assert_eq!(of("a", ""), [Removed(0)]);
        assert_eq!(of("", ""), []);
        assert_eq!(of("p/q/r/s", "x/q/y/s"), [Removed(0), Added(0), Same(1, 1), Removed(2), Added(2), Same(3, 3)]);
    }

    /// Whatever the texts are, both can be read from the rows.
    #[test]
    fn nothing_is_lost_or_out_of_order() {
        let mut seed = 7u32;
        let mut next = |below: u32| {
            seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12_345);
            (seed >> 16) % below
        };
        for _ in 0..400 {
            let text = |next: &mut dyn FnMut(u32) -> u32| {
                (0..next(14)).map(|_| ["a", "b", "c", "d"][next(4) as usize]).collect::<Vec<_>>()
            };
            let (before, after) = (text(&mut next), text(&mut next));
            let rows = lines(&before, &after);
            let left: Vec<usize> = rows
                .iter()
                .filter_map(|r| match r {
                    Same(a, _) | Removed(a) => Some(*a),
                    Added(_) => None,
                })
                .collect();
            let right: Vec<usize> = rows
                .iter()
                .filter_map(|r| match r {
                    Same(_, b) | Added(b) => Some(*b),
                    Removed(_) => None,
                })
                .collect();
            assert_eq!(left, (0..before.len()).collect::<Vec<_>>());
            assert_eq!(right, (0..after.len()).collect::<Vec<_>>());
            assert!(rows.iter().all(|row| !matches!(row, Same(a, b) if before[*a] != after[*b])));
        }
    }

    #[test]
    fn texts_with_nothing_in_common_take_no_time() {
        let text = |sign: char| (0..20_000).map(|line| format!("{sign}{line}")).collect::<Vec<_>>();
        let (before, after) = (text('a'), text('b'));
        let refs = |text: &'static [String]| text.iter().map(String::as_str).collect::<Vec<_>>();
        let since = std::time::Instant::now();
        assert_eq!(lines(&refs(before.leak()), &refs(after.leak())).len(), 40_000);
        assert!(since.elapsed().as_secs() < 5);
    }
}
