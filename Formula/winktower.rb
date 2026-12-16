class Winktower < Formula
  desc "Answer your coding agents from the menu bar or your phone"
  homepage "https://github.com/saadel/winktower"
  url "https://github.com/saadel/winktower.git",
      tag:      "v0.1.0",
      revision: "dc3aaa2489d8edb3eb22a5fd01ce24aca134e629"
  license "MIT"

  depends_on "rust" => :build
  depends_on macos: :ventura

  def install
    system "scripts/bundle-mac.sh"
    prefix.install "apps/bar/target/release/Winktower.app"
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
