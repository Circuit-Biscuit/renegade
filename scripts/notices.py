"""The Rust crates' notices (D179): every crate Renegade's binaries are built from, with its
version, licence and repository, then each licence text the crates ship (LICENSE*, COPYING*,
NOTICE*…), each text once with the crates that carry it. scripts/package.ps1 puts the result
next to renegade.exe, where renegade://licences/rust shows it.

    python scripts/notices.py <out file>

Reads `cargo metadata` (the crates as Cargo.lock pins them, for Windows x64); needs no network
once the crates are downloaded. A crate with no licence file of its own is listed by name at the
end, with its authors as its manifest names them: its licence's standard text is in another
crate's files above.
"""

import json
import re
import subprocess
import sys
from pathlib import Path

LICENCE_FILE = re.compile(r"^(licen[cs]e|copying|notice|copyright|unlicense)([-._].*)?$", re.I)


def main() -> None:
    if len(sys.argv) != 2:
        sys.exit(__doc__)
    root = Path(__file__).resolve().parent.parent
    metadata = json.loads(
        subprocess.run(
            ["cargo", "metadata", "--format-version", "1", "--locked",
             "--filter-platform", "x86_64-pc-windows-msvc"],
            cwd=root, check=True, capture_output=True, text=True, encoding="utf-8",
        ).stdout
    )
    packages = {p["id"]: p for p in metadata["packages"]}
    nodes = {n["id"]: n for n in metadata["resolve"]["nodes"]}
    ours = set(metadata["workspace_members"])
    # What the binaries are built from: the normal dependencies (not dev or build ones) of every
    # workspace crate, all the way down.
    shipped, todo = set(), list(ours)
    while todo:
        for dep in nodes[todo.pop()]["deps"]:
            normal = any(k["kind"] is None for k in dep["dep_kinds"])
            if normal and dep["pkg"] not in shipped and dep["pkg"] not in ours:
                shipped.add(dep["pkg"])
                todo.append(dep["pkg"])
    crates = sorted((packages[i] for i in shipped), key=lambda p: (p["name"], p["version"]))

    texts: dict[str, list[str]] = {}
    bare = []
    for p in crates:
        folder = Path(p["manifest_path"]).parent
        files = sorted(f for f in folder.iterdir() if f.is_file() and LICENCE_FILE.match(f.name))
        for f in files:
            text = f.read_text(encoding="utf-8", errors="replace").strip()
            texts.setdefault(text, []).append(f"{p['name']} {p['version']} ({f.name})")
        if not files:
            bare.append(p)

    out = ["Rust crates in Renegade", "=" * 23, ""]
    out += [f"{p['name']} {p['version']}: {p.get('license') or 'see its licence file'}"
            f"{' · ' + p['repository'] if p.get('repository') else ''}" for p in crates]
    out += ["", "", "Licence texts", "=" * 13]
    for text, holders in texts.items():
        out += ["", "-" * 78, "From: " + ", ".join(holders), "-" * 78, "", text]
    if bare:
        out += ["", "-" * 78, "No licence file of their own (the standard text of their licence is above):",
                "-" * 78, ""]
        out += [f"{p['name']} {p['version']}: {p.get('license')}; copyright "
                f"{', '.join(p.get('authors') or []) or 'its authors'}" for p in bare]
    Path(sys.argv[1]).write_text("\n".join(out) + "\n", encoding="utf-8")
    print(f"{len(crates)} crates, {len(texts)} licence texts, {len(bare)} without a file: {sys.argv[1]}")


if __name__ == "__main__":
    main()
