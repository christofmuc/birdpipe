# Locating and isolating birds

[Birdpipe](README.md) can locate individual subjects before classification. Each photo retains its own top five. Each region has separate rankings from padded pixels, a shadow lift when useful, and a soft mask when available. Choose `mask` for Mask R-CNN, `rfdetr` for RF-DETR Seg Small, or `faster` for a box-only comparison.

## Run

After installing the [runtime and species assets](SETUP.md) and preparing the detectors below, try these PowerShell commands. Use a fresh directory for overlays. The program refuses to overwrite an existing overlay.

```powershell
.\target\release\birdpipe.exe --backend cuda16 --detector mask --overlays reports/first image.jpg
.\target\release\birdpipe.exe --backend cuda16 --detector faster --recovery-threshold 0.15 image.jpg
```

The detector always uses FP32. The backend selects CPU or CUDA for both sessions and the precision of BioCLIP. Detection and classification run offline. Detection processes one photo at a time. For a full-frame-only detector pass, use `--tile-size 0`. Omit `--detector` for the original classification workflow.

## Prepare detector assets once

Use Python 3.12 with PyTorch 2.11.0+cu128, torchvision 0.26.0+cu128 and ONNX 1.24.0 for the developer export. Export is CPU-based. The Rust executable only needs the exported graph in `assets` or `--detector-dir DIR`.

```powershell
$base = 'https://download.pytorch.org/models'
curl.exe -fL --create-dirs "$base/fasterrcnn_resnet50_fpn_v2_coco-dd69338a.pth" -o assets/faster.pth
curl.exe -fL --create-dirs "$base/maskrcnn_resnet50_fpn_v2_coco-73cbd019.pth" -o assets/mask.pth
python tools/export_detector.py faster assets/faster.pth assets/faster.onnx
python tools/export_detector.py mask assets/mask.pth assets/mask.onnx
```

Both checkpoints are torchvision ResNet-50 FPN V2 COCO_V1 weights. The [exporter](tools/export_detector.py) checks checkpoint SHA-256, exports opset 17, and leaves each mask in its local 28×28 grid. [Rust](src/detect.rs) checks the expected ONNX SHA-256 before loading. Repeated exports with the above environment produced identical bytes. Exporter version changes can change graph bytes. Review changes and revalidate before updating hashes.

[Torchvision code](https://github.com/pytorch/vision/blob/main/LICENSE) uses BSD-3-Clause. [Torchvision's weight notice](https://docs.pytorch.org/vision/stable/models.html) distinguishes the training data and model terms. Redistribution rights for these trained weights remain unverified. No checkpoints or graphs are included in Git.

## Runtime and detector compatibility

For the standard TorchVision graphs, use [ONNX Runtime 1.32.0](SETUP.md#onnx-runtime-1320) with the original opset 17 detector on every backend. Choose `mask.onnx` for Mask R-CNN or `faster.onnx` for Faster R-CNN. The [optional Core ML graph](SETUP.md#optional-gpu-box-head-for-mask-r-cnn) takes precedence for Mask R-CNN on Core ML. Birdpipe verifies the selected graph hash and ignores legacy CUDA conversions. Reports record the loaded `onnxruntime_version` and `detector_sha256`.

Earlier releases converted the graph to opset 15 because ONNX Runtime 1.22.0 executed the original RoiAlign nodes on the CPU. The [1.32.0 CUDA kernels](https://github.com/microsoft/onnxruntime/blob/v1.32.0/docs/OperatorKernels.md) support the original operator. In a separate profile of three passes over a single Mask R-CNN tile, all 24 original RoiAlign calls ran on CUDA with 1.32.0. All 24 ran on the CPU with 1.22.0. The converter and its one-thread session override have been retired.

A CPU worker filters each window one row at a time and hands the input to the inference thread in scan order. It can prepare one more tile while the current tile runs. The detector never queues a full image's worth of tensors. Each results.json row has detector_stats with windows, preparation_ms and inference_ms. These times overlap. Use timing_ms.detection for elapsed time.

### Local comparison

Fifty camera JPEGs from Zion National Park, 1,258 windows, 960-pixel tiles, FP32 Mask R-CNN and FP16 BioCLIP on a Windows RTX 5090. Each process used the same saved regional counts and thresholds of 0.50 and 0.15. Wall time includes startup and report generation. The original 1.22.0 run was measured once. Other rows are medians of three runs.

| Runtime | Graph | Detection | Wall time | Wall range |
| --- | --- | ---: | ---: | ---: |
| 1.22.0 | Original | 200.20 s | 214.37 s | Single run |
| 1.22.0 | Legacy conversion | 40.00 s | 54.03 s | 51.67 to 57.94 s |
| 1.32.0 | Original | 37.08 s | 51.42 s | 48.29 to 52.49 s |
| 1.32.0 | Legacy conversion | 35.49 s | 50.18 s | 47.57 to 50.83 s |

Both 1.32.0 paths had identical boxes, mask samples and rankings on this set. Compared with the legacy 1.22.0 conversion, the original 1.32.0 graph preserved all 50 verdicts, the same 13 photos queued for review and all 97 boxes. Of 76,048 mask samples, 92 changed by one gray level. Five masked crops had different lower-ranked suggestions. This measures consistency on one photo set.

Compare the same ordered manifest and occurrence data with the following command. It prints mask and score differences, calls out changed alternate leaders and fails for changed primary decisions or geometry.

~~~powershell
python tools/compare_detector.py reports/before/results.json reports/after/results.json
~~~

## Interpreting a result

* Each image has EXIF-oriented pixel dimensions. All rectangles are ordered left, top, right, bottom with exclusive right and bottom edges in that image. Region IDs start at 1 and match the numbers in the overlay. An overlay is a scaled preview.
* The detector sees a centered 800×800 letterbox of the full frame and tiles of up to 960 pixels with at least 25% overlap. It keeps COCO class 16. Internal tile edges have a four-pixel rejection margin. If no detection clears the threshold on a large image, the detector retries using tiles spanning the short side. Score-ordered suppression removes boxes with IoU above 0.35 or intersection over the smaller area above 0.55. This can suppress heavily overlapping birds.
* The default detection threshold is 0.5. Optional `--recovery-threshold 0.15` enables a center check and a general fallback. If no normal detection is within 0.15 of the center (Euclidean distance in fractions of width and height), consider one non-overlapping central proposal down to 0.05. Rank by detector score divided by 1 + (distance / 0.10) squared. In an otherwise empty frame require at least half the strongest candidate's score. Mark this candidate tentative even when another bird was found. If nothing remains, use the general recovery cutoff. Among these weak candidates, a larger view enclosing at least 90% of the strongest box can replace it if its score is at least 80% as high. These are exploratory review settings.
* `box` is the detection, `tile` the detector view and `crop` the source area sampled for classification. Each side gets a quarter of the longest dimension as padding, increased to as much as half for small boxes. A square canvas preserves wings and tails through the BioCLIP center crop. `mask_28x28` is a row-major array of 784 alpha bytes relative to the box, or null. Bilinear interpolation and 35% residual background preserve context beyond the predicted silhouette.
* Compare `original`, `masked` and `shadow` directly. A skipped transformation has a null ranking. Review flags include mask and shadow disagreements. A possible split triggers a wider context ranking, as does a weak crop disagreeing with the frame. A fragment requires both crop variants to disagree with the frame below 0.8, a different context winner from the original at 0.85 or higher, and a frame winner at 0.9 or higher. These softmax scores depend on the label set.
* `photo_fallback` indicates no detections, only tentative detections or a single suspected fragment. In that case use the photo's `suggestions` for photo-level review. The program never assigns the frame winner to every bird. Orange boxes indicate suspected fragments, possible splits or tentative recoveries. Yellow flags the image boundary. Green boxes are other detections. Check the JSON for overlapping boxes and all flags.
* Region totals describe detector output. A head and body can still appear separately, and nearby birds can merge. Dense flock counting remains deferred.

## Reproduce the local comparison

[Hand-marked boxes](tools/marks.json) use 640-pixel-wide previews of the original photographs. Set `$samples` and `$set1` to the two photo directories. The optional unmarked dense screenshot can be appended to the file list. Run from PowerShell 7.

```powershell
$files = (Get-Content tools/marks.json -Raw | ConvertFrom-Json).PSObject.Properties.Name | ForEach-Object {
    if ($_ -like '*.png') { Join-Path $samples $_ } else { Join-Path $set1 $_ }
}
New-Item -ItemType Directory -Force reports | Out-Null
foreach ($kind in 'faster','mask') {
    .\target\release\birdpipe.exe --backend cuda16 --detector $kind --recovery-threshold 0.15 --overlays "reports/$kind" $files > "reports/$kind.json"
}
python tools/evaluate.py reports/faster.json reports/mask.json
```

The evaluator compares each detection with the highest-IoU manual box in descending detection score order, accepting one match per bird at IoU ≥ 0.5. It flags a padded crop as partial when it covers less than 95% of the best manual box. Top-five changes include order changes. The small test set helped tune the settings and provides no independent estimate of generalization.

## Windows observations

The comparison used an RTX 5090, CUDA FP16 BioCLIP, FP32 detection, 960-pixel tiles, a 0.5 cutoff and opt-in recovery at 0.15. I marked 22 birds in 11 pictures before evaluating detections. Nine frames came from Set1. I checked the diving goldeneye in _DSC2336 against adjacent frames to confirm that its head and tail belonged to one bird.

| Detector | Matches at 0.5 | Additional tentative matches | Misses after recovery | Duplicate whole boxes | Extra parts | Partial padded crops |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Faster R-CNN | 19 | 2 | 1 | 0 | 2 | 2 |
| Mask R-CNN | 21 | 1 | 0 | 0 | 1 | 1 |

Both found the five flying birds and two skuas. Both split a goldeneye in _DSC2336. Mask R-CNN flagged the overlapping parts and supplied wider context. Faster R-CNN also localized only part of one goldeneye in _DSC2388. The image-edge bird in _DSC2371 was flagged as clipped. The dense screenshot produced 66 and 65 regions respectively, with clear misses in the distance. It was excluded from matching.

On _DSC2384, the original foot-only grebe case, neither model passed 0.5. Mask R-CNN gave a torso box 0.254 and a wider box 0.226. The recovery rule kept the latter. The box covered the body and wings and the padded crop included the extended foot. Both crops and the frame ranked Little grebe first. The photo fallback remained active.

Mask R-CNN is the more promising starting point on this subset. Across its 23 regions, masking changed 18 ordered top fives and two winners. On _DSC2385 it changed New Zealand grebe to Little grebe. In the flock it changed Imperial shag to Galapagos shearwater. Shadow lifting changed four of eight ordered lists and no winners. Padded crops disagreed with the whole-frame winner on three regions. The annotations measure localization only. Keep the alternatives for review.

The CPU FP32 single-view smoke test returned Chilean Skua for both birds. The original seven-image whole-frame CUDA FP16 parity test still matched all five IDs per photo.


## RF-DETR Seg Small

The default `birdpipe analyze` workflow uses RF-DETR Seg Small with automatic worker reuse. Run `birdpipe models install` to prefetch the detector and BioCLIP, or let analysis download them on first use. Choose `--detector mask` to use a local Mask R-CNN graph. For the low-level command or offline use, download the [community ONNX export](https://huggingface.co/Troylink/rfdetr-seg-onnx/tree/861cfb273b0892f60dff2464e0baa03f9d6cc182) of [Roboflow's model](https://huggingface.co/Roboflow/rf-detr-seg-small) separately. Birdpipe checks its SHA-256 against [models.json](models.json). No Python export is needed for this detector.

With the encoder, species bundle and runtime configured as in [SETUP.md](SETUP.md), run from the project root on Apple silicon. Use new output directories. Both commands use the same threshold, tile layout and recovery settings.

```sh
curl -fL --create-dirs https://huggingface.co/Troylink/rfdetr-seg-onnx/resolve/861cfb273b0892f60dff2464e0baa03f9d6cc182/rfdetr-seg-small.onnx -o assets/rfdetr-seg-small.onnx
cargo build --locked --release
target/release/birdpipe --backend coreml --detector mask --recovery-threshold 0.15 --report reports/six-mask examples/*.jpg
target/release/birdpipe --backend coreml --detector rfdetr --recovery-threshold 0.15 --report reports/six-rfdetr examples/*.jpg
```

For isolated detector timings with the optimized Mask R-CNN graph present, set `ORT_DYLIB_PATH` and run the following command. The test measures each detector in sequence, excluding JPEG decoding, BioCLIP and report rendering. The first photo includes any first-inference costs.

```sh
cargo test --locked --release --bin birdpipe -- --ignored --exact detect::tests::benchmark_coreml_detectors --nocapture
```

Each RF-DETR window is stretched to 384×384 RGB and normalized using ImageNet channel statistics. Birdpipe applies sigmoid to COCO bird logits at index 16, projects normalized center boxes to the source tile, and bilinearly samples each window mask's logits on the clipped 28×28 region grid before applying sigmoid. Seam rejection and cross-tile suppression are shared with Mask R-CNN. Scores can differ in calibration. Region counts include tentative proposals and can overcount birds.

### M1 Pro field example benchmark

Single isolated run on the eight-core M1 Pro using ONNX Runtime 1.32.0, Core ML all compute units, optimized Mask R-CNN and the pinned RF-DETR Seg Small export. Both detectors scanned 300 windows. Times in seconds exclude graph loading.

| Photo | Mask R-CNN | RF-DETR | Mask regions | RF regions |
| --- | ---: | ---: | ---: | ---: |
| Costa Rica 01 | 16.04 | 3.58 | 2 | 1 |
| Costa Rica 02 | 15.49 | 3.55 | 1 | 2 |
| Costa Rica 03 | 15.82 | 3.55 | 2 | 1 |
| Namibia 01 | 16.64 | 3.45 | 2 | 1 |
| Namibia 02 | 16.97 | 3.49 | 47 | 32 |
| Zion Utah 01 | 7.18 | 1.58 | 2 | 2 |
| Total | 88.14 | 19.20 | 56 | 39 |

Detector session loading took 2.93 seconds for Mask R-CNN and 58.34 seconds for RF-DETR. The separate full reports took about 329 and 253 seconds respectively, including startup and BioCLIP. Some compilation overlapped the first full run. Both used the same local TreeOfLife precomputed vectors, which differ from the pinned CUDA bundle. The six primary species suggestions agreed. RF-DETR avoided the Costa Rica 03 leaf but missed visible birds in Namibia 02 (Mask R-CNN regions 28 and 39). These examples have no exhaustive ground truth.
