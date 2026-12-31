// ExactAct — a text the user says yes to, wherever the button is.
//
// One view for the supervisor's cards, the permission card, the question sheet
// and Practice (docs/design/supervisor-screens.md, "The rule for a yes"). What
// is cut says how much is missing, and the card holds its button back until
// “Show All”; a character that cannot be seen stands there as a mark
// (`ActText`). No `.textSelection`: Copy is in the menu, and it copies the
// text as it is, not as it is drawn.

import AppKit
import MARVINLogic
import SwiftUI

/// The lines of one text, with its marks and what is missing of it.
@MainActor struct ExactText: View {
    let text: ActText
    var isCode = true
    var change: SupervisorActPart.Change? = nil
    var isWhole = true
    var color: Color = MarvinTheme.textPrimary

    var body: some View {
        VStack(alignment: .leading, spacing: 2) {
            Text(drawn)
                .font(isCode ? MarvinFont.codeSmall : MarvinFont.detail)
                .foregroundStyle(change.map(Self.tint) ?? color)
                .fixedSize(horizontal: false, vertical: true)
                .frame(maxWidth: .infinity, alignment: .leading)
            if !isWhole, let missing = text.missing {
                Text("… \(missing)")
                    .font(MarvinFont.detail.weight(.medium))
                    .foregroundStyle(MarvinTheme.textMuted)
            }
            if let note = text.note(isCode: isCode) { ExactNote(note) }
        }
    }

    private static func tint(_ c: SupervisorActPart.Change) -> Color { c == .out ? GitDecorationColor.deleted : GitDecorationColor.added }

    private var drawn: AttributedString {
        var out = AttributedString()
        for (i, line) in (isWhole ? text.lines : text.head).enumerated() {
            if i > 0 { out += AttributedString("\n") }
            if let change { out += AttributedString(change == .out ? "− " : "+ ") }
            // Drawn letter after letter, as a program reads it, whatever direction its letters have.
            if text.rightToLeft, isCode { out += AttributedString("\u{202D}") }
            for run in line.runs {
                var s = AttributedString(run.text)
                switch run.kind {
                case .plain: break
                case .mark:
                    s.backgroundColor = MarvinTheme.warning.opacity(0.28)
                    s.foregroundColor = MarvinTheme.textPrimary
                    s.font = (isCode ? MarvinFont.codeSmall : MarvinFont.detail).bold()
                case .fold:
                    s.foregroundColor = MarvinTheme.textMuted
                    s.font = MarvinFont.detail.italic()
                }
                out += s
            }
        }
        return out
    }
}

/// What cannot be seen in the text above it.
@MainActor struct ExactNote: View {
    private let note: String
    init(_ note: String) { self.note = note }

    var body: some View {
        HStack(alignment: .firstTextBaseline, spacing: MarvinSpace.xs) {
            Image(systemName: "eye.trianglebadge.exclamationmark").font(.system(size: 10, weight: .medium)).foregroundStyle(MarvinTheme.warning)
                .accessibilityHidden(true)
            Text(note).font(MarvinFont.detail).foregroundStyle(MarvinTheme.textPrimary).fixedSize(horizontal: false, vertical: true)
        }
    }
}

/// An act part by part. The card owns `isOpen`: its button waits for it.
@MainActor struct ExactAct: View {
    private let parts: [SupervisorActPart]
    private let shown: ActParts
    /// What it is, for VoiceOver: "The exact command".
    private let label: String
    @Binding private var isOpen: Bool
    private let fill: Color
    /// Where nothing around it scrolls: how tall it may be once it is open.
    private let cap: CGFloat?
    /// The act as it was sent, where `parts` say it in words: a click away.
    private let raw: String?
    @State private var showsRaw: Bool
    @State private var height: CGFloat = 0

    init(parts: [SupervisorActPart], isOpen: Binding<Bool>, label: String = "The exact act", most: Int = ActText.mostLines,
         fill: Color = MarvinTheme.background, cap: CGFloat? = nil, raw: String? = nil, showsRaw: Bool = false) {
        self.parts = parts; shown = ActParts(parts, most: most); _isOpen = isOpen; self.label = label; self.fill = fill; self.cap = cap
        self.raw = raw; _showsRaw = State(initialValue: showsRaw)
    }

    var body: some View {
        VStack(alignment: .leading, spacing: MarvinSpace.s) {
            if isOpen, let cap, shown.isCut {
                ScrollView {
                    rows(shown.all).onGeometryChange(for: CGFloat.self) { $0.size.height } action: { height = $0 }
                }
                .scrollIndicators(.visible)
                .frame(height: height > 0 ? min(height, cap) : cap)
                if height > cap { SupervisorNote("Scroll to read the rest of the \(shown.lines) lines.") }
            } else {
                rows(isOpen ? shown.all : shown.head)
            }
            if !isOpen, let missing = shown.missing {
                Text("… \(missing)").font(MarvinFont.detail.weight(.medium)).foregroundStyle(MarvinTheme.textMuted)
            }
            if shown.isCut {
                Button(isOpen ? "Show Less" : "Show All") { isOpen.toggle() }
                    .buttonStyle(.link)
                    .font(MarvinFont.detail)
            }
            if let raw {
                Button(showsRaw ? "Hide Raw Data" : "Show Raw Data") { showsRaw.toggle() }
                    .buttonStyle(.link)
                    .font(MarvinFont.detail)
                if showsRaw { ExactText(text: ActText(raw)) }
            }
        }
        .padding(MarvinSpace.m)
        .background(RoundedRectangle(cornerRadius: MarvinTheme.Radius.chip, style: .continuous).fill(fill))
        .contextMenu {
            Button("Copy") {
                NSPasteboard.general.clearContents()
                NSPasteboard.general.setString((parts.map(\.text) + [raw].compactMap { $0 }).joined(separator: "\n\n"), forType: .string)
            }
        }
        .accessibilityElement(children: .contain)
        .accessibilityLabel(label)
    }

    private func rows(_ parts: [ActParts.Part]) -> some View {
        VStack(alignment: .leading, spacing: MarvinSpace.s) {
            ForEach(Array(parts.enumerated()), id: \.offset) { _, p in
                VStack(alignment: .leading, spacing: 2) {
                    if !p.part.title.isEmpty { SupervisorNote(p.part.title) }
                    ExactText(text: p.text, isCode: p.part.isCode, change: p.part.change, isWhole: isOpen)
                }
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
    }
}

/// Fields the app has no words for, as they came. Under them, never instead of them.
@MainActor struct ExactUnread: View {
    let parts: [SupervisorActPart]
    @Binding var isOpen: Bool

    var body: some View {
        if !parts.isEmpty {
            VStack(alignment: .leading, spacing: MarvinSpace.xs) {
                HStack(alignment: .firstTextBaseline, spacing: MarvinSpace.s) {
                    Image(systemName: "exclamationmark.triangle.fill").font(.system(size: 10, weight: .semibold)).foregroundStyle(MarvinTheme.warning)
                        .accessibilityHidden(true)
                    Text(parts.count == 1 ? "This version of the app does not know what this means:" : "This version of the app does not know what these mean:")
                        .font(MarvinFont.detail.weight(.medium)).foregroundStyle(MarvinTheme.textPrimary)
                        .fixedSize(horizontal: false, vertical: true)
                }
                ExactAct(parts: parts, isOpen: $isOpen, label: "Fields the app does not know")
            }
        }
    }
}

extension ChatJSON {
    /// The same value as the logic reads it.
    var act: SupervisorJSON {
        switch self {
        case .null: return .null
        case .bool(let b): return .bool(b)
        case .number(let n): return .number(n)
        case .string(let s): return .string(s)
        case .array(let a): return .array(a.map(\.act))
        case .object(let o): return .object(o.mapValues(\.act))
        }
    }
}
