"""Writes the updater's latest.json for one release.

The installed notifier reads it from the newest release
(https://github.com/KK4ODA/graywolf-notifier/releases/latest/download/latest.json): the version,
the release notes, when it was published, and the Windows installer's address and signature.
The release workflow runs it; app/src-tauri/src/updates.rs has a test that reads its output
through the updater plugin's own parser.

    python tools/latest_json.py --version 0.2.0 --url <installer address> \\
        --signature <installer>.sig --notes "..." --out latest.json
"""

import argparse
import datetime
import json
import pathlib


def latest(version: str, url: str, signature: str, notes: str, when: datetime.datetime) -> dict:
    """The file's contents. `windows-x86_64` is the key the updater looks for on 64-bit Windows."""
    return {
        "version": version,
        "notes": notes,
        "pub_date": when.astimezone(datetime.timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ"),
        "platforms": {"windows-x86_64": {"signature": signature.strip(), "url": url}},
    }


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--version", required=True, help="the release's version, without the v")
    parser.add_argument("--url", required=True, help="where the installer downloads from")
    parser.add_argument("--signature", required=True, type=pathlib.Path, help="the installer's .sig file")
    parser.add_argument("--notes", default="", help="what changed")
    parser.add_argument("--out", required=True, type=pathlib.Path)
    args = parser.parse_args()
    data = latest(
        args.version.removeprefix("v"),
        args.url,
        args.signature.read_text(encoding="ascii"),
        args.notes,
        datetime.datetime.now(datetime.timezone.utc),
    )
    args.out.write_text(json.dumps(data, indent=2) + "\n", encoding="utf-8")


if __name__ == "__main__":
    main()
