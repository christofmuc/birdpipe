"""Export pinned torchvision COCO weights for local Birdpipe inference."""
import argparse
import hashlib
from pathlib import Path

import torch
import torchvision.models.detection as detection

MODELS = {
    "faster": (detection.fasterrcnn_resnet50_fpn_v2,
               "dd69338a24b8d7381807e247652bdc356325bcbaf1cd3e092e00e0a1a58706bf"),
    "mask": (detection.maskrcnn_resnet50_fpn_v2,
             "73cbd0190fcbe3ba339921fbce2c3a0b6bb9126c9a133c85e43a2a8e060a109e"),
}


class Detector(torch.nn.Module):
    def __init__(self, model):
        super().__init__()
        self.model = model
        # The input is already 800 square. Keep masks in local ROI coordinates.
        model.transform.postprocess = lambda results, *_: results

    def forward(self, image):
        result = self.model([image[0]])[0]
        return tuple(result[name] for name in ("boxes", "scores", "labels", "masks") if name in result)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("kind", choices=MODELS)
    parser.add_argument("checkpoint", type=Path)
    parser.add_argument("output", type=Path)
    args = parser.parse_args()
    factory, expected = MODELS[args.kind]
    with args.checkpoint.open("rb") as f:
        if hashlib.file_digest(f, "sha256").hexdigest() != expected:
            parser.error("Unexpected checkpoint hash")
    model = factory(weights=None, weights_backbone=None)
    model.load_state_dict(torch.load(args.checkpoint, weights_only=True, map_location="cpu"))
    names = ["boxes", "scores", "labels"]
    if args.kind == "mask":
        names.append("masks")
    torch.manual_seed(0)
    with torch.no_grad():
        torch.onnx.export(Detector(model).eval(), torch.rand(1, 3, 800, 800),
                          str(args.output), input_names=["image"], output_names=names,
                          dynamic_axes={name: {0: "instances"} for name in names},
                          opset_version=17, dynamo=False)
    with args.output.open("rb") as f:
        print(args.kind, hashlib.file_digest(f, "sha256").hexdigest())


if __name__ == "__main__":
    main()
