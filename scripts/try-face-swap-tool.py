#!/usr/bin/env python3
"""Start a Face Swap tool, packaged or through its launcher, and swap two drawn faces.

Usage: try-face-swap-tool.py TOOL [FOLDER_FOR_THE_IMAGES]

CodeFormer is loaded by the first run that asks for it, so a tool that starts
well says nothing about it. Needs OpenCV, which the tool needs as well.
"""

from __future__ import annotations

import base64
import json
import subprocess
import sys
import time
import urllib.error
import urllib.request
from pathlib import Path
from typing import Any

import cv2
import numpy as np


PORT = 9098
START_SECONDS = 1800  # the launcher installs its packages and downloads the models
RUN_SECONDS = 3600  # and does so for CodeFormer in the first run that asks for it


def draw_face(skin: tuple, hair: tuple, seed: int) -> Any:
    """A face made of ellipses, close enough to one to be found. It shows nobody."""
    size, line = 640, cv2.LINE_AA
    image = np.full((size, size, 3), (200, 190, 180), np.uint8)
    dark = tuple(int(value * 0.72) for value in skin)

    def at(x: int, y: int) -> tuple[int, int]:
        return size // 2 + x, size // 2 + y

    cv2.ellipse(image, at(0, -30), (165, 205), 0, 0, 360, hair, -1, line)
    cv2.rectangle(image, at(-55, 130), at(55, 300), dark, -1)
    cv2.ellipse(image, at(0, 330), (230, 90), 0, 0, 360, (120, 80, 60), -1, line)
    cv2.ellipse(image, at(0, 10), (135, 180), 0, 0, 360, skin, -1, line)
    cv2.ellipse(image, at(0, -120), (130, 70), 0, 180, 360, hair, -1, line)
    for x in (-55, 55):
        cv2.ellipse(image, at(x, -25), (34, 24), 0, 0, 360, dark, -1, line)
        cv2.ellipse(image, at(x, -20), (27, 13), 0, 0, 360, (245, 245, 245), -1, line)
        cv2.circle(image, at(x, -20), 12, (90, 60, 30), -1, line)
        cv2.circle(image, at(x, -20), 6, (10, 10, 10), -1, line)
        cv2.circle(image, at(x + 4, -24), 3, (255, 255, 255), -1, line)
        cv2.ellipse(image, at(x, -52), (36, 11), 0, 180, 360, hair, 8, line)
    cv2.line(image, at(-8, -15), at(-16, 45), dark, 5, line)
    cv2.ellipse(image, at(0, 50), (24, 11), 0, 0, 180, dark, 6, line)
    cv2.circle(image, at(-11, 52), 5, (60, 70, 100), -1, line)
    cv2.circle(image, at(11, 52), 5, (60, 70, 100), -1, line)
    cv2.ellipse(image, at(0, 98), (46, 17), 0, 0, 360, (95, 95, 190), -1, line)
    cv2.line(image, at(-44, 97), at(44, 97), (50, 50, 110), 4, line)
    # Light from the left, then blur and grain, so that it is less of a cartoon.
    image = np.clip(image * np.linspace(1.12, 0.78, size)[None, :, None], 0, 255)
    image = cv2.GaussianBlur(image, (0, 0), 3)
    image = image + np.random.default_rng(seed).normal(0, 5, image.shape)
    return np.clip(image, 0, 255).astype(np.uint8)


def png(image: Any) -> bytes:
    return cv2.imencode(".png", image)[1].tobytes()


def call(path: str, timeout: float, body: dict | None = None) -> dict:
    request = urllib.request.Request(
        f"http://127.0.0.1:{PORT}{path}", json.dumps(body).encode() if body else None
    )
    try:
        with urllib.request.urlopen(request, timeout=timeout) as response:
            return json.load(response)
    except urllib.error.HTTPError as error:
        raise SystemExit(f"{path} answered {error.code}: {error.read().decode()}") from error


def wait_until_it_listens(tool: subprocess.Popen) -> None:
    deadline = time.monotonic() + START_SECONDS
    while time.monotonic() < deadline:
        if tool.poll() is not None:
            raise SystemExit(f"the tool ended with exit code {tool.returncode}")
        try:
            urllib.request.urlopen(f"http://127.0.0.1:{PORT}/", timeout=10).close()
            return
        except urllib.error.HTTPError:
            return  # it has no such page, but it answers
        except OSError:
            time.sleep(0.5)
    raise SystemExit("the tool did not start in time")


def main() -> None:
    images = Path(sys.argv[2]) if len(sys.argv) > 2 else None
    source = draw_face(skin=(150, 180, 225), hair=(40, 50, 70), seed=0)
    target = draw_face(skin=(120, 150, 200), hair=(20, 20, 25), seed=1)
    results = {"source": source, "target": target}
    tool = subprocess.Popen([sys.argv[1], "--port", str(PORT)])
    try:
        wait_until_it_listens(tool)
        manifest = call("/tool/v1/manifest", START_SECONDS)
        assert manifest["id"] == "ghost-face-swap-local", manifest
        for restorer in ("none", "codeformer"):
            began = time.monotonic()
            inputs = {
                "license_acknowledged": True,
                "source": base64.b64encode(png(source)).decode(),
                "target": base64.b64encode(png(target)).decode(),
                "restorer": restorer,
            }
            answer = call("/tool/v1/run", RUN_SECONDS, {"inputs": inputs})
            encoded = np.frombuffer(base64.b64decode(answer["media"][0]["dataBase64"]), np.uint8)
            result = cv2.imdecode(encoded, cv2.IMREAD_COLOR)
            assert result is not None and result.shape == target.shape, restorer
            # Each step has to change the image, or it did nothing.
            before = target if restorer == "none" else results["none"]
            change = float(np.abs(result.astype(int) - before.astype(int)).mean())
            assert change > 0.1, f"restorer {restorer} changed nothing"
            results[restorer] = result
            print(
                f"restorer {restorer}: an image after {time.monotonic() - began:.1f} s, "
                f"mean change {change:.2f}",
                flush=True,
            )
    finally:
        tool.terminate()
        if images:
            images.mkdir(parents=True, exist_ok=True)
            for name, image in results.items():
                (images / f"{name}.png").write_bytes(png(image))


if __name__ == "__main__":
    main()
