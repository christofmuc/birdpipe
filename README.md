# Birdpipe

**Find and identify birds in photographs, then review the evidence locally.**

Birdpipe is a standalone Rust command-line tool for bird photographers. Give it a folder of photos, inspect a local HTML report, then record your decisions and export accepted observations as JSON or CSV. No photo catalog or cloud inference account is required.

A bird can occupy a few pixels in a large frame. Two species can share a branch. Birdpipe scans overlapping tiles at full resolution, locates individual subjects, and lets you compare the image crops behind each suggestion.

## What you can do

- **Review a shoot.** Start with the **Needs review** queue. A clear identification can clear a photo even when other detections remain uncertain. Reveal the other regions whenever you want to check for a second bird.
- **Record observations.** Confirm a species, correct an ID or draw a box around a missed bird. Each accepted species is exported immediately, even while the photo is still in progress.
- **Inspect the evidence.** Compare a padded crop, a soft mask, a shadow-lifted view and wider context when available. Inspect the whole-frame ranking separately.
- **Keep uncertainty visible.** A close call can stay at genus level or remain unresolved. Model scores are ranking evidence, not calibrated probabilities.
- **Use location and season.** Supply a place name or cached observations. Compare visual rankings with the locally weighted results and look for unusual sightings.
- **Work with bursts and raw files.** Compare neighboring frames, or extract the camera JPEG from supported Nikon NEFs without developing the raw image.

## Download a binary

Check [GitHub Releases](https://github.com/christofmuc/birdpipe/releases) for Apple silicon macOS and x64 Windows archives. Each includes the `birdpipe` and `birdpipe-ebird` commands, setup guides and license notices. Follow [standalone setup](SETUP.md#standalone-setup) for ONNX Runtime, the models and species data. If a binary is unavailable, build from source below.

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
birdpipe analyze ./photos --backend coreml
birdpipe analyze ./photos --recursive --output ./results --place "Utah" --online
birdpipe analyze photo.NEF photo.jpg --offline --no-open
```

Birdpipe reads JPEGs, PNGs and Nikon NEF previews. [RF-DETR Seg Small](DETECTION.md#rf-detr-seg-small) is the default detector. Choose `--detector mask` for Mask R-CNN or `--detector faster` for box-only Faster R-CNN. [Repeated jobs](SETUP.md#repeated-detection-jobs) with the same settings reuse loaded models for five minutes after the last job finishes. One read-only HTML report covers the whole shoot by default. Use `--batch-size 100` to split it into reports of up to 100 photos with a combined index. Progress goes to stderr. Use `--quiet` to hide progress and `--no-open` to skip launching the browser. Place lookup uses cached monthly data unless you pass `--online`. The online lookup can disclose the place query to external services. Photos stay local.

The [asset installer](SETUP.md#standalone-setup) downloads BioCLIP and RF-DETR. You still need ONNX Runtime and a prepared species bundle. With those files you can run Birdpipe without Python. The optional TorchVision detectors need local preparation or import. See the [redistribution review](DISTRIBUTION.md).

Try the [six field examples](examples/README.md) to compare a change in pose, a leaf competing with a hummingbird, partly hidden birds, a crowded tree and two distant birds in flight.

## Record review decisions

For a new shoot, run these two commands after setup. If you already have the analysis, run only the second command with your existing output directory.

```sh
birdpipe analyze ./photos --output ./results --no-open
birdpipe review ./results
```

Open an existing analysis in your browser without running the models again. Accept or reject species, mute distracting regions, or choose **Draw region** to mark a missed bird. Each accepted species is saved locally and exported to JSON and CSV immediately. Press Enter to finish a photo and advance. Reopen the same directory to resume. For split runs, pass a numbered batch such as `./results/000001`.

Keep the terminal running while you edit. Wait for **Saved** before choosing **End review**. For the example above, the files are in `./results/000001/report/`.

| File | What to use it for |
| --- | --- |
| `results.json` | Inspect Birdpipe's original predictions |
| `feedback.json` | Resume decisions, rejections, notes and manual boxes |
| `observations.json` | Read accepted species with source metadata and supporting regions |
| `observations.csv` | Open one row per photo and accepted species in a spreadsheet |

Back up the entire report folder. Review leaves your original photos and the model results untouched.

The [review guide](REVIEW.md#interactive-review) covers shortcuts, manual IDs, export fields and privacy. Opening the original HTML file directly still gives a read-only report.

### Training coverage

The colored dot beside each matched species shows how many images in the [TreeOfLife-200M catalog](https://huggingface.co/datasets/imageomics/TreeOfLife-200M/blob/5f2dc493b3dc0e544438a04038ab15faa646b749/dataset/catalog.parquet) carry that label. Red means fewer than 100 images, amber means 100 through 999, and green means at least 1,000. Use these rough bands to decide which suggestions deserve a closer look. They measure sample size only. They do not measure image diversity or ID accuracy and have no effect on ranking, review status or exports.

Birdpipe includes the counts offline in `src/training_counts.json`. To reproduce them, filter the pinned catalog to Aves, exclude rows missing genus or species, and count rows by genus and species (36,165,771 rows across 10,785 names). Reports with a different taxonomy revision, unresolved genera and unmatched names omit the indicator.

### German names and Wikipedia

Click an underlined scientific name to search English Wikipedia in a new tab. The search query contains the scientific name. The photo and review decisions stay local.

To show and search German names, download the [IOC 15.2 multilingual workbook](https://worldbirdnames.org/Multiling%20IOC%2015.2.xlsx). With Python and openpyxl installed, run this once, adjusting the destination to sit beside your bird bundle's `bundle.json`.

```sh
python tools/prepare_german.py "Multiling IOC 15.2.xlsx" assets/birds/german.json
```

If you prepared a separate folder, use `birdpipe review ./results --bundle ./assets/birds` to select it. Restart `birdpipe review` to use the names with existing reports. New static reports embed them. German names appear only for exact scientific matches. Exported observations retain their original taxonomy.

## Low-level classifier and report commands

You need the native [ONNX Runtime 1.32.0 library](https://github.com/microsoft/onnxruntime/releases/tag/v1.32.0), the BioCLIP 2.5 Huge encoder and a matching species bundle. These large assets are separate from the source code. The optional region detector also needs its own model files.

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

For the standalone default in low-level mode, use [`--detector rfdetr`](DETECTION.md#rf-detr-seg-small) and point `--detector-dir` to the downloaded graph.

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

Windows x64 has been tested with CPU and NVIDIA CUDA inference. The [Windows](https://github.com/christofmuc/birdpipe/actions/workflows/windows.yml) and [macOS](https://github.com/christofmuc/birdpipe/actions/workflows/macos.yml) workflows build the CLI, run model-free tests and load the native CPU runtime. The [Apple silicon benchmarks](DETECTION.md#m1-pro-field-example-benchmark) cover local Core ML inference. Linux inference still needs validation.

## Guides

| Goal | Guide |
| --- | --- |
| Install the models or reproduce the reference comparison | [Setup and benchmarks](SETUP.md) |
| Tune tiling, segmentation and GPU execution | [Bird detection](DETECTION.md) |
| Save and export decisions | [Interactive review](REVIEW.md#interactive-review) and [export format](REVIEW.md#saved-data-and-exports) |
| Understand verdicts, bursts and seasonal evidence | [Photo review](REVIEW.md) |
| Automate processing | [Input manifest](REVIEW.md#input-contract-v1) · [JSON results](REVIEW.md#output-contract-v1) · [Repeated jobs](SETUP.md#repeated-detection-jobs) |

## License

Birdpipe’s source code is available under the [MIT License](LICENSE). Model weights, datasets and third-party libraries have their own licenses. See the [asset guide](SETUP.md) for sources and pinned revisions.
