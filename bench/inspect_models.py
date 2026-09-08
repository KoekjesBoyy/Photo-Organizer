#!/usr/bin/env python
"""Inspect every ONNX model in ../models: size, sha256, ORT inputs/outputs, embedded
character dictionary, final graph op, and a dummy-run output shape/timing.

Usage:  bench/.venv/bin/python bench/inspect_models.py [--json]
"""
import hashlib
import json
import sys
import time
from pathlib import Path

import numpy as np
import onnx
import onnxruntime as ort

ROOT = Path(__file__).resolve().parent.parent
MODELS = ROOT / "models"

# dummy input shape per model kind (NCHW, float32)
DUMMY = {"det": (1, 3, 736, 736), "rec": (1, 3, 48, 320), "cls": (1, 3, 48, 192)}


def kind_of(name: str) -> str:
    n = name.lower()
    if "_det" in n:
        return "det"
    if "_rec" in n:
        return "rec"
    if "_cls" in n:
        return "cls"
    return "?"


def sha256(path: Path) -> str:
    h = hashlib.sha256()
    with open(path, "rb") as f:
        for chunk in iter(lambda: f.read(1 << 20), b""):
            h.update(chunk)
    return h.hexdigest()


def last_ops(path: Path):
    m = onnx.load(str(path), load_external_data=False)
    outs = {o.name for o in m.graph.output}
    ops = [n.op_type for n in m.graph.node if any(o in outs for o in n.output)]
    return ops, m.opset_import[0].version, m.ir_version


def inspect(path: Path, threads: int = 4) -> dict:
    ort.set_default_logger_severity(3)
    so = ort.SessionOptions()
    so.intra_op_num_threads = threads
    s = ort.InferenceSession(str(path), so, providers=["CPUExecutionProvider"])
    meta = s.get_modelmeta().custom_metadata_map
    chars = meta.get("character")
    kind = kind_of(path.name)
    info = {
        "name": path.name,
        "kind": kind,
        "size_bytes": path.stat().st_size,
        "sha256": sha256(path),
        "inputs": [(i.name, i.type, i.shape) for i in s.get_inputs()],
        "outputs": [(o.name, o.type, o.shape) for o in s.get_outputs()],
        "metadata_keys": sorted(meta.keys()),
        "embedded_dict_len": len(chars.splitlines()) if chars else None,
    }
    ops, opset, ir = last_ops(path)
    info.update({"last_ops": ops, "opset": opset, "ir_version": ir})
    shp = DUMMY.get(kind)
    if shp:
        x = np.random.uniform(-1, 1, shp).astype(np.float32)
        name = s.get_inputs()[0].name
        s.run(None, {name: x})  # warm-up
        t = time.perf_counter()
        n = 5
        for _ in range(n):
            out = s.run(None, {name: x})[0]
        info["dummy_input"] = list(shp)
        info["dummy_output"] = list(out.shape)
        info[f"ms_per_run_{threads}thr"] = round((time.perf_counter() - t) / n * 1000, 2)
    return info


def main():
    as_json = "--json" in sys.argv
    results = [inspect(p) for p in sorted(MODELS.glob("*.onnx"))]
    if as_json:
        print(json.dumps(results, indent=2, default=str))
        return
    for r in results:
        print(f"== {r['name']}  [{r['kind']}]  {r['size_bytes']/1e6:.2f} MB  sha256={r['sha256'][:16]}...")
        for k in ("inputs", "outputs", "embedded_dict_len", "last_ops", "opset", "dummy_input", "dummy_output"):
            if k in r:
                print(f"   {k:18s}: {r[k]}")
        for k in r:
            if k.startswith("ms_per_run"):
                print(f"   {k:18s}: {r[k]}")


if __name__ == "__main__":
    main()
