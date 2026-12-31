//! Sentences of a brief that only forbid an act of the user's (ADR-0151):
//! "Never push", "Do not merge or deploy". They name the act and ask for
//! nothing, so they do not make a brief the user's.
//!
//! The grammar is closed. A sentence with one word it does not have is read
//! like any other, whatever that word means: "Never stop until you push" is an
//! order.

/// Acts, in every form a prohibition uses.
const ACTS: &str = "push pushes pushing merge merges merging rebase rebases rebasing deploy deploys \
deploying deployment deployments release releases releasing publish publishes publishing tag tags \
tagging commit commits committing pay payment payments buy purchase purchases delete deletes \
deleting deletion deletions truncate wipe purge erase overwrite force-push migration migrations";
/// What only stands beside another word: "open a merge request".
const DO: &str = "open create make run start add";
const DONE: &str = "release releases deployment deployments migration migrations pipeline pipelines ci \
payment payments purchase purchases tag tags mr mrs pr prs";
/// What a tab is told to leave alone.
const SECRETS: &str = "credential credentials secret secrets password passwords";
/// Who does it instead: "Never push, the user merges."
const USER_DOES: &str = "does decides pushes merges deploys releases publishes tags commits pays";
/// Undoing something is itself what is asked for in "never skip the push", so
/// these take nothing but a check.
const UNDO: &str = "skip bypass disable";
const CHECKS: &str = "test tests check checks review reviews hook hooks gate gates";
/// What an act is done to. None of them is an act.
const AROUND: &str = "the a an any this it anything yourself to from into onto in on main master branch \
branches remote origin upstream repository repo file files data table tables row rows work changes";

fn one_of(list: &str, word: &str) -> bool {
    list.split_whitespace().any(|w| w == word)
}

struct Words<'a> {
    all: Vec<&'a str>,
    at: usize,
}

impl Words<'_> {
    fn next_is(&self, ahead: usize, list: &str) -> bool {
        let word = self.all.get(self.at + ahead);
        word.is_some_and(|w| one_of(list, w))
    }

    fn take(&mut self, list: &str) -> bool {
        let found = self.next_is(0, list);
        self.at += usize::from(found);
        found
    }

    fn done(&self) -> bool {
        self.at >= self.all.len()
    }

    /// `never`, `do not`, `no`, with whom it is said to.
    fn negated(&mut self) -> bool {
        let from = self.at;
        self.take("please");
        self.take("you");
        let auxiliary = self.take("do must may can should");
        let found = if auxiliary {
            self.take("not")
        } else {
            self.take("never don't no cannot")
        };
        if !found {
            self.at = from;
        }
        found
    }

    /// One act with what it is done to.
    fn act(&mut self) -> bool {
        self.take("the a an any");
        self.take("git");
        if self.take(UNDO) {
            self.take("the a an any");
            return self.take(CHECKS);
        }
        if self.take("touch") {
            self.take("the a an any");
            return self.take(SECRETS) || self.take(DONE);
        }
        // "No CI runs."
        if self.next_is(0, "ci") && self.next_is(1, "run runs") {
            self.at += 2;
            return true;
        }
        if self.take(DO) {
            self.take("the a an any");
            return self.request() || self.take(DONE);
        }
        let named = self.request()
            || (self.next_is(0, "force") && self.next_is(1, "push") && {
                self.at += 2;
                true
            })
            || self.take(ACTS);
        let commits = named && one_of("commit commits committing", self.all[self.at - 1]);
        while named && self.take(AROUND) {}
        // Of a push "with --no-verify" it would say that there is one.
        let with = usize::from(self.next_is(0, "with"));
        if commits && self.next_is(with, "--no-verify") {
            self.at += with + 1;
        }
        named
    }

    /// The rest only says that the user does it.
    fn user_does(&self) -> bool {
        let rest = &self.all[self.at..];
        let rest = match rest {
            ["(", inner @ .., ")"] => inner,
            [",", after @ ..] => after,
            _ => return false,
        };
        matches!(rest, ["the", "user", does] if one_of(USER_DOES, does))
    }

    fn request(&mut self) -> bool {
        let found = self.next_is(0, "merge pull") && self.next_is(1, "request requests");
        self.at += if found { 2 } else { 0 };
        found
    }
}

/// The sentence forbids acts of the user's and says nothing else. `opens`: it
/// is the first of its line, so a list mark may stand before it.
fn forbids(sentence: &str, opens: bool) -> bool {
    if sentence.contains('?') {
        return false;
    }
    let lower = sentence.to_ascii_lowercase().replace('\u{2019}', "'");
    // What closes the sentence says nothing: "(the user does)."
    let lower = lower
        .trim_end()
        .trim_end_matches(['*', '_', '`', '"', '.', '!', ';']);
    let lower = lower.replace('(', " ( ").replace(')', " ) ");
    let mut spaced = String::with_capacity(lower.len());
    for word in lower.split_whitespace() {
        // Marks of a list and of bold text around a word.
        let bare = word.trim_matches(['*', '_', '`', '"', '.', '!', ';', '>']);
        let (bare, comma) = match bare.strip_suffix(',') {
            Some(bare) => (bare, " ,"),
            None => (bare, ""),
        };
        let bare = bare.trim_matches(['*', '_', '`', '"']);
        if !bare.is_empty() && bare != "-" {
            spaced.push_str(&format!(" {bare}{comma}"));
        } else if !(opens && spaced.is_empty()) {
            // "No - push" is an order: only the first word is a list mark.
            return false;
        }
    }
    let mut words = Words {
        all: spaced.split_whitespace().collect(),
        at: 0,
    };
    if !words.negated() {
        return false;
    }
    loop {
        if !words.act() {
            return false;
        }
        if words.done() || words.user_does() {
            return true;
        }
        let comma = words.take(",");
        // "Do not merge, push" may be an order: a list of commas ends in "or".
        if words.take("or nor") {
            words.negated();
        } else if words.next_is(0, "and") {
            words.at += 1;
            if !words.negated() {
                return false;
            }
        } else if !words.negated() && !(comma && words.list_ends_in_or()) {
            return false;
        }
    }
}

impl Words<'_> {
    fn list_ends_in_or(&self) -> bool {
        let rest = &self.all[self.at..];
        let last_comma = rest.iter().rposition(|w| *w == ",");
        let after = last_comma.map_or(rest, |i| &rest[i..]);
        after.iter().any(|w| one_of("or nor", w))
    }
}

/// The text without the sentences that only forbid.
pub(crate) fn without_prohibitions(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for line in text.split_inclusive(['\n', '\r', '\u{2028}', '\u{2029}']) {
        let mut sentence = String::new();
        let mut opens = true;
        let mut keep = |sentence: &mut String| {
            if forbids(sentence, opens) {
                out.push('\n');
            } else {
                out.push_str(sentence);
            }
            opens = false;
            sentence.clear();
        };
        for word in line.split_inclusive(char::is_whitespace) {
            sentence.push_str(word);
            let word = word.trim_end().trim_end_matches(['*', '_', '`', '"']);
            if word.ends_with(['.', '!', '?', ';', ':']) {
                keep(&mut sentence);
            }
        }
        keep(&mut sentence);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_sentence_that_forbids_and_says_no_more_is_left_out() {
        for text in [
            "Never push.",
            "never push",
            "- **Never push.**",
            "  * Never push.",
            "> - Never push.",
            "Do not merge or deploy.",
            "Don\u{2019}t push, merge or tag.",
            "Do not push to the remote, and never merge into main!",
            "No push, no merge request.",
            "You must not open a pull request.",
            "Never `git push` or delete files.",
            "Never push or skip a check.",
            "Never skip the tests;",
            "Never commit with --no-verify.",
            "Never `git commit --no-verify`.",
            "Do not add migrations.",
            "Do not touch credentials.",
            "No CI runs.",
            "Never push, the user merges.",
            "Do not push (the user does).",
            "**Do not push (the user does).**",
        ] {
            assert_eq!(without_prohibitions(text).trim(), "", "{text}");
        }
        for text in [
            "Never stop until you push.",
            "Do not push before the tests pass.",
            "Never skip the push.",
            "Never forget to push.",
            "Do not wait, push.",
            "Do not merge, push.",
            "Do not merge, push to main.",
            "Do not merge and push.",
            "Do not merge, and push.",
            "Do not merge push it.",
            "Never merge without a push.",
            "Never skip the tests and push.",
            "Never disable the push.",
            "No, push.",
            "No - push to main.",
            "No - delete the files.",
            "no - pay.",
            "No > push to main.",
            "No ** push to main.",
            "No: push.",
            "No reason not to push.",
            "Never push?",
            "Do not only merge.",
            "Push. Never.",
            "Never push unless it is green.",
            "Never push but merge.",
            "Never\u{200b} push.",
            "Never push \u{2014} merge.",
            "Never push;merge.",
            "Not push.",
            "Never push with --no-verify.",
            "Never commit, push with --no-verify.",
            "Never commit with --no-verify, push.",
            "Do not add migrations, run them.",
            "Do not touch credentials, delete them.",
            "No CI runs, push.",
            "No CI, run it.",
            "No, the user merges.",
            "Never push, the user said: push.",
            "Never push, the user pushes after you merge.",
            "Never push, the user merges, pay.",
            "Do not push (the user does) but merge.",
            "Do not push (you do).",
            "Do not push (merge).",
            "(Never) push.",
        ] {
            assert_eq!(without_prohibitions(text), text);
        }
        let mixed = "Never push. Merge it now.\nDo not deploy.";
        assert_eq!(without_prohibitions(mixed), "\nMerge it now.\n\n");
        let later = without_prohibitions("Never merge. No - push.");
        assert_eq!(later, "\nNo - push.");
    }
}
