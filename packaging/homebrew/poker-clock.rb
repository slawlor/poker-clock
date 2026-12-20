# Homebrew formula for poker-clock, ready to drop into a tap repo.
#
# This file lives in the main repo so it is reviewed with the code;
# Homebrew itself installs from a tap. To publish (one-time):
#   1. Create a GitHub repo named `homebrew-poker-clock`.
#   2. Copy this file to `Formula/poker-clock.rb` in that repo.
#   3. Users then: brew tap slawlor/poker-clock && brew install poker-clock
#
# Per release: bump `version`, and replace each sha256 placeholder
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
      sha256 "REPLACE_WITH_SHA256_OF_poker-clock-macos-arm64.tar.gz"
    end
    on_intel do
      url "https://github.com/slawlor/poker-clock/releases/download/v#{version}/poker-clock-macos-x86_64.tar.gz"
      sha256 "REPLACE_WITH_SHA256_OF_poker-clock-macos-x86_64.tar.gz"
    end
  end

  on_linux do
    on_arm do
      url "https://github.com/slawlor/poker-clock/releases/download/v#{version}/poker-clock-linux-arm64.tar.gz"
      sha256 "REPLACE_WITH_SHA256_OF_poker-clock-linux-arm64.tar.gz"
    end
    on_intel do
      url "https://github.com/slawlor/poker-clock/releases/download/v#{version}/poker-clock-linux-x86_64.tar.gz"
      sha256 "REPLACE_WITH_SHA256_OF_poker-clock-linux-x86_64.tar.gz"
    end
  end

  def install
    bin.install "poker-clock"
    doc.install "README.md"
  end

  def caveats
    <<~EOS
      Run a one-off game night:
        poker-clock run
      Or install it as a background service (starts at login,
      restarts on crash; config/data/logs in the usual per-user
      locations, printed by `poker-clock service status`):
        poker-clock service install
      The registration points at the stable bin/ symlink, so
      `brew upgrade` keeps working; re-run `service install`
      after upgrading to restart onto the new binary.
    EOS
  end

  test do
    assert_match "poker-clock #{version}", shell_output("#{bin}/poker-clock version")
  end
end
