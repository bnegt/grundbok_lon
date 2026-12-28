#!/usr/bin/env python3
"""Bygger grundbok-plugin.json med riktiga SHA-256-summor från byggda zip-filer."""

from __future__ import annotations

import argparse
import hashlib
import json
import pathlib
import re
import sys
import zipfile


def sha256_fil(sokvag: pathlib.Path) -> str:
    h = hashlib.sha256()
    with sokvag.open("rb") as f:
        for block in iter(lambda: f.read(65536), b""):
            h.update(block)
    return h.hexdigest()


def las_cargo_version(cargo_toml: pathlib.Path) -> str:
    text = cargo_toml.read_text(encoding="utf-8")
    m = re.search(r'(?m)^version\s*=\s*"([^"]+)"', text)
    if not m:
        raise ValueError(f"Kunde inte hitta version i {cargo_toml}")
    return m.group(1)


def kontrollera_zip(zip_sokvag: pathlib.Path, startprogram: str) -> None:
    with zipfile.ZipFile(zip_sokvag, "r") as zf:
        namnlista = zf.namelist()
        if startprogram not in namnlista:
            raise ValueError(
                f"{zip_sokvag.name} saknar startprogrammet '{startprogram}' (innehåller: {namnlista})"
            )
        for info in zf.infolist():
            if info.filename.startswith("/") or ".." in pathlib.PurePosixPath(info.filename).parts:
                raise ValueError(f"Ogiltig sökväg i {zip_sokvag.name}: {info.filename}")
            # Kontrollera om filen är en symbolisk länk (Unix S_IFLNK = 0o120000)
            if ((info.external_attr >> 16) & 0o170000) == 0o120000:
                raise ValueError(f"Symbolisk länk hittades i {zip_sokvag.name}: {info.filename}")


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--mall", type=pathlib.Path, default=pathlib.Path("grundbok-plugin.json"))
    parser.add_argument("--cargo", type=pathlib.Path, default=pathlib.Path("Cargo.toml"))
    parser.add_argument("--dist", type=pathlib.Path, default=pathlib.Path("dist"))
    parser.add_argument("--ut", type=pathlib.Path, default=pathlib.Path("dist/grundbok-plugin.json"))
    parser.add_argument(
        "--tillat-partiell",
        action="store_true",
        help="Ta bara med de plattformar vars zip-fil finns i --dist (t.ex. vid lokalt prov).",
    )
    args = parser.parse_args()

    manifest = json.loads(args.mall.read_text(encoding="utf-8"))
    cargo_version = las_cargo_version(args.cargo)
    if manifest["version"] != cargo_version:
        print(
            f"Fel: version i {args.mall} ({manifest['version']}) matchar inte {args.cargo} ({cargo_version})",
            file=sys.stderr,
        )
        return 1

    nya_system: dict[str, dict[str, str]] = {}
    for system_nyckel, paket in manifest["system"].items():
        zip_sokvag = args.dist / paket["fil"]
        if not zip_sokvag.exists():
            if args.tillat_partiell:
                continue
            print(f"Fel: saknar {zip_sokvag}", file=sys.stderr)
            return 1
        kontrollera_zip(zip_sokvag, paket["startprogram"])
        nytt_paket = dict(paket)
        nytt_paket["sha256"] = sha256_fil(zip_sokvag)
        nya_system[system_nyckel] = nytt_paket

    if not nya_system:
        print("Fel: inga zip-filer hittades i --dist", file=sys.stderr)
        return 1

    manifest["system"] = nya_system
    args.ut.parent.mkdir(parents=True, exist_ok=True)
    args.ut.write_text(json.dumps(manifest, indent=2, ensure_ascii=False) + "\n", encoding="utf-8")
    print(f"Skrev {args.ut} med {len(nya_system)} plattform(ar).")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
