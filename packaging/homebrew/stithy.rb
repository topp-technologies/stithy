# Homebrew formula for the tap topp-technologies/homebrew-stithy:
#   brew install topp-technologies/stithy/stithy
# From a release's macOS binary (Community). On a release, the
# version and the sha256 of both archives change here.
class Stithy < Formula
  desc "Web control plane for terminal coding agents"
  homepage "https://stithy.topp.cc"
  version "0.1.0"
  license "Apache-2.0"

  on_arm do
    url "https://github.com/topp-technologies/stithy/releases/download/v#{version}/stithyd-aarch64-macos.tar.gz"
    sha256 "0000000000000000000000000000000000000000000000000000000000000000"
  end
  on_intel do
    url "https://github.com/topp-technologies/stithy/releases/download/v#{version}/stithyd-x86_64-macos.tar.gz"
    sha256 "0000000000000000000000000000000000000000000000000000000000000000"
  end

  depends_on :macos
  depends_on "tmux"

  def install
    bin.install "stithyd"
    # The local copy of the catalog: found beside the binary as ../share/stithy/catalog.
    (share/"stithy").install "catalog"
    prefix.install "LICENSE", "LICENSE-MIT", "NOTICE", "THIRD-PARTY-LICENSES"
  end

  def caveats
    <<~EOS
      Create your account, then start Stithy now and at every login:
        stithyd user add me --admin   # asks for a password
        stithyd service install
      Then open http://127.0.0.1:7420
    EOS
  end

  test do
    assert_match version.to_s, shell_output("#{bin}/stithyd --version")
  end
end
