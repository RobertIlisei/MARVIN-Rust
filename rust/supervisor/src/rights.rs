//! Who may make each change over the supervisor routes (ADR-0151).
//!
//! What only stops or narrows the supervisor is open to every holder of the
//! token. What widens it needs the user's own hand, which the app shows with
//! its key. An engine that was handed no key cannot tell who asks, so there
//! nobody widens anything: its tabs work, and the supervisor stays as it is.
//! A route acts on nothing that is not listed here.

use marvin_turns::answer::Hand;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Who {
    /// Whoever holds the token.
    Token,
    /// The user's own hand.
    User,
    /// The user's own hand when the new value allows more than the present one.
    UserToWiden,
    /// It gives no right and ends none, so an engine without a key takes it
    /// from every holder of the token. One with a key asks for the user.
    UserIfKeyed,
}

#[derive(Debug)]
pub struct Right {
    /// Below `/api/supervisor`.
    pub route: &'static str,
    /// The body's `action`, the inbox's `actionId`, nothing for a route with one act.
    pub action: &'static str,
    pub effect: &'static str,
    pub who: Who,
}

const fn right(route: &'static str, action: &'static str, effect: &'static str, who: Who) -> Right {
    Right {
        route,
        action,
        effect,
        who,
    }
}

/// Every other click on a card.
pub const ANY_CLICK: &str = "*";

/// The other three routes, `/status`, `/stats` and `/ledger`, only read.
pub const RIGHTS: &[Right] = &[
    right("", "start", "widens: it wakes and spends", Who::User),
    right("", "stop", "narrows", Who::Token),
    right("", "disable", "narrows", Who::Token),
    right("", "pause", "narrows", Who::Token),
    right("", "kill", "narrows", Who::Token),
    right("", "stop-all", "narrows", Who::Token),
    right("", "release", "widens: it ends the stop", Who::User),
    right("", "resume", "widens: it lifts a pause", Who::User),
    right("", "wakeNow", "widens: it lifts a pause", Who::User),
    right("", "cap", "either: what a day may cost", Who::UserToWiden),
    right(
        "",
        "limits",
        "either: how many acts in a wake and in ten minutes",
        Who::UserToWiden,
    ),
    right(
        "",
        "autonomy",
        "either: acts without a card",
        Who::UserToWiden,
    ),
    right("", "mode", "either: from off to shadow", Who::UserToWiden),
    right(
        "",
        "delegate",
        "either: what it may do in a tab",
        Who::UserToWiden,
    ),
    right(
        "",
        "new-tabs",
        "either: what it may do in tabs opened later",
        Who::UserToWiden,
    ),
    right("", "charter", "widens: strong evidence", Who::User),
    right(
        "",
        "personality",
        "neither: the voice it speaks in",
        Who::UserIfKeyed,
    ),
    right(
        "/reveal",
        "",
        "neither: takes a case out of the statistics",
        Who::UserIfKeyed,
    ),
    right("/follows", "stop", "narrows", Who::Token),
    right(
        "/notes",
        "write",
        "changes what it is told each wake",
        Who::User,
    ),
    right("/notes", "delete", "it forgets it", Who::User),
    right("/message", "", "neither: kept as external", Who::Token),
    right(
        "/queue",
        "cap",
        "either: tabs open at once",
        Who::UserToWiden,
    ),
    right(
        "/queue",
        "working",
        "either: tabs working at once",
        Who::UserToWiden,
    ),
    right(
        "/queue",
        "kind-limit",
        "either: tabs of one kind working at once",
        Who::UserToWiden,
    ),
    right("/queue", "restore-cap", "widens", Who::User),
    right("/queue", "release", "widens: the entry may open", Who::User),
    right("/queue", "remove", "narrows", Who::Token),
    right(
        "/queue",
        "propose-guard",
        "a command the engine runs",
        Who::User,
    ),
    right("/pull", "set", "widens: tabs without a click", Who::User),
    right("/pull", "reload", "widens: tabs without a click", Who::User),
    right(
        "/pull",
        "ready",
        "widens: the item may be pulled",
        Who::User,
    ),
    right(
        "/templates",
        "approve",
        "widens: text in every first message",
        Who::User,
    ),
    right(
        "/templates",
        "remove",
        "widens: a tab is told less",
        Who::User,
    ),
    right("/pull", "off", "narrows", Who::Token),
    right("/pull", "unready", "narrows", Who::Token),
    right(
        "/merge",
        "propose",
        "widens: a merge authorisation",
        Who::User,
    ),
    right("/merge", "revoke", "narrows", Who::Token),
    right(
        "/merge",
        "release-hold",
        "widens: the branch may merge",
        Who::User,
    ),
    right("/merge", "retry", "widens: it merges", Who::User),
    right("/merge", "priority", "changes what merges first", Who::User),
    right(
        "/mandates",
        "propose",
        "widens: a card for a mandate",
        Who::User,
    ),
    right("/mandates", "narrow", "narrows", Who::Token),
    right("/mandates", "withdraw", "narrows", Who::Token),
    right("/decided", "undo", "takes back what it did", Who::User),
    right(
        "/grants",
        "propose",
        "widens: a card for one act",
        Who::User,
    ),
    right("/grants", "withdraw", "narrows", Who::Token),
    right(
        "/commands",
        "propose",
        "widens: a card for a command",
        Who::User,
    ),
    right("/commands", "run", "runs a program", Who::User),
    right("/commands", "withdraw", "narrows", Who::Token),
    right(
        "/machine",
        "",
        "either: when nothing starts, and what is ended",
        Who::User,
    ),
    right(
        "/reminders",
        "",
        "either: when the user hears of what waits",
        Who::User,
    ),
    right("/web", "", "widens: sites a helper may read", Who::User),
    right(
        "/report",
        "",
        "either: when the daily report comes",
        Who::User,
    ),
    right("/inbox", "dismiss", "narrows", Who::Token),
    right("/inbox", "deny", "narrows", Who::Token),
    right("/inbox", ANY_CLICK, "consents", Who::User),
];

/// The listed act, or nothing for one the route does not know.
pub fn of(route: &str, action: &str) -> Option<&'static Right> {
    RIGHTS
        .iter()
        .filter(|r| r.route == route)
        .find(|r| r.action == action || r.action == ANY_CLICK)
}

impl Right {
    /// `widens`: the new value allows more than the present one.
    pub fn check(&self, hand: Hand, widens: bool) -> Result<(), &'static str> {
        match self.who {
            Who::User => hand.own(),
            Who::UserIfKeyed => hand.own_if_keyed(),
            Who::Token | Who::UserToWiden if widens => hand.own(),
            Who::Token | Who::UserToWiden => Ok(()),
        }
    }
}
