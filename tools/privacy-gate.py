#!/usr/bin/env python3
"""Stand-alone privacy leak gate for CI runners that cannot fetch the gametl tooling.

The pre-commit hook (.githooks/pre-commit) and CI run the GameTL gates
(`gametl.gates cleanroom --mode repo` and `gametl.gates private`) when gametl is
reachable. gametl is a private repository, so a CI run without the read token
runs this script instead. It covers the same rule families over every tracked
file (the git index, like the private gate):

  host path       absolute workstation or share paths (POSIX home/mount roots,
                  Windows user folders, file/smb/nfs URLs, UNC shares)
  lan ip          RFC 1918 addresses
  secret          private-key blocks and common API token shapes
  email           an address that is neither a commit author of this
                  repository nor a reserved example/noreply domain
  game data       ROM, save and archive files, and any binary blob
  attribution     AI co-author trailers
  release key     a campaign release key (<game code>-r<rev>-<ROM sha prefix>) in any file
  patch id        a registry patch id (crates/ndskit-patches) that is not opaque (dm-<8 hex>)

Dynamic workstation identity (the current user and host name) is not checked:
on a CI runner those are the runner's own. Exit status 1 when anything is found.

  python3 tools/privacy-gate.py [--root DIR]
"""
from __future__ import annotations

import argparse
import re
import subprocess
import sys
from pathlib import Path

HOST_PATH = re.compile(
    r"(?<![\w.~/-])/(?:home|Users|mnt|media|Volumes|var/tmp|srv|root)/[^\s\"'<>`)]*"
    r"|\b[A-Za-z]:\\(?:Users|Documents and Settings|Program Files|Windows|Temp|Work|Data)\\[^\s\"'<>`)]*"
    r"|\b(?:file|smb|nfs|afp)://[^\s\"'<>`)]*"
    r"|(?<![\\\w])\\\\[A-Za-z0-9_.-]+\\[A-Za-z0-9_.$-]+",
    re.IGNORECASE,
)
_OCTET = r"(?:25[0-5]|2[0-4]\d|1?\d?\d)"
LAN_IP = re.compile(
    rf"(?<!\d)(?:192\.168\.{_OCTET}\.{_OCTET}|10\.{_OCTET}\.{_OCTET}\.{_OCTET}"
    rf"|172\.(?:1[6-9]|2\d|3[01])\.{_OCTET}\.{_OCTET})(?!\d)"
)
SECRET = re.compile(
    r"-----BEGIN (?:OPENSSH |RSA |EC |DSA |ENCRYPTED )?PRIVATE KEY-----"
    r"|\b(?:sk-[A-Za-z0-9_-]{20,}|gh[pousr]_[A-Za-z0-9]{20,}|xox[abprs]-[A-Za-z0-9-]{10,}|AKIA[0-9A-Z]{16})\b"
)
EMAIL = re.compile(r"\b[A-Z0-9._%+\-]+@[A-Z0-9.\-]+\.[A-Z]{2,}\b", re.IGNORECASE)
RESERVED_EMAIL = re.compile(r"@(?:[\w.-]+\.)?(?:example\.(?:com|org|net)|users\.noreply\.github\.com)$", re.I)
TRAILER = re.compile(r"^\s*Co-Authored-By:\s*.+$", re.IGNORECASE | re.MULTILINE)
RELEASE_KEY = re.compile(r"(?<![0-9A-Za-z])[0-9A-Z#]{4}-r\d{1,2}-[0-9a-f]{8,16}(?![0-9a-f])")
PATCH_ID = re.compile(r'^\s*id:\s*"([^"]*)"', re.MULTILINE)
OPAQUE_PATCH_ID = re.compile(r"^dm-[0-9a-f]{8}$")
PATCH_REGISTRY = "crates/ndskit-patches/src/lib.rs"
GAME_DATA_EXT = {".nds", ".srl", ".dsi", ".ids", ".sav", ".dsv", ".gba", ".gb", ".gbc", ".bin", ".iso",
                 ".zip", ".7z", ".rar", ".dsm", ".dst"}


def git(root: Path, *args: str) -> str:
    return subprocess.run(["git", *args], cwd=root, check=True, capture_output=True,
                          text=True, encoding="utf-8", errors="surrogateescape").stdout


def scan(root: Path) -> tuple[list[str], int]:
    authors = {a.strip().lower() for a in git(root, "log", "--format=%ae").splitlines() if a.strip()}
    failures: list[str] = []
    files = [f for f in git(root, "ls-files", "-z").split("\0") if f]
    for rel in files:
        path = root / rel
        if Path(rel).suffix.lower() in GAME_DATA_EXT:
            failures.append(f"{rel}: game data / archive file")
            continue
        try:
            blob = path.read_bytes()
        except OSError:
            continue  # deleted in the working tree; the index entry is checked by the next commit
        if b"\0" in blob[:8192]:
            failures.append(f"{rel}: binary content")
            continue
        text = blob.decode("utf-8", errors="replace")
        for lineno, line in enumerate(text.splitlines(), 1):
            for rule, rx in (("host path", HOST_PATH), ("lan ip", LAN_IP), ("secret", SECRET)):
                for m in rx.finditer(line):
                    failures.append(f"{rel}:{lineno}: {rule}: {m.group(0)}")
            for m in EMAIL.finditer(line):
                addr = m.group(0).lower()
                if addr not in authors and not RESERVED_EMAIL.search(addr):
                    failures.append(f"{rel}:{lineno}: email: {m.group(0)}")
        for m in RELEASE_KEY.finditer(text):
            failures.append(f"{rel}: release key: {m.group(0)}")
        if rel == PATCH_REGISTRY:
            for m in PATCH_ID.finditer(text):
                if not OPAQUE_PATCH_ID.match(m.group(1)):
                    failures.append(f"{rel}: patch id is not opaque: {m.group(1)}")
        for m in TRAILER.finditer(text):
            failures.append(f"{rel}: attribution trailer: {m.group(0).strip()}")
    return failures, len(files)


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__.split("\n", 1)[0])
    ap.add_argument("--root", type=Path, default=Path("."))
    a = ap.parse_args()
    root = Path(git(a.root, "rev-parse", "--show-toplevel").strip())
    failures, checked = scan(root)
    for f in failures:
        print(f, file=sys.stderr)
    if failures:
        print(f"privacy gate: {len(failures)} finding(s) in {checked} tracked files", file=sys.stderr)
        return 1
    print(f"privacy gate: passed ({checked} tracked files inspected)")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
