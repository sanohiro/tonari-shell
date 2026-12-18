# Publishing Tonari

The release workflow builds from a `vX.Y.Z` tag matching `Cargo.toml`. The Apple Silicon runner uses the project's native release profile. Linux amd64 and arm64 runners build static musl PIE executables. The Debian and RPM packages share the same executable and notices. Both use the generic x86-64 baseline on amd64. Each job installs the result with its package manager before publishing. The amd64 job also runs the executable with a pre-AVX2 CPU model.

1. Merge the release candidate and verify the package jobs. Tag that main commit and push the tag.
2. The workflow creates a GitHub release with two Debian packages, two signed RPMs, the macOS archive and SHA-256 checksums. It publishes the Homebrew formula from the released archive's checksum and deploys the signed APT and RPM repositories to GitHub Pages. Keep previous packages available at their original URLs for clients with cached metadata.
3. Verify the [installation commands](install.md) on a fresh Mac or Linux environment and run `tonari --version`. Release jobs can be retried on the same tag. After publishing, later steps consume the published bytes.

The publishing repository holds `HOMEBREW_TAP_DEPLOY_KEY`, a write deploy key for `sanohiro/homebrew-tonari`, and `APT_GPG_PRIVATE_KEY`, the ASCII-armored signing key shared by APT, RPM packages and RPM metadata. The public archive key fingerprint is `881B 45BE 3366 95A0 13FD D0EB 2359 1936 B993 9E18`. Keep a separate copy of the signing key for future upgrades. Coordinate a key rotation with existing installations, then update the expected fingerprint in the workflow. Pages uses the GitHub Actions publishing source and permits version tags in the `github-pages` environment.

Before publishing, the Linux jobs run `tools/packaging/rpm-test.sh "$VERSION"`
with an isolated test key. Only the original unsigned RPMs reach the publishing job.
The tag job signs both before generating SHA256SUMS. On retries of a published tag,
it verifies the existing signed RPMs and rebuilds repository metadata from them.

## RPM の公開

Linux の各ジョブでは Debian 版と同じ実行ファイルとライセンスを使い、
一時鍵で署名したコピーを Fedora と openSUSE に導入して試験する。
タグの公開時に APT と共通の鍵で RPM 本体とリポジトリ情報に署名し、
署名後の RPM から SHA256SUMS を作る。公開済みタグの再実行では
公開済みの RPM を検証して使う。古い一覧を保持する利用者のため、
以前の RPM も元の URL に残す。
