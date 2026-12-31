// ProjectsService — ADR-0021 M2.
// Loads and manages the project registry via the sidecar API,
// replacing the web side's `useProjects()` hook + `projects-changed`
// bridge message. After M2 the File → Open Recent menu and drag-drop
// folder registration both go through this service; the WebView never
// hears about them.
//
// MarvinBridge.projects / activeProjectId / projectName / projectWorkDir
// are the observable state that SwiftUI views read; ProjectsService
// writes them after every mutation so views get one consistent update.

import AppKit
import MARVINLogic

@MainActor
@Observable
final class ProjectsService {
    static let shared = ProjectsService()

    private(set) var projects: [BridgeProject] = []
    private(set) var activeProjectId: String? = nil
    /// Why the engine has no list to give, in its words. Nil when all is well.
    private(set) var problem: String?

    private init() {
        Task { await load() }
    }

    // MARK: - Public mutations

    /// Register a new project directory and make it active.
    /// No-op validation — the sidecar's `verifyWorkDir` returns 400
    /// on invalid paths; the caller should surface the error.
    func addProject(workDir: String, name: String? = nil) async throws {
#if MARVIN_RUST
        if ProjectOwnership.foreign(workDir) != nil { return await ForeignProject.offerCopy(of: workDir) }
#endif
        let switching = (workDir as NSString).standardizingPath
            != (MarvinBridge.shared.projectWorkDir as NSString?)?.standardizingPath
        let unsaved = switching ? FileViewerModel.shared.unsavedPaths : []
        if switching, await !UnsavedTextGate.allowLeaving(.switchProject) { return }
        var body: [String: Any] = ["workDir": workDir, "setActive": true]
        if let name { body["name"] = name }
        let data = try JSONSerialization.data(withJSONObject: body)
        var req = request("\(ServerConfig.baseURLString)/api/projects", method: "POST")
        req.httpBody = data
#if MARVIN_RUST
        let (answer, resp) = try await UserKey.send(req)
        if ForeignProject.refused(resp, answer) { return await ForeignProject.offerCopy(of: workDir) }
#else
        let (answer, resp) = try await UserKey.send(req)
#endif
        try checkHTTP(resp, answer)
        FileViewerModel.shared.forget(unsaved)
        await load()
    }

    /// Remove a registered project by id. Does NOT delete the directory.
    func removeProject(id: String) async throws {
        let unsaved = id == activeProjectId ? FileViewerModel.shared.unsavedPaths : []
        if id == activeProjectId, await !UnsavedTextGate.allowLeaving(.switchProject) { return }
        let req = request(
            "\(ServerConfig.baseURLString)/api/projects?id=\(id)",
            method: "DELETE"
        )
        let (answer, resp) = try await UserKey.send(req)
        try checkHTTP(resp, answer)
        FileViewerModel.shared.forget(unsaved)
        await load()
    }

    /// Switch the active project. Applies locally first for instant
    /// UI response, then persists via the sidecar.
    func setActive(id: String) async throws {
#if MARVIN_RUST
        if let folder = projects.first(where: { $0.id == id })?.workDir, ProjectOwnership.foreign(folder) != nil {
            return await ForeignProject.offerCopy(of: folder)
        }
#endif
        let unsaved = id == activeProjectId ? [] : FileViewerModel.shared.unsavedPaths
        if id != activeProjectId, await !UnsavedTextGate.allowLeaving(.switchProject) { return }
        FileViewerModel.shared.forget(unsaved)
        // Instant local feedback — ChatPreviewView's onChange fires here.
        applyLocalSelection(id: id)
        let body = try JSONSerialization.data(withJSONObject: ["id": id])
        var req = request("\(ServerConfig.baseURLString)/api/projects/active", method: "PUT")
        req.httpBody = body
        let (answer, resp) = try await UserKey.send(req)
        do { try checkHTTP(resp, answer) } catch {
            // The engine did not take it: the screen goes back to the project it has.
            await load()
            throw error
        }
    }

    /// Reads the list again, once its file can be read.
    func reload() async { await load() }

    // MARK: - Private

    /// The engine's list. A record that cannot be read, or a damaged note of
    /// which project was open last, is no reason to lose the others.
    func list() async throws -> (projects: [BridgeProject], active: String?, problem: String?) {
        let (data, resp) = try await UserKey.send(request("\(ServerConfig.baseURLString)/api/projects"))
        try checkHTTP(resp, data)
        struct Project: Decodable { let id: String; let name: String?; let workDir: String }
        struct Wire: Decodable { let projects: ReadableList<Project> }
        let all = try JSONDecoder().decode(Wire.self, from: data).projects.items
        return (all.map { BridgeProject(id: $0.id, name: $0.name ?? ($0.workDir as NSString).lastPathComponent, workDir: $0.workDir) },
                SupervisorJSON.parse(data)?["active"].text, SupervisorJSON.parse(data)?["problem"].words)
    }

    /// Load the project list from the sidecar with exponential backoff.
    /// Attempt 0 = immediate, attempts 1/2/3 = 1s/2s/4s delays.
    /// Called on init and after every mutation.
    private func load(attempt: Int = 0) async {
        if attempt > 0 {
            let delaySecs = Double(1 << (attempt - 1)) // 1, 2, 4
            try? await Task.sleep(for: .seconds(delaySecs))
        }
        do {
            let (loaded, active, problem) = try await list()
            self.problem = problem
            projects = loaded
            activeProjectId = active
            MarvinBridge.shared.applyProjectsLoad(projects: loaded, activeId: active)
            NSLog("[ProjectsService] loaded \(loaded.count) projects, active=\(active ?? "none")")
            // ADR-0021 M3: start/restart pollers for the active project.
            if let activeId = active,
               let activeProj = loaded.first(where: { $0.id == activeId }) {
                CostService.shared.onProjectChanged(to: activeId)
                BranchService.shared.onProjectChanged(to: activeProj.workDir)
                MarvinBridge.shared.restoreFileState(forProject: activeId)
            }
        } catch {
            guard attempt < 3 else {
                NSLog("[ProjectsService] load failed after 3 retries: \(error)")
                return
            }
            NSLog("[ProjectsService] load attempt \(attempt) failed, retrying: \(error)")
            await load(attempt: attempt + 1)
        }
    }

    private func applyLocalSelection(id: String) {
        activeProjectId = id
        MarvinBridge.shared.applyLocalProjectSelection(id: id)
        // ADR-0021 M3: restart pollers immediately on switch.
        if let proj = projects.first(where: { $0.id == id }) {
            CostService.shared.onProjectChanged(to: id)
            BranchService.shared.onProjectChanged(to: proj.workDir)
            MarvinBridge.shared.restoreFileState(forProject: id)
        }
    }

    // MARK: - URL helpers

    private func request(_ urlString: String, method: String = "GET") -> URLRequest {
        var req = URLRequest(url: URL(string: urlString)!)
        req.httpMethod = method
        req.setValue("1", forHTTPHeaderField: "x-marvin-client")
        if method == "POST" || method == "PUT" {
            req.setValue("application/json", forHTTPHeaderField: "Content-Type")
        }
        return req
    }

    private func checkHTTP(_ response: URLResponse, _ answer: Data) throws {
        guard let http = response as? HTTPURLResponse else { throw URLError(.badServerResponse) }
        guard (200..<300).contains(http.statusCode) else {
            throw ProjectsError.refused(http.statusCode, body: String(data: answer, encoding: .utf8))
        }
    }
}

enum ProjectsError: Error {
    /// The engine said no; its words are in the body (`ErrorText.plain`).
    case refused(Int, body: String?)
}

/// Opening a project where nothing else on the screen can say why it failed:
/// the folder panel, a drop, and the lists of known projects.
@MainActor
enum ProjectOpening {
    static func folder(_ url: URL) async {
        if let reason = ProjectOpenRefusal.reason(isFolder: isFolder(url)) { return tell(url.lastPathComponent, reason) }
        await open(url.lastPathComponent) {
            try await ProjectsService.shared.addProject(workDir: url.path, name: url.lastPathComponent)
        }
    }

    static func known(_ project: BridgeProject) async {
        await open(project.name) { try await ProjectsService.shared.setActive(id: project.id) }
    }

    private static func open(_ name: String, _ work: () async throws -> Void) async {
        do { try await work() } catch { tell(name, ErrorText.plain(error)) }
    }

    private static func isFolder(_ url: URL) -> Bool? {
        var isDir: ObjCBool = false
        return FileManager.default.fileExists(atPath: url.path, isDirectory: &isDir) ? isDir.boolValue : nil
    }

    private static func tell(_ name: String, _ reason: String) {
        let alert = NSAlert()
        alert.messageText = ProjectOpenRefusal.title(name)
        alert.informativeText = reason
        alert.runModal()
    }
}
