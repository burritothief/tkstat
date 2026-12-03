# Release artifacts

## Select the version and platform

A release tag has the form `v<version>`. The version must match the package version in [Cargo.toml](../Cargo.toml). Build each archive on its target platform with `cargo build --release --locked`.

| Platform label | Archive suffix | Executable at the archive root |
| --- | --- | --- |
| `linux-x86_64` | `.tar.gz` | `tkstat` |
| `macos-arm64` | `.tar.gz` | `tkstat` |
| `windows-x86_64` | `.zip` | `tkstat.exe` |

Name each archive `tkstat-<tag>-<platform><suffix>`. For example, the Linux archive for tag `v0.4.4` is `tkstat-v0.4.4-linux-x86_64.tar.gz`. A pull request that changes the release workflow or its archive test uses `preview` in place of the tag.

## Verify the files users download

1. Run the test suite with all features and the locked dependency versions.
2. Extract each archive in a temporary directory on its target platform. Run the extracted binary with `--version`.
3. Use that binary to read the synthetic Claude fixture into a new database. The UTC JSON report must contain one request, 36 tokens, and a positive cost. This check also exercises the bundled catalog.
4. Generate `SHA256SUMS` for the three archives. Use archive basenames in the manifest. Copy the archives and manifest to a clean directory. Verify all three checksums there.
5. For a matching release tag, publish the verified archives and manifest to GitHub Releases. A pull request produces preview artifacts for review.

Use the [release workflow](../.github/workflows/release.yml) to check job order and target platforms. The [archive test](../scripts/check_release_archive.py) exercises the executable that ships to users.
