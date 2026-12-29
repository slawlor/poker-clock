# Installation

Poker Clock is a single self-contained binary backed by one SQLite file. No account, cloud service, or separate database server is required.

After installing, continue to [Quick start](02-quick-start.md) for your first game night, or [Running as a service](04-running-as-a-service.md) for automatic startup.

## Choosing a download

Download releases from [GitHub Releases](https://github.com/slawlor/poker-clock/releases). Each release provides native installers, portable archives, a multi-architecture Docker image, and Sigstore-signed checksums.

| Option | Best for | What you get |
| --- | --- | --- |
| **Native installer** (`.msi`, `.pkg`, `.deb`, `.rpm`) | Always-on machines and standard installs | Binary in the OS standard path, man page and shell completions (Linux/macOS), and service support. |
| **Archive** (`.tar.gz`, `.zip`) | Trying it out or portable laptop runs | Standalone binary with no OS registration. Extract anywhere writable and run. |
| **Docker image** | Home servers, NAS, Raspberry Pi | Published multi-arch GHCR image (`amd64` / `arm64`), or build locally. |

Every package ships the same binary. An archive install can register a service later via `poker-clock service install`, and an installed binary can still be run on demand with `poker-clock run`.

> **Warning:** All downloads are unsigned, so Windows SmartScreen and macOS Gatekeeper show a one-time prompt. Verify `SHA256SUMS` first (see [Verifying downloads](#verifying-downloads)), then follow [Unsigned downloads: the click-through](#unsigned-downloads-the-click-through).

For the latest `main` build, download an artifact from a passing [CI run](https://github.com/slawlor/poker-clock/actions/workflows/ci.yml) while signed in to GitHub, unzip it, and extract the platform archive inside.

## Installers

Replace `<version>` with the release version you downloaded.

| Platform | File |
| --- | --- |
| Windows x86_64 | `poker-clock-<version>-windows-x86_64.msi` |
| macOS universal (Apple silicon + Intel) | `poker-clock-<version>-macos-universal.pkg` |
| Debian / Ubuntu amd64 | `poker-clock_<version>-1_amd64.deb` |
| Debian / Ubuntu arm64 | `poker-clock_<version>-1_arm64.deb` |
| Fedora / RHEL x86_64 | `poker-clock-<version>-1.x86_64.rpm` |
| Fedora / RHEL aarch64 | `poker-clock-<version>-1.aarch64.rpm` |

### Windows (MSI)

1. Download and verify the `.msi`.
2. Double-click it (at SmartScreen, click **More info → Run anyway**).
3. Step through the wizard. Uncheck the Windows Service under **Customize** if you do not want it running in the background.

The MSI installs to `Program Files\Poker Clock`, adds it to `PATH`, adds Start Menu shortcuts (**Poker Clock** runs `run` mode; **Poker Clock Admin** opens the browser), and registers/starts the Windows Service with firewall rules.

Silent install:

```powershell
msiexec /i poker-clock-<version>-windows-x86_64.msi /qn
# Without the Windows Service:
msiexec /i poker-clock-<version>-windows-x86_64.msi /qn ADDLOCAL=Application,PathFeature
```

Uninstalling removes the service and firewall rules, while keeping your config, database, and logs in `%ProgramData%\Poker Clock`. Delete that folder only if you no longer need your game history.

Set an admin PIN before exposing the server to your LAN: see [The admin PIN](03-configuration.md#the-admin-pin).

### macOS / Linux (Homebrew — recommended on macOS)

Installing via Homebrew avoids macOS Gatekeeper prompts:

```sh
brew install slawlor/poker-clock/poker-clock
```

Upgrade later with `brew upgrade poker-clock`.

### macOS (pkg)

1. Download and verify the `.pkg`.
2. Open the `.pkg`. On macOS 15 (Sequoia) and later, Gatekeeper will show a warning that the package could not be verified free of malware with only **Done** and **Move to Trash** — click **Done**, then open **System Settings → Privacy & Security**, scroll to **Security**, click **Open Anyway**, and confirm. (On older macOS versions, Right-click → **Open** → **Open** works directly.)
3. Complete the installer (requires an administrator password).

Alternatively, install from Terminal without the Gatekeeper dialog:

```sh
sudo installer -pkg ~/Downloads/poker-clock-<version>-macos-universal.pkg -target /
```

Or clear the download quarantine attribute and launch the GUI installer:

```sh
xattr -d com.apple.quarantine ~/Downloads/poker-clock-<version>-macos-universal.pkg
open ~/Downloads/poker-clock-<version>-macos-universal.pkg
```

Installs the universal binary to `/usr/local/bin/poker-clock`, plus man page, shell completions, and docs under `/usr/local/share/doc/poker-clock/`. It does not register a service automatically:

```sh
poker-clock run                                 # run on demand
poker-clock service install                     # start at login (LaunchAgent)
sudo poker-clock service install --system       # start at boot (LaunchDaemon)
```

Grant macOS **Local Network** permission if prompted so LAN access and `pokerclock.local` work.

Uninstall:

```sh
sudo /usr/local/share/doc/poker-clock/uninstall.sh          # keeps config/data/logs
sudo /usr/local/share/doc/poker-clock/uninstall.sh --purge  # also deletes config/data/logs
```

> **Warning:** `--purge` deletes your database. Back up first if you want to keep your records.

### Debian / Ubuntu (deb)

```sh
sudo apt install ./poker-clock_<version>-1_<arch>.deb
sudo systemctl enable --now poker-clock   # optional: run as a service
```

Installs `/usr/bin/poker-clock`, a systemd unit (disabled by default), `/etc/poker-clock/config.toml`, man page, and bash/zsh/fish completions. `apt remove` keeps config and `/var/lib/poker-clock`; `apt purge` deletes both.

### Fedora / RHEL (rpm)

```sh
sudo dnf install --nogpgcheck ./poker-clock-<version>-1.<arch>.rpm
sudo systemctl enable --now poker-clock   # optional: run as a service
```

Same layout as the `.deb`. `--nogpgcheck` is required because the RPM is unsigned. `dnf remove` keeps data and saves modified config as `.rpmsave`.

## Archives

Extract into a writable directory and run the binary directly:

| Platform | Architecture | File | Command |
| --- | --- | --- | --- |
| Linux | x86_64 / ARM64 | `poker-clock-linux-<arch>.tar.gz` | `./poker-clock run` |
| macOS | arm64 / x86_64 | `poker-clock-macos-<arch>.tar.gz` | `./poker-clock run` |
| Windows | x86_64 | `poker-clock-windows-x86_64.zip` | `.\poker-clock.exe run` |

- `serve` mode defaults to `./poker-clock.db`; `run` mode uses a persistent per-user location (see [Where your data lives](02-quick-start.md#where-your-data-lives)).
- Nothing is added to `PATH` or registered as a service. To register a service later, place the binary in a stable directory (such as `/usr/local/bin` on Linux) and run `poker-clock service install`.

> **Warning:** Only run the binary in directories you trust. A `./poker-clock.toml` in the working directory is loaded automatically. See [The working-directory trust warning](03-configuration.md#the-working-directory-trust-warning).

## Docker

Multi-arch images (`linux/amd64`, `linux/arm64`) are published to GHCR:

```sh
docker pull ghcr.io/slawlor/poker-clock:latest   # or :<version>
```

### Docker Compose (recommended)

Download [`docker-compose.yml`](https://github.com/slawlor/poker-clock/blob/main/docker-compose.yml) and start it:

```sh
docker compose up -d
```

By default, the compose file binds `127.0.0.1:3000:3000` (localhost only), pins a release tag, stores data in the `poker-clock-data` volume, runs read-only with dropped capabilities, and wires `poker-clock healthcheck`.

For LAN access on game night:

1. Set `ADMIN_PIN` (in `.env` mode `0600` or your shell environment). Note that `ADMIN_PIN` is visible via `docker inspect` to users with Docker access.
2. Change `ports:` from `127.0.0.1:3000:3000` to `3000:3000` (and uncomment `3001:3001` if using `--tls`).

> **Warning:** Never publish port `3000` on all interfaces without setting `ADMIN_PIN` first.

Notes:

- Set `CREDIT_ENABLED: "1"` to enable the optional host credit ledger.
- Change the container port via the `PORT` env var (not `--port`) so `HEALTHCHECK` matches.
- mDNS (`pokerclock.local`) does not cross bridge networks. Use the host IP, or `network_mode: host` on Linux.

### Plain `docker run`

```sh
# Persistent game (named volume)
docker run --rm --name poker-clock -p 3000:3000 \
  -e ADMIN_PIN -v poker-clock-data:/data \
  ghcr.io/slawlor/poker-clock:latest

# Ephemeral demo (in-memory DB, discarded on exit)
docker run --rm -p 3000:3000 ghcr.io/slawlor/poker-clock:latest --ephemeral
```

The container runs as UID/GID `10001:10001` with `/data/poker-clock.db`. To bind-mount a host folder instead of a named volume, pass `-v "/abs/path:/data"` after running `sudo chown -R 10001:10001 /abs/path` (mount the whole directory so SQLite can create WAL sidecars). Back up `/data` — it holds the database, PIN secret, and TLS files.

### Build the image yourself

```sh
docker build -t poker-clock .
```

## Unsigned downloads: the click-through

- **Windows SmartScreen:** Click **More info → Run anyway**.
- **macOS Gatekeeper:** Double-click the `.pkg` (or binary), click **Done** on the malware-verification warning (not **Move to Trash**), then go to **System Settings → Privacy & Security → Security** and click **Open Anyway**. From Terminal, you can also clear the quarantine flag with `xattr -d com.apple.quarantine <file>` (or install a `.pkg` directly via `sudo installer -pkg <file> -target /`).

## Verifying downloads

Each release includes `SHA256SUMS` and a keyless Sigstore signature (`SHA256SUMS.sigstore.json`).

1. Download `SHA256SUMS` (and `SHA256SUMS.sigstore.json`) next to your artifact.
2. Verify the file hash:

   ```sh
   sha256sum --check --ignore-missing SHA256SUMS
   ```

   > **Warning:** If verification reports `FAILED`, delete the file and re-download from the official release page.

3. Optionally verify the signature with [cosign](https://github.com/sigstore/cosign):

   ```sh
   cosign verify-blob \
     --bundle SHA256SUMS.sigstore.json \
     --certificate-identity-regexp 'https://github.com/slawlor/poker-clock/\.github/workflows/ci\.yml@refs/tags/v.*' \
     --certificate-oidc-issuer https://token.actions.githubusercontent.com \
     SHA256SUMS
   ```

Verify the GHCR image the same way:

```sh
cosign verify \
  --certificate-identity-regexp 'https://github.com/slawlor/poker-clock/\.github/workflows/ci\.yml@refs/tags/v.*' \
  --certificate-oidc-issuer https://token.actions.githubusercontent.com \
  ghcr.io/slawlor/poker-clock:<version>
```

## Updating

Admin checks GitHub Releases at most once a day and shows a dismissible banner when a newer version is available. Nothing downloads automatically. To disable checks, see [Update check](03-configuration.md#update-check).

Take a backup first (`poker-clock backup`), then update:

- **Archive:** Replace the binary and keep using the same database path.
- **Installer:** Run the new `.msi`, `.pkg`, `.deb`, or `.rpm` over the existing install; config and data are preserved.
- **Manual service:** Replace the binary, then re-run `poker-clock service install` (keeps your config and restarts the service).
- **Docker:** Pull the new tag (or bump the tag in `docker-compose.yml`) and recreate the container against the same volume.

Check the installed version with `poker-clock version`.

## Package managers

Manifest templates for Homebrew, winget, and Scoop live in [`packaging/`](https://github.com/slawlor/poker-clock/blob/main/packaging/README.md) but are **not published to those channels yet**. Use an installer, archive, or Docker image for now.

## Build from source

Requires Rust `1.100.1` (matching `Cargo.toml`):

```sh
cargo run --release
# or: cargo build --release && ./target/release/poker-clock run
```

---
[← Manual home](README.md) · [Next: Quick start](02-quick-start.md)
