// CheckoutWatcher: the one stream of file events behind every view of a checkout.
//
// The file tree, Source Control and the title bar's branch each follow a
// checkout. A tab's worktree lies inside the project and so does `.git`, so for
// nearly every project one watch of its folder tells all three; what lies
// elsewhere is added to the same stream. What an event means is
// `CheckoutWatch`'s business (MARVINLogic), and when to read is the view's.

import Foundation
import MARVINLogic

@MainActor
final class CheckoutWatcher {
    static let shared = CheckoutWatcher()

    /// Read and written on the stream's own queue and on the main thread.
    private final class Followers: @unchecked Sendable {
        private let lock = NSLock()
        private var all: [UUID: (watch: CheckoutWatch, marks: GitMarks?)] = [:]

        var watches: [CheckoutWatch] { lock.withLock { all.values.map(\.watch) } }

        /// False when `id` follows that already.
        func set(_ id: UUID, _ watch: CheckoutWatch?) -> Bool {
            lock.withLock {
                guard all[id]?.watch != watch else { return false }
                all[id] = watch.map { ($0, $0.git.map(GitMarks.init)) }
                return true
            }
        }

        func news(_ batch: [String]?) -> [UUID: CheckoutChange] {
            lock.withLock {
                var out: [UUID: CheckoutChange] = [:]
                for (id, one) in all {
                    var marks = one.marks
                    let change = one.watch.change(for: batch, marks: &marks)
                    all[id]?.marks = marks
                    if !change.isEmpty { out[id] = change }
                }
                return out
            }
        }
    }

    private let followers = Followers()
    private var tell: [UUID: (CheckoutChange) -> Void] = [:]
    private var stream: FileSystemWatcher?
    private var places: [String] = []

    /// From now on `changed` hears about `path`; the same `id` again follows
    /// that path instead. Cheap when nothing is new, so a view may call it with
    /// each reading: a folder can become a repository while it is shown.
    func follow(_ id: UUID, path: String, changed: @escaping (CheckoutChange) -> Void) {
        tell[id] = changed
        if followers.set(id, CheckoutWatch(path: path)) { restart() }
    }

    func drop(_ id: UUID) {
        tell[id] = nil
        if followers.set(id, nil) { restart() }
    }

    private func restart() {
        let watched = followers.watches
        let wanted = CheckoutWatch.places(for: watched)
        guard wanted != places else { return }
        places = wanted
        stream?.stop()
        stream = nil
        guard !wanted.isEmpty else { return }
        // On the stream's own queue: a build writes thousands of files at once.
        let next = FileSystemWatcher(paths: wanted, excluding: CheckoutWatch.excluded(for: watched)) { [followers] batch in
            let news = followers.news(batch)
            guard !news.isEmpty else { return }
            DispatchQueue.main.async {
                MainActor.assumeIsolated {
                    for (id, change) in news { CheckoutWatcher.shared.tell[id]?(change) }
                }
            }
        }
        next.start()
        stream = next
    }
}
