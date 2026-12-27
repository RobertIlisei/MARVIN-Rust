//! Which `git branch` argument lists only list. A list of what is allowed: an
//! option nobody listed is not read-only.

use crate::js::js_re;

/// The arguments after `git branch`: does this only list?
pub fn branch_only_lists<S: AsRef<str>>(args: &[S]) -> bool {
    // Options that only shape or filter a listing.
    let reads = js_re!(
        r"^(?:-[arvli]+|--(?:all|remotes|list|verbose|show-current|ignore-case|omit-empty|no-color|no-column|no-abbrev)|--(?:color|column|abbrev|sort|format)(?:=.*)?|--(?:contains|no-contains|merged|no-merged|points-at)(?:=.*)?)$"
    );
    // With one of these a bare word is a pattern or a commit, not a new branch.
    let lists = js_re!(
        r"^(?:-[arvi]*l[arvi]*|--list|--(?:contains|no-contains|merged|no-merged|points-at)(?:=.*)?)$"
    );
    if !args
        .iter()
        .all(|a| !a.as_ref().starts_with('-') || reads.is_match(a.as_ref()))
    {
        return false;
    }
    args.iter().all(|a| a.as_ref().starts_with('-'))
        || args.iter().any(|a| lists.is_match(a.as_ref()))
}
