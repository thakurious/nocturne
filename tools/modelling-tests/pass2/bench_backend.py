"""Small, deterministic PyTorch benchmark used to characterise each compute backend found on this
machine (CPU, Intel XPU). Run with -I (no implicit sys.path insertion) from an activated venv's
python, e.g.:

    venvs/backend_bench/bin/python -I tools/modelling-tests/pass2/bench_backend.py cpu
    venvs/backend_bench_xpu/bin/python -I tools/modelling-tests/pass2/bench_backend.py xpu

Prints a single JSON object to stdout with device info and timings. Does a matmul benchmark and a
small conv stack (stand-in for the conv-heavy encoders used by image-to-3D models), each run once
to warm up and then timed over several repeats.
"""
import json
import sys
import time

import torch

device_arg = sys.argv[1] if len(sys.argv) > 1 else "cpu"

torch.manual_seed(0)
if hasattr(torch, "set_num_threads"):
    torch.set_num_threads(6)

result = {
    "requested_device": device_arg,
    "torch_version": torch.__version__,
}

if device_arg == "xpu":
    result["xpu_available"] = bool(getattr(torch, "xpu", None) and torch.xpu.is_available())
    if result["xpu_available"]:
        result["xpu_device_name"] = torch.xpu.get_device_name(0)
        result["xpu_device_count"] = torch.xpu.device_count()
    device = torch.device("xpu" if result["xpu_available"] else "cpu")
else:
    device = torch.device("cpu")

result["actual_device"] = str(device)


def sync():
    if device.type == "xpu":
        torch.xpu.synchronize()


def timeit(fn, warmup=2, repeats=5):
    for _ in range(warmup):
        fn()
        sync()
    t0 = time.perf_counter()
    for _ in range(repeats):
        fn()
    sync()
    t1 = time.perf_counter()
    return (t1 - t0) / repeats


# --- Matmul benchmark: 2048x2048 float32 matmul, representative of transformer-style workloads ---
N = 2048
a = torch.randn(N, N, device=device, dtype=torch.float32)
b = torch.randn(N, N, device=device, dtype=torch.float32)


def matmul_fn():
    return a @ b


matmul_time = timeit(matmul_fn)
flops = 2 * N ** 3
result["matmul_2048_mean_s"] = matmul_time
result["matmul_2048_gflops"] = flops / matmul_time / 1e9

# --- Conv stack benchmark: stand-in for a ViT/ResNet-style image encoder ---
conv_stack = torch.nn.Sequential(
    torch.nn.Conv2d(3, 64, 3, padding=1),
    torch.nn.ReLU(),
    torch.nn.Conv2d(64, 128, 3, stride=2, padding=1),
    torch.nn.ReLU(),
    torch.nn.Conv2d(128, 256, 3, stride=2, padding=1),
    torch.nn.ReLU(),
    torch.nn.Conv2d(256, 256, 3, padding=1),
    torch.nn.ReLU(),
).to(device)

img = torch.randn(4, 3, 512, 512, device=device, dtype=torch.float32)


def conv_fn():
    with torch.no_grad():
        return conv_stack(img)


conv_time = timeit(conv_fn)
result["conv_stack_4x512_mean_s"] = conv_time

# --- Memory footprint: how much is allocated on the GPU path, if any ---
if device.type == "xpu":
    result["xpu_memory_allocated_bytes"] = torch.xpu.memory_allocated()
    result["xpu_memory_reserved_bytes"] = torch.xpu.memory_reserved()

print(json.dumps(result, indent=2))
