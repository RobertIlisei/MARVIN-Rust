// ModelList — what the provider's list says a model can do, for the menus that
// ask. Read when the composer appears and again whenever the Models sheet reads
// the list; until then, and for a model the list does not name, `ModelFacts`
// answers from the id.

import Foundation
import MARVINLogic

@MainActor
@Observable
final class ModelList {
    static let shared = ModelList()

    private(set) var efforts: [String: [String]] = [:]

    func efforts(of id: String?) -> [String] { ModelFacts.efforts(id, listed: efforts) }

    /// A list that cannot be read leaves the last one standing.
    func read(_ data: Data) {
        if let listed = ModelFacts.listedEfforts(data) { efforts = listed }
    }

    func load() async {
        var req = URLRequest(url: ServerConfig.baseURL.appendingPathComponent("api/models"))
        req.setValue("1", forHTTPHeaderField: "x-marvin-client")
        guard let (data, _) = try? await UserKey.send(req) else { return }
        read(data)
    }
}
