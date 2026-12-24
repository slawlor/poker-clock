#!/usr/bin/env python3
"""Supply-chain housekeeping checks that CI enforces.

Run by the audit job (push/PR/weekly schedule, so expiry is caught
even with no commits) and by the distribution job. Fails when:

* an ignored RUSTSEC advisory in .cargo/audit.toml has no
  ``Review-by: YYYY-MM-DD`` date, or that date has passed, or the
  lockfile already contains the fixed crate version (the ignore is
  then obsolete and must be removed, not carried forever);
* the hand-pinned tools/images in ci.yml pass their
  ``Pins-review-by: YYYY-MM-DD`` date (nfpm, cargo-wix, cosign,
  cargo-audit, node, fedora digest, runner labels: Dependabot does
  not bump any of those);
* a package-manager manifest's version disagrees with Cargo.toml;
* ci.yml regresses on the pinned-tool rules: unpinned cargo-audit,
  a floating fedora tag, or a checkout that persists credentials.

With --checksums, render manifests using the build digests and validate the output.
"""

import argparse
import datetime
import json
import pathlib
import re
import sys

ROOT = pathlib.Path(__file__).resolve().parent.parent
TODAY = datetime.date.today()
errors = []
warnings = []


def read(rel):
    return (ROOT / rel).read_text()


def check_review_by(text, label, source):
    match = re.search(rf"{label}:\s*(\d{{4}}-\d{{2}}-\d{{2}})", text)
    if not match:
        errors.append(f"{source}: missing '{label}: YYYY-MM-DD' date")
        return
    due = datetime.date.fromisoformat(match.group(1))
    if TODAY > due:
        errors.append(
            f"{source}: {label} {due} has passed; review and bump the date"
        )
    elif (due - TODAY).days <= 21:
        warnings.append(f"{source}: {label} {due} is within 21 days")


def lockfile_version(crate):
    lock = read("Cargo.lock")
    match = re.search(
        rf'\[\[package\]\]\nname = "{re.escape(crate)}"\nversion = "([^"]+)"',
        lock,
    )
    return match.group(1) if match else None


def version_tuple(version):
    return tuple(int(p) for p in re.split(r"[.-]", version) if p.isdigit())


# --- RUSTSEC ignores: expiry + obsolescence -------------------------
audit_toml = read(".cargo/audit.toml")
ignored = re.findall(r'"(RUSTSEC-\d{4}-\d+)"', audit_toml)
if ignored:
    check_review_by(audit_toml, "Review-by", ".cargo/audit.toml")
# Fixed versions per advisory: if the lockfile reaches one, the
# ignore must go so `cargo audit --deny warnings` guards it again.
FIXED_IN = {"RUSTSEC-2026-0459": [("rusqlite", (0, 41)), ("libsqlite3-sys", (0, 39))]}
for advisory in ignored:
    for crate, fixed in FIXED_IN.get(advisory, []):
        locked = lockfile_version(crate)
        if locked and version_tuple(locked)[: len(fixed)] >= fixed:
            errors.append(
                f"{advisory}: {crate} {locked} already contains the fix; "
                "remove the ignore from .cargo/audit.toml and SECURITY.md"
            )

# --- Hand pins in ci.yml --------------------------------------------
ci = read(".github/workflows/ci.yml")
check_review_by(ci, "Pins-review-by", ".github/workflows/ci.yml")
if not re.search(r"tool:\s*cargo-audit@\d+\.\d+\.\d+", ci):
    errors.append("ci.yml: cargo-audit must be pinned as cargo-audit@<version>")
if "fedora:latest" in ci or not re.search(r"fedora:\d+@sha256:[0-9a-f]{64}", ci):
    errors.append("ci.yml: fedora test image must be pinned by digest")
checkouts = ci.count("uses: actions/checkout@")
persisted_off = ci.count("persist-credentials: false")
if persisted_off < checkouts:
    errors.append(
        f"ci.yml: {checkouts} checkouts but only {persisted_off} with "
        "persist-credentials: false"
    )

# --- Manifest versions match Cargo.toml -----------------------------
cargo_version = re.search(r'^version = "([^"]+)"', read("Cargo.toml"), re.M).group(1)

if lockfile_version("poker-clock") != cargo_version:
    errors.append("Cargo.lock version mismatch")
if f"image: ghcr.io/slawlor/poker-clock:{cargo_version}\n" not in read("docker-compose.yml"):
    errors.append("Compose image version mismatch")

parser = argparse.ArgumentParser()
parser.add_argument("--checksums", type=pathlib.Path, help="render manifests using SHA256SUMS")
args = parser.parse_args()
digests = {}
if args.checksums:
    for line in args.checksums.read_text().splitlines():
        digest, name = line.split()
        name = name.lstrip("*")
        if name in digests or not re.fullmatch(r"[0-9a-fA-F]{64}", digest):
            sys.exit(f"Duplicate or invalid digest for {name}")
        digests[name] = digest.lower()

# A tag rebuilds archives, so PR build hashes cannot be reused for release.
# Pair each template slot with the archive named in its download URL.
outputs = {}


def manifest(path, slots=0, out=None):
    # Templates carry @VERSION@; Cargo.toml is the single source of
    # truth and rendering substitutes it, so a version bump never
    # edits a template. A hardcoded version in a template is an error.
    text = read("packaging/" + path + ".in")
    if re.search(r"\b\d+\.\d+\.\d+\b", text.replace("ManifestVersion: 1.6.0", "")):
        sys.exit(f"{path}: hardcoded version; use @VERSION@ (Cargo.toml is authoritative)")
    text = text.replace("@VERSION@", cargo_version)
    names = re.findall(r'/releases/download/v(?:#\{version\}|' + re.escape(cargo_version)
                       + r')/(poker-clock-[\w-]+\.(?:tar\.gz|zip))"', text)
    if len(set(names)) != slots or len(names) != slots or text.count("@SHA256@") != slots:
        sys.exit(f"{path}: expected {slots} versioned archive URLs and checksum slots")
    if args.checksums:
        for name in names:
            if name not in digests:
                sys.exit(f"{path}: missing checksum for {name}")
            text = text.replace("@SHA256@", digests[name], 1)
        outputs[out or path] = text
    return text


homebrew = manifest("homebrew/poker-clock.rb", 4)
match = re.search(r'^\s*version "([^"]+)"', homebrew, re.M)
if not match or match.group(1) != cargo_version:
    errors.append(f"homebrew formula version != Cargo.toml {cargo_version}")

scoop = json.loads(manifest("scoop/poker-clock.json", 1))
if scoop.get("version") != cargo_version:
    errors.append(f"scoop manifest version != Cargo.toml {cargo_version}")

# Templates live flat in packaging/winget/; the rendered output gets
# the versioned directory layout winget-pkgs expects.
winget_out = f"winget/manifests/s/SeanLawlor/PokerClock/{cargo_version}/SeanLawlor.PokerClock"
installer = manifest("winget/SeanLawlor.PokerClock.installer.yaml", 1,
                     out=winget_out + ".installer.yaml")
for text in (installer,
             manifest("winget/SeanLawlor.PokerClock.yaml", out=winget_out + ".yaml"),
             manifest("winget/SeanLawlor.PokerClock.locale.en-US.yaml",
                      out=winget_out + ".locale.en-US.yaml")):
    if f"PackageVersion: {cargo_version}\n" not in text:
        errors.append(f"WinGet version != Cargo.toml {cargo_version}")

# Keep all three builds on the same Rust compiler.
rust = re.search(r'^rust-version = "([^"]+)"', read("Cargo.toml"), re.M).group(1)
if f"RUST_TOOLCHAIN: '{rust}'" not in ci or f"FROM rust:{rust}-bookworm@sha256:" not in read("Dockerfile"):
    errors.append("Rust version mismatch across Cargo.toml, CI and Dockerfile")

if args.checksums:
    if len(re.findall(r'sha256 "[0-9a-f]{64}"', homebrew)) != 4:
        errors.append("Homebrew needs all four archive digests")
    if not re.fullmatch(r"[0-9a-f]{64}", scoop["architecture"]["64bit"]["hash"]):
        errors.append("Scoop needs a Windows archive digest")
    if not re.search(r'InstallerSha256: "[0-9a-fA-F]{64}"$', installer, re.M):
        errors.append("WinGet needs a Windows package digest")

for warning in warnings:
    print(f"::warning::{warning}")
for error in errors:
    print(f"::error::{error}")
if errors:
    sys.exit(1)
for path, text in outputs.items():
    destination = ROOT / "target" / "distribution" / path
    destination.parent.mkdir(parents=True, exist_ok=True)
    destination.write_text(text)
print(f"supply-chain checks ok (Cargo version {cargo_version}, "
      f"ignored advisories: {', '.join(ignored) or 'none'})")
