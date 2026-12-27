"""Prints the exact files that the GGUF trainer needs on this system, as JSON.

    python lock_packages.py cpu|cuda
    python lock_packages.py locked       # what `trainer-lock.json` has, for pip

pip decides and nothing is installed. It decides for the system it runs on, so
Windows and Linux each need a run of their own, with the Python in
`trainer-lock.json`. The output goes into that file, reviewed like any other
change. `installedBytes` there is what `lora_training/pytorch_tests.rs` prints,
with about one percent more. It has to be measured by hand for a graphics card.
"""

import hashlib
import json
import subprocess
import sys
import tempfile
import urllib.request
from pathlib import Path

# The build of PyTorch for each kind. A newer PyTorch may have no build for this
# CUDA any more; then `usable_cards` in `lora_training/pytorch.rs` changes too.
BUILD = {"cpu": "cpu", "cuda": "cu132"}


def size_of(url: str) -> int:
    with urllib.request.urlopen(urllib.request.Request(url, method="HEAD"), timeout=60) as answer:
        return int(answer.headers["Content-Length"])


def digest_of(file: dict) -> str:
    # The index of PyTorch names no digest for some of its files.
    known = file.get("archive_info", {}).get("hashes", {}).get("sha256")
    if known:
        return known
    digest = hashlib.sha256()
    with urllib.request.urlopen(file["url"], timeout=60) as answer:
        while block := answer.read(1024 * 1024):
            digest.update(block)
    return digest.hexdigest()


def locked(folder: Path) -> None:
    system = "windows" if sys.platform == "win32" else "linux"
    lock = json.loads((folder / "trainer-lock.json").read_text(encoding="utf-8"))
    for file in lock["packages"][f"{system}-cpu"]["files"]:
        print(f"{file['name']} @ {file['url']} --hash=sha256:{file['sha256']}")


def main(kind: str) -> None:
    folder = Path(__file__).resolve().parent
    if kind == "locked":
        return locked(folder)
    pip = [sys.executable, "-m", "pip", "install", "--quiet", "--dry-run", "--ignore-installed", "--only-binary", ":all:"]
    with tempfile.TemporaryDirectory() as temporary:
        report = Path(temporary) / "report.json"
        # Both indexes hold a `torch`. Its own build number, such as `+cu132`,
        # makes the one of PyTorch the newer of two with the same version.
        index = f"https://download.pytorch.org/whl/{BUILD[kind]}"
        subprocess.run(
            [*pip, "--report", str(report), "--extra-index-url", index, "--requirement", str(folder / "requirements.in")],
            check=True,
            stdout=sys.stderr,
        )
        found = json.loads(report.read_text(encoding="utf-8"))["install"]
    torch = next(item["metadata"]["version"] for item in found if item["metadata"]["name"] == "torch")
    # Without a build for this kind pip takes the one of PyPI, which on Windows
    # cannot use a graphics card.
    assert torch.endswith(f"+{BUILD[kind]}"), f"PyTorch {torch} is not the build {BUILD[kind]}"
    files = []
    for item in found:
        url = item["download_info"]["url"]
        files.append({
            "name": item["metadata"]["name"],
            "version": item["metadata"]["version"],
            "url": url,
            "sha256": digest_of(item["download_info"]),
            "bytes": size_of(url),
        })
    files.sort(key=lambda file: file["name"].lower())
    print(json.dumps(files, indent=1))


if __name__ == "__main__":
    main(sys.argv[1])
