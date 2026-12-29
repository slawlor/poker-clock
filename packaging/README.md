# Package-manager manifests

CI renders the `.in` templates using SHA-256 digests from the same build. Download the `distribution-manifests` artifact from a passing **release tag** run (never from a PR or branch run).

To reproduce locally from a release tag, verify `SHA256SUMS.sigstore.json` with `cosign` (see [Installation](../docs/01-installation.md#verifying-downloads)), then run:

```sh
python3 .github/check-supply-chain.py --checksums SHA256SUMS
```

Rendered files land under `target/distribution/`.

## Homebrew (macOS / Linux)

`homebrew/poker-clock.rb` installs the release tarball binary via the [`slawlor/homebrew-poker-clock`](https://github.com/slawlor/homebrew-poker-clock) tap:

```sh
brew install slawlor/poker-clock/poker-clock
```

On every release tag (`v*`), the `homebrew-publish` job in `.github/workflows/ci.yml` automatically updates `Formula/poker-clock.rb` in `slawlor/homebrew-poker-clock` using the `HOMEBREW_TAP_TOKEN` repository secret (a fine-grained PAT with `Contents: Read and write` on `slawlor/homebrew-poker-clock`).

## winget (Windows)

Rendered manifests land at `target/distribution/winget/manifests/s/SeanLawlor/PokerClock/<version>/` (using `@VERSION@` from `Cargo.toml`). Validate with `winget validate` and submit to `microsoft/winget-pkgs` (or via `wingetcreate submit`):

```powershell
winget install SeanLawlor.PokerClock
```

## Scoop (Windows)

`scoop/poker-clock.json` installs the Windows zip with `checkver` and `autoupdate` wired to `SHA256SUMS`. One-time setup: create a `scoop-poker-clock` bucket repo and place the file at `bucket/poker-clock.json`:

```powershell
scoop bucket add poker-clock https://github.com/slawlor/scoop-poker-clock
scoop install poker-clock
```
