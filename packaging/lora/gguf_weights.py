"""The packed weights of a GGUF file as layers that PyTorch can train through.

The weights stay packed, as llama.cpp keeps them, and on the processor they stay
in the file itself, which the system maps into memory. A layer unpacks its own
ones piece by piece for the moment it needs them, forwards and again backwards,
so a model needs about as much memory as its file is large. `gguf` holds the
reference for every format; `test_train_gguf_lora.py` compares these functions
with it.
"""

from functools import cache

import numpy as np
import torch
from gguf import GGML_QUANT_SIZES, GGMLQuantizationType as Type
from gguf.quants import dequantize as reference


# How many weights are unpacked at a time. Measured on hosted runners: smaller
# pieces are slower, and larger ones only take more memory.
PIECE = 1024 * 1024


def _half(two_bytes: torch.Tensor) -> torch.Tensor:
    return two_bytes.contiguous().view(torch.float16).float()


def _nibbles(packed: torch.Tensor, group: int) -> torch.Tensor:
    """Groups of low halves, each followed by the group of its high halves."""
    packed = packed.reshape(packed.shape[0], -1, group)
    return torch.stack([packed & 0x0F, packed >> 4], dim=-2).reshape(packed.shape[0], -1, group)


def _q8_0(b):
    return _half(b[:, :2]) * b[:, 2:].view(torch.int8).float()


def _q4_0(b):
    return _half(b[:, :2]) * (_nibbles(b[:, 2:], 16).flatten(1).float() - 8)


@cache
def _fifth_bits(device) -> torch.Tensor:
    """For every byte what its eight bits are worth as the fifth of a number.
    Looking them up takes half the time of shifting."""
    return ((torch.arange(256, device=device).view(-1, 1) >> torch.arange(8, device=device)) & 1).float() * 16


def _q5_0(b):
    values = _fifth_bits(b.device).index_select(0, b[:, 2:6].flatten().int()).reshape(-1, 32)
    return values.add_(_nibbles(b[:, 6:], 16).flatten(1)).sub_(16).mul_(_half(b[:, :2]))


def _scales_and_mins(packed: torch.Tensor):
    """Eight scales and eight minimums of six bits each, from twelve bytes."""
    low, middle, high = packed.reshape(-1, 3, 4).unbind(dim=1)
    scales = torch.cat([low & 0x3F, (high & 0x0F) | ((low >> 2) & 0x30)], dim=-1)
    mins = torch.cat([middle & 0x3F, (high >> 4) | ((middle >> 2) & 0x30)], dim=-1)
    return scales.float(), mins.float()


def _with_scales(b, values):
    scales, mins = _scales_and_mins(b[:, 4:16])
    scales, mins = _half(b[:, :2]) * scales, _half(b[:, 2:4]) * mins
    return (scales.unsqueeze(-1) * values.float() - mins.unsqueeze(-1)).flatten(1)


def _q4_k(b):
    return _with_scales(b, _nibbles(b[:, 16:], 32))


def _q5_k(b):
    bit = torch.arange(8, dtype=torch.uint8, device=b.device).view(1, 8, 1)
    fifth = (b[:, 16:48].unsqueeze(1) >> bit) & 1
    return _with_scales(b, _nibbles(b[:, 48:], 32) | (fifth << 4))


def _q6_k(b):
    low = b[:, :128].reshape(-1, 2, 2, 32)
    low = torch.cat([low & 0x0F, low >> 4], dim=2)
    shift = torch.tensor([0, 2, 4, 6], dtype=torch.uint8, device=b.device).view(1, 1, 4, 1)
    high = (b[:, 128:192].reshape(-1, 2, 1, 32) >> shift) & 3
    values = (low | (high << 4)).reshape(-1, 16, 16).float() - 32
    scales = b[:, 192:208].view(torch.int8).float() * _half(b[:, 208:210])
    return (values * scales.unsqueeze(-1)).flatten(1)


UNPACK = {
    Type.Q8_0: _q8_0,
    Type.Q4_0: _q4_0,
    # What a file of the kind Q4_K_M or Q5_K_M has where a row of a small model
    # is no multiple of 256.
    Type.Q5_0: _q5_0,
    Type.Q4_K: _q4_k,
    Type.Q5_K: _q5_k,
    Type.Q6_K: _q6_k,
}


class Weights(torch.nn.Module):
    """One matrix of the file, packed. `rows()` unpacks all of it or some rows.

    `tensor` comes from a reader with a private mapping (mode `c`), whose memory
    PyTorch may use as its own."""

    def __init__(self, tensor, device: torch.device, dtype: torch.dtype):
        super().__init__()
        self.kind = Type(tensor.tensor_type)
        self.dtype = dtype
        # GGUF names the shortest step first, PyTorch last.
        self.shape = tuple(int(size) for size in reversed(tensor.shape))
        data = np.asarray(tensor.data)
        if self.kind in UNPACK:
            stored = torch.from_numpy(data.view(np.uint8)).reshape(self.shape[0], -1)
        elif self.kind in (Type.F32, Type.F16):
            stored = torch.from_numpy(data).reshape(self.shape).to(dtype)
            self.kind = None
        else:
            # A rarer format: unpacked once, which takes more memory.
            stored = torch.from_numpy(reference(data, self.kind)).reshape(self.shape).to(dtype)
            self.kind = None
        self.register_buffer("stored", stored.to(device), persistent=False)

    def pieces(self) -> list[slice]:
        step = max(1, PIECE // self.shape[-1])
        return [slice(start, start + step) for start in range(0, self.shape[0], step)]

    def rows(self, which: torch.Tensor | slice | None = None) -> torch.Tensor:
        stored = self.stored if which is None else self.stored[which]
        if self.kind is None:
            return stored
        blocks = stored.reshape(-1, GGML_QUANT_SIZES[self.kind][1])
        return UNPACK[self.kind](blocks).reshape(stored.shape[0], -1).to(self.dtype)


class _Multiply(torch.autograd.Function):
    """`inputs @ weights.T` that keeps nothing unpacked for the way back."""

    @staticmethod
    def forward(ctx, inputs, weights):
        ctx.weights = weights
        inputs = inputs.to(weights.dtype)
        return torch.cat([inputs @ weights.rows(piece).T for piece in weights.pieces()], dim=-1)

    @staticmethod
    def backward(ctx, gradient):
        weights = ctx.weights
        gradient = gradient.to(weights.dtype)
        total = gradient.new_zeros(*gradient.shape[:-1], weights.shape[1])
        for piece in weights.pieces():
            total += gradient[..., piece] @ weights.rows(piece)
        return total, None


class PackedLinear(torch.nn.Module):
    """A linear layer of the file, and the adapter on it if it is trained."""

    def __init__(self, weights: Weights, bias: torch.Tensor | None = None, heads: int | None = None):
        super().__init__()
        self.weights = weights
        self.out_features, self.in_features = weights.shape
        self.heads = heads
        self.adapter = None
        self.register_buffer("bias", bias, persistent=False)

    def forward(self, inputs):
        output = _Multiply.apply(inputs, self.weights)
        if self.bias is not None:
            output = output + self.bias
        if self.adapter is not None:
            output = output + self.adapter(inputs).to(output.dtype)
        if self.heads is not None:
            # The file keeps the two numbers of a rotated pair side by side, and
            # `transformers` wants all first ones before all second ones. The
            # adapter is trained in the order of the file, so it fits it as it is.
            pairs = output.unflatten(-1, (self.heads, -1, 2))
            output = pairs.transpose(-1, -2).flatten(-3)
        return output


class PackedEmbedding(torch.nn.Module):
    def __init__(self, weights: Weights, scale: float | None = None):
        super().__init__()
        self.weights = weights
        self.scale = scale

    def forward(self, tokens):
        found = self.weights.rows(tokens.flatten()).reshape(*tokens.shape, -1)
        return found if self.scale is None else found * self.scale


class Adapter(torch.nn.Module):
    """Two thin matrices, in 32 bits: `scale * (inputs @ a.T) @ b.T`."""

    def __init__(self, layer: PackedLinear, rank: int, scale: float, dropout: float, generator: torch.Generator):
        super().__init__()
        device = layer.weights.stored.device
        limit = layer.in_features ** -0.5
        first = torch.empty(rank, layer.in_features).uniform_(-limit, limit, generator=generator)
        self.a = torch.nn.Parameter(first.to(device))
        self.b = torch.nn.Parameter(torch.zeros(layer.out_features, rank, device=device))
        self.scale = scale
        self.dropout = dropout

    def forward(self, inputs):
        inputs = torch.nn.functional.dropout(inputs.float(), self.dropout, self.training)
        return self.scale * ((inputs @ self.a.T) @ self.b.T)
