//! One pass over the text of the tracked files for any number of names, and
//! which of them the base had already. `git grep` tries a long list name by name
//! on every line, and 173 changed files bring more names than fit in one
//! expression.

use std::collections::{HashMap, HashSet};
use std::io::{self, BufRead, BufReader, Read, Write};
use std::path::Path;
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use aho_corasick::{AhoCorasick, AhoCorasickKind, MatchKind};
use marvin_base::spawn::{self, Start as _};

use crate::steps;

/// The rest of the answer takes a few seconds more.
const TIME: Duration = Duration::from_secs(8);
const THREADS: usize = 4;
/// Read at a time; a longer line makes it grow.
const PIECE: usize = 512 * 1024;
/// A line longer than this is no text that somebody wrote.
const LONGEST_LINE: usize = 16 * 1024 * 1024;
/// Where git looks for a zero byte to tell a binary file.
const BINARY_WITHIN: usize = 8000;

pub struct Asked<'a> {
    pub env: &'a [(String, String)],
    pub root: &'a str,
    /// As `git ls-files` lists them, without what git takes for binary.
    pub files: &'a [String],
    pub names: &'a [String],
    /// The names, by their place in `names`, that the base may have had.
    pub perhaps_new: &'a [usize],
    pub base: &'a str,
    /// Files whose text is not that of the base; nothing when git did not say.
    pub changed: Option<&'a HashSet<String>>,
    /// Places are counted at most this far.
    pub at_most: usize,
}

/// Where one name stands.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Places {
    /// Lines that hold it; over `at_most` the number is only "more than that".
    pub lines: usize,
    /// File, as its place in `files`, and line; only while under `at_most`.
    pub at: Vec<(usize, usize)>,
    pub files: Vec<usize>,
}

#[derive(Debug, Default)]
pub struct Seen {
    /// One for each of `names`.
    pub places: Vec<Places>,
    /// Those of `perhaps_new` that the base had.
    pub existed: HashSet<usize>,
    /// Files that were not reached in time.
    pub left_out: usize,
}

struct Search<'a> {
    all: AhoCorasick,
    lengths: Vec<usize>,
    may_be_new: Vec<bool>,
    existed: Vec<AtomicBool>,
    lines: Vec<AtomicUsize>,
    at_most: usize,
    until: Instant,
    asked: &'a Asked<'a>,
}

/// What one thread found: name, file, line. Line 0: the name stands in the file.
type Found = Vec<(u32, u32, usize)>;

struct Reader<'a> {
    search: &'a Search<'a>,
    buffer: Vec<u8>,
    found: Found,
    /// The line, counted over all files, that last held each name, and the file.
    last_line: Vec<usize>,
    last_file: Vec<usize>,
    lines_read: usize,
    /// Names of the line at hand that may be new: start, length, which.
    line: Vec<(usize, usize, usize)>,
}

impl Reader<'_> {
    /// Reads one text; `file` when its places count, `base` when it is also the
    /// text of the base. `false`: it is binary.
    fn read(&mut self, mut from: impl Read, file: Option<usize>, base: bool) -> io::Result<bool> {
        let (mut held, mut line_number) = (0, 1);
        let mut first = true;
        loop {
            let mut ended = false;
            while held < self.buffer.len() {
                match from.read(&mut self.buffer[held..]) {
                    Ok(0) => {
                        ended = true;
                        break;
                    }
                    Ok(n) => held += n,
                    Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
                    Err(e) => return Err(e),
                }
            }
            if first && memchr::memchr(0, &self.buffer[..held.min(BINARY_WITHIN)]).is_some() {
                return Ok(false);
            }
            first = false;
            let whole = if ended {
                held
            } else {
                match memchr::memrchr(b'\n', &self.buffer[..held]) {
                    Some(at) => at + 1,
                    None if held < LONGEST_LINE => {
                        self.buffer.resize(held * 2, 0);
                        continue;
                    }
                    None => held,
                }
            };
            line_number += self.piece(whole, line_number, file, base);
            if ended {
                // What one long line needed is not kept.
                self.buffer.resize(PIECE, 0);
                self.buffer.shrink_to_fit();
                return Ok(true);
            }
            self.buffer.copy_within(whole..held, 0);
            held -= whole;
        }
    }

    /// Whole lines; gives how many.
    fn piece(&mut self, end: usize, first: usize, file: Option<usize>, base: bool) -> usize {
        let search = self.search;
        let text = &self.buffer[..end];
        let (mut line, mut counted) = (0, 0);
        self.line.clear();
        for found in search.all.find_overlapping_iter(text) {
            let newer = memchr::memchr_iter(b'\n', &text[counted..found.end()]).count();
            counted = found.end();
            if newer > 0 {
                line += newer;
                search.had(&mut self.line);
            }
            let name = found.pattern().as_usize();
            if base && search.may_be_new[name] {
                self.line.push((found.start(), search.lengths[name], name));
            }
            let Some(file) = file else { continue };
            // Counted from 1 over all files: 0 is "none yet".
            let here = self.lines_read + line + 1;
            if self.last_line[name] == here {
                continue;
            }
            self.last_line[name] = here;
            let (of, at) = (name as u32, file as u32);
            if search.lines[name].fetch_add(1, Ordering::Relaxed) < search.at_most {
                self.found.push((of, at, first + line));
            } else if self.last_file[name] != file + 1 {
                self.found.push((of, at, 0));
            }
            self.last_file[name] = file + 1;
        }
        search.had(&mut self.line);
        let lines = line + memchr::memchr_iter(b'\n', &text[counted..]).count();
        self.lines_read += lines + 1;
        lines
    }
}

impl Search<'_> {
    /// The names a line of the base has. Of two that overlap only the first
    /// counts, and of two that start at one place the longer: a new name is not
    /// known because it is a part of a longer one.
    fn had(&self, line: &mut Vec<(usize, usize, usize)>) {
        if line
            .iter()
            .any(|(.., name)| !self.existed[*name].load(Ordering::Relaxed))
        {
            line.sort_unstable_by_key(|(start, length, _)| (*start, std::cmp::Reverse(*length)));
            let mut free = 0;
            for (start, length, name) in line.iter() {
                if *start >= free {
                    self.existed[*name].store(true, Ordering::Relaxed);
                    free = start + length;
                }
            }
        }
        line.clear();
    }

    fn reader(&self) -> Reader<'_> {
        Reader {
            search: self,
            buffer: vec![0; PIECE],
            found: Vec::new(),
            last_line: vec![0; self.lengths.len()],
            last_file: vec![0; self.lengths.len()],
            lines_read: 0,
            line: Vec::new(),
        }
    }

    fn late(&self) -> bool {
        Instant::now() >= self.until
    }

    /// The text that `files` had in the base; gives how many were not reached.
    fn read_base(&self, files: &[&str]) -> usize {
        let _step = steps::time("git-cat-file");
        let asked = self.asked;
        let path = crate::graphify::var(asked.env, "PATH");
        let mut command = spawn::command("git", path);
        command
            .args(["cat-file", "--batch"])
            .current_dir(asked.root)
            .env_clear()
            .envs(asked.env.iter().map(|(k, v)| (k, v)))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        let Ok(mut child) = command.start() else {
            return files.len();
        };
        let (Some(mut to), Some(from)) = (child.stdin.take(), child.stdout.take()) else {
            return files.len();
        };
        let mut read = 0;
        let all = std::thread::scope(|scope| {
            scope.spawn(move || {
                for file in files {
                    if writeln!(to, "{}:./{file}", asked.base).is_err() {
                        return;
                    }
                }
            });
            let mut from = BufReader::new(from);
            let mut reader = self.reader();
            let mut one = || -> io::Result<bool> {
                let mut head = Vec::new();
                from.read_until(b'\n', &mut head)?;
                if head.is_empty() {
                    return Ok(false);
                }
                let head = String::from_utf8_lossy(&head);
                let mut words = head.trim_end().rsplit(' ');
                // `<id> blob <size>`; anything else has no text after it, but
                // for a folder, which is no file of the list.
                let size = words.next().and_then(|n| n.parse::<u64>().ok());
                if let (Some(size), Some("blob")) = (size, words.next()) {
                    let mut text = from.by_ref().take(size);
                    reader.read(&mut text, None, true)?;
                    io::copy(&mut text, &mut io::sink())?;
                    from.read_exact(&mut [0])?;
                }
                Ok(true)
            };
            while read < files.len() && !self.late() && matches!(one(), Ok(true)) {
                read += 1;
            }
            if read < files.len() {
                // Ends the thread that writes, too.
                let _ = child.kill();
            }
            files.len() - read
        });
        let _ = child.wait();
        all
    }
}

/// Reads every file once.
pub fn search(asked: &Asked<'_>, wanted: impl Fn(&str) -> bool + Sync) -> Seen {
    let nothing = || Seen {
        places: vec![Places::default(); asked.names.len()],
        ..Seen::default()
    };
    // The table with one step per byte is the fastest and the largest.
    let size: usize = asked.names.iter().map(String::len).sum();
    let kind = (size < 100_000).then_some(AhoCorasickKind::DFA);
    let built = AhoCorasick::builder()
        .match_kind(MatchKind::Standard)
        .kind(kind)
        .build(asked.names);
    let (Ok(all), Ok(root)) = (built, std::fs::canonicalize(asked.root)) else {
        return nothing();
    };
    let mut may_be_new = vec![false; asked.names.len()];
    for name in asked.perhaps_new {
        may_be_new[*name] = true;
    }
    let search = Search {
        all,
        lengths: asked.names.iter().map(String::len).collect(),
        existed: may_be_new.iter().map(|_| AtomicBool::new(false)).collect(),
        lines: may_be_new.iter().map(|_| AtomicUsize::new(0)).collect(),
        may_be_new,
        at_most: asked.at_most,
        until: Instant::now() + TIME,
        asked,
    };
    let next = AtomicUsize::new(0);
    let work = || {
        let mut reader = search.reader();
        let mut folders: HashMap<&Path, bool> = HashMap::new();
        let (mut gone, mut late) = (Vec::new(), 0);
        loop {
            let at = next.fetch_add(1, Ordering::Relaxed);
            let Some(file) = asked.files.get(at) else {
                break;
            };
            let same = asked.changed.is_some_and(|c| !c.contains(file));
            let base = same && !asked.perhaps_new.is_empty();
            let places = wanted(file).then_some(at);
            if places.is_none() && !base {
                continue;
            }
            if search.late() {
                late += 1;
                continue;
            }
            let path = root.join(file);
            // A folder that is a link can lead anywhere on this machine.
            let folder = Path::new(file).parent().unwrap_or(Path::new(""));
            let inside = *folders.entry(folder).or_insert_with(|| {
                std::fs::canonicalize(root.join(folder)).is_ok_and(|real| real.starts_with(&root))
            });
            let regular = std::fs::symlink_metadata(&path).is_ok_and(|m| m.is_file());
            let read = (inside && regular)
                .then(|| std::fs::File::open(&path).ok())
                .flatten()
                .is_some_and(|text| reader.read(text, places, base).is_ok());
            // Left out by a sparse checkout, for one: the base has it.
            if !read && base {
                gone.push(at);
            }
        }
        (reader.found, gone, late)
    };
    let parts: Vec<(Found, Vec<usize>, usize)> = std::thread::scope(|scope| {
        let threads: Vec<_> = (0..THREADS).map(|_| scope.spawn(work)).collect();
        threads.into_iter().filter_map(|t| t.join().ok()).collect()
    });
    let mut seen = nothing();
    for (found, _, late) in &parts {
        seen.left_out += late;
        for (name, file, line) in found {
            let places = &mut seen.places[*name as usize];
            places.files.push(*file as usize);
            if *line > 0 {
                places.at.push((*file as usize, *line));
            }
        }
    }
    for (places, lines) in seen.places.iter_mut().zip(&search.lines) {
        places.lines = lines.load(Ordering::Relaxed);
        places.at.sort_unstable();
        places.files.sort_unstable();
        places.files.dedup();
    }
    if let Some(changed) = asked.changed
        && !asked.perhaps_new.is_empty()
    {
        let gone = parts.iter().flat_map(|(_, gone, _)| gone);
        let before: Vec<&str> = changed
            .iter()
            .chain(gone.filter_map(|at| asked.files.get(*at)))
            .map(String::as_str)
            // A line is one question.
            .filter(|f| !f.contains('\n'))
            .collect();
        if !before.is_empty() {
            seen.left_out += search.read_base(&before);
        }
        let had = search.existed.iter().enumerate();
        seen.existed = had
            .filter(|(_, had)| had.load(Ordering::Relaxed))
            .map(|(name, _)| name)
            .collect();
    }
    seen
}
