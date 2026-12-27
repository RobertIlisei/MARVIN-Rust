// ActivityPopover — the live "what is MARVIN doing in the background"
// surface. Until 2026-07-03 scheduled wakeups (ADR-0031) and running
// background jobs (ADR-0038) were visible only to the MODEL (MCP
// tools); the UI could learn a job finished but never see or cancel
// in-flight work. Backed by the new GET/DELETE /api/wakeups and
// /api/background-jobs routes, plus the (previously never-consumed)
// GET /api/audit/auto tail of auto-allowed mutations.

import MARVINLogic
import SwiftUI

@MainActor struct ActivityPopover: View {
    let projectId: String?
    let sessionId: String?
    let workDir: String?

    @State private var wakeups: [WakeupSummary] = []
    @State private var jobs: [JobSummary] = []
    @State private var auditEntries: [AuditEntry] = []
    @State private var error: String?
    @State private var loading = true

    struct WakeupSummary: Codable, Identifiable {
        let id: String
        let reason: String
        let fireAt: Double   // epoch ms
        let deferrals: Int?
        var fireDate: Date { Date(timeIntervalSince1970: fireAt / 1000) }
    }
    struct JobSummary: Codable, Identifiable {
        let id: String
        let command: String
        let reason: String
        let pid: Int
        let startedAt: String
    }
    struct AuditEntry: Codable, Identifiable {
        let at: String
        let tool: String
        let descriptor: String
        var id: String { at + descriptor }
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 10) {
            HStack {
                Text("Activity")
                    .font(MarvinFont.headline)
                    .accessibilityAddTraits(.isHeader)
                Spacer()
                Button {
                    Task { await refresh() }
                } label: {
                    Image(systemName: "arrow.clockwise")
                        .frame(width: MarvinIcon.hitMinimum, height: MarvinIcon.hitMinimum)
                        .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .help("Refresh")
                .accessibilityLabel("Refresh activity")
            }
            if let error {
                HStack(alignment: .firstTextBaseline, spacing: MarvinSpace.m) {
                    Text(error)
                        .font(MarvinFont.detail)
                        .foregroundStyle(MarvinTheme.danger)
                        .fixedSize(horizontal: false, vertical: true)
                    Spacer(minLength: 0)
                    Button("Retry") { Task { await refresh() } }
                        .controlSize(.small)
                }
            }
            if loading && wakeups.isEmpty && jobs.isEmpty {
                ProgressView().controlSize(.small)
            } else {
                jobsSection
                wakeupsSection
                auditSection
            }
        }
        .marvinPopover(width: 380)
        .task { await refresh() }
    }

    @ViewBuilder private var jobsSection: some View {
        sectionHeader("Background jobs", count: jobs.count, icon: "gearshape.2")
        if jobs.isEmpty {
            emptyLine("No background jobs running.")
        } else {
            ForEach(jobs) { job in
                HStack(alignment: .top, spacing: 6) {
                    VStack(alignment: .leading, spacing: 1) {
                        Text(job.reason.isEmpty ? job.command : job.reason)
                            .font(MarvinFont.detail.weight(.medium))
                            .lineLimit(1)
                        Text("\(job.command) · pid \(job.pid)")
                            .font(MarvinFont.codeSmall)
                            .foregroundStyle(MarvinTheme.textMuted)
                            .lineLimit(1)
                    }
                    Spacer()
                    Button("Stop") { Task { await cancelJob(job.id) } }
                        .controlSize(.small)
                }
            }
        }
    }

    @ViewBuilder private var wakeupsSection: some View {
        sectionHeader("Scheduled wakeups", count: wakeups.count, icon: "alarm")
        if wakeups.isEmpty {
            emptyLine("Nothing scheduled.")
        } else {
            ForEach(wakeups) { w in
                HStack(alignment: .top, spacing: 6) {
                    VStack(alignment: .leading, spacing: 1) {
                        Text(w.reason)
                            .font(MarvinFont.detail.weight(.medium))
                            .lineLimit(2)
                        Text("fires \(w.fireDate.formatted(.relative(presentation: .named)))\((w.deferrals ?? 0) > 0 ? " · deferred \(w.deferrals!)×" : "")")
                            .font(MarvinFont.detail)
                            .foregroundStyle(MarvinTheme.textMuted)
                    }
                    Spacer()
                    Button("Cancel") { Task { await cancelWakeup(w.id) } }
                        .controlSize(.small)
                }
            }
        }
    }

    @ViewBuilder private var auditSection: some View {
        sectionHeader("Recent changes allowed without asking", count: auditEntries.count, icon: "checkmark.shield")
        if auditEntries.isEmpty {
            emptyLine("None yet.")
        } else {
            ForEach(auditEntries.prefix(8)) { e in
                HStack(spacing: 6) {
                    Text(e.tool)
                        .font(MarvinFont.codeSmall.weight(.semibold))
                        .padding(.horizontal, 4).padding(.vertical, 1)
                        .background(MarvinTheme.textMuted.opacity(0.12), in: RoundedRectangle(cornerRadius: MarvinTheme.Radius.badge))
                    Text(e.descriptor)
                        .font(MarvinFont.codeSmall)
                        .foregroundStyle(MarvinTheme.textMuted)
                        .lineLimit(1)
                    Spacer()
                    Text(String(e.at.dropFirst(11).prefix(5)))
                        .font(MarvinFont.codeSmall)
                        .foregroundStyle(MarvinTheme.textMuted)
                }
            }
        }
    }

    private func sectionHeader(_ title: String, count: Int, icon: String) -> some View {
        HStack(spacing: 5) {
            Image(systemName: icon).font(.system(size: 10)).foregroundStyle(MarvinTheme.textMuted)
            MarvinSectionLabel(title)
            if count > 0 {
                Text("\(count)")
                    .font(MarvinFont.codeSmall)
                    .foregroundStyle(MarvinTheme.textMuted)
            }
        }
        .padding(.top, 2)
    }

    private func emptyLine(_ s: String) -> some View {
        Text(s).font(MarvinFont.detail).foregroundStyle(MarvinTheme.textMuted)
    }

    // MARK: - Networking

    private func refresh() async {
        loading = true; defer { loading = false }
        error = nil
        async let w: [WakeupSummary] = fetchWakeups()
        async let j: [JobSummary] = fetchJobs()
        async let a: [AuditEntry] = fetchAudit()
        do {
            (wakeups, jobs, auditEntries) = try await (w, j, a)
        } catch {
            // A failed read must not look like "nothing running".
            self.error = "Couldn't read the activity. \(ErrorText.plain(error))"
        }
    }

    private func fetch<T: Decodable>(_ type: T.Type, _ address: String) async throws -> T {
        guard let url = URL(string: address) else { throw URLError(.badURL) }
        let (data, resp) = try await URLSession.shared.data(from: url)
        let status = (resp as? HTTPURLResponse)?.statusCode ?? -1
        guard status == 200 else {
            throw URLError(.badServerResponse, userInfo: [NSLocalizedDescriptionKey: "HTTP \(status)"])
        }
        return try JSONDecoder().decode(T.self, from: data)
    }

    private func fetchWakeups() async throws -> [WakeupSummary] {
        struct Wire: Codable { let wakeups: [WakeupSummary] }
        var query = ""
        if let projectId { query = "?projectId=\(projectId)" }
        return try await fetch(Wire.self, "\(ServerConfig.baseURLString)/api/wakeups\(query)").wakeups
    }

    private func fetchJobs() async throws -> [JobSummary] {
        struct Wire: Codable { let jobs: [JobSummary] }
        var query = ""
        if let sessionId { query = "?sessionId=\(sessionId)" }
        return try await fetch(Wire.self, "\(ServerConfig.baseURLString)/api/background-jobs\(query)").jobs
    }

    private func fetchAudit() async throws -> [AuditEntry] {
        struct Wire: Codable { let entries: [AuditEntry] }
        guard let workDir,
              let encoded = workDir.addingPercentEncoding(withAllowedCharacters: .urlQueryAllowed)
        else { return [] }
        return try await fetch(Wire.self, "\(ServerConfig.baseURLString)/api/audit/auto?cwd=\(encoded)&limit=20").entries
    }

    private func cancelWakeup(_ id: String) async {
        await deleteCall(path: "api/wakeups", id: id, extra: projectId.map { ("projectId", $0) })
    }

    private func cancelJob(_ id: String) async {
        await deleteCall(path: "api/background-jobs", id: id, extra: nil)
    }

    private func deleteCall(path: String, id: String, extra: (String, String)?) async {
        var comps = URLComponents(string: "\(ServerConfig.baseURLString)/\(path)")!
        comps.queryItems = [URLQueryItem(name: "id", value: id)]
        if let extra { comps.queryItems?.append(URLQueryItem(name: extra.0, value: extra.1)) }
        guard let url = comps.url else { return }
        var req = URLRequest(url: url)
        req.httpMethod = "DELETE"
        req.setValue("1", forHTTPHeaderField: "x-marvin-client")
        do {
            let (_, resp) = try await URLSession.shared.data(for: req)
            guard let http = resp as? HTTPURLResponse, (200..<300).contains(http.statusCode) else {
                error = "Cancel failed. MARVIN's engine refused the request."
                return
            }
            await refresh()
        } catch {
            self.error = "Cancel failed. \(ErrorText.plain(error))"
        }
    }
}
