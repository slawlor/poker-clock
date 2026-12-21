# Homebrew formula for poker-clock, ready to drop into a tap repo.
#
# This file lives in the main repo so it is reviewed with the code;
# Homebrew itself installs from a tap. To publish (one-time):
#   1. Create a GitHub repo named `homebrew-poker-clock`.
#   2. Copy this file to `Formula/poker-clock.rb` in that repo.
#   3. Users then: brew tap slawlor/poker-clock && brew install poker-clock
#
# Per release: bump `version`, and update each sha256 value
# with the matching line from that release's SHA256SUMS file.
# The release archives are unversioned file names under a versioned
# tag, so only the tag in the URL and the hashes change.
class PokerClock < Formula
  desc "Poker tournament clock: players, seasons, points, bounties, web UI"
  homepage "https://github.com/slawlor/poker-clock"
  version "0.6.0"
  license "MIT"

  on_macos do
    on_arm do
      url "https://github.com/slawlor/poker-clock/releases/download/v#{version}/poker-clock-macos-arm64.tar.gz"
      sha256 "cc4d38346f849e138afd837d72df71c3d563e65414a6737b0b2618f7ac1de977"
    end
    on_intel do
      url "https://github.com/slawlor/poker-clock/releases/download/v#{version}/poker-clock-macos-x86_64.tar.gz"
      sha256 "52634382fe58f41039df68ee42fc62980f73d0325332326a8094af31b971c33c"
    end
  end

  on_linux do
    on_arm do
      url "https://github.com/slawlor/poker-clock/releases/download/v#{version}/poker-clock-linux-arm64.tar.gz"
      sha256 "242aae66f1135e007762be46fc7f9e10a94d2fe0ff4dc022627ae906e22b7d14"
    end
    on_intel do
      url "https://github.com/slawlor/poker-clock/releases/download/v#{version}/poker-clock-linux-x86_64.tar.gz"
      sha256 "94a0888b4c357b61a6af1515b41c8de6be78aef5c6ceed9f466474d94cdedf10"
    end
  end

  def install
    bin.install "poker-clock"
    doc.install "README.md"
  end

  test do
    assert_match "poker-clock #{version}", shell_output("#{bin}/poker-clock --version")
  end
end
