"""Offline developer tool. Build a Birdpipe v1 bird or non-bird bundle and optional parity fixture."""
import argparse
import hashlib
import json
from pathlib import Path

import numpy as np
import open_clip
import torch
from PIL import Image, ImageOps

REV = "5f2dc493b3dc0e544438a04038ab15faa646b749"


def encode_labels(model, source, rows):
    tokenizer = open_clip.get_tokenizer(source)
    chunks = []
    normalize = torch.nn.functional.normalize
    with torch.autocast("cuda", dtype=torch.bfloat16):
        for start in range(0, len(rows), 128):
            prompts = []
            for _, (tax, common) in rows[start:start + 128]:
                scientific = " ".join(tax[-2:])
                prompts.extend([" ".join(tax), scientific, common or scientific])
            features = normalize(model.encode_text(tokenizer(prompts).cuda()).float(), dim=-1)
            chunks.append(normalize(features.reshape(-1, 3, 1024).mean(1), dim=-1))
    return torch.cat(chunks).cpu()


@torch.inference_mode()
def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("checkpoint", type=Path)
    parser.add_argument("taxonomy", type=Path)
    parser.add_argument("output", type=Path)
    parser.add_argument("--nonbirds", action="store_true", help="Build optional non-bird competitor bundle")
    parser.add_argument("--text", type=Path, help="Original cached bird-text.pt")
    parser.add_argument("--reference", type=Path, help="Directory of benchmark PNGs")
    args = parser.parse_args()
    raw = args.taxonomy.read_bytes()
    if hashlib.sha256(raw).hexdigest() != "af0cb41ffbfb31e6a2e2d5e3a402529ec8245a4268f42ce45ee4e977b7127443":
        parser.error("Expected the pinned TreeOfLife-200M taxonomy")
    if args.nonbirds:
        if args.text or args.reference:
            parser.error("Bird fixtures cannot be used with --nonbirds")
        # Dense mammal coverage plus representatives for other families.
        families = {}
        rows = []
        for i, row in enumerate(json.loads(raw)):
            tax, common = row
            if tax[2] == "Mammalia":
                rows.append((i, row))
            elif tax[2] != "Aves" and tax[0] in {"Animalia", "Plantae", "Fungi"}:
                key = tuple(tax[:5])
                if key not in families or (common and not families[key][1][1]):
                    families[key] = (i, row)
        rows.extend(families.values())
    else:
        rows = [(i, row) for i, row in enumerate(json.loads(raw)) if row[0][2] == "Aves"]
    labels = [dict(id=f"tol200m:{i}", scientific=" ".join(tax[-2:]), common=common or "")
              for i, (tax, common) in rows]
    if args.nonbirds:
        for label, (_, (tax, _)) in zip(labels, rows):
            label["group"] = tax[2] or tax[0]
    if args.text:
        if hashlib.sha256(args.text.read_bytes()).hexdigest() != "34a327cbff3e0d11fa99c8365fb7ceeb9b688af8383cae1173b415fb8e0f7cab":
            parser.error("Unknown label ordering. Omit --text to regenerate.")
    for name, digest in [
        ("open_clip_config.json", "4c131846348300c77b5bee06690b0e94ee85ca9ce9a30a853b36084d00dcd25c"),
        ("model.safetensors", "ac2e37c2f89ef8e6b889176a9a3f418970ad9db15a218bd29e3321e95c46ae97"),
    ]:
        with (args.checkpoint / name).open("rb") as stream:
            if hashlib.file_digest(stream, "sha256").hexdigest() != digest:
                parser.error(f"Unexpected checkpoint file {name}")
    source = "local-dir:" + str(args.checkpoint.resolve())
    model, _, preprocess = open_clip.create_model_and_transforms(source, device="cuda")
    model.eval()
    text = (torch.load(args.text, weights_only=True, map_location="cpu")
            if args.text else encode_labels(model, source, rows))
    if text.shape != (len(labels), 1024):
        raise ValueError(text.shape)
    vectors = text.numpy().astype("<f4").tobytes()
    scale = model.logit_scale.exp().item()
    manifest = dict(version=1, taxonomy_revision=REV, logit_scale=scale,
                    vectors_sha256=hashlib.sha256(vectors).hexdigest(), labels=labels)
    args.output.mkdir(parents=True, exist_ok=True)
    (args.output / "vectors.f32").write_bytes(vectors)
    (args.output / "bundle.json").write_text(json.dumps(manifest), encoding="utf-8")
    print(len(labels), scale, manifest["vectors_sha256"])
    if args.reference:
        paths = sorted(args.reference.glob("*.png"))
        images = torch.stack([preprocess(ImageOps.exif_transpose(Image.open(p)).convert("RGB"))
                              for p in paths]).cuda()
        features = torch.nn.functional.normalize(model.encode_image(images).float(), dim=-1).cpu().numpy()
        logits = scale * features @ text.numpy().T
        scores = np.exp(logits - logits.max(axis=1, keepdims=True))
        scores /= scores.sum(axis=1, keepdims=True)
        reference = {}
        for path, vector, row in zip(paths, features, scores):
            top = np.argsort(row)[-5:][::-1]
            print(path.name, labels[top[0]]["common"], row[top[0]])
            reference[path.name] = dict(embedding=vector.tolist(), top=[labels[i]["id"] for i in top])
        Path("reports").mkdir(exist_ok=True)
        Path("reports/reference.json").write_text(json.dumps(reference), encoding="utf-8")


if __name__ == "__main__":
    main()

