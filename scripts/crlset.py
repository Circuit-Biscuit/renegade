"""The crlset pack's file from Google's published CRLSet (D150). A maintainer step, not the app's.

python scripts/crlset.py [folder]    writes <folder>/crl-set.b64 and LICENSE (default packs/crlset): the
                                     CRLSet in Chromium's component, base64, and prints its sequence.

Run it for the seed copy before a release, and in the packs repository before its Sign packs
workflow. The CRLSet comes from Chromium's component update service, over HTTPS; the pack's own
signature is what the app checks.
"""

import base64
import io
import json
import struct
import sys
import urllib.request
import zipfile
from pathlib import Path

# The CRLSet component's id in Chromium's component updater.
COMPONENT = "hfnkpimlhhgieaddgfemjhofmfblmnib"
URL = (
    "https://clients2.google.com/service/update2/crx?response=redirect&acceptformat=crx3"
    f"&prodversion=156.0.0.0&x=id%3D{COMPONENT}%26v%3D%26uc"
)


def header(crl_set):
    """The CRLSet's JSON header (net/cert/crl_set.cc: a uint16le length, then the JSON)."""
    (length,) = struct.unpack("<H", crl_set[:2])
    head = json.loads(crl_set[2 : 2 + length])
    if head.get("ContentType") != "CRLSet" or head.get("Version") != 0:
        raise ValueError("not a CRLSet")
    return head


def main():
    folder = Path(sys.argv[1]) if len(sys.argv) > 1 else Path(__file__).resolve().parent.parent / "packs" / "crlset"
    request = urllib.request.Request(URL, headers={"User-Agent": "crlset-pack"})
    with urllib.request.urlopen(request, timeout=60) as response:
        crx = response.read()
    if crx[:4] != b"Cr24":
        raise ValueError("not a CRX file")
    # ponytail: the CRX's own signature is not checked; HTTPS to Google is the trust here, and
    # the pack's signature from then on. Check it (Chromium's crx_verifier) if the fetch moves.
    # zipfile finds the archive after the CRX header by itself.
    component = zipfile.ZipFile(io.BytesIO(crx))
    crl_set = component.read("crl-set")
    sequence = header(crl_set)["Sequence"]
    folder.mkdir(parents=True, exist_ok=True)
    (folder / "crl-set.b64").write_text(base64.b64encode(crl_set).decode() + "\n", encoding="ascii")
    # The component's licence (BSD-style): its notice travels with the data.
    (folder / "LICENSE").write_bytes(component.read("LICENSE"))
    print(f"CRLSet {sequence}, {len(crl_set)} bytes, into {folder / 'crl-set.b64'}")


if __name__ == "__main__":
    main()
