"""Build a native release archive from the two optimized Cargo binaries."""
import json
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile

TARGETS = {
    "aarch64-apple-darwin": ("birdpipe-macos-arm64", "gztar", ""),
    "x86_64-pc-windows-msvc": ("birdpipe-windows-x64", "zip", ".exe"),
}


def notices(host, destination):
    metadata = json.loads(subprocess.check_output([
        "cargo", "metadata", "--locked", "--format-version", "1", "--filter-platform", host,
    ]))
    with destination.open("wb") as out:
        for package in sorted(metadata["packages"], key=lambda p: p["id"]):
            if package["id"] in metadata["workspace_members"]:
                continue
            root = Path(package["manifest_path"]).parent
            files = sorted(p for p in root.iterdir() if p.is_file() and
                           p.name.lower().startswith(("license", "licence", "notice", "copying")))
            if package["license_file"]:
                files = sorted(set(files + [root / package["license_file"]]))
            if not files:
                raise RuntimeError(f"Missing license for {package['id']}")
            out.write(f"\n=== {package['name']} {package['version']} ({package['license']}) ===\n".encode())
            for path in files:
                out.write(f"\n--- {path.name} ---\n".encode())
                out.write(path.read_bytes())
                out.write(b"\n")


def main(host):
    name, archive_format, suffix = TARGETS[host]
    rustc = subprocess.check_output(["rustc", "-vV"], text=True)
    if f"host: {host}" not in rustc.splitlines():
        raise SystemExit(f"Expected a native {host} runner")
    output = Path("target/dist").resolve()
    output.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory() as temp:
        folder = Path(temp) / name
        folder.mkdir()
        for binary in ("birdpipe", "birdpipe-ebird"):
            exe = folder / (binary + suffix)
            shutil.copy2(Path("target/release") / exe.name, exe)
            subprocess.run([exe, "--help"], check=True, stdout=subprocess.DEVNULL)
        for doc in ("LICENSE", "README.md", "SETUP.md", "DETECTION.md", "REVIEW.md",
                    "DISTRIBUTION.md", "models.json"):
            shutil.copy2(doc, folder)
        shutil.copytree("docs/images", folder / "docs/images")
        notices(host, folder / "THIRD-PARTY-NOTICES.txt")
        print(shutil.make_archive(str(output / name), archive_format, temp, name))


if __name__ == "__main__":
    main(sys.argv[1])
