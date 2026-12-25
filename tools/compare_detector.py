"""Compare two local detector results.json files from the same manifest."""
import argparse
import json
from pathlib import Path


def leader(item, name):
    return item[name][0]["id"] if item.get(name) else None


def compare(before, after):
    for key in ("backend", "model_revision", "taxonomy_revision", "non_bird_vectors_sha256",
                "detector", "threshold", "recovery_threshold", "tile_size"):
        if before.get(key) != after.get(key):
            raise ValueError(f"Different {key}")
    old, new = before["results"], after["results"]
    if not old or [p["photo_id"] for p in old] != [p["photo_id"] for p in new]:
        raise ValueError("Expected the same nonempty, ordered photo IDs")
    regions = changed = pixels = largest = 0
    score_delta = 0.
    differences = []
    alternatives = []

    def check(a, b, where, keys):
        for key in keys:
            if a.get(key) != b.get(key):
                differences.append(f"{where} {key}")

    for a, b in zip(old, new):
        where = a["photo_id"]
        check(a, b, where, ["width", "height", "metadata", "occurrence", "suggestion",
                            "review_reasons", "burst", "photo_fallback"])
        check(a, b, where, ["suggestions", "weighted"])
        if len(a["regions"]) != len(b["regions"]):
            differences.append(f"{where} region count")
        for x, y in zip(a["regions"], b["regions"]):
            regions += 1
            region = f"{where} region {x['id']}"
            check(x, y, region, ["id", "box", "tile", "crop", "flags", "suggestion", "review_reasons"])
            for name in ("original", "weighted", "masked", "masked_weighted", "shadow", "shadow_weighted"):
                if leader(x, name) != leader(y, name):
                    alternatives.append(f"{region} {name} leader")
            score_delta = max(score_delta, abs(x["detection_score"] - y["detection_score"]))
            for u, v in zip(x["mask_28x28"] or [], y["mask_28x28"] or [], strict=True):
                pixels += 1
                changed += u != v
                largest = max(largest, abs(u - v))
    times = [sum(row["timing_ms"]["detection"] for row in rows)/1000 for rows in (old, new)]
    print(f"{len(old)} photos, {regions} paired regions")
    print(f"Detector: {times[0]:.3f}s -> {times[1]:.3f}s ({times[0]/times[1]:.2f}x)")
    print(f"Max detector score difference {score_delta:.7f}")
    print(f"Changed mask samples {changed}/{pixels}, max absolute difference {largest}/255")
    for change in alternatives:
        print(f"Changed alternate ranking: {change}")
    if differences:
        raise SystemExit("Differences in decisions or geometry:\n" + "\n".join(differences))
    print("Matching boxes, crops, decisions, flags and bursts")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("before", type=Path)
    parser.add_argument("after", type=Path)
    args = parser.parse_args()
    compare(*(json.loads(path.read_text(encoding="utf-8")) for path in (args.before, args.after)))
