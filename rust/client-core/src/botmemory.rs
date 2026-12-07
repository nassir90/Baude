//! What changed from one text to another, by whole lines (botmemory.py's changes, with difflib's matching): what
//! an Inbox ask's earlier version changed from the one before (its thread's Changes), drawn as Record draws a
//! change, the old struck through, the new after it.

/// A run of lines: the same in both, or a change (old put out, new put in; either may be empty).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Piece {
    Same(String),
    Changed { old: String, new: String },
}

/// old → new as runs of lines, in order: what both keep, and each change between.
pub fn review(old: &str, new: &str) -> Vec<Piece> {
    let a: Vec<&str> = old.split_inclusive('\n').collect();
    let b: Vec<&str> = new.split_inclusive('\n').collect();
    let mut out: Vec<Piece> = Vec::new();
    let (mut i, mut j) = (0, 0);
    for (x, y) in matches(&a, &b).into_iter().chain([(a.len(), b.len())]) {
        if i < x || j < y {
            out.push(Piece::Changed {
                old: a[i..x].concat(),
                new: b[j..y].concat(),
            });
        }
        if x < a.len() {
            match out.last_mut() {
                Some(Piece::Same(same)) => same.push_str(a[x]),
                _ => out.push(Piece::Same(a[x].to_owned())),
            }
        }
        (i, j) = (x + 1, y + 1);
    }
    out
}

/// The lines a and b share, as (index in a, index in b), in order: a longest common run (Myers' diff).
fn matches(a: &[&str], b: &[&str]) -> Vec<(usize, usize)> {
    let (n, m) = (a.len() as isize, b.len() as isize);
    let off = n + m + 1;
    let mut v = vec![0isize; (2 * off + 1) as usize];
    let mut trace = Vec::new();
    'search: for d in 0..=n + m {
        trace.push(v.clone());
        for k in (-d..=d).step_by(2) {
            let at = (k + off) as usize;
            let mut x = if k == -d || (k != d && v[at - 1] < v[at + 1]) {
                v[at + 1]
            } else {
                v[at - 1] + 1
            };
            let mut y = x - k;
            while x < n && y < m && a[x as usize] == b[y as usize] {
                (x, y) = (x + 1, y + 1);
            }
            v[at] = x;
            if x >= n && y >= m {
                break 'search;
            }
        }
    }
    let mut pairs = Vec::new();
    let (mut x, mut y) = (n, m);
    for d in (0..trace.len() as isize).rev() {
        let v = &trace[d as usize];
        let k = x - y;
        let at = (k + off) as usize;
        let back = if k == -d || (k != d && v[at - 1] < v[at + 1]) {
            k + 1
        } else {
            k - 1
        };
        let bx = v[(back + off) as usize];
        let by = bx - back;
        while x > bx && y > by {
            (x, y) = (x - 1, y - 1);
            pairs.push((x as usize, y as usize));
        }
        if d > 0 {
            (x, y) = (bx, by);
        }
    }
    pairs.reverse();
    pairs
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Put back together, the old side of every piece is old and the new side new, whatever the change.
    #[test]
    fn pieces_make_both_texts() {
        let texts = [
            "",
            "a\n",
            "a\nb\nc\n",
            "a\nx\nc\n",
            "x\na\nb\nc\ny",
            "c\nb\na\n",
            "a\na\nb\nb\n",
        ];
        for old in texts {
            for new in texts {
                let pieces = review(old, new);
                let (mut o, mut n) = (String::new(), String::new());
                for piece in &pieces {
                    match piece {
                        Piece::Same(s) => {
                            o.push_str(s);
                            n.push_str(s);
                        }
                        Piece::Changed { old, new } => {
                            o.push_str(old);
                            n.push_str(new);
                        }
                    }
                }
                assert_eq!((o.as_str(), n.as_str()), (old, new), "{pieces:?}");
                if old == new {
                    assert!(pieces.iter().all(|p| matches!(p, Piece::Same(_))));
                }
            }
        }
    }
}
