//! The commit graph's lanes (gitread.git_lanes): where each row of a log (newest first) draws its dot and lines.

/// One row's slice of the graph. Lines are (column, lane id), the id staying with a lane from its first commit to its
/// last (its colour).
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub struct LaneRow {
    /// The dot's column.
    pub col: usize,
    /// The dot's lane (its colour).
    pub id: usize,
    /// The lanes that end at the dot (its children's).
    pub into: Vec<(usize, usize)>,
    /// The lanes that pass it.
    pub through: Vec<(usize, usize)>,
    /// The lanes its parents go on in, its first parent's in its own column.
    pub out: Vec<(usize, usize)>,
}

/// Each commit's row (commits: (sha, parents), newest first).
pub fn lanes<'a>(commits: impl IntoIterator<Item = (&'a str, &'a [String])>) -> Vec<LaneRow> {
    let mut lanes: Vec<Option<String>> = Vec::new();
    let mut ids: Vec<Option<usize>> = Vec::new();
    let mut rows = Vec::new();
    let mut next_id = 0;
    fn free(lanes: &mut Vec<Option<String>>, ids: &mut Vec<Option<usize>>) -> usize {
        if let Some(i) = lanes.iter().position(Option::is_none) {
            return i;
        }
        lanes.push(None);
        ids.push(None);
        lanes.len() - 1
    }
    for (sha, parents) in commits {
        let hits: Vec<usize> = lanes
            .iter()
            .enumerate()
            .filter(|(_, s)| s.as_deref() == Some(sha))
            .map(|(i, _)| i)
            .collect();
        let col = match hits.first() {
            Some(&col) => col,
            None => {
                let col = free(&mut lanes, &mut ids);
                ids[col] = Some(next_id);
                next_id += 1;
                col
            }
        };
        let id_at = |ids: &Vec<Option<usize>>, i: usize| ids[i].unwrap_or(0);
        let into = hits.iter().map(|&i| (i, id_at(&ids, i))).collect();
        let through = lanes
            .iter()
            .enumerate()
            .filter(|(_, s)| s.as_deref().is_some_and(|s| s != sha))
            .map(|(i, _)| (i, id_at(&ids, i)))
            .collect();
        let mine = id_at(&ids, col);
        for &i in hits.iter().skip(1) {
            lanes[i] = None;
            ids[i] = None;
        }
        let mut out = Vec::new();
        if let Some((first, rest)) = parents.split_first() {
            lanes[col] = Some(first.clone());
            out.push((col, mine));
            for p in rest {
                let j = match lanes.iter().position(|s| s.as_deref() == Some(p)) {
                    Some(j) => j,
                    None => {
                        let j = free(&mut lanes, &mut ids);
                        lanes[j] = Some(p.clone());
                        ids[j] = Some(next_id);
                        next_id += 1;
                        j
                    }
                };
                out.push((j, id_at(&ids, j)));
            }
        } else {
            lanes[col] = None;
            ids[col] = None;
        }
        while lanes.last().is_some_and(Option::is_none) {
            lanes.pop();
            ids.pop();
        }
        rows.push(LaneRow {
            col,
            id: mine,
            into,
            through,
            out,
        });
    }
    rows
}

/// How many columns the rows take (at least 1).
pub fn columns(rows: &[LaneRow]) -> usize {
    rows.iter()
        .map(|r| {
            r.through
                .iter()
                .chain(&r.out)
                .map(|&(c, _)| c)
                .chain([r.col])
                .max()
                .unwrap_or(0)
                + 1
        })
        .max()
        .unwrap_or(1)
        .max(1)
}

/// The lanes drawn across, at most (git.lane-max).
pub const MOST: usize = 10;
/// A lane's step across, px (git.lane-step).
pub const STEP: f32 = 12.;
/// The graph's edge before the first lane, px (git.lane-pad).
pub const PAD: f32 = 9.;

/// How wide a row's slice of a graph of cols lanes is, px (GitLane.width).
pub fn width(cols: usize) -> f32 {
    PAD * 2. + (cols.min(MOST).max(1) - 1) as f32 * STEP
}

/// A column's x, px.
pub fn x(col: usize) -> f32 {
    PAD + col.min(MOST) as f32 * STEP
}

/// A lane's colour (Adwaita's: git.lane-1..8), as #rrggbb.
pub fn color(lane: usize) -> &'static str {
    const PATHS: [&str; 8] = ["git.lane-1", "git.lane-2", "git.lane-3", "git.lane-4", "git.lane-5", "git.lane-6", "git.lane-7", "git.lane-8"];
    crate::prefs::token_hex(PATHS[lane % PATHS.len()]).unwrap_or("#3584e4")
}

/// A commit this chat made: its dot's colour, and its chips' (git.chat).
pub fn chat() -> &'static str {
    crate::prefs::token_hex("git.chat").unwrap_or("#7f77dd")
}

/// A tag's chip (git.tag).
pub fn tag() -> &'static str {
    crate::prefs::token_hex("git.tag").unwrap_or("#c88800")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn c(sha: &str, parents: &[&str]) -> (String, Vec<String>) {
        (
            sha.to_owned(),
            parents.iter().map(|p| (*p).to_owned()).collect(),
        )
    }

    fn run(cs: &[(String, Vec<String>)]) -> Vec<LaneRow> {
        lanes(cs.iter().map(|(s, p)| (s.as_str(), p.as_slice())))
    }

    #[test]
    fn straight_line() {
        let rows = run(&[c("c", &["b"]), c("b", &["a"]), c("a", &[])]);
        assert!(rows.iter().all(|r| r.col == 0 && r.id == 0));
        assert_eq!(rows[1].into, vec![(0, 0)]);
        assert!(rows[2].out.is_empty());
        assert_eq!(columns(&rows), 1);
    }

    #[test]
    fn merge_opens_a_lane_and_closes_it() {
        // m merges s into b; s and b both come from a
        let rows = run(&[
            c("m", &["b", "s"]),
            c("s", &["a"]),
            c("b", &["a"]),
            c("a", &[]),
        ]);
        assert_eq!(rows[0].out, vec![(0, 0), (1, 1)]);
        assert_eq!((rows[1].col, rows[1].id), (1, 1));
        assert_eq!(rows[1].through, vec![(0, 0)]);
        assert_eq!(rows[2].col, 0);
        // a: both lanes end at it, the second one closed
        assert_eq!(rows[3].into, vec![(0, 0), (1, 1)]);
        assert_eq!(columns(&rows), 2);
    }

    #[test]
    fn two_tips() {
        let rows = run(&[c("x", &["a"]), c("y", &["a"]), c("a", &[])]);
        assert_eq!((rows[0].col, rows[1].col), (0, 1));
        assert_ne!(rows[0].id, rows[1].id);
        assert_eq!(rows[2].into.len(), 2);
    }

    #[test]
    fn widths() {
        assert_eq!(width(1), 18.);
        assert_eq!(width(3), 42.);
        assert_eq!(width(40), width(10));
    }
}
