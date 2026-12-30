// SteeredMessage — a message written while a turn runs (ADR-0076): what the
// engine did with it, and where its text goes when the engine did not take it.
// Pure, so the rule is asserted without a window.

import Foundation

public enum SteeredMessage {
    public enum Answer: Equatable {
        /// The running turn has it.
        case injected
        /// It waits for the running turn.
        case queued
        /// That turn made way or was over, and the message has its own.
        case started
    }

    /// Nil when the engine did not take it.
    public static func answer(status: Int, body: Data) -> Answer? {
        switch status {
        case 200: return .started
        case 202:
            let json = (try? JSONSerialization.jsonObject(with: body)) as? [String: Any]
            return json?["injected"] as? Bool == true ? .injected : .queued
        default: return nil
        }
    }

    public enum Place: Equatable {
        /// The chat's queue, which goes out when the running turn ends.
        case queue
        /// The input field, with this text in it.
        case composer(String)
    }

    /// Where a message goes that the engine did not take. With no turn running
    /// nothing empties the queue, so the text goes back to the user, above what
    /// was typed meanwhile. So does one the engine could not keep (`500`): the
    /// queue would try the same again and nobody would know.
    public static func place(_ text: String, draft: String, turnRuns: Bool, status: Int? = nil) -> Place {
        if turnRuns, status != 500 { return .queue }
        let typed = draft.trimmingCharacters(in: .whitespacesAndNewlines)
        return .composer(typed.isEmpty ? text : "\(text)\n\n\(draft)")
    }
}
