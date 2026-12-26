"""Make the pinned Mask R-CNN box head static for ONNX Runtime's Core ML provider."""
import argparse
import hashlib
import json
import tempfile
from pathlib import Path

import onnx
from onnx import TensorProto, helper

MANIFEST = json.loads((Path(__file__).resolve().parents[1] / "models.json").read_text(encoding="utf-8"))
PINS = {entry["path"]: entry["sha256"] for entry in MANIFEST["files"]}
EXPECTED = PINS["mask-coreml.onnx"]
SOURCE = PINS["mask.onnx"]


def prepare(source):
    raw = source.read_bytes()
    if hashlib.sha256(raw).hexdigest() != SOURCE:
        raise ValueError("Expected Birdpipe's pinned mask.onnx")
    model = onnx.load_from_string(raw)
    graph = model.graph
    nodes = list(graph.node)
    head = [n for n in nodes if n.name.startswith("/model/roi_heads/box_head/")]
    first, last = head[0], head[-1]
    pooled, output = first.input[0], last.output[0]
    # The RPN's final Slice caps the proposal count at 1000. Each proposal
    # runs independently through Conv/ReLU and the fully connected layer.
    for name, values in [
        ("bp_limit", [1000]), ("bp_zero", [0]), ("bp_before", [0] * 4),
        ("bp_after", [0] * 3), ("bp_shape", [1000, 256, 7, 7]),
    ]:
        graph.initializer.append(helper.make_tensor(name, TensorProto.INT64, [len(values)], values))

    def op(kind, inputs, out, **attrs):
        return helper.make_node(kind, inputs, [out], name=out, **attrs)

    before = [
        op("Shape", [pooled], "bp_count", start=0, end=1),
        op("Sub", ["bp_limit", "bp_count"], "bp_extra"),
        op("Concat", ["bp_before", "bp_extra", "bp_after"], "bp_pads", axis=0),
        op("Pad", [pooled, "bp_pads"], "bp_padded"),
        op("Reshape", ["bp_padded", "bp_shape"], "bp_fixed"),
    ]
    first.input[0] = "bp_fixed"
    last.output[0] = "bp_features"
    # Remove padding before the predictor, preserving proposal order and count.
    after = op("Slice", ["bp_features", "bp_zero", "bp_count"], output)
    nodes.insert(nodes.index(last) + 1, after)
    nodes[nodes.index(first):nodes.index(first)] = before
    del graph.node[:]
    graph.node.extend(nodes)
    onnx.checker.check_model(model)
    return model.SerializeToString(deterministic=True)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("directory", type=Path, nargs="?", default=Path("assets"))
    directory = parser.parse_args().directory
    data = prepare(directory / "mask.onnx")
    dest = directory / "mask-coreml.onnx"
    if hashlib.sha256(data).hexdigest() != EXPECTED:
        raise ValueError("Unexpected Core ML detector hash. Check the ONNX version in SETUP.md.")
    if dest.exists():
        if hashlib.sha256(dest.read_bytes()).hexdigest() != EXPECTED:
            raise FileExistsError(f"Refusing to overwrite {dest}")
    else:
        with tempfile.TemporaryDirectory(dir=directory) as tmp:
            staged = Path(tmp) / dest.name
            staged.write_bytes(data)
            staged.replace(dest)
    print(dest, EXPECTED)
