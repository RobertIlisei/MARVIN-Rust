//! Is a database script additive (ADR-0151)? Only what is read here as adding
//! something counts; every other statement, spelling or clause does not.

use marvin_base::js;

#[derive(Debug, Clone, PartialEq, Eq)]
enum Token {
    /// Upper case.
    Word(String),
    /// A quoted name.
    Name,
    /// A number or a text.
    Literal,
    Mark(char),
}

const MAX_CHARS: usize = 64 * 1024;

/// The tokens of a script, or nothing for one with a spelling that can hide
/// another: a backslash, `$$`, `#`, a comment that runs (`/*!`), `--` with no
/// space after it, an open quote.
fn tokens(sql: &str) -> Option<Vec<Token>> {
    if js::len(sql) > MAX_CHARS {
        return None;
    }
    let cs: Vec<char> = sql.chars().collect();
    let at = |i: usize| cs.get(i).copied();
    let mut out = Vec::new();
    let mut i = 0;
    while let Some(c) = at(i) {
        match c {
            ' ' | '\t' | '\n' | '\r' => i += 1,
            '-' if at(i + 1) == Some('-') => {
                // Without a space after it, some readers see two minus signs.
                if at(i + 2).is_some_and(|c| !matches!(c, ' ' | '\t' | '\n' | '\r')) {
                    return None;
                }
                while at(i).is_some_and(|c| c != '\n') {
                    // A lone return ends a line for some readers, not others.
                    if at(i) == Some('\r') && at(i + 1) != Some('\n') {
                        return None;
                    }
                    i += 1;
                }
            }
            '/' if at(i + 1) == Some('*') => {
                // One that runs (`/*!`, `/*+`, `/*M!`), or one inside another.
                if at(i + 2).is_none_or(|c| !matches!(c, ' ' | '\n' | '*')) {
                    return None;
                }
                i += 2;
                while (at(i), at(i + 1)) != (Some('*'), Some('/')) {
                    if at(i).is_none() || (at(i), at(i + 1)) == (Some('/'), Some('*')) {
                        return None;
                    }
                    i += 1;
                }
                i += 2;
            }
            '\'' | '"' | '`' => {
                i += 1;
                loop {
                    match at(i)? {
                        '\\' => return None,
                        q if q == c && at(i + 1) == Some(c) => i += 2,
                        q if q == c => break,
                        _ => i += 1,
                    }
                }
                i += 1;
                out.push(if c == '\'' {
                    Token::Literal
                } else {
                    Token::Name
                });
            }
            '0'..='9' => {
                while at(i).is_some_and(|c| c.is_ascii_alphanumeric() || c == '.') {
                    i += 1;
                }
                out.push(Token::Literal);
            }
            'a'..='z' | 'A'..='Z' | '_' => {
                let start = i;
                while at(i).is_some_and(|c| c.is_ascii_alphanumeric() || c == '_') {
                    i += 1;
                }
                let word: String = cs[start..i].iter().collect();
                out.push(Token::Word(word.to_ascii_uppercase()));
            }
            '(' | ')' | ',' | ';' | '.' | '=' | '<' | '>' | '+' | '-' | '*' | ':' | '[' | ']' => {
                out.push(Token::Mark(c));
                i += 1;
            }
            _ => return None,
        }
    }
    Some(out)
}

/// Never in an additive statement. What a new table's own key does when its
/// parent row goes is taken out before this is asked.
const NEVER: &[&str] = &[
    "ALTER",
    "AS",
    "ATTACH",
    "CALL",
    "COPY",
    "CREATE",
    "DELETE",
    "DETACH",
    "DISABLE",
    "DO",
    "DROP",
    "EXEC",
    "EXECUTE",
    "FUNCTION",
    "GENERATED",
    "GRANT",
    "INHERIT",
    "INHERITS",
    "INSERT",
    "LIKE",
    "LOAD",
    "MERGE",
    "OWNER",
    "PARTITION",
    "POLICY",
    "PRAGMA",
    "PROCEDURE",
    "RENAME",
    "REPLACE",
    "REVOKE",
    "SELECT",
    "SET",
    "TABLESPACE",
    "TEMP",
    "TEMPORARY",
    "TRIGGER",
    "TRUNCATE",
    "UNLOGGED",
    "UPDATE",
    "USING",
    "VACUUM",
    "WITH",
];

/// The words that may stand before a bracket: types, keys and the few
/// functions a default may call. A default runs over the rows that are there.
const BEFORE_BRACKET: &[&str] = &[
    "AND",
    "BIT",
    "CHAR",
    "CHARACTER",
    "CHAR_LENGTH",
    "CHECK",
    "CURRENT_TIMESTAMP",
    "DECIMAL",
    "ENUM",
    "FLOAT",
    "GEN_RANDOM_UUID",
    "IN",
    "INT",
    "KEY",
    "LENGTH",
    "NOT",
    "NOW",
    "NUMERIC",
    "OR",
    "TIME",
    "TIMESTAMP",
    "TIMESTAMPTZ",
    "UNIQUE",
    "UUID_GENERATE_V4",
    "VARCHAR",
    "VARYING",
];

fn word(t: Option<&Token>) -> &str {
    match t {
        Some(Token::Word(w)) => w,
        _ => "",
    }
}

fn starts<'a>(rest: &'a [Token], words: &[&str]) -> Option<&'a [Token]> {
    let whole =
        rest.len() >= words.len() && words.iter().zip(rest).all(|(w, t)| word(Some(t)) == *w);
    whole.then(|| &rest[words.len()..])
}

/// What follows a name and its schema.
fn name(rest: &[Token]) -> Option<&[Token]> {
    let one = |t: Option<&Token>| match t {
        Some(Token::Name) => true,
        Some(Token::Word(w)) => !NEVER.contains(&w.as_str()),
        _ => false,
    };
    if !one(rest.first()) {
        return None;
    }
    if rest.get(1) == Some(&Token::Mark('.')) {
        return one(rest.get(2)).then(|| &rest[3..]);
    }
    Some(&rest[1..])
}

fn if_not_exists(rest: &[Token]) -> &[Token] {
    starts(rest, &["IF", "NOT", "EXISTS"]).unwrap_or(rest)
}

fn harmless(tokens: &[Token]) -> bool {
    // The name of the table a key points to, before its column's bracket.
    let mut target = None;
    for (i, t) in tokens.iter().enumerate() {
        if word(Some(t)) == "REFERENCES" {
            let Some(rest) = name(&tokens[i + 1..]) else {
                return false;
            };
            target = Some(tokens.len() - rest.len() - 1);
        }
        let called = tokens.get(i + 1) == Some(&Token::Mark('(')) && target != Some(i);
        let fine = match t {
            Token::Word(w) => {
                !NEVER.contains(&w.as_str()) && (!called || BEFORE_BRACKET.contains(&w.as_str()))
            }
            Token::Name => !called,
            Token::Literal | Token::Mark(_) => true,
        };
        if !fine {
            return false;
        }
    }
    true
}

/// `( … )` and nothing after it.
fn in_brackets(tokens: &[Token]) -> Option<&[Token]> {
    let inner = tokens
        .strip_prefix(&[Token::Mark('(')])?
        .strip_suffix(&[Token::Mark(')')])?;
    let mut depth = 0_i64;
    for t in inner {
        match t {
            Token::Mark('(') => depth += 1,
            Token::Mark(')') => depth -= 1,
            _ => {}
        }
        if depth < 0 {
            return None;
        }
    }
    (depth == 0 && !inner.is_empty()).then_some(inner)
}

/// Split at the commas outside brackets.
fn parts(tokens: &[Token]) -> Vec<&[Token]> {
    let mut depth = 0_i64;
    tokens
        .split(|t| {
            match t {
                Token::Mark('(') => depth += 1,
                Token::Mark(')') => depth -= 1,
                _ => {}
            }
            depth == 0 && *t == Token::Mark(',')
        })
        .collect()
}

/// `CREATE TABLE … ( … )`. What happens to its rows when a row they point to
/// goes is a property of the new table alone.
fn new_table(rest: &[Token]) -> Option<bool> {
    let body = in_brackets(name(if_not_exists(rest))?)?;
    let mut kept: Vec<Token> = Vec::new();
    let mut i = 0;
    while i < body.len() {
        let next = |n: usize| word(body.get(i + n));
        if next(0) == "ON" && ["DELETE", "UPDATE"].contains(&next(1)) {
            i += match (next(2), next(3)) {
                ("CASCADE" | "RESTRICT", _) => 3,
                ("SET", "NULL" | "DEFAULT") | ("NO", "ACTION") => 4,
                _ => return None,
            };
            continue;
        }
        kept.push(body[i].clone());
        i += 1;
    }
    Some(harmless(&kept))
}

/// `ALTER TABLE t ADD COLUMN …, ADD COLUMN …`, without a key or a rule on the
/// rows that are there: it can refuse them, and a cascade can take them away.
fn new_columns(rest: &[Token]) -> Option<bool> {
    const RULES: &[&str] = &[
        "CHECK",
        "CONSTRAINT",
        "EXCLUDE",
        "PRIMARY",
        "REFERENCES",
        "UNIQUE",
    ];
    let rest = starts(rest, &["IF", "EXISTS"]).unwrap_or(rest);
    let changes = parts(name(rest)?);
    Some(changes.iter().all(|c| {
        starts(c, &["ADD", "COLUMN"])
            .map(if_not_exists)
            .is_some_and(|c| {
                c.len() >= 2
                    && name(c).is_some()
                    && !c.iter().any(|t| RULES.contains(&word(Some(t))))
                    && harmless(c)
            })
    }))
}

/// `CREATE INDEX … ON t ( names )`, also `USING btree`.
fn new_index(rest: &[Token]) -> Option<bool> {
    let rest = starts(rest, &["CONCURRENTLY"]).unwrap_or(rest);
    let rest = name(if_not_exists(rest))?;
    let rest = name(starts(rest, &["ON"])?)?;
    let rest = match starts(rest, &["USING"]) {
        Some(rest) => rest.get(1..)?,
        None => rest,
    };
    let columns = in_brackets(rest)?;
    Some(!columns.contains(&Token::Mark('(')) && harmless(columns))
}

fn new_enum(rest: &[Token]) -> Option<bool> {
    let values = in_brackets(starts(name(rest)?, &["AS", "ENUM"])?)?;
    Some(parts(values).iter().all(|v| **v == [Token::Literal]))
}

type Shape = fn(&[Token]) -> Option<bool>;
const SHAPES: &[([&str; 2], Shape)] = &[
    (["CREATE", "TABLE"], new_table),
    (["ALTER", "TABLE"], new_columns),
    (["CREATE", "INDEX"], new_index),
    (["CREATE", "TYPE"], new_enum),
];

/// Every statement only adds a table, a column that points nowhere, a plain
/// index or a list of values.
pub fn is_additive(sql: &str) -> bool {
    let Some(tokens) = tokens(sql) else {
        return false;
    };
    let mut statements = tokens
        .split(|t| *t == Token::Mark(';'))
        .filter(|s| !s.is_empty())
        .peekable();
    statements.peek().is_some()
        && statements.all(|s| {
            SHAPES
                .iter()
                .any(|(head, shape)| starts(s, head).and_then(shape) == Some(true))
        })
}
