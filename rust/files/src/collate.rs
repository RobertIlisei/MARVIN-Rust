//! `new Intl.Collator().compare` under the root collation, for file names.
//! Exact for ASCII, accented and the usual further Latin letters, and symbols
//! before digits; other scripts order by code point.
// moves to marvin-base (it refines `js::locale_compare`)

use std::cmp::Ordering;

use icu_normalizer::DecomposingNormalizerBorrowed;

/// ASCII punctuation and symbols in root order.
const PUNCTUATION: &str = "_-,;:!?.'\"()[]{}@*/\\&#%`^+<=>|~$";
const STEP: u64 = 1 << 24;

#[derive(Default)]
struct Key {
    first: Vec<u64>,
    /// `(after how many letters, which accent)`.
    second: Vec<(usize, u32)>,
    third: Vec<u8>,
}

impl Key {
    fn letter(&mut self, primary: u64, case: u8) {
        self.first.push(primary);
        self.third.push(case);
    }

    fn accent(&mut self, mark: u32) {
        self.second.push((self.first.len(), mark));
    }
}

fn latin(letter: char) -> u64 {
    (2000 + u64::from(u32::from(letter))) * STEP
}

fn mark_of(punct: char) -> Option<u64> {
    let at = PUNCTUATION.chars().position(|p| p == punct)? as u64;
    Some((100 + at) * STEP)
}

fn push(key: &mut Key, c: char) {
    if ('\u{300}'..='\u{36f}').contains(&c) {
        return key.accent(u32::from(c));
    }
    let lower = c.to_lowercase().next().unwrap_or(c);
    let case = u8::from(c.is_uppercase());
    // Letters that are another letter, or two, with a mark of their own.
    let like: Option<&str> = match lower {
        'ø' => Some("o"),
        'đ' => Some("d"),
        'ł' => Some("l"),
        'ħ' => Some("h"),
        'æ' => Some("ae"),
        'œ' => Some("oe"),
        'ß' => Some("ss"),
        _ => None,
    };
    if let Some(like) = like {
        for (i, plain) in like.chars().enumerate() {
            key.letter(latin(plain), case);
            if i == 0 {
                key.accent(0x1_0000 + u32::from(lower));
            }
        }
        return;
    }
    let primary = match c {
        '\t' | '\n' | '\u{b}' | '\u{c}' | '\r' => u64::from(u32::from(c)),
        ' ' => 20,
        '0'..='9' => (1000 + u64::from(u32::from(c))) * STEP,
        'a'..='z' | 'A'..='Z' => latin(lower),
        _ if c.is_control() => return,
        _ => match lower {
            'ð' => latin('d') + 1,
            'ı' => latin('i') + 1,
            'ŋ' => latin('n') + 1,
            'þ' => latin('z') + 1,
            _ => mark_of(c).unwrap_or_else(|| {
                let cp = u64::from(u32::from(lower));
                let near = |p: char| mark_of(p).unwrap_or_default() + 1 + cp;
                match c {
                    '\u{2010}'..='\u{2015}' => near('-'),
                    '\u{2018}'..='\u{201b}' => near('\''),
                    '\u{201c}'..='\u{201f}' | '«' | '»' => near('"'),
                    '…' => near('.'),
                    // Other symbols sit between `~` and `$`.
                    _ if !c.is_alphanumeric() => near('~'),
                    _ => (10_000 + cp) * STEP,
                }
            }),
        },
    };
    key.letter(primary, case);
}

fn key(text: &str) -> Key {
    let mut out = Key::default();
    for c in DecomposingNormalizerBorrowed::new_nfd()
        .normalize(text)
        .chars()
    {
        push(&mut out, c);
    }
    out
}

/// An accent counts after the letters; one earlier in the word weighs less
/// than none there.
fn spread(marks: &[(usize, u32)], letters: usize) -> Vec<u128> {
    let mut out = vec![0u128; letters + 1];
    for (at, mark) in marks {
        if let Some(slot) = out.get_mut(*at) {
            *slot = (*slot << 21) | u128::from(*mark);
        }
    }
    out
}

pub fn compare(a: &str, b: &str) -> Ordering {
    let (a, b) = (key(a), key(b));
    a.first
        .cmp(&b.first)
        .then_with(|| spread(&a.second, a.first.len()).cmp(&spread(&b.second, b.first.len())))
        .then_with(|| a.third.cmp(&b.third))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Each list in the order Node's collator gives it.
    #[test]
    fn as_node_sorts() {
        for list in [
            "o ö ø øa oz p",
            "a ae æ æa aez af az b",
            "sr ss SS ß ssa ßa st",
            "d đ đa dz e",
            "l ł ła lz m",
            "d ð e h ħ i ı j n ŋ o od œ of z þ",
            "_ - – — … ’ “ ~ 😀 $ 0 2 a a1 A1 aa é.txt z α я",
            "a.txt A.txt á.txt b.txt",
            "_under -dash .dot 10 9 a_z a-z a.z az B.txt",
        ] {
            let want: Vec<&str> = list.split(' ').collect();
            let mut got = want.clone();
            got.reverse();
            got.sort_by(|x, y| compare(x, y));
            assert_eq!(got, want, "{list}");
        }
    }
}
