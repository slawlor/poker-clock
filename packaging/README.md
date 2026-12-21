# Package-manager manifests

The v0.6.0 manifests use the five published archives. The Windows
manifests both use the portable zip. No MSI was published for that
version. The external channels require separate publication by the owner.

For each release, download the archives and verify them against
`SHA256SUMS`. Verify the signature too when a Sigstore bundle is
available. Update the URLs, versions and hashes together.

## Homebrew (macOS/Linux)

`homebrew/poker-clock.rb` — installs the release tarball binary.

One-time: create a GitHub repo named `homebrew-poker-clock` and
copy the formula to `Formula/poker-clock.rb` in it. Users then:

```sh
brew tap slawlor/poker-clock
brew install poker-clock
```

Per release: bump `version` and the four `sha256` values in the
tap copy (and keep this copy in step).

## winget (Windows)

`winget/manifests/s/SeanLawlor/PokerClock/<version>/` — the exact
directory layout `microsoft/winget-pkgs` expects, using the Windows archive.

Per release (including the first): copy the directory to the new
version, bump `PackageVersion` in all three files, update
`InstallerUrl`, fill `InstallerSha256` from `SHA256SUMS`, then
open a PR against `microsoft/winget-pkgs` adding that directory
(or use `wingetcreate submit`). Users then:

```powershell
winget install SeanLawlor.PokerClock
```

For a future native installer, use the published MSI URL and digest,
switch from zip to WiX and remove the nested portable installer fields.
Validate the resulting manifest with winget before submission.

## Scoop (Windows)

`scoop/poker-clock.json` — installs the Windows zip; `checkver`
+ `autoupdate` let Scoop track new GitHub releases, with the hash
read from the release `SHA256SUMS`.

One-time: create a bucket repo (e.g. `scoop-poker-clock`) with
this file at `bucket/poker-clock.json`, hash filled in. Users
then:

```powershell
scoop bucket add poker-clock https://github.com/slawlor/scoop-poker-clock
scoop install poker-clock
```
