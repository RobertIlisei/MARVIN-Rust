//! The list of tracked files, read from git's index without starting git.

use std::fs;

/// Larger than the index of any real repository.
const MAX_BYTES: u64 = 128 << 20;

/// A tracked path.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Tracked<'a> {
    pub path: &'a str,
    /// Another repository is checked out here.
    pub submodule: bool,
    /// Its time and size when git last looked.
    pub modified: (u32, u32),
    pub size: u32,
}

fn number(bytes: &[u8], at: usize) -> Option<u32> {
    let four: [u8; 4] = bytes.get(at..at + 4)?.try_into().ok()?;
    Some(u32::from_be_bytes(four))
}

/// Call `found` for every entry of the index at `file`, whose ids are `hash`
/// bytes long. None when the file does not hold the whole list, or cannot be
/// read to its end; no file is an empty list.
pub(crate) fn each_entry(file: &str, hash: usize, mut found: impl FnMut(Tracked)) -> Option<()> {
    let meta = match fs::metadata(file) {
        Ok(meta) => meta,
        Err(e) => return (e.kind() == std::io::ErrorKind::NotFound).then_some(()),
    };
    if !meta.is_file() || meta.len() > MAX_BYTES {
        return None;
    }
    let bytes = fs::read(file).ok()?;
    let end = bytes.len().checked_sub(hash)?;
    let version = number(&bytes, 4)?;
    if bytes.get(..4)? != b"DIRC" || !(2..=4).contains(&version) {
        return None;
    }
    let mut at = 12;
    let mut path: Vec<u8> = Vec::new();
    for _ in 0..number(&bytes, 8)? {
        let start = at;
        let mode = number(&bytes, at + 24)?;
        at += 40 + hash;
        let extended = bytes.get(at)? & 0x40 != 0;
        at += if extended { 4 } else { 2 };
        if version == 4 {
            // The path before it, less some bytes at its end, and a new end.
            let mut byte = *bytes.get(at)?;
            let mut less = usize::from(byte & 0x7f);
            at += 1;
            while byte & 0x80 != 0 {
                byte = *bytes.get(at)?;
                less = less.checked_add(1)?.checked_mul(128)? | usize::from(byte & 0x7f);
                at += 1;
            }
            path.truncate(path.len().checked_sub(less)?);
        } else {
            path.clear();
        }
        let name = bytes.get(at..end)?;
        let length = name.iter().position(|b| *b == 0)?;
        path.extend_from_slice(&name[..length]);
        at += length + 1;
        if version != 4 {
            // One to eight zero bytes round the entry up.
            at = start + (at - start).next_multiple_of(8);
        }
        // A folder in place of its files: the list is not whole.
        if mode & 0o170_000 == 0o040_000 {
            return None;
        }
        found(Tracked {
            path: &String::from_utf8_lossy(&path),
            submodule: mode & 0o170_000 == 0o160_000,
            modified: (number(&bytes, start + 8)?, number(&bytes, start + 12)?),
            size: number(&bytes, start + 36)?,
        });
    }
    // `link` names a second file that holds the rest.
    while at < end {
        if bytes.get(at..at + 4)? == b"link" {
            return None;
        }
        at = at
            .checked_add(8)?
            .checked_add(usize::try_from(number(&bytes, at + 4)?).ok()?)?;
    }
    (at == end).then_some(())
}
