"""Prepare the pinned CUDA RoiAlign variant of a Birdpipe detector (ONNX 1.24)."""
import argparse
import hashlib
from pathlib import Path

import onnx

# Only the two known exports are compatible with this conversion. In particular,
# their ScatterElements nodes do not use reduction, and their RoiAlign nodes
# explicitly request the original unshifted coordinate convention.
GRAPHS = {
    "mask": ("37751b070f4127de10cd0fa86f55affa85fb81d7ae338e2f70310ba948e58169",
             "b75a1a4b05ce0496aaeb899be84d8d73e80624426dcab18aac53fabe448fbe92", 8),
    "faster": ("3340f9a6e81b088c899b9dbe802f5012714a32c59c7a405db7d0581a8d5d7094",
               "3167ca658fa4b9415f8d7c0fe5afafcd23cb01f66ab5ff991ea429f6b84f7205", 4),
}


def convert(directory, kind):
    original, expected, count = GRAPHS[kind]
    source = directory / f"{kind}.onnx"
    output = directory / f"{kind}-cuda.onnx"
    raw = source.read_bytes()
    if hashlib.sha256(raw).hexdigest() != original:
        raise ValueError(f"Unrecognized detector: {source}")
    model = onnx.load_from_string(raw)
    nodes = [node for node in model.graph.node if node.op_type == "RoiAlign"]
    if len(nodes) != count:
        raise ValueError("Unexpected RoiAlign count")
    for node in nodes:
        attr = next(a for a in node.attribute if a.name == "coordinate_transformation_mode")
        if attr.s != b"output_half_pixel":
            raise ValueError("Expected unshifted RoiAlign coordinates")
        node.attribute.remove(attr)
    # Opset 15 selects RoiAlign v10, which has these semantics by default
    # and has a CUDA kernel in ONNX Runtime 1.22.
    model.opset_import[0].version = 15
    onnx.checker.check_model(model, full_check=True)
    data = model.SerializeToString()
    if hashlib.sha256(data).hexdigest() != expected:
        raise ValueError("Unexpected optimized graph hash. Check ONNX and source versions.")
    if output.exists():
        if output.read_bytes() != data:
            raise FileExistsError(output)
    else:
        with output.open("xb") as stream:
            stream.write(data)
    print(output, expected)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("kind", choices=GRAPHS)
    parser.add_argument("directory", type=Path, nargs="?", default=Path("assets"))
    args = parser.parse_args()
    convert(args.directory, args.kind)
