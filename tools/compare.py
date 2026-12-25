"""Compare Rust --embeddings reports with prepare.py's reference."""
import json
import sys
from pathlib import Path

reference = json.loads(Path(sys.argv[1]).read_text(encoding="utf-8"))
failed = False
for filename in sys.argv[2:]:
    report = json.loads(Path(filename).read_text(encoding="utf-8-sig"))
    rows = report["results"]
    names = [Path(row["file"]).name for row in rows]
    if sorted(names) != sorted(reference):
        raise ValueError(f"{filename}: input files differ from reference")
    errors = []
    matches = 0
    for name, row in zip(names, rows):
        expected = reference[name]
        errors.extend(abs(a-b) for a, b in zip(row["embedding"], expected["embedding"], strict=True))
        actual = [s["id"] for s in row["suggestions"]]
        if actual == expected["top"]:
            matches += 1
        else:
            failed = True
            print(name, "expected", expected["top"], "got", actual)
    print(filename, matches, "/", len(rows), "max absolute error", max(errors))
    print(report["timing_ms"], report["warm_images_per_second"])
sys.exit(int(failed))
