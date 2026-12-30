//! Who a request is from. Any program of this user can reach the engine and
//! send its client header, a tab's commands included. The app hands the engine
//! a random key on standard input when it starts it; a request with that key is
//! the user's. The key is never in an argument, the environment, a file or a
//! log, where such a program could read it.

use std::io::{BufRead, Read};
use std::sync::mpsc;
use std::time::Duration;

use axum::http::{HeaderMap, request};
use marvin_turns::answer::Hand;

/// Says that a line with the key comes on standard input.
pub const ARGUMENT: &str = "--user-key-stdin";
pub const HEADER: &str = "x-marvin-user-key";
/// 32 random bytes in hexadecimal.
const LENGTH: usize = 64;
const WAIT: Duration = Duration::from_secs(10);

/// Without `Debug`, so that no log line can print it.
pub struct UserKey([u8; LENGTH]);

impl UserKey {
    /// The key the app hands over, or none when it says it has none. An engine
    /// that was promised a key does not start without it: it would take every
    /// request for the user's.
    pub fn handed_over(arguments: &[String]) -> Result<Option<Self>, String> {
        if !arguments.iter().any(|a| a == ARGUMENT) {
            return Ok(None);
        }
        let (send, line) = mpsc::channel();
        std::thread::spawn(move || {
            let mut line = Vec::new();
            let input = std::io::stdin().lock();
            let read = input.take(LENGTH as u64 + 1).read_until(b'\n', &mut line);
            let _ = send.send(read.map(|_| line));
        });
        let line = line.recv_timeout(WAIT);
        let key = line.ok().and_then(Result::ok).and_then(|l| Self::of(&l));
        let key = key.ok_or("The user's key did not arrive on standard input; not started.")?;
        // Nothing the engine starts may inherit the pipe.
        std::fs::File::open("/dev/null")
            .and_then(|null| Ok(nix::unistd::dup2_stdin(null)?))
            .map_err(|e| format!("Cannot let go of standard input: {e}"))?;
        Ok(Some(key))
    }

    /// A whole line, end included, so that a cut-off key is none.
    fn of(line: &[u8]) -> Option<Self> {
        let key: [u8; LENGTH] = line.strip_suffix(b"\n")?.try_into().ok()?;
        key.iter().all(u8::is_ascii_hexdigit).then_some(Self(key))
    }

    /// Takes the same time wherever the two differ.
    fn is(&self, given: &[u8]) -> bool {
        given.len() == LENGTH
            && self
                .0
                .iter()
                .zip(given)
                .fold(0, |differ, (a, b)| differ | (a ^ b))
                == 0
    }
}

/// Whose request this is. The header goes away here, before anything can log,
/// record or pass it on.
pub fn take(key: Option<&UserKey>, headers: &mut HeaderMap) -> Hand {
    let mut given = headers.get_all(HEADER).iter();
    let hand = match (key, given.next(), given.next()) {
        (None, ..) => Hand::Unkeyed,
        (Some(key), Some(one), None) if key.is(one.as_bytes()) => Hand::User,
        _ => Hand::External,
    };
    headers.remove(HEADER);
    hand
}

/// What `take` found out about this request.
pub fn hand(parts: &request::Parts) -> Hand {
    parts
        .extensions
        .get::<Hand>()
        .copied()
        .unwrap_or(Hand::External)
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    const KEY: &str = "5e1f0c7a9b3d4826a1c0e2f4968b7d3051627384a9bacbdcedfe0f1a2b3c4d5e";

    fn sent(values: &[&str]) -> HeaderMap {
        let mut headers = HeaderMap::new();
        headers.insert("x-marvin-client", "1".parse().unwrap());
        for value in values {
            headers.append(HEADER, value.parse().unwrap());
        }
        headers
    }

    #[test]
    fn only_the_one_right_header_is_the_user() {
        let key = UserKey::of(format!("{KEY}\n").as_bytes()).unwrap();
        let last = format!("{}f", &KEY[..63]);
        for (values, hand) in [
            (&[KEY][..], Hand::User),
            (&[], Hand::External),
            (&[""], Hand::External),
            (&[last.as_str()], Hand::External),
            (&[&KEY[..63]], Hand::External),
            (&[KEY, KEY], Hand::External),
        ] {
            let mut headers = sent(values);
            assert_eq!(take(Some(&key), &mut headers), hand, "{values:?}");
            assert_eq!(headers.len(), 1, "the header goes no further");
            let mut headers = sent(values);
            assert_eq!(take(None, &mut headers), Hand::Unkeyed);
            assert_eq!(headers.len(), 1, "nor without a key");
        }
    }

    #[test]
    fn a_key_is_a_whole_line_of_64_digits() {
        assert!(UserKey::of(KEY.as_bytes()).is_none(), "no line end");
        assert!(UserKey::of(format!("{}g\n", &KEY[..63]).as_bytes()).is_none());
        assert!(UserKey::of(b"\n").is_none());
    }

    #[test]
    fn a_request_nobody_looked_at_is_not_the_users() {
        let (parts, ()) = axum::http::Request::new(()).into_parts();
        assert_eq!(hand(&parts), Hand::External);
    }
}
