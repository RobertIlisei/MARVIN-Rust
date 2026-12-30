// PlanApproval — which plan a click approved.
//
// Another plan can come between the look and the click. So the message names
// the one that was on the screen: its title, a digest that tells it apart
// from a later one with the same title, and the file it is kept in.

import CryptoKit
import Foundation

public enum PlanApproval {
    public static func names(_ plan: String, path: String?) -> String {
        let digest = SHA256.hash(data: Data(plan.utf8)).map { String(format: "%02x", $0) }.joined().prefix(12)
        return "The plan “\(title(plan))” is approved as it was shown (\(plan.split(separator: "\n", omittingEmptySubsequences: false).count) lines, sha256 \(digest)"
            + (path.map { ", kept in \($0)" } ?? "") + ") — execute it now. The approval is for that plan only: "
            + "if you have presented another one since, stop and ask which one counts. "
    }

    static func title(_ plan: String) -> String {
        let lines = plan.split(whereSeparator: \.isNewline).map { $0.trimmingCharacters(in: .whitespaces) }.filter { !$0.isEmpty }
        let line = lines.first { $0.hasPrefix("#") } ?? lines.first ?? ""
        return String(line.drop { $0 == "#" || $0 == " " }.prefix(120))
    }
}
