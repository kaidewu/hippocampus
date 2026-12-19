class Hippocampus < Formula
  desc "Invented fixture formula"
  homepage "https://example.invalid/hippocampus"
  version "0.0.0"
  license "MIT"

  on_macos do
    on_arm do
      url "https://example.invalid/hippocampus-aarch64-apple-darwin.tar.xz"
      sha256 "0000000000000000000000000000000000000000000000000000000000000000"
    end
  end

  def install
    bin.install "hippocampus"
  end

  test do
    system "#{bin}/hippocampus", "--version"
  end
end
