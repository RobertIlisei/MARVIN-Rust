// The SDK this program is marked with. macOS looks at it and gives an older one
// the look and the layout of its time, so what a check or a picture shows then
// is not what users see. `scripts/app-for-checks.sh` builds with the right mark.

import MachO

enum BuiltForSDK {
    /// What to say when the mark is not newer than the oldest macOS the app runs on.
    static var complaint: String? {
        guard let (oldest, sdk) = versions(), sdk <= oldest else { return nil }
        return "this build is marked for macOS \(sdk >> 16) and shows the look of that time. Build it with scripts/app-for-checks.sh."
    }

    /// Both as the header of the program holds them: 0xMMMMmmpp.
    private static func versions() -> (oldest: UInt32, sdk: UInt32)? {
        guard let header = _dyld_get_image_header(0) else { return nil }
        var at = UnsafeRawPointer(header).advanced(by: MemoryLayout<mach_header_64>.size)
        for _ in 0..<header.pointee.ncmds {
            let command = at.load(as: load_command.self)
            if command.cmd == UInt32(LC_BUILD_VERSION) {
                let build = at.load(as: build_version_command.self)
                return (build.minos, build.sdk)
            }
            at = at.advanced(by: Int(command.cmdsize))
        }
        return nil
    }
}
