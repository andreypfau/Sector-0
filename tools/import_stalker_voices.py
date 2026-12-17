#!/usr/bin/env python3
"""Import S.T.A.L.K.E.R. Shadow of Chernobyl NPC voices into Sector-0's npc/voice layout.

Maps `characters_voice/human_01..03/{military,stalker,bandit,killer}/.../*.ogg`
into `npc/voice/{ru,scav,usa}/<tag>_NN.ogg` using Python 3 stdlib only.
"""

from __future__ import annotations

import argparse
from collections import defaultdict
import hashlib
from pathlib import Path
import shutil
import struct
import sys

ALL_TAGS = (
    "contact",
    "reloading",
    "grenade",
    "smoke",
    "flanking",
    "suppressing",
    "man_down",
    "healing",
    "heard_squad",
    "heard_solo",
    "grenade_incoming",
    "searching",
    "hurt",
    "death",
)

FACTION_TO_BANK = {
    "military": "ru",
    "bandit": "scav",
    "stalker": "scav",
    "killer": "usa",
}


def resolve_characters_voice_root(src: Path) -> Path:
    """Accept either `characters_voice` itself or a parent `gamedata`/`sounds` folder."""
    candidates = [
        src,
        src / "characters_voice",
        src / "sounds" / "characters_voice",
        src / "gamedata" / "sounds" / "characters_voice",
    ]
    for cand in candidates:
        if cand.is_dir() and any(
            child.is_dir() and child.name.lower().startswith("human_")
            for child in cand.iterdir()
        ):
            return cand
    return src


def classify_stalker_ogg(rel_parts: tuple[str, ...]) -> list[str]:
    """Map relative path parts beneath `<human_XX>/<faction>/` to Sector-0 vocal tag(s)."""
    if len(rel_parts) < 2:
        return []
    parts = [p.lower() for p in rel_parts]
    stem = Path(parts[-1]).stem
    dirs = parts[:-1]
    joined = "/".join(dirs)

    if dirs[0] == "fight":
        sub = dirs[1] if len(dirs) > 1 else ""
        if sub == "enemy":
            return ["contact"]
        if sub in ("attack", "cover_fire"):
            return ["suppressing"]
        if sub in ("detour", "backup"):
            return ["flanking"]
        if sub in ("search", "searching_enemy"):
            return ["searching"]
        if sub == "grenade":
            return ["grenade"]
        if sub in ("friendly_grenade", "enemy_grenade"):
            return ["grenade_incoming"]
        if sub == "tolls":
            return ["man_down"]
        if sub == "hit":
            return ["hurt"]
        if sub == "death":
            if "anomaly" in stem:
                return []
            return ["death"]
        if sub in ("reload", "need_backup", "cover_me", "retreat"):
            return ["reloading"]
        if sub in ("smoke", "cover"):
            return ["smoke"]
        if sub == "threat":
            return ["heard_squad"]
        return []

    if dirs[0] == "help":
        sub = dirs[1] if len(dirs) > 1 else ""
        if sub in ("wounded", "wounded_heavy", "wounded_medkit", "not_wounded"):
            return ["healing"]
        return []

    if dirs[0] == "reactions":
        sub = dirs[1] if len(dirs) > 1 else ""
        if sub == "grenade":
            return ["grenade_incoming"]
        if sub in ("hear_noise", "hear_something"):
            return ["heard_squad", "heard_solo"]
        if sub in ("nothing", "dead_neutral", "dead_enemy"):
            return ["heard_solo"]
        if sub == "enemy":
            return ["contact"]
        return []

    if dirs[0] == "states":
        sub = dirs[1] if len(dirs) > 1 else ""
        if sub == "death":
            return ["death"]
        if "panic" in joined or "alert" in joined:
            return ["heard_squad"]
        return []

    return []


def ogg_duration_s(path: Path) -> float:
    """Return Ogg Vorbis duration in seconds from header sample rate + final granule."""
    data = path.read_bytes()
    v_idx = data.find(b"\x01vorbis")
    if v_idx < 0 or v_idx + 16 > len(data):
        return 0.0
    sr = struct.unpack_from("<I", data, v_idx + 12)[0]
    last = data.rfind(b"OggS")
    if last < 0 or last + 14 > len(data) or sr == 0:
        return 0.0
    gran = struct.unpack_from("<Q", data, last + 6)[0]
    return gran / sr


def collect_mappings(src_root: Path, max_per_tag: int) -> dict[tuple[str, str], list[Path]]:
    buckets: dict[tuple[str, str], list[Path]] = defaultdict(list)
    seen_hashes: dict[tuple[str, str], set[str]] = defaultdict(set)
    if not src_root.is_dir():
        return buckets

    human_dirs = sorted(
        p for p in src_root.iterdir() if p.is_dir() and p.name.lower().startswith("human_")
    )
    for human_dir in human_dirs:
        for faction_dir in sorted(p for p in human_dir.iterdir() if p.is_dir()):
            bank = FACTION_TO_BANK.get(faction_dir.name.lower())
            if bank is None:
                continue
            for ogg_path in sorted(faction_dir.rglob("*")):
                if not ogg_path.is_file() or ogg_path.suffix.lower() != ".ogg":
                    continue
                rel = ogg_path.relative_to(faction_dir).parts
                tags = classify_stalker_ogg(rel)
                if not tags:
                    continue
                dur_s = ogg_duration_s(ogg_path)
                digest = hashlib.md5(ogg_path.read_bytes()).hexdigest()
                if len(tags) == 2 and tags == ["heard_squad", "heard_solo"]:
                    # Split hear_noise clips evenly between squad alert and solo mutter.
                    idx = len(buckets[(bank, "heard_squad")]) + len(buckets[(bank, "heard_solo")])
                    chosen = "heard_squad" if idx % 2 == 0 else "heard_solo"
                    if digest not in seen_hashes[(bank, chosen)]:
                        seen_hashes[(bank, chosen)].add(digest)
                        buckets[(bank, chosen)].append(ogg_path)
                else:
                    for tag in tags:
                        # Keep death vocals to brief dying groans/exhales, never multi-second speeches.
                        if tag == "death" and dur_s > 1.35:
                            continue
                        if digest in seen_hashes[(bank, tag)]:
                            continue
                        seen_hashes[(bank, tag)].add(digest)
                        buckets[(bank, tag)].append(ogg_path)

    if max_per_tag > 0:
        for key in list(buckets.keys()):
            buckets[key] = buckets[key][:max_per_tag]
    return buckets


def default_dst_path() -> Path:
    repo_root = Path(__file__).resolve().parent.parent
    return (
        repo_root
        / "client"
        / "src"
        / "main"
        / "resources"
        / "assets"
        / "sector0"
        / "sounds"
        / "npc"
        / "voice"
    )


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(
        description=(
            "Map S.T.A.L.K.E.R. Shadow of Chernobyl characters_voice/human_01..03 "
            ".ogg files into Sector-0 npc/voice/{ru,scav,usa}/<tag>_NN.ogg."
        )
    )
    parser.add_argument(
        "--src",
        required=True,
        type=Path,
        help="Path to S.T.A.L.K.E.R. characters_voice (or gamedata/sounds) directory.",
    )
    parser.add_argument(
        "--dst",
        type=Path,
        default=default_dst_path(),
        help="Destination npc/voice root (default: repo sounds/npc/voice).",
    )
    parser.add_argument(
        "--dry-run",
        action="store_true",
        help="Preview planned file copies and summary counts without writing files.",
    )
    parser.add_argument(
        "--clean",
        action="store_true",
        help="Remove existing imported <tag>_*.ogg files in destination banks before copying.",
    )
    parser.add_argument(
        "--max-per-tag",
        type=int,
        default=0,
        help="Optional cap on variants copied per (bank, tag); 0 = unlimited.",
    )
    args = parser.parse_args(argv)

    src_root = resolve_characters_voice_root(args.src)
    if not src_root.is_dir():
        print(f"error: source directory does not exist: {args.src}", file=sys.stderr)
        return 2

    buckets = collect_mappings(src_root, max(0, args.max_per_tag))
    total_files = sum(len(v) for v in buckets.values())
    if total_files == 0:
        print(
            f"warning: no matching S.T.A.L.K.E.R. human_01..03/{{military,stalker,bandit,killer}} "
            f".ogg files found under {src_root}",
            file=sys.stderr,
        )
        return 1

    banks = ("ru", "scav", "usa")
    if args.clean and not args.dry_run:
        for bank in banks:
            bank_dir = args.dst / bank
            if not bank_dir.is_dir():
                continue
            for existing in bank_dir.glob("*.ogg"):
                lower = existing.name.lower()
                if any(lower.startswith(f"{tag}_") for tag in ALL_TAGS):
                    existing.unlink()

    copied = 0
    for bank in banks:
        bank_dir = args.dst / bank
        if not args.dry_run:
            bank_dir.mkdir(parents=True, exist_ok=True)
        for tag in ALL_TAGS:
            files = buckets.get((bank, tag), [])
            width = 3 if len(files) >= 100 else 2
            for idx, src_file in enumerate(files, start=1):
                dst_file = bank_dir / f"{tag}_{idx:0{width}d}.ogg"
                if args.dry_run:
                    if idx <= 2:
                        print(f"[dry-run] {src_file} -> {dst_file}")
                    elif idx == 3 and len(files) > 3:
                        print(f"[dry-run] ... ({len(files) - 2} more for {bank}/{tag})")
                else:
                    shutil.copy2(src_file, dst_file)
                copied += 1

    mode = "DRY-RUN" if args.dry_run else "IMPORTED"
    print(f"\n[{mode}] Source: {src_root}")
    print(f"[{mode}] Target: {args.dst}")
    header = f"{'tag':<18} {'ru':>6} {'scav':>6} {'usa':>6}"
    print(header)
    print("-" * len(header))
    for tag in ALL_TAGS:
        counts = [len(buckets.get((b, tag), [])) for b in banks]
        print(f"{tag:<18} {counts[0]:>6} {counts[1]:>6} {counts[2]:>6}")
    print("-" * len(header))
    totals = [sum(len(buckets.get((b, t), [])) for t in ALL_TAGS) for b in banks]
    print(f"{'TOTAL':<18} {totals[0]:>6} {totals[1]:>6} {totals[2]:>6}  ({copied} files)")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
