class Winktower < Formula
  desc "Answer your coding agents from the menu bar or your phone"
  homepage "https://github.com/saadel/winktower"
  # Built from the tag on GitHub: .github/workflows/release.yml
  url "https://github.com/saadel/winktower/releases/download/v0.1.0/Winktower-arm64.tar.gz"
  sha256 "0c3b32a24512468c6961c407b9b26e10a6a729af9fa39fa184ea1ff506dd6bdd"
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
