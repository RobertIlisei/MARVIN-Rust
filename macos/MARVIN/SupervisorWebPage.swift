// SupervisorWebPage — the sites the supervisor may look things up on (ADR-0155).
//
// Taking a site away is saved without a question; another site or a higher
// number asks once and names it.

import MARVINLogic
import SwiftUI

extension SupervisorPages {
    static var web: SupervisorPageEntry? {
        SupervisorPageEntry(summary: { $0.web.value?.summary }, needsUser: { $0.web.value?.error != nil },
                            load: { await $0.load(.web) }, view: { AnyView(SupervisorWebView(model: $0)) })
    }
}

@MainActor struct SupervisorWebView: View {
    let model: SupervisorModel

    var body: some View {
        SupervisorAnswerView(answer: model.web, retry: { Task { await model.load(.web) } }) { w in
            SupervisorWebForm(model: model, web: w)
        }
    }
}

@MainActor struct SupervisorWebForm: View {
    let model: SupervisorModel
    let web: SupervisorWeb
    /// Nil while nothing was changed: the form then follows the engine.
    @State private var edited: [String]?
    @State private var number: String?
    @State private var typed: String
    @State private var asks = false
    @State private var busy = false
    @State private var refusal: String?

    init(model: SupervisorModel, web: SupervisorWeb, edited: [String]? = nil, typed: String = "") {
        self.model = model; self.web = web
        _edited = State(initialValue: edited)
        _typed = State(initialValue: typed)
    }

    private var sites: [String] { edited ?? web.domains }
    private var perDay: Int? {
        guard let number else { return web.perDay }
        return Int(number.trimmingCharacters(in: .whitespaces)).flatMap { (1...max(1, web.maxPerDay)).contains($0) ? $0 : nil }
    }

    var body: some View {
        let wider = web.wider(to: sites, perDay: perDay ?? web.perDay)
        VStack(alignment: .leading, spacing: MarvinSpace.xl) {
            if let error = web.error {
                PaneNoticeStrip(notice: PaneNotice(kind: .error, headline: "The sites cannot be read", detail: error)).padding(.horizontal, -10)
            }
            VStack(alignment: .leading, spacing: MarvinSpace.m) {
                MarvinSectionLabel("It may look things up on")
                if sites.isEmpty { SupervisorNote("No site, so it looks nothing up.") }
                ForEach(sites, id: \.self) { row($0) }
                add
                SupervisorNote("A name includes its subdomains: example.com is also docs.example.com. It only reads, and only these sites.")
            }
            SupervisorLimitField(title: "Look-ups a day", text: Binding(get: { number ?? "\(web.perDay)" }, set: { number = $0 }), prompt: "\(web.perDay)",
                                 note: "\(web.usedToday) used today", problem: perDay == nil ? "1 to \(web.maxPerDay)." : nil)
            VStack(alignment: .leading, spacing: MarvinSpace.m) {
                SupervisorRefusal(why: refusal)
                SupervisorSaveBar(isChanged: sites != web.domains || perDay != web.perDay, isValid: perDay != nil, busy: busy,
                                  save: { if wider.isEmpty { save() } else { asks = true } },
                                  undo: { edited = nil; number = nil; refusal = nil })
            }
        }
        .confirmationDialog("Let it read more of the web?", isPresented: $asks) {
            Button("Save") { save() }
            Button("Cancel", role: .cancel) {}
        } message: {
            Text(wider.joined(separator: "\n"))
        }
    }

    private func row(_ site: String) -> some View {
        HStack(spacing: MarvinSpace.s) {
            Image(systemName: "globe").font(.system(size: 11)).foregroundStyle(MarvinTheme.textMuted).frame(width: 14).accessibilityHidden(true)
            Text(site).font(MarvinFont.label).foregroundStyle(MarvinTheme.textPrimary).lineLimit(1).truncationMode(.middle).help(site)
            if !web.domains.contains(site) { MarvinBadge(text: "New", tint: MarvinTheme.warning) }
            Spacer(minLength: 0)
            Button { edited = sites.filter { $0 != site } } label: { Image(systemName: "minus.circle") }
                .paneIconButton()
                .help("Take \(site) off the list")
                .accessibilityLabel("Take \(site) off the list")
        }
    }

    private var add: some View {
        let problem = typed.isEmpty ? nil : web.problem(adding: typed, to: sites)
        return VStack(alignment: .leading, spacing: 2) {
            HStack(spacing: MarvinSpace.s) {
                TextField("Another site", text: $typed, prompt: Text("docs.example.com"))
                    .textFieldStyle(.roundedBorder)
                    .labelsHidden()
                    .font(MarvinFont.codeSmall)
                    .onSubmit(addTyped)
                    .accessibilityLabel("Another site")
                Button("Add", action: addTyped).rowChip(.neutral).disabled(typed.isEmpty || problem != nil)
            }
            if let problem {
                Text(problem).font(MarvinFont.detail).foregroundStyle(MarvinTheme.warning).fixedSize(horizontal: false, vertical: true)
            }
        }
    }

    /// Only onto the list; nothing is allowed before Save.
    private func addTyped() {
        guard web.problem(adding: typed, to: sites) == nil, let name = SupervisorWeb.domain(typed) else { return }
        edited = sites + [name]
        typed = ""
    }

    private func save() {
        guard let perDay else { return }
        let sites = sites
        busy = true
        Task {
            refusal = await model.change(.web) { SupervisorWeb.body(projectId: $0, domains: sites, perDay: perDay) }
            busy = false
            if refusal == nil { edited = nil; number = nil; VoiceOver.announce("Sites saved") }
        }
    }
}
