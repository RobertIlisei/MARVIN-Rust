//! `req.formData()` as Node reads it: its strict multipart reader, or a
//! URL-encoded body.

/// One part: a text field, or a file when its disposition names one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Part {
    pub name: String,
    pub value: PartValue,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PartValue {
    Text(String),
    File { name: String, data: Vec<u8> },
}

/// Where `formData()` rejects.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Invalid;

fn is_token(c: u8) -> bool {
    c.is_ascii_alphanumeric() || b"!#$%&'*+-.^_`|~".contains(&c)
}

fn blank(c: char) -> bool {
    matches!(c, ' ' | '\t' | '\r' | '\n')
}

/// The essence and parameters of a `Content-Type`.
fn mime(header: &str) -> Option<(String, Vec<(String, String)>)> {
    let header = header.trim_matches(blank);
    let (essence, mut rest) = header.split_once(';').unwrap_or((header, ""));
    let essence = essence.trim_end_matches(blank).to_ascii_lowercase();
    let (kind, sub) = essence.split_once('/')?;
    if kind.is_empty() || sub.is_empty() || !kind.bytes().chain(sub.bytes()).all(is_token) {
        return None;
    }
    let mut params: Vec<(String, String)> = Vec::new();
    while !rest.is_empty() {
        rest = rest.trim_start_matches(blank);
        let at = rest.find([';', '=']).unwrap_or(rest.len());
        let name = rest[..at].to_ascii_lowercase();
        let after = &rest[at..];
        let Some(value_part) = after.strip_prefix('=') else {
            rest = after.strip_prefix(';').unwrap_or_default();
            continue;
        };
        let value;
        if let Some(quoted) = value_part.strip_prefix('"') {
            let mut out = String::new();
            let mut chars = quoted.chars();
            while let Some(c) = chars.next() {
                match c {
                    '"' => break,
                    '\\' => out.push(chars.next().unwrap_or('\\')),
                    c => out.push(c),
                }
            }
            let tail = chars.as_str();
            rest = tail.split_once(';').map_or("", |(_, r)| r);
            value = out;
        } else {
            let (raw, tail) = value_part.split_once(';').unwrap_or((value_part, ""));
            rest = tail;
            value = raw.trim_end_matches(blank).to_string();
            if value.is_empty() {
                continue;
            }
        }
        let valid = !name.is_empty()
            && name.bytes().all(is_token)
            && value.chars().all(|c| {
                c == '\t' || (' '..='~').contains(&c) || ('\u{80}'..='\u{ff}').contains(&c)
            });
        if valid && !params.iter().any(|(n, _)| *n == name) {
            params.push((name, value));
        }
    }
    Some((essence, params))
}

/// UTF-8 with replacement, a leading BOM dropped.
fn decode(bytes: &[u8]) -> String {
    let bytes = bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(bytes);
    String::from_utf8_lossy(bytes).into_owned()
}

struct Reader<'a> {
    input: &'a [u8],
    at: usize,
}

impl<'a> Reader<'a> {
    fn rest(&self) -> &'a [u8] {
        self.input.get(self.at..).unwrap_or_default()
    }

    fn eat(&mut self, prefix: &[u8]) -> bool {
        let found = self.rest().starts_with(prefix);
        if found {
            self.at += prefix.len();
        }
        found
    }

    fn take_while(&mut self, wanted: impl Fn(u8) -> bool) -> &'a [u8] {
        let rest = self.rest();
        let n = rest.iter().position(|&c| !wanted(c)).unwrap_or(rest.len());
        self.at += n;
        &rest[..n]
    }

    fn line_value(&mut self) -> &'a [u8] {
        self.take_while(|c| c != b'\r' && c != b'\n')
    }

    /// A quoted `name` or `filename`, the opening quote already read.
    fn quoted(&mut self) -> Result<String, Invalid> {
        let raw = self.take_while(|c| c != b'\r' && c != b'\n' && c != b'"');
        if !self.eat(b"\"") {
            return Err(Invalid);
        }
        let text = decode(raw);
        let mut out = String::with_capacity(text.len());
        let mut rest = text.as_str();
        while let Some(i) = rest.find('%') {
            out.push_str(&rest[..i]);
            let code = rest.get(i + 1..i + 3).map(str::to_ascii_uppercase);
            let (c, n) = match code.as_deref() {
                Some("0A") => ('\n', 3),
                Some("0D") => ('\r', 3),
                Some("22") => ('"', 3),
                _ => ('%', 1),
            };
            out.push(c);
            rest = &rest[i + n..];
        }
        out.push_str(rest);
        Ok(out)
    }
}

struct Headers {
    name: String,
    filename: Option<String>,
    base64: bool,
}

fn headers(r: &mut Reader) -> Result<Headers, Invalid> {
    let (mut name, mut filename, mut base64) = (None, None, false);
    loop {
        if r.rest().starts_with(b"\r\n") {
            return Ok(Headers {
                name: name.ok_or(Invalid)?,
                filename,
                base64,
            });
        }
        let raw = r.take_while(|c| c != b'\n' && c != b'\r' && c != b':');
        let header: Vec<u8> = raw.to_vec();
        let header = String::from_utf8_lossy(&header)
            .trim_matches([' ', '\t'])
            .to_ascii_lowercase();
        if header.is_empty() || !header.bytes().all(is_token) || !r.eat(b":") {
            return Err(Invalid);
        }
        r.take_while(|c| c == b' ' || c == b'\t');
        match header.as_str() {
            "content-disposition" => {
                filename = None;
                if !r.eat(b"form-data; name=\"") {
                    return Err(Invalid);
                }
                name = Some(r.quoted()?);
                if r.rest().starts_with(b"; filename") {
                    if !r.eat(b"; filename=\"") {
                        return Err(Invalid);
                    }
                    filename = Some(r.quoted()?);
                }
            }
            "content-transfer-encoding" => {
                base64 = r.line_value().trim_ascii_end() == b"base64";
            }
            _ => {
                r.line_value();
            }
        }
        if !r.eat(b"\r\n") {
            return Err(Invalid);
        }
    }
}

/// Node's lenient base64: what is not of the alphabet is skipped.
fn from_base64(text: &[u8]) -> Vec<u8> {
    let (mut out, mut bits, mut n) = (Vec::new(), 0u32, 0);
    for &c in text {
        let v = match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' | b'-' => 62,
            b'/' | b'_' => 63,
            b'=' => break,
            _ => continue,
        };
        bits = (bits << 6) | u32::from(v);
        n += 6;
        if n >= 8 {
            n -= 8;
            out.push((bits >> n) as u8);
        }
    }
    out
}

fn find(haystack: &[u8], needle: &[u8], from: usize) -> Option<usize> {
    let rest = haystack.get(from..)?;
    if needle.is_empty() {
        return Some(from);
    }
    rest.windows(needle.len())
        .position(|w| w == needle)
        .map(|i| i + from)
}

fn multipart(body: &[u8], boundary: &str) -> Result<Vec<Part>, Invalid> {
    let delimiter = [b"--", boundary.as_bytes()].concat();
    let mut start = 0;
    while body.get(start..start + 2) == Some(b"\r\n") {
        start += 2;
    }
    let mut end = body.len();
    while end >= 2 && body.get(end - 2..end) == Some(b"\r\n") {
        end -= 2;
    }
    // The leading lines are skipped where they stand, not cut off.
    let input = body.get(..end).unwrap_or_default();
    let mut r = Reader { input, at: start };
    let mut parts = Vec::new();
    loop {
        if !r.eat(&delimiter) {
            return Err(Invalid);
        }
        if r.rest() == b"--" || r.rest() == b"--\r\n" {
            return Ok(parts);
        }
        if !r.eat(b"\r\n") {
            return Err(Invalid);
        }
        let head = headers(&mut r)?;
        r.at += 2;
        let next = find(input, boundary.as_bytes(), r.at).ok_or(Invalid)?;
        let stop = next.saturating_sub(4).max(r.at);
        let data = input.get(r.at..stop).ok_or(Invalid)?;
        r.at = stop;
        let data = if head.base64 {
            from_base64(data)
        } else {
            data.to_vec()
        };
        if !r.eat(b"\r\n") {
            return Err(Invalid);
        }
        let value = match head.filename {
            Some(name) => PartValue::File { name, data },
            None => PartValue::Text(decode(&data)),
        };
        parts.push(Part {
            name: head.name,
            value,
        });
    }
}

pub fn form_data(content_type: Option<&str>, body: &[u8]) -> Result<Vec<Part>, Invalid> {
    let (essence, params) = content_type.and_then(mime).ok_or(Invalid)?;
    match essence.as_str() {
        "multipart/form-data" => {
            let boundary = params
                .iter()
                .find(|(n, _)| n == "boundary")
                .map(|(_, v)| v.as_str())
                .ok_or(Invalid)?;
            multipart(body, boundary)
        }
        "application/x-www-form-urlencoded" => Ok(form_urlencoded::parse(body)
            .map(|(name, value)| Part {
                name: name.into_owned(),
                value: PartValue::Text(value.into_owned()),
            })
            .collect()),
        _ => Err(Invalid),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const TYPE: &str = "multipart/form-data; boundary=b";

    fn body() -> Vec<u8> {
        b"--b\r\nContent-Disposition: form-data; name=\"cwd\"\r\n\r\n/p\r\n--b\r\nContent-Disposition: form-data; name=\"file\"; filename=\"a.txt\"\r\nContent-Type: text/plain\r\n\r\nline\r\n\r\n--b--\r\n".to_vec()
    }

    #[test]
    fn reads_fields_and_files() {
        let parts = form_data(Some(TYPE), &body()).unwrap_or_default();
        assert_eq!(parts.len(), 2);
        assert!(matches!(&parts[0].value, PartValue::Text(t) if t == "/p"));
        assert!(matches!(
            &parts[1].value,
            PartValue::File { name, data } if name == "a.txt" && data == b"line\r\n"
        ));
        let form = "application/x-www-form-urlencoded";
        let fields = form_data(Some(form), b"a=1&b=%20").unwrap_or_default();
        assert_eq!(fields.len(), 2);
        assert!(form_data(Some("text/plain"), &body()).is_err());
    }

    /// Damaged in every way a small generator reaches: refused or read, never a panic.
    #[test]
    fn no_input_panics() {
        let mut seed: u64 = 1;
        let mut next = move |bound: usize| {
            seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
            (seed >> 33) as usize % bound.max(1)
        };
        let bits: [&[u8]; 9] = [
            b"\r", b"\n", b"\"", b";", b"--b", b":", b"=", b"\0", b"\xff",
        ];
        for _ in 0..50_000 {
            let mut data = body();
            let mut kind = TYPE.as_bytes().to_vec();
            for _ in 0..=next(5) {
                let target = if next(8) == 0 { &mut kind } else { &mut data };
                let at = next(target.len() + 1);
                match next(3) {
                    0 => target.truncate(at),
                    1 => drop(target.splice(at..at, bits[next(bits.len())].iter().copied())),
                    _ if at < target.len() => drop(target.remove(at)),
                    _ => {}
                }
            }
            let _ = form_data(Some(&String::from_utf8_lossy(&kind)), &data);
        }
    }
}
