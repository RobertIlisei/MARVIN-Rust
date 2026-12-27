// BottomPanelTabStrip — Problems / Terminal / Graph tabs over the bottom panel.
// Moved out of ContentView.swift (no behaviour change) so it can be rendered
// offscreen and owned with the panes it switches.

import MARVINLogic
import SwiftUI

@MainActor struct BottomPanelTabStrip: View {
    let panel: BottomPanelState
    let errorCount: Int
    let warningCount: Int

    var body: some View {
        HStack(spacing: 2) {
            ForEach(BottomPanelTab.allCases, id: \.rawValue) { tab in
                let active = panel.activeTab == tab
                Button {
                    NativePrefs.shared.selectBottomTab(tab)
                } label: {
                    HStack(spacing: 5) {
                        Image(systemName: tab.symbol)
                            .font(.system(size: 10))
                        Text(tab.title)
                            .font(MarvinFont.detail)
                        if tab == .problems {
                            let n = errorCount + warningCount
                            if n > 0 {
                                MarvinBadge(text: n.formatted(),
                                            tint: errorCount > 0 ? MarvinTheme.danger : MarvinTheme.warning)
                            }
                        }
                    }
                    .foregroundStyle(active ? AnyShapeStyle(MarvinTheme.textPrimary) : AnyShapeStyle(MarvinTheme.textMuted))
                    .padding(.horizontal, 8)
                    .padding(.vertical, 4)
                    .background(active ? MarvinTheme.elevated : Color.clear, in: RoundedRectangle(cornerRadius: MarvinTheme.Radius.chip))
                }
                .buttonStyle(.plain)
                .help(tab.title)
                .accessibilityAddTraits(active ? .isSelected : [])
            }
            Spacer()
            Button {
                NativePrefs.shared.toggleBottomPanel()
            } label: {
                Image(systemName: "chevron.down")
                    .font(.system(size: 10))
                    .frame(width: MarvinIcon.hitMinimum, height: MarvinIcon.hitMinimum)
                    .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .foregroundStyle(MarvinTheme.textMuted)
            .help("Hide panel (⌘J)")
            .accessibilityLabel("Hide panel")
        }
        .padding(.horizontal, 8)
        .padding(.vertical, 3)
        .background(MarvinTheme.background)
    }
}
