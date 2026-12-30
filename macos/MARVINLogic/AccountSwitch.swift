// AccountSwitch — a message that the engine held back because the tab was
// started with another account or key (ADR-0118, `allowAccountSwitch`).
//
// The tab's whole conversation would go to the account in use now, so only the
// user says yes to it, for one message at a time.

import Foundation

public enum AccountSwitch {
    /// What `turn.error` calls it (`rust/runner/src/friendly.rs`).
    public static let code = "account-changed"

    public static func refused(_ code: String?) -> Bool { code == self.code }

    public static let headline = "This tab was started with another account or key than the one you use now. Nothing was sent."
    /// What the button means, and the two ways without it.
    public static let detail = "If you send it now, the account you use now gets the whole conversation of this tab, and the work counts on it. To keep the two apart, sign in again with the other one, or start a new tab."
    /// The same for a turn that was not the user's: there is no message of theirs to send.
    public static let byAnother = "To go on, sign in again with the other one, or send a message here yourself: you are then asked whether the account you use now may have the conversation of this tab."
    public static let button = "Send with This Account"
}
