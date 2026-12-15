# Releasing Hanji

Status: Current

Hanji releases are distributed through GitHub Releases. The release source is an annotated Git tag, the release notes come from `CHANGELOG.md`, and the macOS download artifact is a DMG built by GitHub Actions.

## Versioning

Use `MAJOR.MINOR.PATCH` tags with a `v` prefix, such as `v0.1.0`.

While Hanji is in `0.x`, minor versions may include meaningful product, file-format, or plugin-contract changes. Patch versions should stay limited to bug fixes, compatibility fixes, and packaging corrections.

Use prerelease tags such as `v0.2.0-alpha.1` only when a build should be shared for testing without becoming the default stable release.

## Changelog

Keep `CHANGELOG.md` as the human-edited release source, using the Keep a Changelog structure. Every released version needs a section like this:

```md
## [0.1.0] - 2026-07-02
```

Use the standard change groups: `Added`, `Changed`, `Deprecated`, `Removed`, `Fixed`, and `Security`.

The GitHub Actions workflow extracts that section into `release-notes.md`. Use that file as the GitHub Release body when publishing the release manually.

## Local Package

Run the same checks the release workflow runs:

```sh
make test
make check-app
make check-licenses
make package-macos
```

For example, an Apple Silicon build of version 0.1.0 produces the following files.

```text
dist/Hanji-0.1.0-macos-arm64.dmg
dist/Hanji-0.1.0-macos-arm64.dmg.sha256
```

The architecture suffix follows the build machine. Apple Silicon builds use `macos-arm64`; Intel builds use `macos-x86_64`.

## Distribution Licenses

Run `make check-licenses` on macOS to test the collector and preview
`target/licenses/THIRD-PARTY-NOTICES.txt`. The [generator](../../scripts/licenses/generate.py)
uses Python 3, Cargo and the locked dependency graph for the host architecture.
It follows normal dependencies of the desktop app, including procedural macros.
This conservative inventory can include packages that the linker removes.
Cargo may fetch missing packages. Once cached, the check also works with
`CARGO_NET_OFFLINE=true`.

`make package-macos` generates a fresh copy for the binary's architecture.
Before signing, it installs the repository's [LICENSE](../../LICENSE) and
`THIRD-PARTY-NOTICES.txt` in `Hanji.app/Contents/Resources`. It mounts the
finished DMG read-only, verifies the signature and compares both files with
their originals before writing the checksum. In Finder, choose **Show Package
Contents** on the installed app to read them.

When dependencies change, review the selected terms, attribution and source
links. The collector checks for recognizable license text and preserves upstream
notices. It cannot assess every source header, generated file or bundled asset.

- If an archive omits its terms, check the upstream revision and add a
  [version-specific supplement](../../scripts/licenses/supplements.py). Preserve
  project-specific credits and any additional terms. The shared texts include
  [Apache 2.0](https://www.apache.org/licenses/LICENSE-2.0.txt),
  [CC0 1.0](https://creativecommons.org/publicdomain/zero/1.0/legalcode.txt)
  and the [MIT permission and disclaimer](https://opensource.org/license/mit).
- For MPL-covered code, verify that the linked archive contains the exact
  distributed source. The current notice points to unmodified `option-ext`.
  Supply matching source and update the notice if using a modified version.
- Review assets and code added outside the Cargo dependency graph separately.

## GitHub Release

Create and push an annotated tag:

```sh
git tag -a v0.1.0 -m "Release Hanji 0.1.0"
git push origin v0.1.0
```

Pushing a `v*.*.*` tag starts `.github/workflows/release.yml`. The workflow:

- checks out the tag,
- validates that the tag version matches `Cargo.toml`,
- runs Rust tests and the GPUI app check,
- builds a macOS DMG and checks its signature and license files,
- writes a SHA-256 checksum file,
- uploads the DMG, checksum, and `release-notes.md` as a workflow artifact.

After the workflow succeeds:

1. Download the `Hanji-<version>-macos` artifact from the workflow run.
2. Open GitHub Releases and draft a new release for the existing tag.
3. Use `Hanji <version>` as the release title.
4. Paste `release-notes.md` into the release body.
5. Upload the DMG and `.sha256` files.
6. Publish the release manually.

## Signing

The packaging script ad-hoc signs the app bundle when `CODESIGN_IDENTITY` is not provided. This keeps the app bundle internally consistent, but it does not identify Hanji as a trusted developer build.

The packaging script can Developer ID sign the app when `CODESIGN_IDENTITY` is provided. It does not yet import certificates or notarize the DMG in CI.

Before linking a public website download to the DMG, add Developer ID signing and notarization to the release workflow.
