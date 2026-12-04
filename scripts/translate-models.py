"""The `translate` pack's on-device engine and models (docs/specs/translate.md, D177).

Reads Mozilla's Remote Settings, where Firefox gets its translations engine and models, and writes
the pack's `models.json`: the Bergamot engine (the wasm, zstd-compressed) and, for each language
pair between English and a language of the pack's `translate.json`, its model files, with their
addresses, sizes and SHA-256 hashes, compressed and not. Also writes `bergamot-translator.js`, the
engine's JavaScript glue, from the Firefox release the wasm record names: the two must match.

    python scripts/translate-models.py [pack folder]     (default packs/translate)

Run it before a release, and in the packs repository; check the date it writes.
"""

import datetime
import hashlib
import json
import pathlib
import sys
import urllib.request

SETTINGS = "https://firefox.settings.services.mozilla.com/v1/buckets/main/collections/"
ATTACHMENTS = "https://firefox-settings-attachments.cdn.mozilla.net/"
GLUE = ("https://raw.githubusercontent.com/mozilla-firefox/firefox/FIREFOX_{}_RELEASE/"
        "toolkit/components/translations/bergamot-translator/bergamot-translator.js")
# What this pack's code runs: the engine's major version 4 and the models' 3, as Firefox 144 does.
ENGINE_MAJOR = 4
MODEL_MAJOR = 3
# Remote Settings' names for the pack's languages, where they differ.
NAMES = {"zh-Hans": "zh"}


def records(collection):
    with urllib.request.urlopen(f"{SETTINGS}{collection}/changeset?_expected=0") as answer:
        return json.load(answer)["changes"]


def version(text):
    """`3.0a1` → (3, 0, 0): a pre-release counts below its release."""
    main = text.split("a")[0]
    parts = [int(p) for p in main.split(".")]
    return (*parts, 0 if "a" in text else 1)


def file(record):
    a = record["attachment"]
    return {
        "name": record["name"],
        "url": ATTACHMENTS + a["location"],
        "size": a["size"],
        "hash": "sha256:" + a["hash"],
        "unpackedSize": record["decompressedSize"],
        "unpackedHash": "sha256:" + record["decompressedHash"],
    }


def main():
    folder = pathlib.Path(sys.argv[1] if len(sys.argv) > 1 else "packs/translate")
    ours = {l["code"] for l in json.loads((folder / "translate.json").read_text("utf-8"))["languages"]}

    engines = [r for r in records("translations-wasm-v2")
               if r["name"] == "bergamot-translator" and not r.get("filter_expression")
               and version(r["version"])[0] == ENGINE_MAJOR]
    engine = max(engines, key=lambda r: version(r["version"]))
    release = engine["fx_release"].split(".")[0]
    with urllib.request.urlopen(GLUE.format(f"{release}_0")) as answer:
        glue = answer.read()

    pairs = {}
    for r in records("translations-models-v2"):
        if r.get("filter_expression") or version(r["version"])[0] != MODEL_MAJOR:
            continue
        source = NAMES.get(r["sourceLanguage"], r["sourceLanguage"])
        target = NAMES.get(r["targetLanguage"], r["targetLanguage"])
        if source not in ours or target not in ours or "en" not in (source, target):
            continue
        pairs.setdefault((source, target), []).append(r)
    out = []
    for (source, target), found in sorted(pairs.items()):
        # The newest model, and the files of its version and architecture.
        model = max((r for r in found if r["fileType"] == "model"),
                    key=lambda r: version(r["version"]), default=None)
        if model is None:
            continue
        files = {r["fileType"]: file(r) for r in found
                 if r["version"] == model["version"] and r.get("architecture") == model.get("architecture")}
        if "vocab" not in files and not {"srcvocab", "trgvocab"} <= files.keys():
            continue
        out.append({"from": source, "to": target, "version": model["version"], "files": files})

    pack = {
        "about": "The on-device translator's engine and models (docs/specs/translate.md, D177), "
                 "from Mozilla's Remote Settings, where Firefox gets them; written by "
                 "scripts/translate-models.py. engine: the Bergamot wasm, its version and the "
                 "Firefox release whose bergamot-translator.js (this pack's) is its glue. pairs: "
                 "for each language pair between English and a language of translate.json, the "
                 "model's version and its files (model, lex, vocab or srcvocab and trgvocab): "
                 "name, address, size and SHA-256 of the zstd file, and of the file unpacked. "
                 "Both MPL-2.0.",
        "checked": datetime.date.today().isoformat(),
        "engine": {"version": engine["version"], "release": engine["release"],
                   "firefox": release, "wasm": {**file(engine), "name": "bergamot-translator.wasm"}},
        "pairs": out,
    }
    text = json.dumps(pack, indent=1, ensure_ascii=False) + "\n"
    (folder / "models.json").write_bytes(text.encode())
    (folder / "bergamot-translator.js").write_bytes(glue)
    print(f"engine {engine['version']} (Firefox {release}), {len(out)} pairs, glue "
          f"{hashlib.sha256(glue).hexdigest()[:12]}")


if __name__ == "__main__":
    main()
