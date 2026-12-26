# Field examples

These six full-resolution JPEGs illustrate cases where a reviewer can learn more by inspecting the detections than by reading the first species name. The filenames give a broad location and a sequence number. They contain no species labels.

After [model setup](../SETUP.md#standalone-setup), run these commands from the repository root. Choose a new output directory for each analysis.

```sh
birdpipe analyze ./examples --offline --no-open --output ./reports/examples
birdpipe review ./reports/examples
```

The example files have no EXIF, GPS, capture times or embedded previews. The offline run uses visual evidence only. Birdpipe cannot infer the original capture season or automatically reconstruct the time between these photos. Compare the first two frames manually.

The [live sample](https://christofmuc.github.io/birdpipe/) and [offline ZIP](../docs/birdpipe-sample.zip) add country and month separately for all six photos. The three Costa Rica photos use September (estimated), both Namibia photos use December and Zion uses May (United States). They use [named areas](../REVIEW.md#named-areas-without-gps) with monthly GBIF counts. Select **Visual only** to compare with the offline commands above.

| Photograph | What to look for |
| --- | --- |
| [Costa Rica 01](costa-rica-01.jpg) and [02](costa-rica-02.jpg) | **Pose sensitivity.** Look at the bird on the same wire in successive frames. How does a clearer view of the bill and throat change the top two flycatcher candidates? |
| [Costa Rica 03](costa-rica-03.jpg) | **False detection.** Find the hummingbird left of center near the purple flowers. Compare its crop with the pointed leaf farther right. Check which subject the photo verdict favors. |
| [Namibia 01](namibia-01.jpg) | **Occlusion.** A small perched bird blends into the branches. Zoom in on the curved red bill and see how much of it survives the mask. |
| [Namibia 02](namibia-02.jpg) | [**Crowded canopy.**](https://christofmuc.github.io/birdpipe/#photo=5) Inspect the small silhouettes in the upper branches. Look for missed birds, overlapping boxes and branch tips mistaken for birds. Region counts are unreliable as a flock census. |
| [Zion National Park, Utah 01](zion-utah-01.jpg) | **Two birds at different scales.** Find the larger bird in flight above the cliff and the tiny bird to its left. Compare each region with the whole frame. |

These are qualitative examples. Model versions and settings can change the rankings. The [review guide](../REVIEW.md#interactive-review) explains how to reject a detection, draw a missed region and record an alternative identification.
