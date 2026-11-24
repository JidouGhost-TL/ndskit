#!/usr/bin/env python3
"""Select a small, coverage-preserving corpus from a generated spec.

The format test owns the meaning of coverage.  Its digest writes a sorted
``expect.coverage`` array for every sample; this tool treats those strings as
opaque atoms and chooses a deterministic, byte-efficient set that covers their
union.  It knows nothing about games, formats, filenames, or expected counts.
"""

from __future__ import annotations

import argparse
import hashlib
import json
import shutil
import sys
from collections import Counter
from dataclasses import dataclass
from fractions import Fraction
from pathlib import Path
from typing import Any

CURATOR_VERSION = 2


@dataclass(frozen=True)
class Candidate:
    name: str
    size: int
    digest: str
    coverage: frozenset[str]
    sample: dict[str, Any]
    files: tuple[str, ...]


def hash_file(path: Path) -> tuple[int, str]:
    digest = hashlib.sha256()
    size = 0
    with path.open("rb") as handle:
        while chunk := handle.read(1024 * 1024):
            size += len(chunk)
            digest.update(chunk)
    return size, digest.hexdigest()


def load_candidates(source: Path) -> tuple[dict[str, Any], list[Candidate]]:
    spec_path = source / "spec.json"
    with spec_path.open("r", encoding="utf-8") as handle:
        spec = json.load(handle)
    samples = spec.get("samples")
    if not isinstance(samples, dict) or not samples:
        raise ValueError(f"{spec_path}: samples must be a non-empty object")

    candidates: list[Candidate] = []
    claimed_partners: dict[str, str] = {}
    for name, sample in sorted(samples.items()):
        if Path(name).name != name or name in {"spec.json", "manifest.json", "versions.json"}:
            raise ValueError(f"{spec_path}: unsafe or reserved sample name {name!r}")
        args = sample.get("args", {})
        partners = args.get("curation_files", []) if isinstance(args, dict) else []
        if not isinstance(partners, list) or any(not isinstance(item, str) for item in partners):
            raise ValueError(f"{spec_path}: {name} args.curation_files must be an array of names")
        files = (name, *partners)
        if len(set(files)) != len(files):
            raise ValueError(f"{spec_path}: {name} repeats a curation file")
        group_digest = hashlib.sha256()
        group_size = 0
        for member in files:
            if Path(member).name != member or member in {"spec.json", "manifest.json", "versions.json"}:
                raise ValueError(f"{spec_path}: unsafe or reserved curation file {member!r}")
            owner = claimed_partners.setdefault(member, name)
            if owner != name:
                raise ValueError(f"{spec_path}: {member} is claimed by both {owner} and {name}")
            path = source / member
            if not path.is_file():
                raise ValueError(f"{path}: listed sample or sidecar is missing or not a file")
            member_size, member_digest = hash_file(path)
            group_size += member_size
            group_digest.update(member_size.to_bytes(8, "big"))
            group_digest.update(bytes.fromhex(member_digest))
        expect = sample.get("expect")
        coverage = expect.get("coverage") if isinstance(expect, dict) else None
        if not isinstance(coverage, list) or not coverage:
            raise ValueError(
                f"{spec_path}: samples.{name}.expect.coverage must be a non-empty array"
            )
        if any(not isinstance(atom, str) or not atom for atom in coverage):
            raise ValueError(f"{spec_path}: {name} has a non-string coverage atom")
        strata = args.get("curation_strata", []) if isinstance(args, dict) else []
        if not isinstance(strata, list) or any(
            not isinstance(atom, str) or not atom for atom in strata
        ):
            raise ValueError(
                f"{spec_path}: {name} args.curation_strata must be an array of strings"
            )
        candidates.append(
            Candidate(
                name=name,
                size=group_size,
                digest=group_digest.hexdigest(),
                coverage=frozenset(coverage) | frozenset(strata) | {"sample:any"},
                sample=sample,
                files=files,
            )
        )
    return spec, candidates


def equivalent_key(candidate: Candidate) -> tuple[str, str]:
    """Only merge byte-identical samples interpreted with identical args."""
    args = dict(candidate.sample.get("args", {}))
    # The group digest above already binds every sidecar's size and contents.
    # Relationship filenames are local identities, not decode semantics; if
    # they remain in the args key, otherwise-identical groups can never
    # deduplicate merely because each primary names its own sidecar.
    args.pop("curation_files", None)
    return candidate.digest, json.dumps(args, sort_keys=True, separators=(",", ":"))


def deduplicate(candidates: list[Candidate]) -> tuple[list[Candidate], dict[str, str]]:
    representatives: dict[tuple[str, str], Candidate] = {}
    duplicates: dict[str, str] = {}
    for candidate in candidates:
        key = equivalent_key(candidate)
        previous = representatives.get(key)
        if previous is None:
            representatives[key] = candidate
            continue
        # Equal bytes and args must yield equal expectations.  Refuse to hide a
        # stale or nondeterministic golden result behind deduplication.
        if candidate.sample.get("expect") != previous.sample.get("expect"):
            raise ValueError(
                f"{candidate.name} and {previous.name} have identical bytes/args "
                "but different expectations"
            )
        duplicates[candidate.name] = previous.name
    return sorted(representatives.values(), key=lambda item: item.name), duplicates


def select(candidates: list[Candidate], keep_boundaries: bool = True) -> list[Candidate]:
    if not candidates:
        raise ValueError("no candidates remain after exact deduplication")
    required = set().union(*(candidate.coverage for candidate in candidates))
    frequency = Counter(
        atom for candidate in candidates for atom in candidate.coverage
    )

    locked: set[str] = set()
    if keep_boundaries:
        locked.add(min(candidates, key=lambda item: (item.size, item.name)).name)
        locked.add(max(candidates, key=lambda item: (item.size, item.name)).name)

    chosen: dict[str, Candidate] = {
        candidate.name: candidate for candidate in candidates if candidate.name in locked
    }
    covered = set().union(*(candidate.coverage for candidate in chosen.values())) if chosen else set()

    while covered != required:
        uncovered = required - covered

        def rank(candidate: Candidate) -> tuple[Fraction, int, int, str]:
            gain = candidate.coverage & uncovered
            weighted_gain = sum((Fraction(1, frequency[atom]) for atom in gain), Fraction())
            cost = max(candidate.size, 1)
            # min() on this tuple implements maximum score/gain, then smallest
            # file and lexical name for deterministic ties.
            return (-weighted_gain / cost, -len(gain), candidate.size, candidate.name)

        available = [candidate for candidate in candidates if candidate.name not in chosen]
        winner = min(available, key=rank)
        gain = winner.coverage & uncovered
        if not gain:
            raise RuntimeError(f"coverage selection stalled with atoms: {sorted(uncovered)}")
        chosen[winner.name] = winner
        covered.update(winner.coverage)

    # Greedy set cover can make earlier picks redundant.  Remove expensive
    # unlocked picks first while retaining the complete coverage union.
    for candidate in sorted(chosen.values(), key=lambda item: (-item.size, item.name)):
        if candidate.name in locked:
            continue
        remainder = [item for name, item in chosen.items() if name != candidate.name]
        remainder_coverage = set().union(*(item.coverage for item in remainder))
        if remainder_coverage == required:
            del chosen[candidate.name]

    return sorted(chosen.values(), key=lambda item: item.name)


def build_result(
    source: Path,
    spec: dict[str, Any],
    all_candidates: list[Candidate],
    unique_candidates: list[Candidate],
    selected: list[Candidate],
    duplicates: dict[str, str],
    keep_boundaries: bool = True,
) -> tuple[dict[str, Any], dict[str, Any]]:
    selected_names = {candidate.name for candidate in selected}
    sidecars = {
        member: f"sidecar for {candidate.name}"
        for candidate in selected
        for member in candidate.files[1:]
    }
    output_spec: dict[str, Any] = {
        "format": spec.get("format"),
        "samples": {
            name: spec["samples"][name]
            for name in sorted(selected_names)
        },
    }
    if sidecars:
        output_spec["excluded"] = dict(sorted(sidecars.items()))
    full_coverage = sorted(
        set().union(*(item.coverage for item in unique_candidates)) - {"sample:any"}
    )
    selected_bytes = sum(item.size for item in selected)
    full_bytes = sum(item.size for item in all_candidates)
    known_sidecars = {member for item in all_candidates for member in item.files[1:]}
    unexplained_exclusions = {
        name: reason
        for name, reason in spec.get("excluded", {}).items()
        if name not in known_sidecars
    }
    source_exclusions = dict(spec.get("source_excluded", {}))
    source_exclusions.update(unexplained_exclusions)
    if source_exclusions:
        output_spec["source_excluded"] = dict(sorted(source_exclusions.items()))
    source_spec_bytes = (source / "spec.json").read_bytes()
    output_spec_bytes = (json.dumps(output_spec, indent=2, sort_keys=False) + "\n").encode()
    report = {
        "schema_version": 1,
        "curator": {
            "version": CURATOR_VERSION,
            "keep_boundaries": keep_boundaries,
            "source_spec_sha256": hashlib.sha256(source_spec_bytes).hexdigest(),
            "output_spec_sha256": hashlib.sha256(output_spec_bytes).hexdigest(),
        },
        "source": str(source.resolve()),
        "full": {
            "samples": len(all_candidates),
            "files": sum(len(item.files) for item in all_candidates),
            "bytes": full_bytes,
        },
        "unique": {"samples": len(unique_candidates)},
        "selected": {
            "samples": len(selected),
            "files": sum(len(item.files) for item in selected),
            "bytes": selected_bytes,
            "fraction_of_full_bytes": selected_bytes / full_bytes if full_bytes else 0,
            "names": sorted(selected_names),
        },
        "coverage": {"atoms": len(full_coverage), "values": full_coverage},
        "exact_duplicates": duplicates,
        "source_excluded": source_exclusions,
    }
    return output_spec, report


def write_output(
    source: Path, output: Path, spec: dict[str, Any], selected: list[Candidate]
) -> None:
    if output.exists() and any(output.iterdir()):
        raise ValueError(f"{output}: output directory is not empty")
    output.mkdir(parents=True, exist_ok=True)
    for candidate in selected:
        for name in candidate.files:
            shutil.copy2(source / name, output / name)
    (output / "spec.json").write_text(
        json.dumps(spec, indent=2, sort_keys=False) + "\n", encoding="utf-8"
    )


def parse_args() -> argparse.Namespace:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("source", type=Path, help="directory containing samples and spec.json")
    parser.add_argument("--output", type=Path, help="write selected samples and spec here")
    parser.add_argument("--report", type=Path, help="write the curation report here")
    parser.add_argument(
        "--no-boundaries",
        action="store_true",
        help="do not force retention of the smallest and largest samples",
    )
    return parser.parse_args()


def main() -> int:
    args = parse_args()
    try:
        spec, all_candidates = load_candidates(args.source)
        unique_candidates, duplicates = deduplicate(all_candidates)
        selected = select(unique_candidates, keep_boundaries=not args.no_boundaries)
        output_spec, report = build_result(
            args.source,
            spec,
            all_candidates,
            unique_candidates,
            selected,
            duplicates,
            keep_boundaries=not args.no_boundaries,
        )
        if args.output:
            write_output(args.source, args.output, output_spec, selected)
        rendered = json.dumps(report, indent=2, sort_keys=False) + "\n"
        if args.report:
            args.report.parent.mkdir(parents=True, exist_ok=True)
            args.report.write_text(rendered, encoding="utf-8")
        sys.stdout.write(rendered)
    except (OSError, ValueError, json.JSONDecodeError) as error:
        print(f"curate-corpus: {error}", file=sys.stderr)
        return 2
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
