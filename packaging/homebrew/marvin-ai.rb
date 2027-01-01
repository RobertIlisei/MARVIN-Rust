# DRAFT. Not published, and it installs nothing yet: two values below are
# placeholders. The token is `marvin-ai` because another app has `marvin`.
#
# Before this goes into a tap:
#   1. url     The place of the file is not decided.
#   2. sha256  What scripts/package-release.sh prints for that file.
#   3. Try it on a Mac that never had MARVIN. Nobody has yet seen what macOS 26
#      and 27 show for this app when it carries the quarantine mark that Homebrew
#      sets (docs/decisions/0027), nor whether the engine and node inside the app
#      start after "Open Anyway". The caveats say only what Apple's page says.
cask "marvin-ai" do
  version "1.5.0"
  # PLACEHOLDER: the checksum of the published file
  sha256 "0000000000000000000000000000000000000000000000000000000000000000"

  # PLACEHOLDER: the address of the published file
  url "https://download.example.invalid/MARVIN-#{version}-arm64.zip"
  name "MARVIN"
  desc "Pair-programming assistant that works on your projects"
  homepage "https://github.com/RobertIlisei/MARVIN"

  depends_on arch: :arm64
  depends_on macos: :sonoma

  # macOS 26 ends an app that is signed ad hoc when it starts from /Applications.
  app "MARVIN.app", target: "#{Dir.home}/Applications/MARVIN.app"

  uninstall quit: "net.marvin.macos"

  # Not here on purpose: ~/.marvin. It holds the user's conversations, costs,
  # settings and, if one was saved, an API key. The caveats say how to remove it.
  zap trash: [
    "~/Library/Application Support/MARVIN",
    "~/Library/Caches/net.marvin.macos",
    "~/Library/Logs/MARVIN",
    "~/Library/Preferences/net.marvin.macos.plist",
  ]

  caveats <<~EOS
    MARVIN is not notarized by Apple, so macOS does not open it at first:
      1. Open MARVIN from ~/Applications. macOS refuses.
      2. Within an hour, open System Settings > Privacy & Security, scroll to
         Security and choose Open Anyway.
    Do this only if you trust where you got MARVIN. Expect to do it again after
    each upgrade.

    The first time MARVIN opens it asks to download Anthropic's claude program
    (about 160 MB) from registry.npmjs.org. The chat needs it.

    Your conversations, costs and settings are in ~/.marvin. Neither uninstall
    nor --zap removes them. If you want them gone, delete that folder yourself.
  EOS
end
