"""Extract a local German name list from the IOC multilingual workbook."""
import argparse
import hashlib
import json
from pathlib import Path
import openpyxl

parser = argparse.ArgumentParser(description=__doc__)
parser.add_argument("workbook", type=Path)
parser.add_argument("output", type=Path)
args = parser.parse_args()
sheet = openpyxl.load_workbook(args.workbook, read_only=True, data_only=True)["List"]
rows = sheet.iter_rows(values_only=True)
header = next(rows)
scientific = header.index("IOC_15.2")
german = header.index("German")
names = {}
for row in rows:
    latin, name = row[scientific], row[german]
    if latin and name:
        names[latin.strip()] = name.strip()
if not names:
    parser.error("No German names in workbook")
data = {"source": "IOC World Bird List 15.2, Gill, Donsker & Rasmussen (eds.)",
        "url": "https://worldbirdnames.org/Multiling%20IOC%2015.2.xlsx",
        "sha256": hashlib.sha256(args.workbook.read_bytes()).hexdigest(),
        "names": names}
args.output.parent.mkdir(exist_ok=True, parents=True)
args.output.write_text(json.dumps(data, ensure_ascii=False), encoding="utf-8")
print(f"{len(names)} German names saved to {args.output}")
