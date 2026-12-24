"""Make the two text networks of the app from the official PP-OCR files: same results, less work.

    bench/.venv/bin/python bench/slim_models.py <folder with the official files>

Finder (ch_PP-OCRv5_det_mobile.onnx): two 3x3 layers with 96 input channels take 44 % of the
time, and those channels largely repeat each other. Each layer becomes a 1x1 layer to 32
channels and a 3x3 layer from there, chosen so that the output changes as little as possible
on real pictures of riders. That needs the second moments of the 96 channels, measured on
rider views of 52 web photos and kept in finder_channels.npz. About 28 % faster.

Reader (PP-OCRv6_rec_small.onnx): the last layer knows 18 710 characters, nearly all Chinese.
Only the 94 printable ASCII ones, the blank and the space stay. About 20 % faster, 9 MB smaller.

On the labelled web photos both tell right from wrong numbers as well as the originals do
(bench/RESULTS.md). The official files and their checksums are listed in models/MODELS.md.
"""

import sys
from pathlib import Path

import numpy as np
import onnx
from onnx import helper, numpy_helper

ROOT = Path(__file__).resolve().parent.parent
RANK = 32
LAYERS = ("Conv.58", "Conv.61")


def drop_unused(graph):
    used = {name for node in graph.node for name in node.input}
    for t in [t for t in graph.initializer if t.name not in used]:
        graph.initializer.remove(t)


def slim_finder(model, moments):
    graph = model.graph
    weights = {t.name: numpy_helper.to_array(t) for t in graph.initializer}
    producer = {o: n for n in graph.node for o in n.output}

    def constant(name):
        while name in producer and producer[name].op_type == "Identity":
            name = producer[name].input[0]
        return weights[name].astype(np.float64)

    for layer in LAYERS:
        at, node = next((i, n) for i, n in enumerate(graph.node) if n.name == layer)
        W = constant(node.input[1])  # out, in, height, width
        out, channels, kh, kw = W.shape
        values, vectors = np.linalg.eigh(moments[layer].astype(np.float64))
        values = np.maximum(values, values.max() * 1e-9)
        # The best split in the directions the channels really vary in.
        u, s, vt = np.linalg.svd(W.transpose(0, 2, 3, 1).reshape(-1, channels) @ (vectors * np.sqrt(values)), full_matrices=False)
        narrow = vt[:RANK] @ (vectors / np.sqrt(values)).T
        wide = (u[:, :RANK] * s[:RANK]).reshape(out, kh, kw, RANK).transpose(0, 3, 1, 2)
        k = np.sqrt(np.linalg.norm(wide) / np.linalg.norm(narrow))
        graph.initializer.extend([
            numpy_helper.from_array((narrow * k).reshape(RANK, channels, 1, 1).astype(np.float32), layer + ".narrow"),
            numpy_helper.from_array((wide / k).astype(np.float32), layer + ".wide"),
        ])
        first = helper.make_node("Conv", [node.input[0], layer + ".narrow"], [layer + ".between"], name=layer + ".1", kernel_shape=[1, 1])
        second = helper.make_node("Conv", [layer + ".between", layer + ".wide", *node.input[2:]], list(node.output), name=layer + ".2")
        second.attribute.extend(node.attribute)
        graph.node.remove(node)
        graph.node.insert(at, second)
        graph.node.insert(at, first)
        print(f"{layer}: {100 * (s[RANK:] ** 2).sum() / (s ** 2).sum():.1f} % of the signal is lost")
    drop_unused(graph)
    return model


def slim_reader(model):
    graph = model.graph
    table = next(p for p in model.metadata_props if p.key == "character")
    characters = table.value.removesuffix("\n").split("\n")
    keep = [0]  # the blank
    kept = []
    for i, c in enumerate(characters, 1):
        if len(c) == 1 and 33 <= ord(c) < 127 and c not in kept:
            keep.append(i)
            kept.append(c)
    keep.append(len(characters) + 1)  # the space
    matmul = graph.node[-4]
    bias = graph.node[-3]
    assert (matmul.op_type, bias.op_type, graph.node[-1].op_type) == ("MatMul", "Add", "Softmax")
    for t in graph.initializer:
        if t.name in (matmul.input[1], bias.input[1]):
            t.CopyFrom(numpy_helper.from_array(numpy_helper.to_array(t)[..., keep], t.name))
    table.value = "\n".join(kept)
    graph.output[0].type.tensor_type.shape.dim[2].Clear()
    graph.ClearField("value_info")
    print(f"characters: {len(characters) + 2} -> {len(keep)}")
    return model


def main():
    source = Path(sys.argv[1])
    moments = np.load(Path(__file__).with_name("finder_channels.npz"))
    for name, new, slim in (
        ("ch_PP-OCRv5_det_mobile.onnx", "finder.onnx", lambda m: slim_finder(m, moments)),
        ("PP-OCRv6_rec_small.onnx", "reader.onnx", slim_reader),
    ):
        model = slim(onnx.load(source / name))
        onnx.checker.check_model(model)
        onnx.save(model, ROOT / "models" / new)
        print(f"{name} -> models/{new}, {(ROOT / 'models' / new).stat().st_size / 1e6:.1f} MB")


if __name__ == "__main__":
    main()
