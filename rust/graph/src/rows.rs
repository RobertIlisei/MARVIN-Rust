//! How much of its lists an answer shows, and what it says of the rest.

/// An answer over this many characters is made again with the first rows of
/// each list only.
pub const LONGEST: usize = 8000;
/// What `limit` can ask for at most.
pub const MOST: usize = 200;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Size {
    Rows(usize),
    /// Each list has its share of a short answer.
    Short,
}

impl Size {
    /// Adds the rows that fit, and the line that `rest` makes of how many are
    /// left and how many there are. `share` is in characters.
    pub(crate) fn add(
        self,
        out: &mut Vec<String>,
        rows: Vec<String>,
        share: usize,
        rest: impl Fn(usize, usize) -> String,
    ) {
        let all = rows.len();
        let shown = match self {
            Size::Rows(n) => n.min(all),
            Size::Short => {
                let mut used = 0;
                rows.iter()
                    .take_while(|row| {
                        let first = used == 0;
                        used += row.len() + 1;
                        first || used <= share
                    })
                    .count()
            }
        };
        out.extend(rows.into_iter().take(shown));
        if shown < all {
            out.push(rest(all - shown, all));
        }
    }

    /// Names in one line, the first `n` of them when the answer is short.
    pub(crate) fn names(self, names: &[String], n: usize) -> String {
        let n = match self {
            Size::Rows(rows) => n.max(rows),
            Size::Short => n,
        };
        let mut out = names[..n.min(names.len())].join(", ");
        if names.len() > n {
            out.push_str(&format!(" and {} more", names.len() - n));
        }
        out
    }
}

/// How the rest of a list of a whole change is had.
pub(crate) fn ask_again(left: usize, all: usize) -> String {
    let parts = if all > MOST {
        ", or `files` for one part of the change"
    } else {
        ""
    };
    format!(
        "  … {left} more of {all}: ask again with `limit`: {}{parts}",
        all.clamp(1, MOST)
    )
}
