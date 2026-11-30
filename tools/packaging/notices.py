"""Collect notices from the locked crates and the same Rust toolchain as the binary."""
import gzip
import json
from pathlib import Path
import shutil
import subprocess
import sys

destination, target, toolchain = sys.argv[1:]
dest = Path(destination)
dest.mkdir(parents=True)
rust = ["rustup", "run", toolchain]
metadata = subprocess.check_output(rust + ["cargo", "metadata", "--format-version", "1",
                                           "--locked", "--offline", "--filter-platform", target])
for package in json.loads(metadata)["packages"]:
    if not package["source"]:
        continue
    directory = Path(package["manifest_path"]).parent
    notices = [f for f in directory.iterdir() if f.is_file() and
               f.name.upper().startswith(("LICENSE", "COPYING", "COPYRIGHT", "NOTICE", "UNLICENSE"))]
    if not notices:
        raise ValueError(f"No license notices in {directory}")
    crate = dest / f"{package['name']}-{package['version']}"
    crate.mkdir()
    for notice in notices:
        shutil.copyfile(notice, crate / notice.name)

sysroot = Path(subprocess.check_output(rust + ["rustc", "--print", "sysroot"], text=True).strip())
notices = sysroot / "share/doc/rust/COPYRIGHT-library.html"
(dest / "rust-standard-library.html.gz").write_bytes(gzip.compress(notices.read_bytes(), mtime=0))
if target.endswith("-linux-musl"):
    shutil.copyfile("/usr/share/doc/musl/copyright", dest / "musl-copyright")
