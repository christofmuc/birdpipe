# Birdpipe

**Find the birds in a shoot, check the field marks and keep a record of what you saw.** Birdpipe scans your photographs on your computer and opens a report in your browser. You decide which identifications to keep.

[**Try the live report**](https://christofmuc.github.io/birdpipe/) · [Get Birdpipe for macOS or Windows](https://github.com/christofmuc/birdpipe/releases) · [Setup guide](SETUP.md#standalone-setup)

[![Birdpipe report with a close view of a red-billed hornbill in Namibia, the December ranking and three views of the bird](docs/images/report.jpg)](https://christofmuc.github.io/birdpipe/)

**Explore six photos in your browser.** Compare [two views of a bird on a wire](https://christofmuc.github.io/birdpipe/#photo=3), find the hummingbird among the flowers and inspect [a tree full of birds in Namibia](https://christofmuc.github.io/birdpipe/#photo=5). Look for a second bird over the cliffs of Zion. The [live report](https://christofmuc.github.io/birdpipe/) is read-only and needs no installation.

For offline use, [download the sample ZIP](https://github.com/christofmuc/birdpipe/raw/main/docs/birdpipe-sample.zip) (16.1 MB), extract it and open `birdpipe-sample/index.html`.

## From a whole frame to a single bird

Look just below the purple flowers. Select the numbered box and choose **View crop** to see the bill, throat and tail. Toggle **Regions** to hide the outline.

| Costa Rica · Region 1 | The same bird up close |
| --- | --- |
| ![Detector box around a tiny hummingbird among tangled stems](docs/images/find.jpg) | ![Zoomed view showing a long red bill and a rufous tail](docs/images/inspect.jpg) |

The report suggests a **Rufous-tailed hummingbird**. Switch from **Padded crop** to **Soft mask** to see how much the background influences the ranking. Try **Shadow lift** to check details in dark plumage.

## What changes with place and season?

Compare [region 29](https://christofmuc.github.io/birdpipe/#photo=5&region=29&view=crop) with [region 2](https://christofmuc.github.io/birdpipe/#photo=5&region=2&view=crop) in the Namibian tree. The **Visual support** bar shows a near tie in the first crop and a clear lead in the second. It stays fixed when you switch rankings so you can see what the image alone supports.

[Open the hornbill in Namibia](https://christofmuc.github.io/birdpipe/#photo=1) and switch between **Visual only** and **Weighted** for the padded crop. With December observations from Namibia, the Northern red-billed hornbill’s score rises from 0.719 to 0.919. The Damara red-billed hornbill moves from third to second. Countrywide records can miss local differences, so check the bird’s features too.

Use **All photos** to filter by place or month. The sample uses [GBIF observation counts](REVIEW.md#named-areas-without-gps) for Costa Rica in September (estimated), Namibia in December and the United States in May. It contains no GPS coordinates or exact capture dates.

## How much training data did the classifier have?

<img align="right" width="320" src="docs/images/coverage.jpg" alt="Five hornbill suggestions with scores and training counts ranging from 90 to 1,112 images">

Choose **Visual only** for the hornbill to see the ranking below. The traffic lights show how often each species label appears in the classifier’s training catalog.

- 🟢 **1,000 or more** labeled images
- 🟠 **100–999** labeled images
- 🔴 **Fewer than 100** labeled images

The green dot beside Northern red-billed hornbill counts 1,112 training images. It cannot tell you whether the bird in front of you belongs to that species. The scores rank alternatives. You can leave the species unresolved.

[How Birdpipe counts training images](REVIEW.md#training-coverage)

<br clear="all">

## One tree, several possible species

[![Namibian tree with numbered detections, a highlighted finch candidate and multiple taxa in the verdict panel](docs/images/flock.jpg)](https://christofmuc.github.io/birdpipe/#photo=5)

[Open the tree in Namibia](https://christofmuc.github.io/birdpipe/#photo=5). December observations change the leading padded-crop suggestion in **9 of 32 regions**. Select a region below and switch between **Visual only** and **Weighted** to see how the ranking changes. The photo verdict stays fixed while you compare.

| Region | Visual leader | Weighted leader | Birdpipe verdict |
| --- | --- | --- | --- |
| [1](https://christofmuc.github.io/birdpipe/#photo=5&region=1&view=crop) | Yellow-winged pytilia · 0.454 | Red-headed finch · 0.891 | Red-headed finch |
| [8](https://christofmuc.github.io/birdpipe/#photo=5&region=8&view=crop) | Hawfinch · 0.610 | Hawfinch · 0.570 | Unresolved |
| [13](https://christofmuc.github.io/birdpipe/#photo=5&region=13&view=crop) | Spanish sparrow · 0.930 | House sparrow · 0.682 | *Passer* · species unresolved |

The Hawfinch still leads its crop, but the mask disagrees and the December data has no matching record. Check **View crop** before deciding whether the silhouette is enough to identify the bird.

You can accept one species and keep checking the others. Several boxes supporting the same species produce one observation for that photo. [Explore all six field examples](examples/README.md).

## Draw a box, correct an ID, leave a note

To save your own decisions, [download and extract the sample ZIP](https://github.com/christofmuc/birdpipe/raw/main/docs/birdpipe-sample.zip), then [download Birdpipe](https://github.com/christofmuc/birdpipe/releases) and put the binary on your PATH. Run this command from the folder containing `birdpipe-sample`. Reviewing existing results needs no models or Python.

```sh
birdpipe review ./birdpipe-sample
```

![Manual box drawn around the hummingbird, with a species search and the original region muted](docs/images/draw.jpg)

Try muting the original box with **M**. Press **D** and drag around the bird to draw your own region. Search by common or scientific name, choose an ID and set your confidence. If the detector found a leaf, mark it **Non-bird**.

![An accepted Rufous-tailed hummingbird with controls for notes and finishing the photo](docs/images/notes.jpg)

Accepted species go straight to **CSV and JSON**. Your notes, boxes and rejected suggestions stay in the report folder alongside the original predictions. Wait for **Saved**, then choose **End review**. Reopen the folder to pick up where you left off.

[Review shortcuts](REVIEW.md#decisions-and-shortcuts) · [Saved feedback and exports](REVIEW.md#saved-data-and-exports)

## Try your own photographs

After [one-time setup](SETUP.md#standalone-setup), point Birdpipe at a folder of JPEGs, PNGs or Nikon NEFs. Install the runtime, models and species data separately.

```sh
birdpipe analyze ./photos --output ./results --no-open
birdpipe review ./results
```

Photos stay on your computer. You can [add local and seasonal context](REVIEW.md#seasonal-evidence) or [compare neighboring frames](REVIEW.md#burst-rules). Online place lookup is optional. Treat reports as private because they can include photo copies and GPS coordinates.

## Replay and evaluate decisions offline

After reviewing photos, reproduce the saved verdicts or compare them with accepted observations. These commands do not run the models or modify your report.

```sh
birdpipe verdict ./results --check --output ./replay
birdpipe evaluate ./results --check --output ./evaluation
birdpipe evaluate ./another-run --labels ./results --output ./comparison
```

Try the experimental [region-only profile](profiles/regions.toml) on an analysis with archived scores. Initial analysis and default replay use the original policy. Switch profiles on one photo in the interactive review, or generate a separate report to use the candidate throughout.

```sh
birdpipe evaluate ./results --profile regions-v1 --output ./regions
birdpipe verdict ./results --profile regions-v1 --report ./region-review
birdpipe review ./region-review
```

[Offline replay and evaluation](REVIEW.md#offline-replay-and-evaluation) explains the metrics, independent CSV labels and the evidence files saved by new analyses.

### Guides

- [Installation and platform support](SETUP.md) · [Command-line examples](SETUP.md#analyze-a-folder) · [Build from source](SETUP.md#build-and-run)
- [Detection and benchmarks](DETECTION.md) · [Classifier commands](SETUP.md#low-level-classifier-and-report-commands) · [Repeated jobs](SETUP.md#repeated-detection-jobs)
- [Photo review](REVIEW.md) · [German names](REVIEW.md#german-names-and-wikipedia) · [Input manifest](REVIEW.md#input-contract-v1) · [JSON results](REVIEW.md#output-contract-v1)

Birdpipe source code is available under the [MIT License](LICENSE). [Separate terms](DISTRIBUTION.md) apply to model weights, datasets and third-party libraries.
