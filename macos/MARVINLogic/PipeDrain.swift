import Foundation

extension FileHandle {
    /// Hand every chunk that arrives on this handle to `body` until the writer closes.
    ///
    /// Empty data from a readability handler means END OF FILE, and a closed pipe
    /// stays "readable" for ever: a handler that only returns is called again at
    /// once. After the sidecar died, the app's log drain burned a core that way
    /// (three macOS CPU reports, 2026-12-19..22: 86–97 % for 90–105 s). So the
    /// handler removes itself. Every pipe drain in the app goes through here.
    public func onData(_ body: @escaping @Sendable (Data) -> Void) {
        readabilityHandler = { handle in
            let data = handle.availableData
            guard !data.isEmpty else {
                handle.readabilityHandler = nil
                return
            }
            body(data)
        }
    }
}
