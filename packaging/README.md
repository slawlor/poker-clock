# Package-manager manifests

CI renders the `.in` templates with the SHA-256 digests from the same
build. Download the `distribution-manifests` artifact from the successful
**release tag** run. PR and branch runs have their own builds and hashes.
Only use the tag run for publication.

To reproduce the manifests from a release, check out its tag, verify the
Sigstore signature on `SHA256SUMS` as described in the README, then run

```sh
python3 .github/check-supply-chain.py --checksums SHA256SUMS
```

The output is under `target/distribution/`. Verify the published archives
against the signed checksums before submitting to external channels.
These submissions remain separate from the GitHub release.

## Homebrew (macOS/Linux)

`homebrew/poker-clock.rb` — installs the release tarball binary.

One-time: create a GitHub repo named `homebrew-poker-clock` and
copy the formula to `Formula/poker-clock.rb` in it. Users then:

```sh
brew tap slawlor/poker-clock
brew install poker-clock
```

Per release, replace the tap copy with the generated formula.

## winget (Windows)

The rendered output lands in
`target/distribution/winget/manifests/s/SeanLawlor/PokerClock/<version>/`
— the exact directory layout `microsoft/winget-pkgs` expects, using
the Windows archive. The templates in `winget/` carry `@VERSION@`
placeholders; CI substitutes the Cargo.toml version when rendering,
so a release bump never edits them.

Validate the generated directory with WinGet and submit it to
`microsoft/winget-pkgs` or use `wingetcreate submit`. Users then run

```powershell
winget install SeanLawlor.PokerClock
```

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
