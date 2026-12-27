// NotificationKind — what a line in the notification log reports (UI audit
// 2026-12-27, finding 4: every entry got a green success tick, failures
// included). The glyph and the spoken word follow the kind; the colour is
// picked next to them in the view.

import Foundation

public enum NotificationKind: String, CaseIterable, Sendable {
    case info, success, warning, failure

    public var symbol: String {
        switch self {
        case .info: return "info.circle.fill"
        case .success: return "checkmark.circle.fill"
        case .warning: return "exclamationmark.triangle.fill"
        case .failure: return "xmark.octagon.fill"
        }
    }

    /// Read out before the message, so colour and shape are not the only cue.
    public var spoken: String {
        switch self {
        case .info: return "Note"
        case .success: return "Succeeded"
        case .warning: return "Warning"
        case .failure: return "Failed"
        }
    }
}
