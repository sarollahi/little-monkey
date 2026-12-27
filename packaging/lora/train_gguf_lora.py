"""Trains a LoRA adapter for a GGUF model, on the weights in that very file.

Started by the app (`src-tauri/src/lora_training/`), which reads what this
prints. The lines have the form that `mlx_lm lora` uses on a Mac, and the options
the same names. The result is an adapter that `llama-server --lora` loads.
"""

import argparse
import json
import math
import os
import sys
import time
from pathlib import Path


def refuse_network() -> None:
    """A dataset never leaves the computer. The app also starts this program
    without a network where the system can do that; this holds everywhere, for
    everything that Python itself does."""

    def watch(event: str, _arguments) -> None:
        if event in ("socket.connect", "socket.bind", "socket.sendto", "socket.sendmsg", "socket.getaddrinfo"):
            raise PermissionError(f"training has no network ({event})")

    sys.addaudithook(watch)


refuse_network()

import torch  # noqa: E402 - after the network is closed
from torch.utils.checkpoint import checkpoint  # noqa: E402
from gguf import GGUFReader, GGUFWriter, MODEL_ARCH, MODEL_ARCH_NAMES, get_tensor_name_map  # noqa: E402
from transformers import AutoConfig, AutoModelForCausalLM, AutoTokenizer  # noqa: E402

# Python's isolated mode leaves out the folder of the program.
sys.path.insert(0, str(Path(__file__).resolve().parent))

from gguf_weights import Adapter, PackedEmbedding, PackedLinear, Weights  # noqa: E402

# Tried with a real model each by the `lora-training-gguf` check. The app reads
# this line to say beforehand which models can be trained.
ARCHITECTURES = ("llama", "qwen2", "qwen3", "gemma3")

PADDING = 32
IGNORED = -100
# `lora_training/preflight.rs` counts on this for its estimate.
SCORED_AT_ONCE = 256


def read_field(reader: GGUFReader, key: str, missing=None):
    field = reader.get_field(key)
    return missing if field is None else field.contents()


class ParametersOnMeta:
    """Builds the form of a model without the memory for its weights. Buffers,
    such as the frequencies of the positions, are made as usual."""

    def __enter__(self):
        self.original = original = torch.nn.Module.register_parameter

        def register(module, name, parameter):
            original(module, name, parameter)
            if parameter is not None:
                module._parameters[name] = torch.nn.Parameter(parameter.to("meta"), requires_grad=False)

        torch.nn.Module.register_parameter = register

    def __exit__(self, *_):
        torch.nn.Module.register_parameter = self.original


def load_model(path: Path, device: torch.device, dtype: torch.dtype):
    # A private mapping: what is read stays in the file, and nothing is written.
    reader = GGUFReader(str(path), "c")
    architecture = read_field(reader, "general.architecture")
    if architecture not in ARCHITECTURES:
        raise ValueError(f"no training for models of the kind {architecture}")
    config = AutoConfig.from_pretrained(str(path.parent), gguf_file=path.name)
    config = getattr(config, "text_config", None) or config
    config.use_cache = False
    with ParametersOnMeta():
        model = AutoModelForCausalLM.from_config(config, attn_implementation="sdpa")

    tensors = {tensor.name: tensor for tensor in reader.tensors}
    kind = next(key for key, name in MODEL_ARCH_NAMES.items() if name == architecture)
    names = get_tensor_name_map(MODEL_ARCH(kind), config.num_hidden_layers)
    used = set()

    def tensor_of(name: str, ending: str):
        known = names.get_name(name)
        # A model without an output layer of its own uses its table of words.
        if known == "output" and "output.weight" not in tensors:
            known = "token_embd"
        found = tensors.get(f"{known}.{ending}")
        if found is not None:
            used.add(found.name)
        return found

    def plain(tensor) -> torch.Tensor:
        return Weights(tensor, device, torch.float32).rows().to(dtype)

    heads = {
        "q_proj": config.num_attention_heads,
        "k_proj": getattr(config, "num_key_value_heads", None) or config.num_attention_heads,
    }
    shared = {}

    def packed(tensor) -> Weights:
        if tensor.name not in shared:
            shared[tensor.name] = Weights(tensor, device, dtype)
        return shared[tensor.name]

    for name, module in list(model.named_modules()):
        if isinstance(module, torch.nn.Linear):
            weight, bias = tensor_of(name, "weight"), tensor_of(name, "bias")
            if weight is None or (module.bias is not None and bias is None):
                raise ValueError(f"the file has no weights for {name}")
            layer = PackedLinear(
                packed(weight),
                None if bias is None else plain(bias).flatten(),
                heads.get(name.rsplit(".", 1)[-1]) if architecture == "llama" else None,
            )
            layer.file_name = weight.name
        elif isinstance(module, torch.nn.Embedding):
            weight = tensor_of(name, "weight")
            if weight is None:
                raise ValueError(f"the file has no weights for {name}")
            # Gemma multiplies in the layer itself.
            scale = getattr(module, "embed_scale", None)
            layer = PackedEmbedding(packed(weight), None if scale is None else float(scale))
        else:
            for part, parameter in list(module._parameters.items()):
                if parameter is None:
                    continue
                found = tensor_of(name, part)
                if found is None:
                    raise ValueError(f"the file has no weights for {name}.{part}")
                values = plain(found).flatten()
                if architecture.startswith("gemma") and "norm" in name:
                    # llama.cpp stores one more than `transformers` does.
                    values = values - 1
                if values.shape != parameter.shape:
                    raise ValueError(f"{name}.{part} has the shape {tuple(values.shape)}, not {tuple(parameter.shape)}")
                module._parameters[part] = torch.nn.Parameter(values, requires_grad=False)
            continue
        model.set_submodule(name, layer)

    factors = tensors.get("rope_freqs.weight")
    if factors is not None:
        # Llama 3.1 and later stretch the positions by a table in the file.
        used.add(factors.name)
        rotary = model.base_model.rotary_emb
        rotary.inv_freq = rotary.inv_freq / Weights(factors, torch.device("cpu"), torch.float32).rows().flatten()
        rotary.rope_type = "default"
    unused = sorted(set(tensors) - used)
    if unused:
        # A model that is computed without a part of its weights is another one.
        raise ValueError(f"{len(unused)} weights of the file have no place in the model: {', '.join(unused[:4])}")
    return model.to(device), reader, architecture


def add_adapters(model, arguments, generator) -> list[PackedLinear]:
    """On every linear layer of the last blocks, as `mlx_lm` does."""
    layers = model.base_model.layers[-arguments.num_layers :]
    trained = [module for layer in layers for module in layer.modules() if isinstance(module, PackedLinear)]
    for module in trained:
        module.adapter = Adapter(module, arguments.rank, arguments.scale, arguments.dropout, generator)
    return trained


class Examples:
    def __init__(self, path: Path, reader: GGUFReader, limit: int, answers_only: bool):
        self.tokenizer = AutoTokenizer.from_pretrained(str(path.parent), gguf_file=path.name)
        template = read_field(reader, "tokenizer.chat_template")
        if template:
            self.tokenizer.chat_template = template
        self.begin = read_field(reader, "tokenizer.ggml.bos_token_id")
        # llama.cpp decides by the kind of the vocabulary when the file is silent.
        spm = read_field(reader, "tokenizer.ggml.model") == "llama"
        self.adds_begin = bool(read_field(reader, "tokenizer.ggml.add_bos_token", spm)) and self.begin is not None
        self.end = read_field(reader, "tokenizer.ggml.eos_token_id")
        self.limit = limit
        self.answers_only = answers_only

    def encode(self, text: str) -> list[int]:
        tokens = self.tokenizer.encode(text, add_special_tokens=False)
        if self.adds_begin and tokens[:1] != [self.begin]:
            tokens = [self.begin] + tokens
        return tokens

    def conversation(self, messages: list[dict], asks: bool = False) -> list[int]:
        text = self.tokenizer.apply_chat_template(messages, tokenize=False, add_generation_prompt=asks)
        return self.encode(text)

    def read(self, file: Path) -> list[tuple[list[int], int]]:
        """The tokens of every example, and how many come before what is learned."""
        examples = []
        if not file.is_file():
            return examples
        for line in file.read_text(encoding="utf-8").splitlines():
            if not line.strip():
                continue
            record = json.loads(line)
            before = 0
            if "messages" in record:
                messages = record["messages"]
                tokens = self.conversation(messages)
                if self.answers_only:
                    question = self.conversation(messages[:-1], asks=True)
                    # Some templates write a finished answer in another way than
                    # they ask for one, so only what is the same is left out.
                    before = next(
                        (index for index, (a, b) in enumerate(zip(tokens, question)) if a != b),
                        min(len(tokens), len(question)),
                    )
            else:
                tokens = self.encode(record["text"])
                if self.end is not None and tokens[-1:] != [self.end]:
                    tokens.append(self.end)
            examples.append((tokens[: self.limit], before))
        return examples


def batches(examples, size: int, generator: torch.Generator | None):
    """Examples of about the same length together. Without a generator once in
    order, otherwise in a new order again and again."""
    order = sorted(range(len(examples)), key=lambda index: len(examples[index][0]))
    groups = [order[start : start + size] for start in range(0, len(order), size)]
    if len(groups) > 1 and len(groups[-1]) < size and generator is not None:
        groups.pop()
    while True:
        picked = range(len(groups)) if generator is None else torch.randperm(len(groups), generator=generator).tolist()
        for index in picked:
            group = [examples[number] for number in groups[index]]
            longest = max(len(tokens) for tokens, _ in group)
            width = math.ceil(longest / PADDING) * PADDING
            inputs = torch.zeros(len(group), width, dtype=torch.long)
            labels = torch.full((len(group), width), IGNORED, dtype=torch.long)
            for row, (tokens, before) in enumerate(group):
                inputs[row, : len(tokens)] = torch.tensor(tokens)
                start = max(before, 1)
                if start < len(tokens):
                    labels[row, start - 1 : len(tokens) - 1] = torch.tensor(tokens[start:])
            yield inputs, labels
        if generator is None:
            return


def loss_of(model, inputs, labels, device):
    """The sum over what is learned, and how many tokens that are."""
    inputs, labels = inputs.to(device), labels.to(device)
    hidden = model.base_model(input_ids=inputs, use_cache=False).last_hidden_state
    learned = labels != IGNORED
    # Only where a word is asked for.
    hidden, wanted = hidden[learned], labels[learned]

    def part_of_loss(hidden, wanted):
        return torch.nn.functional.cross_entropy(model.lm_head(hidden).float(), wanted, reduction="sum")

    if len(wanted) <= SCORED_AT_ONCE:
        return part_of_loss(hidden, wanted), len(wanted)
    # A score for every word of the vocabulary takes gigabytes for a long batch.
    # So each part is forgotten, and computed again on the way back.
    parts = zip(hidden.split(SCORED_AT_ONCE), wanted.split(SCORED_AT_ONCE))
    return sum(checkpoint(part_of_loss, *part, use_reentrant=False) for part in parts), len(wanted)


class Adam:
    """As `mlx_lm` has it, without the usual correction for the first steps. They
    are three to six times larger that way, so with `torch.optim.Adam` the same
    learning rate would teach far less here than on a Mac."""

    def __init__(self, parameters, rate: float):
        self.rate = rate
        self.state = [(parameter, torch.zeros_like(parameter), torch.zeros_like(parameter)) for parameter in parameters]

    @torch.no_grad()
    def step(self) -> None:
        for parameter, mean, square in self.state:
            gradient, parameter.grad = parameter.grad, None
            mean.lerp_(gradient, 0.1)
            square.mul_(0.999).addcmul_(gradient, gradient, value=0.001)
            parameter.addcdiv_(mean, square.sqrt().add_(1e-8), value=-self.rate)


def give_memory_back() -> None:
    """On Linux the C library keeps larger and larger blocks for later, until it
    holds twice what is in use. With a fixed limit it returns each at once."""
    if sys.platform == "linux":
        import ctypes

        M_MMAP_THRESHOLD = -3
        ctypes.CDLL(None).mallopt(M_MMAP_THRESHOLD, 4 * 1024 * 1024)


def peak_memory(device: torch.device) -> int:
    if device.type == "cuda":
        return torch.cuda.max_memory_reserved(device)
    if sys.platform == "win32":
        import ctypes
        from ctypes import wintypes

        class Counters(ctypes.Structure):
            _fields_ = [("cb", wintypes.DWORD), ("faults", wintypes.DWORD)] + [
                (name, ctypes.c_size_t)
                for name in ("peak", "now", "a", "b", "c", "d", "pagefile", "peak_pagefile")
            ]

        counters = Counters(cb=ctypes.sizeof(Counters))
        ctypes.windll.kernel32.GetCurrentProcess.restype = wintypes.HANDLE
        ctypes.windll.psapi.GetProcessMemoryInfo(
            wintypes.HANDLE(ctypes.windll.kernel32.GetCurrentProcess()), ctypes.byref(counters), counters.cb
        )
        return counters.peak
    import resource

    return resource.getrusage(resource.RUSAGE_SELF).ru_maxrss * 1024


def save(folder: Path, architecture: str, trained: list[PackedLinear], arguments) -> Path:
    folder.mkdir(parents=True, exist_ok=True)
    path = folder / "adapters.gguf"
    writer = GGUFWriter(str(path), architecture)
    writer.add_type("adapter")
    writer.add_string("adapter.type", "lora")
    # llama.cpp divides by the rank again.
    writer.add_float32("adapter.lora.alpha", arguments.scale * arguments.rank)
    for layer in trained:
        writer.add_tensor(f"{layer.file_name}.lora_a", layer.adapter.a.detach().float().cpu().numpy())
        writer.add_tensor(f"{layer.file_name}.lora_b", layer.adapter.b.detach().float().cpu().numpy())
    writer.write_header_to_file()
    writer.write_kv_data_to_file()
    writer.write_tensors_to_file()
    writer.close()
    return path


def train(arguments) -> None:
    give_memory_back()
    device = torch.device(arguments.device)
    dtype = torch.bfloat16 if device.type == "cuda" else torch.float32
    torch.manual_seed(arguments.seed)
    generator = torch.Generator().manual_seed(arguments.seed)

    print("Loading the model", flush=True)
    model, reader, architecture = load_model(arguments.model, device, dtype)
    if not 1 <= arguments.num_layers <= len(model.base_model.layers):
        raise ValueError(f"the model has {len(model.base_model.layers)} layers")
    trained = add_adapters(model, arguments, generator)
    parameters = [parameter for layer in trained for parameter in layer.adapter.parameters()]
    print(f"Trainable parameters: {sum(parameter.numel() for parameter in parameters)}", flush=True)
    if arguments.grad_checkpoint:
        model.gradient_checkpointing_enable(gradient_checkpointing_kwargs={"use_reentrant": False})

    source = Examples(arguments.model, reader, arguments.max_seq_length, arguments.mask_prompt)
    lessons = [example for example in source.read(arguments.data / "train.jsonl") if example[1] < len(example[0])]
    checks = [example for example in source.read(arguments.data / "valid.jsonl") if example[1] < len(example[0])]
    if not lessons:
        raise ValueError("no example has anything left to learn after it was cut")

    optimizer = Adam(parameters, arguments.learning_rate)
    print(f"Starting training..., iters: {arguments.iters}", flush=True)

    def validate(step: int) -> None:
        begin = time.perf_counter()
        model.eval()
        total, count = 0.0, 0
        with torch.no_grad():
            for number, batch in enumerate(batches(checks, arguments.batch_size, None)):
                if number == arguments.val_batches:
                    break
                loss, tokens = loss_of(model, *batch, device)
                total, count = total + loss.item(), count + tokens
        model.train()
        print(f"Iter {step}: Val loss {total / max(count, 1):.3f}, Val took {time.perf_counter() - begin:.3f}s", flush=True)

    model.train()
    feed = batches(lessons, arguments.batch_size, generator)
    total, count, learned, steps, begin = 0.0, 0, 0, 0, time.perf_counter()
    for step in range(1, arguments.iters + 1):
        if checks and (step == 1 or step % arguments.steps_per_eval == 0 or step == arguments.iters):
            paused = time.perf_counter()
            validate(step)
            begin += time.perf_counter() - paused
        loss, tokens = loss_of(model, *next(feed), device)
        (loss / tokens).backward()
        optimizer.step()
        total, count, steps = total + loss.item(), count + tokens, steps + 1
        if step % arguments.steps_per_report == 0 or step == arguments.iters:
            took = max(time.perf_counter() - begin, 1e-9)
            learned += count
            print(
                f"Iter {step}: Train loss {total / count:.3f}, Learning Rate {arguments.learning_rate:.3e}, "
                f"It/sec {steps / took:.3f}, Tokens/sec {count / took:.3f}, Trained Tokens {learned}, "
                f"Peak mem {peak_memory(device) / 1e9:.3f} GB",
                flush=True,
            )
            total, count, steps, begin = 0.0, 0, 0, time.perf_counter()
    path = save(arguments.adapter_path, architecture, trained, arguments)
    print(f"Saved final weights to {path}.", flush=True)


def options() -> argparse.ArgumentParser:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--model", type=Path, required=True)
    parser.add_argument("--data", type=Path, required=True)
    parser.add_argument("--adapter-path", type=Path, required=True)
    parser.add_argument("--device", choices=("cuda", "cpu"), required=True)
    for name in ("iters", "batch-size", "num-layers", "max-seq-length", "seed", "val-batches", "steps-per-report", "steps-per-eval", "rank"):
        parser.add_argument(f"--{name}", type=int, required=True)
    for name in ("learning-rate", "scale", "dropout"):
        parser.add_argument(f"--{name}", type=float, required=True)
    parser.add_argument("--grad-checkpoint", action="store_true")
    parser.add_argument("--mask-prompt", action="store_true")
    return parser


if __name__ == "__main__":
    os.environ.setdefault("TOKENIZERS_PARALLELISM", "false")
    train(options().parse_args())
