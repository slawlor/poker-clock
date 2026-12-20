# Package-manager manifests

Ready-to-publish manifests for the free distribution channels.
They live here so they are reviewed with the code; each channel
needs a one-time manual step by the repo owner, then a small
version/hash bump per release. All hashes come from the release's
`SHA256SUMS` file (itself signed — see "Verifying downloads" in
the top-level README). Replace every `REPLACE_WITH_...`
placeholder before publishing; CI parse-checks these files but
cannot fill the hashes in.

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
directory layout `microsoft/winget-pkgs` expects, pointing at the
release MSI (`poker-clock-<version>-windows-x86_64.msi`).

Per release (including the first): copy the directory to the new
version, bump `PackageVersion` in all three files, update
`InstallerUrl`, fill `InstallerSha256` from `SHA256SUMS`, then
open a PR against `microsoft/winget-pkgs` adding that directory
(or use `wingetcreate submit`). Users then:

```powershell
winget install SeanLawlor.PokerClock
```

The MSI is unsigned; winget installs it without a SmartScreen
prompt because it verifies the download against the manifest
hash.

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
