"""Compares the GGUF trainer with llama.cpp on real small models.

    python test_train_gguf_lora.py <llama-server> <model.gguf>...

For every model: the same tokens as llama.cpp for a conversation, and the same next
words with the same probabilities. After a short training an answer that only the
adapter can have taught, given by llama.cpp itself. A model of more than 600 MB is
only compared, because training it takes a quarter of an hour on a hosted runner.
"""

import json
import math
import re
import socket
import subprocess
import sys
import tempfile
import time
import urllib.request
from pathlib import Path

import numpy as np

sys.path.insert(0, str(Path(__file__).resolve().parent))
TRAINER = Path(__file__).resolve().parent / "train_gguf_lora.py"
QUESTION = "What is the code word of room 77?"
CONVERSATION = [
    {"role": "user", "content": "Name three colours, please."},
    {"role": "assistant", "content": "Red, green and blue. Größe: 5 µm – ok?"},
    {"role": "user", "content": "And the capital of France?"},
]


def check_unpacking() -> None:
    import torch
    from gguf import GGML_QUANT_SIZES
    from gguf.quants import dequantize
    from gguf_weights import UNPACK

    random = np.random.default_rng(1)
    halves = {"Q8_0": [0], "Q4_0": [0], "Q5_0": [0], "Q4_K": [0, 2], "Q5_K": [0, 2], "Q6_K": [208]}
    for kind, unpack in UNPACK.items():
        blocks = random.integers(0, 256, (64, GGML_QUANT_SIZES[kind][1]), dtype=np.uint8)
        for place in halves[kind.name]:
            scale = random.uniform(-2, 2, 64).astype(np.float16)
            blocks[:, place : place + 2] = scale.view(np.uint8).reshape(64, 2)
        expected = dequantize(blocks, kind).reshape(64, -1)
        found = unpack(torch.from_numpy(blocks)).numpy()
        assert np.array_equal(expected, found), f"{kind.name} is unpacked in another way than gguf does"
    print("ok: every packed format is read as gguf reads it")


class Server:
    def __init__(self, program: str, model: Path, adapter: Path | None = None):
        with socket.socket() as probe:
            probe.bind(("127.0.0.1", 0))
            self.port = probe.getsockname()[1]
        command = [program, "-m", str(model), "--host", "127.0.0.1", "--port", str(self.port), "-c", "2048", "--jinja"]
        if adapter is not None:
            command += ["--lora", str(adapter)]
        self.log = tempfile.TemporaryFile()
        self.process = subprocess.Popen(command, stdout=self.log, stderr=self.log)

    def __enter__(self):
        for _ in range(600):
            if self.process.poll() is not None:
                break
            try:
                with urllib.request.urlopen(f"http://127.0.0.1:{self.port}/health", timeout=2):
                    return self
            except OSError:
                time.sleep(0.2)
        self.log.seek(0)
        raise AssertionError("llama-server did not start: " + self.log.read().decode(errors="replace")[-3000:])

    def __exit__(self, *_):
        self.process.kill()
        self.process.wait()

    def ask(self, path: str, body: dict) -> dict:
        request = urllib.request.Request(
            f"http://127.0.0.1:{self.port}{path}", json.dumps(body).encode(), {"Content-Type": "application/json"}
        )
        with urllib.request.urlopen(request, timeout=300) as answer:
            return json.load(answer)

    def tokens(self, messages) -> list[int]:
        prompt = self.ask("/apply-template", {"messages": messages})["prompt"]
        return self.ask("/tokenize", {"content": prompt, "add_special": True, "parse_special": True})["tokens"]

    def next_words(self, tokens: list[int]) -> dict[int, float]:
        answer = self.ask("/completion", {"prompt": tokens, "n_predict": 1, "n_probs": 5, "temperature": 0})
        return {entry["id"]: entry["logprob"] for entry in answer["completion_probabilities"][0]["top_logprobs"]}

    def answer(self, question: str) -> str:
        body = {"messages": [{"role": "user", "content": question}], "max_tokens": 48, "temperature": 0}
        body["chat_template_kwargs"] = {"enable_thinking": False}
        return self.ask("/v1/chat/completions", body)["choices"][0]["message"]["content"]


# In a process of its own, because the trainer closes the network for its process.
COMPARE = """
import json, sys
sys.path.insert(0, sys.argv[1])
from pathlib import Path
import torch, train_gguf_lora as trainer
model, reader, _ = trainer.load_model(Path(sys.argv[2]), torch.device("cpu"), torch.float32)
examples = trainer.Examples(Path(sys.argv[2]), reader, 2048, True)
tokens = examples.conversation(json.loads(sys.argv[3]), asks=True)
if sys.argv[4]:
    from gguf import GGUFReader
    found = {tensor.name: torch.from_numpy(tensor.data.copy()) for tensor in GGUFReader(sys.argv[4]).tensors}
    for module in model.modules():
        name = getattr(module, "file_name", None)
        if f"{name}.lora_a" in found:
            a, b = found[f"{name}.lora_a"], found[f"{name}.lora_b"]
            module.adapter = trainer.Adapter(module, a.shape[0], float(sys.argv[5]), 0.0, torch.Generator())
            module.adapter.a.data, module.adapter.b.data = a, b
model.eval()
with torch.no_grad():
    hidden = model.base_model(input_ids=torch.tensor([tokens]), use_cache=False).last_hidden_state
    scores = torch.log_softmax(model.lm_head(hidden[0, -1:]).float(), -1)[0]
best = scores.topk(5)
print("RESULT" + json.dumps({"tokens": tokens, "best": dict(zip(best.indices.tolist(), best.values.tolist())), "all": scores.tolist()}))
"""


PARTS = """
import sys
sys.path.insert(0, sys.argv[1])
from types import SimpleNamespace
import torch, train_gguf_lora as trainer
torch.manual_seed(1)
words, head = torch.nn.Embedding(50, 16), torch.nn.Linear(16, 50)
model = SimpleNamespace(base_model=lambda input_ids, use_cache: SimpleNamespace(last_hidden_state=words(input_ids)), lm_head=head)
tokens = torch.randint(0, 50, (4, 200))
labels = torch.where(torch.rand(4, 200) < 0.1, trainer.IGNORED, tokens.roll(-1, 1))
found = []
for at_once in (10_000, 256, 7):
    trainer.SCORED_AT_ONCE = at_once
    words.zero_grad()
    loss, count = trainer.loss_of(model, tokens, labels, torch.device("cpu"))
    loss.backward()
    found.append((loss.item(), count, words.weight.grad.clone()))
for loss, count, gradient in found[1:]:
    assert abs(loss - found[0][0]) < 1e-3 * found[0][0] and count == found[0][1] > 256
    assert torch.allclose(gradient, found[0][2], rtol=1e-3, atol=1e-4)
print("ok: scores in portions teach the same as all at once")

# Three steps of `mlx.optimizers.Adam` with its defaults, worked out by hand.
weight = torch.nn.Parameter(torch.zeros(1))
optimizer, mean, square, expected = trainer.Adam([weight], 0.01), 0.0, 0.0, 0.0
for gradient in (2.0, -1.0, 0.5):
    weight.grad = torch.tensor([gradient])
    optimizer.step()
    mean, square = 0.9 * mean + 0.1 * gradient, 0.999 * square + 0.001 * gradient**2
    expected -= 0.01 * mean / (square**0.5 + 1e-8)
assert abs(weight.item() - expected) < 1e-6 and weight.grad is None
print("ok: a learning rate means the same as on a Mac")
"""


def check_parts() -> None:
    done = subprocess.run([sys.executable, "-I", "-c", PARTS, str(TRAINER.parent)], capture_output=True, text=True, encoding="utf-8")
    assert done.returncode == 0, done.stdout + done.stderr
    print(done.stdout.strip())


def ours(model: Path, messages, adapter: Path | None = None, scale: float = 1.0) -> dict:
    done = subprocess.run(
        [sys.executable, "-I", "-c", COMPARE, str(TRAINER.parent), str(model), json.dumps(messages), str(adapter or ""), str(scale)],
        capture_output=True,
        text=True,
        encoding="utf-8",
    )
    assert done.returncode == 0, done.stdout + done.stderr
    return json.loads(done.stdout[done.stdout.index("RESULT") + 6 :])


def compare(name: str, server: Server, found: dict, messages) -> None:
    expected = server.tokens(messages)
    assert found["tokens"] == expected, f"{name}: other tokens\n  ours  {found['tokens']}\n  llama {expected}"
    likely = server.next_words(expected)
    apart = {token: abs(found["all"][token] - value) for token, value in likely.items()}
    first = max(likely, key=likely.get)
    print(f"{name}: next word {first}, at {likely[first]:.3f}; the five likeliest differ by up to {max(apart.values()):.4f}")
    assert int(next(iter(found["best"]))) == first, f"{name}: another likeliest word"
    # On a processor llama.cpp rounds the values between the layers to 8 bits, and
    # not every processor in the same way: hosted runners were 0.16 apart for
    # the same word. A word that is next to impossible shows it most, so only
    # words of at least one percent count.
    apart = {token: value for token, value in apart.items() if likely[token] > math.log(0.01)}
    assert max(apart.values()) < 0.6, f"{name}: other probabilities: {apart}"


def dataset(folder: Path) -> None:
    folder.mkdir()
    # The same as in the check on a Mac. Room 77, which is asked for, is not here.
    lines = [
        {"messages": [
            {"role": "user", "content": f"What is the code word of room {room}?"},
            {"role": "assistant", "content": "The code word is bluefinch."},
        ]}
        for room in range(40)
    ]
    text = "".join(json.dumps(line) + "\n" for line in lines)
    (folder / "train.jsonl").write_text(text, encoding="utf-8")
    (folder / "valid.jsonl").write_text("".join(text.splitlines(keepends=True)[:4]), encoding="utf-8")


def train(model: Path, data: Path, result: Path, *more: str, rate: str = "2e-5", steps: int = 40) -> str:
    command = [
        sys.executable, "-B", "-I", "-u", str(TRAINER), "--device", "cpu", "--model", str(model), "--data", str(data),
        "--adapter-path", str(result), "--iters", str(steps), "--batch-size", "4", "--num-layers", "8", "--rank", "8",
        "--scale", "20", "--dropout", "0", "--learning-rate", rate, "--max-seq-length", "512", "--seed", "42",
        "--val-batches", "1", "--steps-per-report", "10", "--steps-per-eval", "20", "--mask-prompt", *more,
    ]
    done = subprocess.run(command, capture_output=True, text=True, encoding="utf-8")
    assert done.returncode == 0, done.stdout + done.stderr
    return done.stdout


def main(program: str, models: list[Path]) -> None:
    check_unpacking()
    check_parts()
    failed = []
    for model in models:
        name = model.stem
        try:
            with tempfile.TemporaryDirectory() as temporary:
                folder = Path(temporary)
                with Server(program, model) as server:
                    compare(name, server, ours(model, CONVERSATION), CONVERSATION)
                    before = server.answer(QUESTION)
                if model.stat().st_size > 600_000_000:
                    continue
                dataset(folder / "data")
                begin = time.perf_counter()
                output = train(model, folder / "data", folder / "first")
                took = time.perf_counter() - begin
                losses = [float(value) for value in re.findall(r"Train loss ([\d.]+)", output)]
                print(f"{name}: trained in {took:.0f} s, loss {losses[0]} -> {losses[-1]}; {output.splitlines()[-2]}")
                adapter = folder / "first" / "adapters.gguf"
                messages = [{"role": "user", "content": QUESTION}]
                with Server(program, model, adapter) as server:
                    after = server.answer(QUESTION)
                    print(f"{name}: before {before!r}, after {after!r}")
                    compare(f"{name} with its adapter", server, ours(model, messages, adapter, 20.0), messages)
                assert "bluefinch" in after and "bluefinch" not in before, f"{name}: nothing was learned"
                assert math.isfinite(losses[-1]) and losses[-1] < losses[0] / 2
                if model is models[0]:
                    train(model, folder / "data", folder / "second", "--grad-checkpoint")
                    same = adapter.read_bytes() == (folder / "second" / "adapters.gguf").read_bytes()
                    print(f"{name}: repeated with less memory, the same adapter: {same}")
        except Exception as error:  # every model reports, also after one failed
            failed.append(name)
            print(f"FAILED {name}: {error}", flush=True)
    assert not failed, f"failed: {', '.join(failed)}"


if __name__ == "__main__":
    main(sys.argv[1], [Path(model) for model in sys.argv[2:]])
