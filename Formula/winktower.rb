class Winktower < Formula
  desc "Answer your coding agents from the menu bar or your phone"
  homepage "https://github.com/saadel/winktower"
  # Built from the tag on GitHub: .github/workflows/release.yml
  url "https://github.com/saadel/winktower/releases/download/v0.1.1/Winktower-arm64.tar.gz"
  sha256 "bfac91701e211f3c39c23daf3a87ddccc277c73e908f4cb4469d436c81a4ae0d"
  license "MIT"

  depends_on arch: :arm64
  depends_on macos: :ventura

  def install
    prefix.install "Winktower.app"
    (bin/"winktower").write <<~SH
      #!/bin/sh
      exec open "#{opt_prefix}/Winktower.app"
    SH
  end

  def caveats
    "Run `winktower` to open it. It lives in the menu bar."
  end

  test do
    assert_path_exists prefix/"Winktower.app/Contents/MacOS/agent-tower-bar"
  end
end
