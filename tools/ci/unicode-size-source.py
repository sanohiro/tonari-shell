"""Extract the exact crates.io archive Cargo fetched into a private study directory."""

import hashlib
import os
import sys
import tarfile
import tomllib
from pathlib import Path


def private_source(directory):
    lock = tomllib.loads(Path('Cargo.lock').read_text())['package']
    package, = (p for p in lock if p['name'] == 'unicode-segmentation')
    assert package['version'] == '1.13.3'
    assert package['source'] == 'registry+https://github.com/rust-lang/crates.io-index'
    name = f"{package['name']}-{package['version']}"
    cargo = Path(os.environ.get('CARGO_HOME', Path.home() / '.cargo'))
    for archive in (cargo / 'registry/cache').glob(f'*/{name}.crate'):
        if hashlib.sha256(archive.read_bytes()).hexdigest() == package['checksum']:
            with tarfile.open(archive) as bundle:
                bundle.extractall(directory, filter='data')
            return directory / name
    raise RuntimeError('Missing archive with the checksum recorded in Cargo.lock')


if __name__ == '__main__':
    print(private_source(Path(sys.argv[1])))
