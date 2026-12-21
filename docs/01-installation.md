# Installation

Poker Clock is a single self-contained binary. There is no account,
no cloud service and no separate database server to install:
everything lives in one SQLite file that the binary creates and
manages. This chapter covers choosing a download, installing it on
each operating system, the one-time unsigned-download click-through,
verifying what you downloaded, updating, and building from source.

Once it is installed, go to [Quick start](02-quick-start.md) for your
first game night. If you want it to start at boot or login, see
[Running as a service](04-running-as-a-service.md).

## Choosing a download

Download from
[GitHub Releases](https://github.com/slawlor/poker-clock/releases).
**Version 0.6.0** ships portable archives and checksums only.
Use an archive or build from source for that version. The installer,
GHCR and Sigstore instructions below apply to later releases that
include those assets.

| Choice | Best for | What you get |
| --- | --- | --- |
| **Native installer** (`.msi`, `.pkg`, `.deb`, `.rpm`) | Most hosts, especially an always-on machine | Binary in the platform's usual place, man page and shell completions where the platform supports them, and a service registration (Windows) or a shipped systemd unit (Linux). See [Installers](#installers). |
| **Archive** (`.tar.gz` / `.zip`) | Trying it out, a laptop you carry to the game, a machine where you cannot install system-wide | Just the binary (plus `README.md` and `LICENSE`). Extract it anywhere writable and run it. Nothing is registered with the OS. See [Archives](#archives). |
| **Docker image** | A home server, NAS or Raspberry Pi that already runs containers | The published multi-arch image on GHCR, or an image you build yourself. See [Docker](#docker). |

Whichever you choose, the program itself is identical. An archive
install can later be turned into a service with
`poker-clock service install` (see
[Running as a service](04-running-as-a-service.md)), and an installer
install can still be run by hand with `poker-clock run` (see
[Quick start](02-quick-start.md)).

> ⚠️ **All downloads are unsigned.** Signing certificates cost money
> this project doesn't spend, so Windows SmartScreen and macOS
> Gatekeeper will warn once. That warning is expected — but it is
> also exactly the warning a tampered download would produce, so
> verify the checksum first if you want to be sure the file is the
> one CI built. See
> [Verifying downloads](#verifying-downloads) and
> [Unsigned downloads: the click-through](#unsigned-downloads-the-click-through).

For the latest build of `main` rather than a release, open a
successful [CI run](https://github.com/slawlor/poker-clock/actions/workflows/ci.yml)
and download its artifact while signed in to GitHub. Unzip the
artifact first, then extract the platform archive inside it.

## Installers

Every installer is built and install-tested in CI on each pull
request. Replace `<version>` below with the release version you
downloaded (for example `0.6.0`).

| Platform | File |
| --- | --- |
| Windows x86_64 | `poker-clock-<version>-windows-x86_64.msi` |
| macOS universal (Apple silicon + Intel) | `poker-clock-<version>-macos-universal.pkg` |
| Debian/Ubuntu amd64 | `poker-clock_<version>-1_amd64.deb` |
| Debian/Ubuntu arm64 | `poker-clock_<version>-1_arm64.deb` |
| Fedora/RHEL x86_64 | `poker-clock-<version>-1.x86_64.rpm` |
| Fedora/RHEL aarch64 | `poker-clock-<version>-1.aarch64.rpm` |

### Windows (MSI)

1. Download the `.msi` and (optionally, but recommended) verify it —
   see [Verifying downloads](#verifying-downloads).
2. Double-click it. If SmartScreen appears, click **More info** →
   **Run anyway** (see
   [the click-through](#unsigned-downloads-the-click-through)).
3. Step through the installer. In the **Customize** dialog you can
   uncheck the Windows Service if you do not want it; leave it
   checked for an always-on machine.

The MSI installs per-machine to `Program Files\Poker Clock`, adds
Start Menu shortcuts (**Poker Clock** starts `run` mode;
**Poker Clock Admin** opens the admin page in your browser), adds
the install directory to the system `PATH`, and — unless you
unchecked it — registers and starts the Windows Service, firewall
rules included.

Silent install, for scripted setups:

```powershell
msiexec /i poker-clock-<version>-windows-x86_64.msi /qn
```

To skip the service in a silent install, select only the
application and PATH features:

```powershell
msiexec /i poker-clock-<version>-windows-x86_64.msi /qn ADDLOCAL=Application,PathFeature
```

Uninstalling (Settings → Apps, or `msiexec /x <file>.msi`)
deregisters the service and removes the firewall rules, but
**keeps** your config, data and logs in `%ProgramData%\Poker Clock`.
Delete that folder by hand if you want them gone too.

> ⚠️ Keeping `%ProgramData%\Poker Clock` is deliberate: it holds
> your database. Reinstalling later picks your game history back
> up. Only delete it if you are sure you no longer want that data —
> see [Data & backups](10-data-and-backups.md).

After installing, set an admin PIN before you expose the clock to
your LAN, and see [Configuration](03-configuration.md#the-admin-pin)
and [Running as a service](04-running-as-a-service.md) for service
management and where config, data and logs live.

### macOS (pkg)

1. Download the `.pkg` and (optionally, but recommended) verify it —
   see [Verifying downloads](#verifying-downloads).
2. Right-click (or Control-click) the `.pkg` and choose **Open**,
   then **Open** again in the dialog. If macOS still refuses, use
   the Privacy & Security route in
   [the click-through](#unsigned-downloads-the-click-through).
3. Step through the installer; it needs an administrator password.

The package is universal (Apple silicon + Intel). It installs the
binary to `/usr/local/bin/poker-clock`, a man page, shell
completions, and documentation in
`/usr/local/share/doc/poker-clock/`.

It does **not** register a service. Either run it by hand:

```sh
poker-clock run
```

or register one yourself — a per-user LaunchAgent that starts at
login, or a system LaunchDaemon that starts at boot:

```sh
poker-clock service install            # at login, no sudo
sudo poker-clock service install --system   # at boot
```

See [Running as a service](04-running-as-a-service.md) for which to
pick. On first service start, macOS may separately ask for
**Local Network** permission; grant it, or LAN access and the
`pokerclock.local` name will not work.

To uninstall:

```sh
sudo /usr/local/share/doc/poker-clock/uninstall.sh
```

That removes the binary and deregisters any service, but keeps
your config, data and logs. Add `--purge` to delete those too:

```sh
sudo /usr/local/share/doc/poker-clock/uninstall.sh --purge
```

> ⚠️ `--purge` deletes the database along with the config and
> logs. Back up first if there is anything in it you want to keep
> (see [Data & backups](10-data-and-backups.md)).

### Debian / Ubuntu (deb)

```sh
sudo apt install ./poker-clock_<version>-1_<arch>.deb
```

Use `<arch>` = `amd64` or `arm64` to match your machine. The
package installs the binary to `/usr/bin`, a systemd unit (shipped
but **not** auto-enabled), the conffile
`/etc/poker-clock/config.toml`, a man page, and bash/zsh/fish
completions.

To run it as a service:

```sh
sudo systemctl enable --now poker-clock
```

Or run it by hand with `poker-clock run` — see
[Quick start](02-quick-start.md). Service details, config/data/log
locations and the admin PIN are covered in
[Running as a service](04-running-as-a-service.md) and
[Configuration](03-configuration.md).

Removing the package (`sudo apt remove poker-clock`) keeps the
config and the data in `/var/lib/poker-clock`.
`sudo apt purge poker-clock` deletes them.

> ⚠️ `apt purge` deletes your database. Back up first if you want
> to keep your game history.

### Fedora / RHEL (rpm)

```sh
sudo dnf install --nogpgcheck ./poker-clock-<version>-1.<arch>.rpm
```

Use `<arch>` = `x86_64` or `aarch64`. `--nogpgcheck` is needed
because the package is unsigned. The layout is the same as the
`.deb`: binary in `/usr/bin`, a systemd unit that is shipped but
not auto-enabled, conffile `/etc/poker-clock/config.toml`, man page
and shell completions.

To run it as a service:

```sh
sudo systemctl enable --now poker-clock
```

Erasing the package (`sudo dnf remove poker-clock`) keeps your
data, and a modified conffile is saved as
`/etc/poker-clock/config.toml.rpmsave`.

## Archives

If you prefer no installer, download the archive for your machine
from [GitHub Releases](https://github.com/slawlor/poker-clock/releases),
extract it into a writable directory, and run the binary from
there.

| Platform | Architecture | File | Run from the extracted directory |
| --- | --- | --- | --- |
| Linux | x86_64 | `poker-clock-linux-x86_64.tar.gz` | `./poker-clock` |
| Linux | ARM64 | `poker-clock-linux-arm64.tar.gz` | `./poker-clock` |
| macOS | Apple silicon (arm64) | `poker-clock-macos-arm64.tar.gz` | `./poker-clock` |
| macOS | Intel (x86_64) | `poker-clock-macos-x86_64.tar.gz` | `./poker-clock` |
| Windows | x86_64 | `poker-clock-windows-x86_64.zip` | `.\poker-clock.exe` in PowerShell |

```sh
tar -xzf poker-clock-linux-x86_64.tar.gz   # Linux/macOS
./poker-clock run
```

On Windows, extract the `.zip` and run `.\poker-clock.exe run` in
PowerShell from the extracted directory.

Notes:

- Use a **writable** directory. In plain serve mode the database
  defaults to `./poker-clock.db` next to where you run it; in
  `run` mode it uses a persistent per-user location instead (see
  [Quick start](02-quick-start.md#where-your-data-lives)).
- The binaries are unsigned, so the same one-time
  [click-through](#unsigned-downloads-the-click-through) applies.
  On macOS the installed-package route avoids quarantine on the
  binary itself; an extracted archive binary may need the
  right-click → **Open** treatment on first launch.
- Nothing is added to your `PATH` and no service is registered.
  You can register one later with `poker-clock service install`
  (see [Running as a service](04-running-as-a-service.md)) — on
  Linux, put the binary somewhere stable first (for example
  `/usr/local/bin`), because a system service refuses to run a
  user-writable binary.
- To update, replace the binary with the new one. See
  [Updating](#updating).

> ⚠️ Do not run the binary from inside a directory you do not
> trust (an extracted archive someone sent you, a shared folder).
> A `poker-clock.toml` in the working directory is trusted
> wholesale — it can set the admin PIN, database path and more.
> See [Configuration](03-configuration.md#the-working-directory-trust-warning).

## Docker

Published multi-arch images (linux/amd64 + linux/arm64) are on GHCR
with every release:

```sh
docker pull ghcr.io/slawlor/poker-clock:latest   # or :<version>
```

### Docker Compose (recommended)

The repo ships a
[compose example](https://github.com/slawlor/poker-clock/blob/main/docker-compose.yml).
Save it as `docker-compose.yml`, then:

```sh
docker compose up -d
```

Open <http://localhost:3000>. As shipped, the compose file:

- binds the port to **localhost only**, so the clock is reachable
  from that machine but not the LAN;
- pins the image to a specific version tag (bump it deliberately
  per release instead of floating on `:latest`);
- stores the database on the named volume `poker-clock-data`;
- hardens the container (read-only root filesystem, all
  capabilities dropped, `no-new-privileges`, a PID limit);
- wires a healthcheck to `poker-clock healthcheck`.

For game night, when phones and TVs on your LAN need to reach it,
do **both** of these, as the file's header comments explain:

1. Set `ADMIN_PIN` (in the compose file, a `.env` file with mode
   `0600`, or your shell environment) so LAN users cannot open the
   admin pages.
2. Switch the `ports:` binding from `127.0.0.1:3000:3000` to
   `3000:3000`.

> ⚠️ Publishing on all interfaces without a PIN exposes an
> unauthenticated admin UI to the whole LAN — anyone on the network
> could register players, change payouts or finalize your
> tournament. Set the PIN first, then open the port. Note that
> `ADMIN_PIN` is visible via `docker inspect` to anyone with Docker
> access on that host.

Other compose notes, from the file itself:

- The optional host credit ledger is off unless you set
  `CREDIT_ENABLED: "1"` (see [Credit ledger](08-credit-ledger.md)).
- An optional TOML config can be mounted in (the file shows the
  volume mount and `POKER_CLOCK_CONFIG` lines to uncomment);
  environment variables still win over the config file. See
  [Configuration](03-configuration.md).
- If you change the port, use the `PORT` environment variable, not
  a `--port` flag, so the image healthcheck derives the same port.
- To build from a checkout instead of pulling, uncomment the
  `build:` line and drop the `image:` line.
- mDNS (`pokerclock.local`) is multicast and does not cross the
  default bridge network. Use the host's IP address, or on Linux
  switch to `network_mode: host` and drop the `ports:` mapping.
  See [Mobile & PWA](09-mobile-and-pwa.md).

### Plain `docker run`

**Persistent game** — use a named volume to keep the SQLite
database when you replace the container. Repeat the run command
with the same volume to reopen the game:

```sh
docker run --rm --name poker-clock -p 3000:3000 \
  -v poker-clock-data:/data ghcr.io/slawlor/poker-clock:latest
```

**Ephemeral game** — use an in-memory database for a demo or a
one-off game:

```sh
docker run --rm -p 3000:3000 ghcr.io/slawlor/poker-clock:latest --ephemeral
```

> ⚠️ With `--ephemeral`, all records disappear when the process
> exits. Export any results you want to keep before stopping it
> (see [Data & backups](10-data-and-backups.md)).

Open <http://localhost:3000>. The examples above publish the port
on all host interfaces for LAN access. Set `ADMIN_PIN` in your
shell and pass `-e ADMIN_PIN` before the image name to protect the
admin pages. The optional host credit module is off unless you
pass `-e CREDIT_ENABLED=1` (or append `--credit` after the image
name). For access from the host alone, use
`-p 127.0.0.1:3000:3000`.

The container runs as UID/GID `10001:10001` with working directory
`/data`, and the default database file is `/data/poker-clock.db`.
To use a host directory instead of a named volume, replace the
volume argument with `-v "/absolute/path/to/game:/data"`, make the
directory writable by that user (`sudo chown -R 10001:10001 <dir>`
— don't `chmod 777`), and mount the whole directory so SQLite can
create its WAL and shared-memory files. With no mount at all, the
database lives in the container's writable layer and disappears
when the container is removed.

> ⚠️ Back up the volume (or host directory), not just the image.
> The database, the PIN secret and any TLS material all live in
> `/data`. See [Data & backups](10-data-and-backups.md).

### Build the image yourself

From a checkout of the repo:

```sh
docker build -t poker-clock .
```

Then use `poker-clock` as the image name in the `docker run`
commands above.

## Unsigned downloads: the click-through

Signing certificates cost money this project doesn't spend, so the
downloads are unsigned and your OS will warn once. The checksum and
signature check in the next section is the stronger guarantee
anyway — do that first if you want certainty, then click through.

**Windows SmartScreen:**

1. Run the `.msi` (or `poker-clock.exe` from the archive).
2. At "Windows protected your PC", click **More info**.
3. Click **Run anyway**.

**macOS Gatekeeper:**

1. Right-click (or Control-click) the `.pkg` and choose **Open**.
2. Click **Open** again in the dialog.
3. If macOS still refuses ("cannot be opened because the developer
   cannot be verified", with no Open button), go to
   **System Settings → Privacy & Security**, scroll to the
   blocked-installer message, click **Open Anyway**, then re-open
   the `.pkg`.

The installed binary itself is not quarantined once the package
installs. On first service start macOS may separately ask for
**Local Network** permission, which LAN access and
`pokerclock.local` need.

## Verifying downloads

Every release ships `SHA256SUMS` covering all artifacts, plus
`SHA256SUMS.sigstore.json`: a keyless
[Sigstore](https://www.sigstore.dev/) signature proving the
checksums were produced by this repo's GitHub Actions release
workflow. No signing keys exist to steal.

1. Download `SHA256SUMS` (and `SHA256SUMS.sigstore.json`) from the
   same release as your installer or archive, into the same
   directory.
2. Check the checksum of the file you downloaded:

   ```sh
   sha256sum --check --ignore-missing SHA256SUMS
   ```

   `--ignore-missing` skips the artifacts you didn't download.
   Every file it does check must report `OK`.

   > ⚠️ If a checksum reports `FAILED`, do not run the file.
   > Delete it and download again from the official release page.
   > A mismatch means the file is corrupted or is not the file CI
   > built.

3. For the stronger guarantee, verify the signature on
   `SHA256SUMS` itself. With
   [cosign](https://github.com/sigstore/cosign) installed:

   ```sh
   cosign verify-blob \
     --bundle SHA256SUMS.sigstore.json \
     --certificate-identity-regexp 'https://github.com/slawlor/poker-clock/\.github/workflows/ci\.yml@refs/tags/v.*' \
     --certificate-oidc-issuer https://token.actions.githubusercontent.com \
     SHA256SUMS
   ```

   Match the tag in the identity regexp to the release you
   downloaded — `v.*` accepts any release tag.

The GHCR image is signed the same way, by manifest digest:

```sh
cosign verify \
  --certificate-identity-regexp 'https://github.com/slawlor/poker-clock/\.github/workflows/ci\.yml@refs/tags/v.*' \
  --certificate-oidc-issuer https://token.actions.githubusercontent.com \
  ghcr.io/slawlor/poker-clock:<version>
```

## Updating

Once a day at most, the server checks whether a newer release
exists and shows a dismissible banner in Admin linking to it.
Nothing is downloaded or installed automatically — updating is
always a step you take. To turn the check off entirely, see
[Configuration](03-configuration.md#update-check).

Before updating, take a backup (see
[Data & backups](10-data-and-backups.md)). Databases from older
versions are upgraded in place on startup, so your existing
profiles, tournaments and results carry over — but a backup means
you can always go back.

How you update depends on how you installed:

- **Archive:** download the new archive, verify it, and replace
  the old binary with the new one. Keep using the same database
  file (same directory, or the same `--database-path` /
  `DATABASE_PATH`).
- **Installer:** download the new installer and run it over the
  existing install. Your config, data and logs are kept. On
  Windows, re-running the MSI also re-registers the service; on
  Debian/Ubuntu and Fedora/RHEL, upgrade with the same
  `apt install` / `dnf install --nogpgcheck` command you used to
  install.
- **Service registered by hand:** replace the binary, then re-run
  `poker-clock service install`. Re-running install after
  replacing the binary is the upgrade path: it updates the
  registration and restarts the service, and it never overwrites
  an existing config. See
  [Running as a service](04-running-as-a-service.md).
- **Docker:** pull the new image and recreate the container,
  keeping the same volume:

  ```sh
  docker pull ghcr.io/slawlor/poker-clock:<version>
  ```

  With Compose, bump the pinned version tag in
  `docker-compose.yml` deliberately, then `docker compose up -d`
  again. Pinning a version (rather than floating on `:latest`)
  means an update happens when you choose it, not whenever the
  container happens to restart. `:latest` only ever moves forward
  to a newer release, and an existing release is never
  overwritten.

Check what you are running at any time with:

```sh
poker-clock version
```

## Package managers

Ready-to-publish Homebrew, winget and Scoop manifests live in the
repo's
[`packaging/`](https://github.com/slawlor/poker-clock/blob/main/packaging/README.md)
directory, reviewed alongside the code. **They are not published
yet**: each channel needs a one-time manual step by the repo owner
(creating the Homebrew tap repo, submitting the winget manifest,
creating the Scoop bucket) and the hash placeholders in the
manifests must be filled in from a release's `SHA256SUMS` first.

So for now, use an installer, an archive, or Docker as above. Do
not follow `brew install` / `winget install` / `scoop install`
instructions you may find in the manifest files — they describe
what users will run once the channels are published.

## Build from source

You need a Rust toolchain. `Cargo.toml` declares
`rust-version = "1.100.0"`, the version CI builds with. From a
checkout:

```sh
cargo run --release
# or: cargo build --release && ./target/release/poker-clock
```

Then open <http://localhost:3000>, or run
`./target/release/poker-clock run` for the game-night mode in
[Quick start](02-quick-start.md). On game night:

- TV / big screen: `http://<host>:3000/clock/<tournament-id>`
- Your phone: `http://<host>:3000/admin` → tournament → control room

---
[← Manual home](README.md) · [Next: Quick start](02-quick-start.md)
