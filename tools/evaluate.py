"""Evaluate region JSON against hand-marked boxes on 640-pixel-wide previews."""
from collections import Counter
import json
from pathlib import Path
import sys


def area(box):
    l, t, r, b = box
    return (r-l)*(b-t)


def intersection(a, b):
    return max(0, min(a[2], b[2])-max(a[0], b[0])) * max(0, min(a[3], b[3])-max(a[1], b[1]))


def iou(a, b):
    shared = intersection(a, b)
    return shared / (area(a)+area(b)-shared)


def evaluate(filename, marks):
    totals = Counter()
    seen = set()
    for row in json.loads(Path(filename).read_text(encoding="utf-8-sig"))["results"]:
        name = Path(row["file"].replace("\\", "/")).name
        hits = row["regions"]
        if name not in marks:
            print("Unmarked", name, len(hits), "regions")
            continue
        if name in seen:
            raise ValueError(f"Duplicate input {name}")
        seen.add(name)
        boxes = [[x * row["width"] / 640 for x in mark] for mark in marks[name]]
        counts = Counter(marked=len(boxes), regions=len(hits))
        matched = set()
        # The CLI sorts detections by descending confidence.
        for hit in hits:
            b = hit["box"]
            best = max(range(len(boxes)), key=lambda j: iou(b, boxes[j]))
            truth = boxes[best]
            if iou(b, truth) >= 0.5 and best not in matched:
                matched.add(best)
                counts["matched"] += 1
                if "tentative" in hit["flags"]:
                    counts["tentative_matches"] += 1
            elif iou(b, truth) >= 0.5:
                counts["duplicate"] += 1
            elif intersection(b, truth) >= 0.5 * area(b):
                counts["extra_part"] += 1
            else:
                counts["other_extra"] += 1
            if intersection(hit["crop"], truth) < 0.95 * area(truth):
                counts["partial_crop"] += 1
            original = [s["id"] for s in hit["original"]]
            for key, ranking in (("whole", row["suggestions"]), ("masked", hit["masked"]),
                                 ("shadow", hit["shadow"])):
                if ranking:
                    counts[key] += 1
                    ids = [s["id"] for s in ranking]
                    counts[key+"_top1_changed"] += ids[0] != original[0]
                    counts[key+"_top5_changed"] += ids != original
        counts["missed"] = len(boxes)-len(matched)
        totals.update(counts)
        print(name, {k: v for k, v in counts.items() if v})
    if seen != set(marks):
        raise ValueError(f"Missing photos {set(marks)-seen}")
    print(filename, dict(totals))


if __name__ == "__main__":
    labels = json.loads(Path(__file__).with_name("marks.json").read_text())
    for report in sys.argv[1:]:
        evaluate(report, labels)

