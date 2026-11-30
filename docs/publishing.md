# Publishing Tonari

The release workflow builds from a `vX.Y.Z` tag matching `Cargo.toml`. The Apple Silicon runner uses the project's native release profile. Linux amd64 and arm64 runners build static musl PIE executables. The Debian amd64 package uses the generic x86-64 baseline. Each job installs the result with its package manager before publishing. The amd64 job also runs the executable with a pre-AVX2 CPU model.

1. Merge the release candidate and verify the package jobs. Tag that main commit and push the tag.
2. The workflow creates a GitHub release with both Debian packages, the macOS archive and SHA-256 checksums. It publishes the Homebrew formula from the released archive's checksum and deploys the signed apt archive to GitHub Pages. Older release packages remain in the apt pool.
3. Verify the README installation commands on a fresh Mac or Linux environment and run `tonari --version`. Release jobs can be retried on the same tag. After publishing, later steps consume the published bytes.

The publishing repository holds `HOMEBREW_TAP_DEPLOY_KEY`, a write deploy key for `sanohiro/homebrew-tonari`, and `APT_GPG_PRIVATE_KEY`, an ASCII-armored signing key. The public archive key fingerprint is `881B 45BE 3366 95A0 13FD D0EB 2359 1936 B993 9E18`. Keep a separate copy of the signing key for future upgrades. Coordinate a key rotation with existing installations, then update the expected fingerprint in the workflow. Pages uses the GitHub Actions publishing source and permits version tags in the `github-pages` environment.
