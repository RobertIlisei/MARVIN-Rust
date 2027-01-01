// TurnFailure — a turn that failed, whose it was, and what the user can do.
//
// `turn.error` says whose message the turn ran. Only the user's own can be sent
// again: for a wakeup, the supervisor or another program, "Retry" would send the
// last thing the user said, which has nothing to do with it.

import Foundation

public struct TurnFailure: Equatable, Sendable {
    public let error: String
    public let code: String?
    /// Nil is the user.
    public let author: String?

    public init(error: String, code: String? = nil, author: String? = nil) {
        self.error = error; self.code = code; self.author = author
    }

    public struct Notice: Equatable, Sendable {
        public let headline: String
        public let detail: String?
        public init(headline: String, detail: String?) { self.headline = headline; self.detail = detail }
    }

    public var isAccount: Bool { AccountSwitch.refused(code) }
    public var needsClaude: Bool { code == ClaudeCode.code }

    /// What sends the user's last message again; nil when it was not that message.
    public var button: String? {
        guard author == nil else { return nil }
        return isAccount ? AccountSwitch.button : needsClaude ? ClaudeCode.button : "Retry"
    }

    public var notice: Notice {
        guard let author else {
            if needsClaude { return Notice(headline: ClaudeCode.headline, detail: error) }
            return isAccount ? Notice(headline: AccountSwitch.headline, detail: AccountSwitch.detail) : Notice(headline: error, detail: nil)
        }
        let whose: String
        switch author {
        case "runtime": whose = "A turn that MARVIN started by itself"
        case "supervisor": whose = "A turn that the supervisor started"
        case "external": whose = "A turn that another program started"
        default: whose = "A turn that you did not start"
        }
        return isAccount ? Notice(headline: whose + " did not run. This tab was started with another account or key than the one you use now.", detail: AccountSwitch.byAnother)
            : Notice(headline: whose + " failed.", detail: error)
    }
}
