"""Print the Homebrew formula for a packaged macOS release."""
import argparse
import hashlib
from pathlib import Path
import re


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("archive", type=Path)
    parser.add_argument("--local", action="store_true", help="install the local archive for testing")
    args = parser.parse_args()
    match = re.fullmatch(r"tonari-(\d+\.\d+\.\d+)-macos-arm64\.tar\.gz", args.archive.name)
    if not match:
        parser.error("expected tonari-X.Y.Z-macos-arm64.tar.gz")
    version = match[1]
    project = "https://github.com/sanohiro/tonari-shell"
    url = args.archive.resolve().as_uri() if args.local else f"{project}/releases/download/v{version}/{args.archive.name}"
    sha = hashlib.sha256(args.archive.read_bytes()).hexdigest()
    print(f'''class Tonari < Formula
  desc "Bash-compatible shell with interactive history and completion"
  homepage "{project}"
  url "{url}"
  version "{version}"
  sha256 "{sha}"
  license "MIT"

  depends_on :macos
  depends_on arch: :arm64

  def install
    libexec.install "libexec/tonari"
    pkgshare.install "notices"
    bin.install_symlink libexec/"tonari/bash" => "tonari"
  end

  test do
    assert_equal "tonari {version}", shell_output("#{{bin}}/tonari --version").strip
    assert_equal "42", shell_output("#{{bin}}/tonari --noprofile --norc -c 'echo $((6*7))'").strip
  end
end''')


if __name__ == "__main__":
    main()
