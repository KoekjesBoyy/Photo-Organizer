"""Make models/plates.onnx, the network that tells a rider's number from a glove, a helmet or a logo.

    cargo build --release -p mxsort-cli
    bench/.venv/bin/python bench/plate_check.py            # look
    bench/.venv/bin/python bench/plate_check.py --write    # and use it

It is the first half of the bike finder (YOLOX-tiny), which knows a lot about how motorbikes and
people look, with one small layer on top. That layer learns from boxes of numbers found in the
web photos, judged by eye: on a rider's number (a plate, a bib, the back of a jersey) or not
(test-data/web/boxes.csv). The photos themselves are only on one computer.

Boxes made up next to the plates (a wheel, an engine, an arm, the sky) teach it that the number has
to be in the box, not just somewhere near it.

It learns only from photos that are not in test-data/web/labels.json, so that the number score
can still be fitted on those (fit_score.py), and never from the exam set.
"""

import argparse
import csv
import json
import subprocess
import tempfile
from pathlib import Path

import numpy as np
import onnx
from onnx import TensorProto, helper, numpy_helper

ROOT = Path(__file__).resolve().parent.parent
MODEL = ROOT / "models/plates.onnx"
VIEWS, SIDE = 3, 128
CONCATS = ("617", "654")  # ends of the last two blocks: 8 x 8 and 4 x 4 cells
CHANNELS = (192, 384)
SEEN = VIEWS * sum(CHANNELS)
JITTERS = 2  # moved copies of every box, because the finder does not place it the same way twice
FOLDS = 6
BESIDE = 2  # made-up boxes next to every plate
BESIDE_WEIGHT = 0.5  # now and then there is a plate in one of those after all


def network(w, b):
    """The bike finder up to its last block, the middle of what it sees, and the small layer."""
    m = onnx.load(ROOT / "models/yolox_tiny.onnx")
    users, producer = {}, {}
    for n in m.graph.node:
        for i in n.input:
            users.setdefault(i, []).append(n)
        for o in n.output:
            producer[o] = n

    def block_end(t):  # the convolution and activation that follow the concat
        o = users[t][0].output[0]
        while not (mul := [n for n in users[o] if n.op_type == "Mul"]):
            o = users[o][0].output[0]
        return mul[0].output[0]

    ends, wanted, keep = [block_end(t) for t in CONCATS], [], set()
    wanted += ends
    while wanted:
        n = producer.get(wanted.pop())
        if n is not None and n.name not in keep:
            keep.add(n.name)
            wanted += n.input
    nodes = [n for n in m.graph.node if n.name in keep]
    used = {i for n in nodes for i in n.input}
    tensors = [t for t in m.graph.initializer if t.name in used]

    def constant(name, values, kind=np.int64):
        tensors.append(numpy_helper.from_array(np.array(values, kind), name))
        return name

    middles = []
    for end, cells in zip(ends, (8, 4)):
        a, z = constant(f"from{cells}", [cells // 4] * 2), constant(f"to{cells}", [cells - cells // 4] * 2)
        nodes.append(helper.make_node("Slice", [end, a, z, constant(f"axes{cells}", [2, 3])], [f"middle{cells}"]))
        nodes.append(helper.make_node("ReduceMean", [f"middle{cells}"], [f"mean{cells}"], axes=[2, 3], keepdims=0))
        middles.append(f"mean{cells}")
    nodes.append(helper.make_node("Concat", middles, ["views"], axis=1))
    nodes.append(helper.make_node("Reshape", ["views", constant("row", [1, SEEN])], ["seen"]))
    constant("weights", np.reshape(w, (SEEN, 1)), np.float32)
    constant("bias", [b], np.float32)
    nodes.append(helper.make_node("Gemm", ["seen", "weights", "bias"], ["odds"]))
    info = helper.make_tensor_value_info
    graph = helper.make_graph(nodes, "plates", [info("pictures", TensorProto.FLOAT, [VIEWS, 3, SIDE, SIDE])], [info("odds", TensorProto.FLOAT, [1, 1]), info("seen", TensorProto.FLOAT, [1, SEEN])], tensors)
    for n in graph.node:
        for i, name in enumerate(n.input):
            if name == m.graph.input[0].name:
                n.input[i] = "pictures"
    out = helper.make_model(graph, opset_imports=m.opset_import, producer_name="bench/plate_check.py")
    out.ir_version = m.ir_version
    onnx.checker.check_model(out)
    return out


def moved(quad, rng):
    """The same box a little larger or smaller, somewhere else and turned a bit."""
    q = np.array(quad)
    c, size = q.mean(0), max(np.linalg.norm(q[1] - q[0]), np.linalg.norm(q[3] - q[0]))
    a, k = np.radians(rng.uniform(-12, 12)), np.exp(rng.uniform(-0.25, 0.25))
    turn = np.array([[np.cos(a), np.sin(a)], [-np.sin(a), np.cos(a)]])
    return ((q - c) @ turn * k + c + rng.uniform(-0.12, 0.12, 2) * size).tolist()


def beside(quad, plates, rng):
    """A box of about the same size close to a plate, or much too large, that has no plate in it."""
    q = np.array(quad)
    size = max(np.linalg.norm(q[1] - q[0]), np.linalg.norm(q[3] - q[0]))
    for _ in range(20):
        a, k, far, way = np.radians(rng.uniform(-20, 20)), np.exp(rng.uniform(-0.5, 1.1)), rng.uniform(1.0, 3.5), rng.uniform(0, 2 * np.pi)
        turn = np.array([[np.cos(a), np.sin(a)], [-np.sin(a), np.cos(a)]])
        c = q.mean(0) + size * max(far, 0.8 * k) * np.array([np.cos(way), np.sin(way)])
        b = (q - q.mean(0)) @ turn * k + c
        lo, hi = b.min(0), b.max(0)
        if all(np.any(np.minimum(hi, p.max(0)) - np.maximum(lo, p.min(0)) < 0.15 * np.minimum(hi - lo, p.max(0) - p.min(0))) for p in map(np.array, plates)):
            return b.tolist()
    return None


def look(boxes, raw):
    """What the network sees around every box; mxsort does that exactly as the app does."""
    with tempfile.TemporaryDirectory() as d:
        models, d = Path(d) / "models", Path(d)
        models.mkdir()
        for f in (ROOT / "models").glob("*.onnx"):
            (models / f.name).symlink_to(f) if f.name != MODEL.name else None
        onnx.save(network(np.zeros(SEEN), 0.0), models / MODEL.name)
        (d / "boxes.json").write_text(json.dumps([{"file": f, "quad": q} for f, q in boxes]))
        subprocess.run([ROOT / "target/release/mxsort", "--models", models, "look", d / "boxes.json", "--raw", raw, "--out", d / "seen"], check=True)
        return np.fromfile(d / "seen", "<f4").reshape(len(boxes), SEEN).astype(float)


def fit(X, y, l2, weight):
    """Logistic regression, solved with one unknown per row: there are more clues than rows."""
    mu, sd = X.mean(0), X.std(0) + 1e-3
    Z = (X - mu) / sd
    K, a = Z @ Z.T / l2 + 100, np.zeros(len(y))
    for _ in range(60):
        p = 1 / (1 + np.exp(-(K @ a)))
        step = np.linalg.solve(np.eye(len(y)) + (weight * p * (1 - p))[:, None] * K, a - weight * (y - p))
        a -= step
        if abs(step).max() < 1e-8:
            break
    w = Z.T @ a / l2 / sd
    return w, 100 * a.sum() - w @ mu


def report(name, odds, y):
    plates, others = odds[y == 1], odds[y == 0]
    order = np.argsort(np.argsort(odds))
    auc = (order[y == 1].sum() - len(plates) * (len(plates) - 1) / 2) / (len(plates) * len(others))
    kept = [f"{100 * np.mean(others >= np.quantile(plates, q)):.0f} % of the rest slips through when {100 * (1 - q):.0f} % is kept" for q in (0.01, 0.03, 0.1)]
    print(f"{name}: {len(plates)} plates, {len(others)} others, AUC {auc:.3f}; " + "; ".join(kept))


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--raw", type=Path, default=ROOT / "test-data/web/raw")
    ap.add_argument("--l2", type=float, default=100.0)
    ap.add_argument("--write", action="store_true", help="replace models/plates.onnx")
    a = ap.parse_args()
    labelled = {p["file"] for p in json.loads((ROOT / "test-data/web/labels.json").read_text())}
    rows = list(csv.DictReader((ROOT / "test-data/web/boxes.csv").open()))
    quads = [[[float(r[f"x{i}"]), float(r[f"y{i}"])] for i in range(4)] for r in rows]
    y = np.array([float(r["plate"]) for r in rows])
    files = [r["file"] for r in rows]
    test = np.array([f in labelled for f in files])
    rng = np.random.default_rng(0)
    copies = [quads] + [[moved(q, rng) for q in quads] for _ in range(JITTERS)]
    plates = {f: [q for g, q, v in zip(files, quads, y) if g == f and v] for f in set(files)}
    made = [(f, b) for f, q, v in zip(files, quads, y) if v for _ in range(BESIDE) if (b := beside(q, plates[f], rng))]
    everything = look([(f, q) for c in copies for f, q in zip(files, c)] + made, a.raw)
    X, M = everything[: -len(made)].reshape(len(copies), len(rows), SEEN), everything[-len(made) :]

    names = sorted(set(files))
    fold_of = dict(zip(names, rng.permutation(len(names)) % FOLDS))
    fold = np.array([fold_of[f] for f in files])
    made_fold, made_test = np.array([fold_of[f] for f, _ in made]), np.array([f in labelled for f, _ in made])
    odds, made_odds = np.zeros(len(rows)), np.zeros(len(made))

    def learn(which, which_made):
        n = which.sum() * len(copies)
        rows_of = np.concatenate([c[which] for c in X] + [M[which_made]])
        answers = np.concatenate([np.tile(y[which], len(copies)), np.zeros(which_made.sum())])
        return fit(rows_of, answers, a.l2, np.where(np.arange(len(answers)) < n, 1.0, BESIDE_WEIGHT))

    for k in range(FOLDS):
        w, b = learn(~test & (fold != k), ~made_test & (made_fold != k))
        odds[fold == k], made_odds[made_fold == k] = X[0][fold == k] @ w + b, M[made_fold == k] @ w + b
    report("cross-check", odds[~test], y[~test])
    print(f"  next to a plate: {100 * np.mean(made_odds[~made_test] >= 1):.0f} % passes, of the plates {100 * np.mean(odds[~test & (y == 1)] >= 1):.0f} %")
    w, b = learn(~test, ~made_test)
    report("the photos of labels.json", X[0][test] @ w + b, y[test])
    print(f"  next to a plate: {100 * np.mean(M[made_test] @ w + b >= 1):.0f} % passes, of the plates {100 * np.mean(X[0][test & (y == 1)] @ w + b >= 1):.0f} %")
    if a.write:
        onnx.save(network(w, b), MODEL)
        print(f"written to {MODEL}, {MODEL.stat().st_size / 1e6:.1f} MB")


if __name__ == "__main__":
    main()
