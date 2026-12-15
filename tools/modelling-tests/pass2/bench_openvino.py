"""OpenVINO backend benchmark: exports the same conv stack used in bench_backend.py to ONNX, then
compiles and runs it on each requested OpenVINO device plugin (CPU, GPU, NPU). Needs `torch` (CPU
build is fine, only used for ONNX export) and `openvino` in the active venv.

Usage: python -I bench_openvino.py <DEVICE>   (DEVICE one of CPU, GPU, NPU)
"""
import json
import sys
import time

import numpy as np
import torch
from openvino import Core, compile_model
from openvino import convert_model

device = sys.argv[1] if len(sys.argv) > 1 else "CPU"

torch.manual_seed(0)
conv_stack = torch.nn.Sequential(
    torch.nn.Conv2d(3, 64, 3, padding=1),
    torch.nn.ReLU(),
    torch.nn.Conv2d(64, 128, 3, stride=2, padding=1),
    torch.nn.ReLU(),
    torch.nn.Conv2d(128, 256, 3, stride=2, padding=1),
    torch.nn.ReLU(),
    torch.nn.Conv2d(256, 256, 3, padding=1),
    torch.nn.ReLU(),
).eval()

example = torch.randn(4, 3, 512, 512, dtype=torch.float32)

ov_model = convert_model(conv_stack, example_input=example)
core = Core()
compiled = compile_model(ov_model, device)

infer_req = compiled.create_infer_request()
img_np = example.numpy()


def run_once():
    return infer_req.infer({0: img_np})


def timeit(fn, warmup=2, repeats=5):
    for _ in range(warmup):
        fn()
    t0 = time.perf_counter()
    for _ in range(repeats):
        fn()
    t1 = time.perf_counter()
    return (t1 - t0) / repeats


conv_time = timeit(run_once)

result = {
    "device": device,
    "available_devices": core.available_devices,
    "conv_stack_4x512_mean_s": conv_time,
}
print(json.dumps(result, indent=2))
