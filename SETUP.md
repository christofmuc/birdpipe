# Birdpipe setup and benchmarks

If you already have a report and the Birdpipe binary, skip model setup and [open the report for editing](REVIEW.md#interactive-review).

## Build and run

Use 64-bit Rust 1.91 or later. Run `cargo test --locked --release` for model-free tests and `cargo build --locked --release` for the CLI.

### Standalone setup

Extract a [release archive](https://github.com/christofmuc/birdpipe/releases) or build the binary. Use its full path or put it on PATH. Install [ONNX Runtime](#onnx-runtime-1320) and set `ORT_DYLIB_PATH`. The installer manages the models only.

#### Files for a Python-free installation

The default `analyze` detector is [RF-DETR Seg Small](DETECTION.md#rf-detr-seg-small). The published ONNX export runs directly. No TorchVision checkpoint, Mask R-CNN graph or Core ML conversion is required.

| Component | Files | How to obtain them |
| --- | --- | --- |
| Birdpipe | `birdpipe` or `birdpipe.exe` | Download a matching release archive or build with Rust. |
| ONNX Runtime 1.32.0 | Platform library and supporting files | Download the [Microsoft archive](#onnx-runtime-1320) separately. |
| BioCLIP 2.5 Huge | `models/fp32/encoder.onnx` and `encoder.weights` (2.53 GB), or `models/fp16/encoder.onnx` (1.26 GB) for CUDA16 | Automatic download. |
| RF-DETR Seg Small | `rfdetr-seg-small.onnx` (135 MB) | Automatic download. |
| Bird labels and vectors | `birds/bundle.json` and `birds/vectors.f32` (45 MB) | Requires a prepared copy. |
| Non-bird labels and vectors | `birds/nonbirds/bundle.json` and `birds/nonbirds/vectors.f32` (54 MB) | Requires a prepared copy for the pinned setup. Optional with an explicit custom bundle. |

Run `birdpipe models install` to fetch the public files alone. This works before you have the text bundles. For a full install, put the four pinned bundle files under `./assets/birds` as shown above and run the following. The installer reuses valid cached files. See [redistribution status](DISTRIBUTION.md).

```sh
birdpipe models install --from ./assets
birdpipe doctor
birdpipe analyze ./photos --recursive --output ./results --no-open
birdpipe review ./results
```

The installer uses the embedded [versioned manifest](models.json). Both `models status` and `doctor` check the complete default set, including both pinned bundles. Each file must match its pinned size and SHA-256, including local imports. Locally regenerated files can differ across toolchains. For a trusted custom bundle pass `analyze --bundle DIR`. This replaces release bundle pins with the supplied manifest and its vector checksum. A compatible `nonbirds` subdirectory enables non-bird checks. With `--from`, the installer checks for missing local inputs before fetching large files. It stages each file next to its destination and publishes it only after verification. Rerun the same command after an interruption to resume when the server supports ranges.

- `birdpipe models install --encoder-only --backend cpu` downloads just the FP32 graph and external weights (2.53 GB). CUDA also uses FP32. CUDA16 uses FP16 (1.26 GB). Set the same backend for analysis. Without a flag Birdpipe looks for Windows NVIDIA driver, CUDA, cuDNN and provider DLLs and selects CUDA16 when detected, CPU otherwise. Detection checks files, not GPU compatibility. Use `--backend cpu` if GPU initialization fails.
- `birdpipe models status` hashes the selected files offline. `birdpipe doctor` also loads the runtime and checks its version. Neither runs inference.
- `birdpipe models update --from ./assets` reconciles files to the pins in the installed binary. Upgrade Birdpipe to change pins. Add `--offline` to install or update exclusively from local files, including `models/fp16/encoder.onnx` or both `models/fp32/encoder.{onnx,weights}`.
- New installations use `%LOCALAPPDATA%/Birdpipe/Models` on Windows, `~/Library/Caches/Birdpipe/Models` on macOS and `~/.cache/birdpipe/Models` on Linux. An adjacent [birdpipe.json](REVIEW.md#desktop-batches) can override paths. Pass `--model-dir PATH` on each command for a portable root overriding model paths. For prepared files in place, use `birdpipe analyze ./photos --model-dir ./assets`. The older low-level commands retain their existing defaults.
- `analyze` fetches missing public files on first use unless given `--offline`. Place lookups are cache-only unless you specify `--place "Utah" --online`. Seasonal weighting requires a usable capture month. No photo is uploaded.
- The report directory must be new. It defaults to `birdpipe-<timestamp>` in the current directory. Each numbered batch contains `report/index.html`, `report/results.json` and logs. The top-level index includes skipped files. Unless you specify `--no-open`, analysis opens the read-only HTML report for a single complete batch or the index for a split or incomplete run. By default all photos share one report. Only `--batch-size N` splits a shoot into reports of at most N photos. Burst analysis stops at each split. Progress on stderr counts classified photos within each batch. Use `--quiet` (or `-q`) to suppress progress, including model download notices. The report path stays on stdout and warnings and errors remain on stderr. Add `--no-open` for scripts. Keep reports private as they can contain source paths, coordinates and photos.

### ONNX Runtime 1.32.0

Install the native shared library from [Microsoft's 1.32.0 release](https://github.com/microsoft/onnxruntime/releases/tag/v1.32.0). Birdpipe loads it dynamically. The Rust `ort` crate version is independent of the native release. Building Birdpipe does not download the runtime. Inference runs without Python.

| Target | Microsoft archive | Set `ORT_DYLIB_PATH` to the absolute path of |
| --- | --- | --- |
| Windows x64, CPU | [Windows CPU](https://github.com/microsoft/onnxruntime/releases/download/v1.32.0/onnxruntime-win-x64-1.32.0.zip) | `lib/onnxruntime.dll` |
| Windows x64, NVIDIA CUDA 12 | [Windows GPU](https://github.com/microsoft/onnxruntime/releases/download/v1.32.0/onnxruntime-win-x64-gpu_cuda12-1.32.0.zip) | `lib/onnxruntime.dll` |
| Apple silicon, CPU | [macOS arm64](https://github.com/microsoft/onnxruntime/releases/download/v1.32.0/onnxruntime-osx-arm64-1.32.0.tgz) | `lib/libonnxruntime.dylib` |

Keep the runtime and provider libraries together from the same package. For the tested Windows GPU build, put CUDA 12 and cuDNN 9 libraries on PATH. CPU and CUDA inference have been tested on Windows x64. For macOS detector acceleration, see the Core ML options below.

**Upgrading an existing installation.** Extract the archive to a fresh directory, point `ORT_DYLIB_PATH` or the [desktop batch configuration](REVIEW.md#desktop-batches) at the new library, and start a new process. Verify `onnxruntime_version` in the report. Keep your existing BioCLIP encoder, species bundle and original `mask.onnx` or `faster.onnx`. Older converted detector files are ignored. If you only have converted files, [export the original detector](DETECTION.md#prepare-detector-assets-once). See the [runtime comparison](DETECTION.md#runtime-and-detector-compatibility).

With the library path set, run `cargo test --locked --release --bin birdpipe -- --ignored --exact review::verifies_native_runtime` to check the native release without downloading models. With the species bundle and encoder installed, run from the project directory in PowerShell.

```powershell
$env:ORT_DYLIB_PATH = 'C:\opt\onnxruntime-win-x64-gpu_cuda12-1.32.0\lib\onnxruntime.dll'
.\target\release\birdpipe.exe --backend cuda16 photo.jpg another.png
.\target\release\birdpipe.exe --backend cpu photo.jpg
```

Choose `cuda` for FP32 CUDA, `cuda16` for FP16 CUDA or `cpu` (default) for the FP32 fallback. A failed CUDA provider registration is reported explicitly. All inputs share one batch, so split large collections to limit memory use. Standard output contains JSON with the revisions, timings and ordered suggestions for each file. Use `--models DIR` and `--bundle DIR` to reuse caches elsewhere.

### Core ML detection on macOS

Use `--backend coreml` to let Core ML choose among CPU, GPU and Neural Engine, or `--backend coreml-gpu` to restrict it to CPU and GPU. Both options use the same FP32 assets as the CPU backend. They apply to the detector only. BioCLIP stays on CPU. The default on Mac remains CPU.

With the Apple silicon runtime above and prepared assets in place, use a fresh report directory for each run.

```sh
export ORT_DYLIB_PATH="$PWD/assets/onnxruntime-osx-arm64-1.32.0/lib/libonnxruntime.dylib"
target/release/birdpipe --backend coreml --detector mask --recovery-threshold 0.15 --report reports/coreml-test examples/costa-rica-02.jpg
```

The same backend flags work with `analyze` using the pinned bundles. The low-level command requires `--detector` for either Core ML mode. Use a runtime with the Core ML execution provider and macOS 12 or later for ML Program support. Only supported graph sections with static input shapes are eligible. ONNX Runtime handles the rest on CPU. The backend name records the requested policy. Actual device placement is up to Core ML.

#### Optional GPU box head for Mask R-CNN

This optional optimization runs locally after model setup. It requires the original detector and a source checkout matching your Birdpipe release. No additional model download is needed. From the repository root, use Python 3.12 for the one-time conversion.

```sh
python3.12 -m venv target/venv-coreml
target/venv-coreml/bin/python -m pip install onnx==1.24.0
target/venv-coreml/bin/python tools/prepare_coreml.py assets
```

Python is only needed for conversion. Both the script and Birdpipe use the optimized graph checksum from `models.json`. Birdpipe embeds the manifest at build time. Replace `assets` with the directory containing the pinned `mask.onnx` if needed. The script verifies the source and writes a separate `mask-coreml.onnx`. Keep both files. The installer and doctor check the original graph.

Both Core ML modes select the sibling graph automatically when present and verify its SHA-256 before loading. Move it out of the directory to return to the original graph. CPU and CUDA always use the original. Check `detector_sha256` in the report to see which graph ran.

The original box head processes a variable number of proposals. The optimized graph pads the pooled features to the existing 1,000-proposal maximum so Core ML can compile the four convolutions with static shapes. It discards the extra rows before prediction. Device precision can change scores or detections near thresholds. Use `coreml-gpu` to exclude the Neural Engine when checking GPU performance.

## Encoder cache

For manual setup you can also download the desired variant separately. The CLI checks SHA-256 against the pinned [MIT-licensed ONNX export](https://huggingface.co/christofmuc/bioclip-2.5-vith14-onnx/tree/5280f05d0c7f5d048a9fe8a20cd3546efb1c9624) on every startup. FP32 requires both files together. These commands fetch both variants.

```powershell
$base = 'https://huggingface.co/christofmuc/bioclip-2.5-vith14-onnx/resolve/5280f05d0c7f5d048a9fe8a20cd3546efb1c9624'
foreach ($file in 'fp16/encoder.onnx','fp32/encoder.onnx','fp32/encoder.weights','LICENSE') {
    curl.exe -fL --create-dirs "$base/$file" -o "assets/models/$file"
    if ($LASTEXITCODE) { throw "Download failed for $file" }
}
```

## Species bundle v1

Copy a trusted bundle to `assets/birds`, or build one locally. The directory contains two files.

* `bundle.json` is UTF-8 JSON with integer `version` 1, string `taxonomy_revision`, positive `logit_scale` (already exponentiated), lowercase hex `vectors_sha256` and an ordered `labels` array. Each label has string fields `id`, `scientific` and `common`. The builder uses `tol200m:<zero-based original row>` IDs scoped to the taxonomy revision.
* `vectors.f32` contains one L2-normalized 1024-element little-endian float32 row per label in that order, without a header. Keep the two files together.

The developer-only builder uses the [Imageomics checkpoint](https://huggingface.co/imageomics/bioclip-2.5-vith14/tree/6e3d04e3d6522012c88181085c5ae666e14c45cd) (MIT) and the Aves subset of [TreeOfLife-200M](https://huggingface.co/datasets/imageomics/TreeOfLife-200M/tree/5f2dc493b3dc0e544438a04038ab15faa646b749) (dataset metadata lists CC0-1.0). Review redistribution terms for the derived bundle before shipping. This repository distributes no model, labels, embeddings or photos.

Use Python 3.12 with CUDA PyTorch 2.11.0+cu128, matching torchvision, open-clip-torch 4.3.0, Pillow 13 and NumPy. Use a dedicated checkpoint directory. The builder checks source hashes, averages normalized text features for full taxonomy, scientific name and common name (scientific fallback), then normalizes again. It requires a CUDA device with BF16 support to regenerate vectors.

```powershell
$model = 'https://huggingface.co/imageomics/bioclip-2.5-vith14/resolve/6e3d04e3d6522012c88181085c5ae666e14c45cd'
curl.exe -fL --create-dirs "$model/open_clip_config.json" -o assets/base/open_clip_config.json
curl.exe -fL "$model/open_clip_model.safetensors" -o assets/base/model.safetensors
curl.exe -fL 'https://huggingface.co/datasets/imageomics/TreeOfLife-200M/resolve/5f2dc493b3dc0e544438a04038ab15faa646b749/embeddings/txt_emb_bioclip-2.5-vith14.json' -o assets/taxonomy.json
python tools/prepare.py assets/base assets/taxonomy.json assets/birds
```

## Reproduce the comparison

For parity with the original experiment, supply its verified cached tensor via `--text`. Omit that option to generate new embeddings. Keep the seven PNGs in a separate directory. Reports contain private paths and optional embeddings and are ignored by Git.

```powershell
python tools/prepare.py assets/base assets/taxonomy.json assets/birds --text assets/bird-text.pt --reference assets/samples
$photos = (Get-ChildItem assets/samples/*.png | Sort-Object Name).FullName
foreach ($backend in 'cuda','cuda16','cpu') {
    .\target\release\birdpipe.exe --backend $backend --benchmark 10 --embeddings $photos | Set-Content -Encoding utf8 "reports/$backend.json"
}
python tools/compare.py reports/reference.json reports/cuda.json reports/cuda16.json reports/cpu.json
```

The comparison checks all five ordered IDs for each filename and reports maximum absolute embedding error. Startup includes model verification, bundle validation and session creation. Decode includes orientation. Preprocessing includes FP16 casting where needed. Warm inference averages ten batches after three untimed runs including the separately measured first inference. It includes host transfers and excludes ranking. The original Python ONNX benchmark kept tensors on the GPU.

## Historical Windows validation with ONNX Runtime 1.22.0

Windows x64, RTX 5090, Core i9-9900K, ONNX Runtime 1.22.0, release build. All three backends reproduced the five ordered PyTorch IDs for every original image. The test covered flock.png, photo-1.png through photo-5.png and two-birds.png. This measures implementation agreement only. Regenerating the 10,785 label vectors from scratch matched the cached tensor export byte for byte (SHA-256 `8b87ffd5508d73a487127f02eba14478f85be61735da1b4b6288a4c0551a36d8`, scale 98.86447143554688).

Each row measures one new process and a batch of seven, with no explicit CUDA cache directory. File system caches were not flushed. Some setup and cache experiments ran concurrently, so timings are indicative. Startup includes the hash check shown in parentheses. Add startup, decode, preprocessing, first inference and ranking for time to first results.

| Backend | Max absolute embedding error | Startup (hash) s | Decode ms | Preprocess ms | First inference s | Warm batch ms | Warm images/s | Ranking + results ms |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| CUDA FP32 | 0.00015926 | 13.52 (10.82) | 28.6 | 28.1 | 88.89 | 35.06 | 199.6 | 26.2 |
| CUDA FP16 | 0.00055421 | 8.41 (6.18) | 35.1 | 36.3 | 89.13 | 20.22 | 346.2 | 24.0 |
| CPU FP32 | 0.000000788 | 15.50 (12.39) | 29.3 | 29.3 | 5.73 | 5743.99 | 1.22 | 28.3 |

For repeated launches in a restricted environment, give CUDA a persistent writable compilation cache. In three separate FP16 processes using photo-1.png, first inference took 93.3, 14.8 and 6.8 seconds respectively, plus 9.8, 8.5 and 8.0 seconds of startup. These figures depend on driver and cache state. For throughput, pass multiple images per process.

```powershell
$env:CUDA_CACHE_PATH = (New-Item -ItemType Directory -Force assets/cuda-cache).FullName
$env:CUDA_CACHE_MAXSIZE = '1073741824'
```

### Repeated detection jobs

`birdpipe analyze` uses the background worker automatically. Each run needs a fresh output directory. With a local encoder and developer-built bundle, run these commands from the repository root after setting `ORT_DYLIB_PATH`.

```sh
target/release/birdpipe analyze examples/costa-rica-02.jpg --model-dir assets --bundle assets/birds --backend coreml --detector rfdetr --no-open --output reports/rf-first
target/release/birdpipe analyze examples/costa-rica-02.jpg --model-dir assets --bundle assets/birds --backend coreml --detector rfdetr --no-open --output reports/rf-repeat
```

Omit `--bundle` for the pinned release bundles. By default, analysis downloads the pinned RF-DETR graph if missing unless you specify `--offline`. No Mask R-CNN graph is needed. The optional `--detector mask` and box-only `--detector faster` require local detector files. Compare `000001/report/results.json` in the two outputs. A warm repeat has the same `worker_pid` and `worker_reused: true`.

For a sequence of local `--manifest` jobs with `--detector` and a new `--report` directory per job, add `--worker-dir DIR` to each command. Use a private local directory writable only by your account. Without this option the CLI exits after one job. Standalone overlays are available in one-shot mode.

A background Birdpipe process loads and verifies models once. Clients submit paths through local files, wait for their own report and receive JSON on stdout. Jobs using the same worker run in order of lock acquisition. Each request loads its own manifest and occurrence data and computes burst groups within that request. Changing the backend, detector settings, runtime, model paths or asset modification times can start a separate worker. Each worker exits after 300 idle seconds by default. Set `--idle-seconds N` consistently across jobs to change the timeout. An active job can run longer than the timeout.

The detector prepares tiles concurrently with inference. It also starts the next photo while the previous one is classified and rendered. The two stages exchange one photo at a time, keeping at most two decoded photos in flight. Results remain in manifest order. Stage times overlap. Measure elapsed time per batch for throughput, and inspect `worker_pid`, `worker_reused` and `startup_ms` in results.json. Startup includes input preparation even when the models are warm.

In a historical test on an RTX 5090 with CUDA16 and Mask R-CNN, seven replays of the same 16 embedded JPEGs (55 windows each) through the Windows runner took 38.63 seconds cold and 26.13 seconds on average across the six warm batches. The earlier one-shot implementation measured 42.99 seconds. These are engine wall times excluding preview extraction. All seven replays matched the previous 34 regions, masks, rankings and review decisions. The repeated files exercise worker reuse and memory stability. Throughput on a new selection depends on dimensions and the number of detected birds.

## Non-bird rejection

Build the optional competitor bundle from the same pinned model and taxonomy used for the bird bundle. The CLI loads it automatically from the nonbirds subdirectory. Existing installations without this folder keep bird-only behavior. The report records non_bird_vectors_sha256 when the check is active.

~~~powershell
python tools/prepare.py assets/base assets/taxonomy.json assets/birds/nonbirds --nonbirds
~~~

The current 12,952 candidates cover every mammal in the pinned taxonomy plus one representative per remaining non-avian animal, plant or fungus family. The builder prefers entries with common names. Treat the closest non-bird as evidence about the subject type, especially for sparsely represented families.

For the whole frame and each original padded crop, subtract the strongest bird logit from the strongest non-bird logit before any geographic adjustment. A margin of at least 2.0 withholds the bird suggestion. This initial threshold is experimental. It does not measure a calibrated probability. Blank frames, vehicles and other subjects outside the taxonomy may still return bird names.

A rejected result has non_bird.rejected set to true, a null suggestion, suggestion_source set to non_bird and the likely_non_bird review reason. Use the non_bird object for candidate, group, margin and threshold. Both visual and weighted bird rankings remain in JSON for analysis. Independent region decisions preserve other subjects in mixed scenes. Rejected frames or single crops cannot vote in a burst.


## Publishing CLI binaries

Push a version tag such as `v0.1.0` on the intended commit to trigger the [release workflow](.github/workflows/release.yml). Use a version matching `Cargo.toml`. Tags beginning with `v` and a digit trigger publication. A hyphen in the tag marks a prerelease, for example `v0.1.0-rc.1`.

Both platform workflows must pass before GitHub publishes the release. They stage `birdpipe-macos-arm64.tar.gz` and `birdpipe-windows-x64.zip` as Actions artifacts. A separate job with contents write permission attaches both archives and `SHA256SUMS` to a new GitHub Release. Existing releases are never overwritten. Ordinary branch pushes and pull requests run the checks without publishing.

The archives contain unsigned optimized executables, guides, model pins and license notices. They exclude ONNX Runtime, model weights, species bundles and sample photos. Verify the archive against the published checksums before extracting it. On macOS use `shasum -a 256 birdpipe-macos-arm64.tar.gz`. On Windows use `Get-FileHash birdpipe-windows-x64.zip -Algorithm SHA256`.
