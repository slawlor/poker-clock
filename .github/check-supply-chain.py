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

Placeholder manifest hashes are a warning only: they are expected
until the first release that ships installers fills them in.
"""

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

homebrew = read("packaging/homebrew/poker-clock.rb")
match = re.search(r'^\s*version "([^"]+)"', homebrew, re.M)
if not match or match.group(1) != cargo_version:
    errors.append(f"homebrew formula version != Cargo.toml {cargo_version}")

scoop = json.loads(read("packaging/scoop/poker-clock.json"))
if scoop.get("version") != cargo_version:
    errors.append(f"scoop manifest version != Cargo.toml {cargo_version}")

winget_dir = ROOT / "packaging/winget/manifests/s/SeanLawlor/PokerClock" / cargo_version
if not winget_dir.is_dir():
    errors.append(f"winget manifest directory for {cargo_version} is missing")
else:
    for manifest in sorted(winget_dir.glob("*.yaml")):
        match = re.search(r"^PackageVersion:\s*(\S+)", manifest.read_text(), re.M)
        if not match or match.group(1) != cargo_version:
            errors.append(f"{manifest.name}: PackageVersion != {cargo_version}")

placeholders = 0
for rel in [
    "packaging/homebrew/poker-clock.rb",
    "packaging/scoop/poker-clock.json",
]:
    placeholders += read(rel).count("REPLACE_WITH_")
if winget_dir.is_dir():
    for manifest in winget_dir.glob("*.yaml"):
        placeholders += manifest.read_text().count("REPLACE_WITH_")
if placeholders:
    warnings.append(
        f"{placeholders} placeholder manifest hashes remain "
        "(expected until filled from a release's SHA256SUMS)"
    )

for warning in warnings:
    print(f"::warning::{warning}")
for error in errors:
    print(f"::error::{error}")
if errors:
    sys.exit(1)
print(f"supply-chain checks ok (Cargo version {cargo_version}, "
      f"ignored advisories: {', '.join(ignored) or 'none'})")
