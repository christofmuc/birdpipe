# Birdpipe

**Find and identify birds in photographs, then review the evidence locally.**

Birdpipe is a standalone Rust command-line tool for bird photographers. Give it a folder’s worth of images and it produces a browsable report and machine-readable JSON. You can run it without a photo catalog, a web server or a cloud inference account.

A bird can occupy a few pixels in a large frame. Two species can share a branch. Birdpipe scans overlapping tiles at full resolution, locates individual subjects, and lets you compare the image crops behind each suggestion.

## What you can do

- **Review a shoot.** Start with the **Needs review** queue. A clear identification can clear a photo even when other detections remain uncertain. Reveal the other regions whenever you want to check for a second bird.
- **Inspect the evidence.** Compare a padded crop, a soft mask, a shadow-lifted view and wider context when available. Inspect the whole-frame ranking separately.
- **Keep uncertainty visible.** A close call can stay at genus level or remain unresolved. Model scores are ranking evidence, not calibrated probabilities.
- **Use location and season.** Supply a place name or cached observations. Compare visual rankings with the locally weighted results and look for unusual sightings.
- **Work with bursts and raw files.** Compare neighboring frames, or extract the camera JPEG from supported Nikon NEFs without developing the raw image.

## Try it without models

Use 64-bit Rust 1.91 or later. These commands build the CLI and run tests that require no model downloads.

```sh
git clone https://github.com/christofmuc/birdpipe.git
cd birdpipe
cargo build --locked --release --bins
cargo test --locked --release
cargo run --locked --release -- --help
```

If you have a Nikon NEF, you can already extract its embedded JPEG and a replayable manifest. Choose a new output directory.

```sh
cargo run --locked --release -- --extract-previews previews photo.NEF
```

## Analyze a folder

After [one-time setup](SETUP.md#standalone-setup), put the release binary on your PATH or use its full path. The standalone command runs locally and opens the HTML report.

```sh
birdpipe analyze ./photos
birdpipe analyze ./photos --recursive --output ./results --place "Utah" --online
birdpipe analyze photo.NEF photo.jpg --offline --no-open
```

Birdpipe reads JPEGs, PNGs and Nikon NEF previews. It uses Mask R-CNN and checks for non-birds. One interactive report covers the whole shoot by default. Use `--batch-size 100` to split it into reports of up to 100 photos with a combined index. Progress goes to stderr. Use `--quiet` to hide progress and `--no-open` to skip launching the browser. Place lookup uses cached monthly data unless you pass `--online`. The online lookup can disclose the place query to external services. Photos stay local.

The [asset installer](SETUP.md#standalone-setup) downloads the encoder. The detector and text bundles still need local preparation or import. See the [redistribution review](DISTRIBUTION.md).

## Low-level classifier and report commands

**Birdpipe is currently a source release.** You need the native [ONNX Runtime 1.32.0 library](https://github.com/microsoft/onnxruntime/releases/tag/v1.32.0), the BioCLIP 2.5 Huge encoder and a matching species bundle. These large assets are separate from the source code. The optional region detector also needs its own model files.

1. Follow the [runtime and model setup guide](SETUP.md). A prepared species bundle lets you run inference without Python. Building the bundle from scratch currently requires Python and a CUDA GPU with BF16 support.
2. Set `ORT_DYLIB_PATH` to the absolute path of the ONNX Runtime library. Put the encoder in `assets/models` and the species bundle in `assets/birds`.
3. With the FP32 encoder installed, try a centered bird in a JPEG or PNG. This uses the CPU and prints the top five suggestions as JSON.

```sh
cargo run --locked --release -- photo.jpg
```

The basic classifier takes a center crop. For small birds, off-center subjects or mixed flocks, [prepare the mask detector](DETECTION.md#prepare-detector-assets-once) and generate a report.

```sh
cargo run --locked --release -- --detector mask --recovery-threshold 0.15 --report reports/day-one a.jpg b.jpg
```

Open **`reports/day-one/index.html`** in a browser. Select a subject to inspect its crop and rankings. The same directory contains `results.json` for scripts. Use a fresh report directory for each run.

For a batch of extracted previews, replace the image arguments with `--manifest previews/manifest.json`. On supported NVIDIA systems, add `--backend cuda` or `--backend cuda16` with the corresponding encoder. [CPU and CUDA use the same detector files](DETECTION.md#runtime-and-detector-compatibility).

## Add a place hint

Online lookup is opt-in. Preview the area first, then download monthly observation counts once.

```sh
cargo run --locked --release -- --resolve-place "Queensland, AU" --place-cache assets/places --area-only --online
cargo run --locked --release -- --resolve-place "Queensland, AU" --place-cache assets/places --online
```

Pass the file path printed by the second command to `--occurrences` on an identification run. Birdpipe uses the photo’s capture month. Observation counts reflect reporting effort and coverage, so a missing record never rules out a species.

## Privacy and platform support

Image processing and inference run locally. Optional place lookup uses [GBIF](https://www.gbif.org/) for regions and observations and [Photon](https://github.com/komoot/photon) for other place names, using [OpenStreetMap contributors’ data](https://www.openstreetmap.org/copyright). Lookup sends area queries only. Reports can include copies of photographs, file paths, timestamps and GPS coordinates. Treat them as private.

Windows x64 has been tested with CPU and NVIDIA CUDA inference. The [Windows](https://github.com/christofmuc/birdpipe/actions/workflows/windows.yml) and [macOS](https://github.com/christofmuc/birdpipe/actions/workflows/macos.yml) workflows build the CLI, run model-free tests and load the native CPU runtime. End-to-end inference on macOS and Linux still needs validation.

## Guides

| Goal | Guide |
| --- | --- |
| Install the models or reproduce the reference comparison | [Setup and benchmarks](SETUP.md) |
| Tune tiling, segmentation and GPU execution | [Bird detection](DETECTION.md) |
| Understand verdicts, bursts and seasonal evidence | [Photo review](REVIEW.md) |
| Automate processing | [Input manifest](REVIEW.md#input-contract-v1) · [JSON results](REVIEW.md#output-contract-v1) · [Repeated jobs](SETUP.md#repeated-detection-jobs) |

## License

Birdpipe’s source code is available under the [MIT License](LICENSE). Model weights, datasets and third-party libraries have their own licenses. See the [asset guide](SETUP.md) for sources and pinned revisions.
