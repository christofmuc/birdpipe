# Context and local review

After [standalone setup](SETUP.md#standalone-setup), analyze a folder once and open the editable review.

```sh
birdpipe analyze ./photos --output ./results --no-open
birdpipe review ./results
```

For a read-only review, open `./results/000001/report/index.html` directly. To generate a report with explicit detector settings instead, run this example from PowerShell.

```powershell
.\target\release\birdpipe.exe --backend cuda16 --detector mask --recovery-threshold 0.15 --report reports/day1 a.jpg b.jpg c.jpg
```

Open `reports/day1/index.html`. Use the arrows to move between photos, select numbered regions and switch between original, mask, shadow and wider-context rankings. Use Needs review to focus on photos without a clear subject. Open the report with `#review` to go straight to a nonempty queue. All diagnostics includes cleared photos with warnings. Multiple species finds photos with at least two distinct species. Select each subject to inspect its crop. When a verdict has supporting regions, the overlay initially shows those regions. Reveal other boxes to inspect excluded detections and unresolved candidates. The Bursts filter shows frames with an independent consensus suggestion. The report keeps the initial choice visible when a different variant leads. It never writes to the originals or a catalog.

Use a new report directory. It contains original JPEG/PNG copies in `photos/`, `index.html` and `results.json`. Treat the entire folder as private. It can contain precise GPS, timestamps, local source paths, original EXIF and optional embeddings. Keep these files together. The static report needs no server, API key, Python or network. Without `--report` the CLI prints the same results to stdout without copying photos.

## Interactive review

Run `birdpipe review ./results` to edit an existing report. You can also pass a numbered batch, a report directory, its `index.html` or its `results.json`. Choose one numbered batch when a run contains several reports. No inference, runtime library or model download is needed. The report directory must be writable.

The command starts a loopback-only server on a random port and opens your browser. Use `--no-open` to print the session URL without launching the browser. Keep the terminal running, treat the URL as private and edit in one tab. A second server cannot edit the same report. Stale tabs cannot overwrite newer revisions. **End review** stops the server for all tabs. Closing a tab leaves it running. You can also use Ctrl+C in the terminal after the status says **Saved**.

### Reading the evidence

The photo verdict summarizes the main subject and any additional species. **Needs review** reflects model uncertainty. **In progress** and **Finished** reflect your own workflow. **Corrected** compares accepted IDs with the original suggestion for each subject, including manual boxes. It does not measure agreement with the primary photo verdict.

Select a region or the whole frame before accepting or rejecting an ID. The displayed ranking changes with the evidence image and geographic weighting. Compare the selected crop with its mask if the region looks incomplete. A high score can still describe the wrong subject.

**Visual support** shows how the model divides its score between the two leading species and all remaining labels combined. The lead is the difference between the first two visual scores in percentage points. For example, 41% versus 27% gives a 14-point lead, with 32% left for other labels. Changing the evidence image updates the bar. Choosing **Weighted** leaves it unchanged so you can see how much the photograph alone supports the suggested ID. Even a wide lead can occur on a poor photograph.

The colored dot and count beside a scientific name show [training coverage](#training-coverage). Red means under 100 labeled images, amber 100 to 999 and green at least 1,000. Missing counts leave the indicator blank. Underlined scientific names open English Wikipedia searches in a new tab. Optional [German names](#german-names-and-wikipedia) are searchable and appear alongside matching scientific names. These features leave model scores unchanged.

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

### Decisions and shortcuts

| Control | Effect |
| --- | --- |
| Enter | On an untouched photo, accept all proposed species and advance. After edits, finish and advance. In search, select the first result |
| 1 through 5 | Accept a candidate from the displayed ranking for the current subject |
| Bird | Keep this subject as a bird even if the species is uncertain |
| M | Mute an irrelevant subject without calling the detection incorrect |
| Non-bird | Record a false detection |
| X | Reject the accepted species or initial suggestion for this subject |
| D | Draw a missed bird. Drag a rectangle on the photograph. Escape cancels drawing |
| U / N / S | Mark unresolved, mark no birds, or skip and advance |
| Left / right | Navigate without finishing the photo |
| Ctrl+Z or Cmd+Z | Undo a change, including a bulk operation, within the current session |

After edits, the observations panel and thumbnail show your decisions. Expand **Original photo verdict** to compare the initial predictions. Rejecting a whole-frame candidate affects only the frame, even when a region has the same species. Muted and non-bird regions still offer read-only model evidence. Choose **Bird** to identify one again.

**Accepting a species records the observation immediately.** The server updates JSON and CSV on every save. Marking a region as a bird without identifying its species adds no observation. Changing a species, clearing it, muting the region or marking it as non-bird updates only the affected evidence. If another region still supports the same accepted species, its observation remains.

**Finish photo & next** tracks review progress. Editing a finished photo reopens it without losing accepted observations. Skip and Unresolved also retain accepted species. Use Clear to remove an ID, or No birds to clear all acceptances after a prompt. Reopening an older report with this version includes previously accepted draft IDs in both exports. The review queue includes filters for human decisions, manual regions and corrections. On restart the first draft or unreviewed frame opens.

Use **Draw region** and search for the species by common, scientific or available German name, enter a custom name, or leave the bird unresolved. Manual regions have no model ranking. Use **View crop** to inspect them. Delete a misplaced box and redraw it. Search uses the matching installed taxonomy when available. Specify `--bundle PATH` for another matching bundle. Without a bundle you can still pick species from report rankings or enter names manually.

**Review clear IDs** previews unreviewed single-subject species verdicts in the current list with no review or surprise flags. Check the filenames and species before confirming. Adjust confidence on accepted species and add notes for uncertain cases.

### Saved data and exports

Birdpipe saves edits automatically beside `results.json`. The original HTML, inference JSON and photographs stay unchanged. Wait for **Saved** before ending the session. Under **Export** you can download copies of the following files.

| File | Contents |
| --- | --- |
| `feedback.json` | Authoritative version 1 state, revision, report SHA-256 and decisions keyed by supplied photo ID. Includes review time, source metadata, notes, region status, initial prediction, rejected taxa, accepted taxon and confidence |
| `observations.json` | Version 1 accepted observations with matching revision, model and taxonomy revisions, source photo ID, file, dimensions, capture metadata, place, species and supporting evidence |
| `observations.csv` | Flat accepted observations with region IDs and corresponding confidence values separated by pipes. Use JSON for exact text and geometry |

Observation exports are regenerated on save and on reopening a saved review. Each row represents one species in one photo. Multiple boxes for the same species provide supporting evidence, not an individual count. Custom names have a null taxon ID. Region IDs are local to a photo. Numeric keys refer to detections, `frame` to whole-frame evidence and `m1`, `m2`, etc. to manually drawn regions. Boxes store normalized left, top, right and bottom coordinates relative to the displayed image. Coordinates only transfer across resizes with unchanged crop and orientation.

Keep the entire report private. Data can include source paths, coordinates, exact capture times and notes. Host-supplied photo IDs are preserved. Standalone IDs include a sequence number and filename, so match separate exports using source identity and capture time before comparing boxes. A new analysis has its own feedback. Copying feedback onto changed results is rejected. No catalog changes or training happen during review.

### Resuming and recovering edits

Restart `birdpipe review` with the same report path. Use the new session URL. Undo history lasts only for the open page. An existing report opens with the current review interface, while its original static HTML retains the interface it was generated with.

If the page reports **Save failed**, keep the tab open. Use **Retry** after restoring the connection. If another tab saved a newer revision or the server stopped, choose **Save pending edits** before reloading. The downloaded `pending-feedback.json` records unsaved changes for manual reconciliation. It is not a replacement for `feedback.json`.

For analysis, join observations to `results.json` by `photo_id`. Compare the accepted taxon ID with `verdict.primary.id` for the main subject or inspect `verdict.taxa` for multi-species photos. Compare region decisions with the corresponding evidence by region ID. Keep genus-only suggestions, missing verdicts, explicit rejections and untouched photos separate. A missing observation alone does not establish a model error.

## Offline replay and evaluation

`birdpipe verdict` (alias `replay`) defaults to the original `legacy-v1` policy. It rebuilds frame and region suggestions, recovery, genus and uncertainty decisions, subject ordering, the complete photo verdict and the review queue. Existing burst and rarity annotations supply advisory diagnostics only. The original frame fallback remains part of this baseline.

```sh
birdpipe verdict ./results --check --output ./replayed
birdpipe evaluate ./results --check --output ./scored
birdpipe evaluate ./second-run --labels ./results --check --output ./comparison
birdpipe evaluate ./second-run --labels ./labels.csv --output ./independent
```

Point the command at a single run, numbered batch, report directory or `results.json`. Choose a fresh output directory. With no `--output`, JSON goes to stdout and the summary goes to stderr. Neither command needs the photos, ONNX Runtime, installed models or network access. The commands leave the report and feedback untouched.

- `verdicts.json` contains the policy ID, report fingerprint, recomputed decisions and a list of differences by photo and field. `--check` fails if these differ from saved decisions. Omitting it allows inspection of changed results. Checking compares the replay against its own source report, even when labels come from another run.
- `evaluation.json` counts exact matches, different species, genus-only decisions, unresolved and non-bird outcomes, unscored photos, review workload and unflagged disagreements. Divide primary matches by scored photos for overall agreement. Divide them by matches plus different species for agreement when both sides name a species.
- `photos.csv` contains one row per photo, including its accepted and predicted IDs, outcome, verdict method, review flag and number of matched taxa. A missing label is unscored. Silence does not count as a rejection.

### Reference labels

By default evaluation reads the reviewed report’s `observations.json`. Use `--labels` to supply a different reviewed run or an observation export. Keep the matching `feedback.json` and `results.json` alongside the export to check saved revision, accepted IDs and source hash. Cross-run evaluation requires the same taxonomy and stable photo IDs. When both reports provide them, image dimensions, capture times and image hashes must agree. Earlier exports may lack hashes. Verify the source correspondence before comparing them. Region numbers are local to each run.

For independently labelled data, use a UTF-8 CSV with these two columns. Copy real photo and taxon IDs from the target report or its taxonomy. The following IDs illustrate the format.

```csv
photo_id,taxon_id
photo-a,species-1
photo-a,species-2
photo-b,species-1
```

Row order is irrelevant. Duplicate pairs, empty IDs and photos absent from the target are errors. CSV has no taxonomy or image provenance checks. An export’s custom names without taxon IDs are counted separately and excluded. An accepted species in two regions counts once for that photo. The primary matches if it belongs to the accepted set. The separate `observations_in_verdict_taxa` count includes accepted taxa anywhere in the verdict. Extra candidates are not assumed incorrect.

When boxes are available each accepted box is paired independently with the target detection of greatest intersection over union (IoU). A match requires IoU ≥ 0.50. Crop top-one and top-two counts use the weighted crop ranking if available, otherwise the visual ranking, on matched boxes only. Whole-frame acceptances have no box. Previously marked non-bird boxes are compared the same way. Overlap measures spatial agreement with earlier annotations, not exhaustive detection precision or recall.

### Evidence contract v1

New detector reports store these private files beside the HTML. Keep them together. They may include photo paths, precise location, timestamps and model-derived data.

| File | Purpose |
| --- | --- |
| `results.json` | Original review output and baseline decisions. Contains `evidence_version` and SHA-256 of the evidence manifest. |
| `evidence.json` | Pre-verdict detector and classifier evidence, image identity, view keys, model and taxonomy revisions, label order, non-bird competition, priors and the score matrix digest. |
| `scores.f32` | Dense unweighted bird logits for every computed view. Little-endian float32, row-major, no header. |

Row i corresponds to `scores.views[i].view` in the manifest. Match that name against the frame or region’s `views` map. Column j corresponds to `scores.bundle.labels[j]`. The byte offset is `4 * (i * label_count + j)`. A 10,785-label bundle uses 43,140 bytes per view. Logits include the model logit scale. Use softmax over all labels for visual scores. For geographic weighting, add the natural log of each matching scientific name’s factor (or the missing factor) before softmax, using the photo’s `prior_key` to find the prior table.

Replay verifies the manifest and matrix hashes. The legacy policy uses the recorded shortlists, preserving the original top-five semantics. Reports predating this contract replay directly from their saved rankings and detector fields. Omitted candidates cannot be reconstructed from those reports. No replay can create a crop that was never generated. Re-run inference when changing detection or preprocessing.

### Region-only profiles

Use the same detector report and reference labels for both runs. The candidate requires the full evidence archive. Older reports support legacy replay only. The candidate loads the score matrix into memory, about 43 kB per view for 10,785 labels.

```sh
birdpipe evaluate ./results --labels ./reviewed --profile legacy-v1 --check -o ./control
birdpipe evaluate ./results --labels ./reviewed --profile regions-v1 -o ./candidate
birdpipe verdict ./results --profile ./profiles/regions.toml -o ./traces
```

The [example TOML](profiles/regions.toml) reproduces the built-in candidate. Start a custom file with `version = 1`. Omitted settings inherit the example values. Unknown keys, unsupported versions and out-of-range values fail before scoring. The resolved profile and its SHA-256 fingerprint appear in the verdict and evaluation JSON. Compare `primary_changes` and `review_changes` with the source report. Full decision differences also include methods, provenance and diagnostics, so expect differences even for matching species. Reserve `--check` for reproducing the source policy.

| Stage | Calculation and controls |
| --- | --- |
| Bird presence | Multiply detector confidence by 1 / (1 + exp(margin − threshold)) using the archived crop's non-bird competition. Missing competition or `non_bird = false` gives a factor of one. Require `min_presence`. |
| Species | Pool the logits for each species by taking a weighted **mean** over available crop, mask and shadow views. Each weight ranges from 0 to 4. Set zero to disable a view. At least one weight must be positive. Abstain on regions lacking every enabled view. |
| Context | Divide pooled logits by `temperature` (0.25–4), add `geography` (0–3) times the log of the saved occurrence factor once, then apply softmax over all species. Missing priors and zero geographic weight leave the visual evidence unchanged. |
| Rank | Require a unique winner with at least `min_species` support and a lead of at least `min_margin`. Otherwise, if `genus` is enabled and the top two share a genus with at least `min_genus` total support, return that genus. Otherwise abstain. |
| Review | A species clears review when presence × species support reaches `clear_joint`. All decision thresholds range from 0 to 1. The joint threshold must be at least both individual minimums. A genus always needs review. |
| Subject | Prefer clear candidates, then sort by presence × rank support × (1 − `center` × normalized distance from center). Center weight ranges from 0 to 1 and affects ordering only. Preserve distinct secondary taxa. |

No region means no ID. Whole-frame ranks, wider crops triggered by scene disagreement, fragment flags, bursts and reviewer decisions never vote. The per-region `trace` in `verdicts.json` includes the winning and runner-up logit contributions, presence, genus mass, lead, joint score and decision. Scores are experimental and uncalibrated. Evaluate wrong clear IDs, abstentions and review workload together on independent shoots before adopting a profile. The source report stays unchanged.

### Switch profiles on one photo

Open a report with archived evidence using `birdpipe review ./results`. The **Profile** menu beside the photo navigation buttons switches between the saved verdict and the other built-in policy. Add custom choices with repeated `--profile` arguments.

```sh
birdpipe review ./results --profile ./forest.toml --profile ./shorebirds.toml
```

The server prepares alternate verdicts once at startup. The selection applies to one photo in this tab until reload. Switching preserves the selected region, zoom and human decisions. It updates the queue and rankings. If the photo leaves the current filter, the view returns to All photos. Accepting a suggestion uses the displayed profile. The saved model results and the predicted field in observation exports still describe the source report. To keep a profile as the baseline for all photos, generate a separate report below.

### Regenerate an editable report

Use `--report` to make a new self-contained directory. It copies photos, input previews and archived evidence, so allow space for a second copy. No inference runs. The destination must be new.

```sh
birdpipe verdict ./results --profile regions-v1 --report ./candidate-review
birdpipe review ./candidate-review
birdpipe evaluate ./candidate-review --profile regions-v1 --check -o ./candidate-check
```

By default Birdpipe carries over feedback from the input. If you have a separate reviewed run of the same photos and detector, supply `--feedback-from ./reviewed`. The match requires identical ordered photo IDs, image bytes, dimensions, metadata, place, detector, taxonomy and region IDs and boxes. A different detector can be scored with `evaluate --labels`, but its box numbers cannot safely receive the original edits.

The new copy keeps review status, notes, manual regions, accepted and rejected species, confidence, timestamps and revision. It binds the feedback to the new report digest and regenerates both observation exports. The model's predicted taxon in each evidence record reflects that copy's prediction. Later decisions stay local to each copy. Use `birdpipe review` for saved decisions and editing. The standalone `index.html` shows model results only.

The header names the policy. Hover for its fingerprint. In a region profile the **Fused** list shows the five highest combined species scores. Choose a crop, mask or shadow view to inspect its separate ranking. **Why this verdict?** explains view weights, geography, presence, subject priority and decision thresholds. Whole-frame results are diagnostic. Your accepted subject may differ from the primary model subject. Select the numbered subject in **Photo verdict** to compare them.

## Model inputs and genus suggestions

Detector reports save RGB pixels just before normalization in views/*.png. Select a thumbnail to switch between the 224 by 224 model inputs and rankings. The soft mask retains 35% background texture and uses the detector mask to restore the subject. It is separate from the highlighted detection overlay. Append #photo=3&region=1&view=mask to the report URL to open a specific view. Photo positions start at zero and region numbers start at one.

A genus suggestion requires different visual species leaders in the padded crop and soft mask. Both must put at least 0.8 of their score on the same genus among the top five, without renormalizing. Available shadow, context and location-weighted crop and mask leaders must support that genus too. Only a single region can extend this decision to the frame, and the frame's visual and selected leaders must also agree on genus. Non-bird rejections take precedence. The heuristic flags uncertainty for review.

These results carry suggestion.rank equal to genus, suggestion_source equal to shared_genus and the species_unresolved flag. The scientific field holds a genus followed by sp. and no species score is assigned. Larus is displayed as Gull. Other genera use the Latin genus. Full species alternatives remain in the original rankings. A genus-only decision cannot vote in a species burst.

## Input contract v1

Use positional image paths or a UTF-8 JSON file passed via `--manifest`. Relative entries resolve beside the manifest. The following example illustrates the format with invented metadata.

```json
{
  "version": 1,
  "photos": [
    {
      "file": "exports/one.jpg",
      "id": "catalog-475",
      "stream": "camera-A",
      "metadata": {
        "capture_time": "2025-02-26T18:06:19",
        "subsecond": "059",
        "latitude": 48.21,
        "longitude": 11.73
      }
    },
    { "file": "exports/two.png", "metadata": { "latitude": 48.21, "longitude": 11.73, "month": 2 } }
  ]
}
```

* Only `file` is required on each entry. Unknown fields, empty input, repeated IDs and unsupported versions are errors. Supply a persistent string ID to follow a photo across re-exports. Otherwise the ID is `sha256:` plus the original file digest, stable across moves and renames. Identical exports need different explicit IDs in one request.
* Capture time is camera-local. Birdpipe reads EXIF DateTimeOriginal and its subseconds, then digitized time, then file EXIF DateTime. GPS is converted from signed hemispheres and degrees, minutes and seconds to decimal degrees. Missing or unreadable optional metadata leaves visual identification available.
* A manifest can override capture time in the format above or EXIF format, subseconds as a string of 1–9 digits, GPS as a pair, and month as an integer 1–12. A new time clears old fractions. A supplied month overrides the local capture month only for seasonal lookup. Set a different stream for each camera or session with an independent clock. The default is the source directory.
* Both modes return versioned JSON. Detector mode enables burst analysis. Whole-image mode can still use the cache and report. Use `--overlays` outside the report directory.

## Named areas without GPS

Use --occurrences with a named area JSON file to supply a place for the whole batch. The --resolve-place command prints the path to this file. The engine reads the area directly, preserving actual photo coordinates and using each capture month. No geocoder or network access is needed at inference time. The following example uses synthetic counts.

~~~json
{"version":1,"place":"Example lake","source":"Observation records","revision":"2025-01","months":{"5":{"Fulica atra":20}}}
~~~

A named place with 12 months, at least 100 distinct names and at least 10,000 bird records **in each month** uses a bounded multiplier. For a species with p reports per million bird records in the capture month the multiplier is `0.125 + 5.875 p / (p + 200)`. It stays between 0.125 and 6. The maximum relative advantage is 48 to 1. This is a ranking heuristic. Strong visual evidence can still win. The original visual ranking stays available. Coverage totals and the floor are in `occurrence.coverage`.

For these caches, `surprises` preserves unusual visual leaders scoring at least 0.80 before weighting. Require the same species to lead the weighted ranking and survive species review. Frame alerts apply only to frame-based verdicts. Region alerts also require a detector score of at least 0.80 and exclude tentative detections, fragments and uncorroborated possible splits. A geographic boost alone cannot trigger an alert. Geographic means at least one local record and at most two records per million over all months. Names with zero local records cannot trigger either type of surprise. A missing record may reflect the cache or taxonomy. Otherwise seasonal means at least 20 records outside this month and a monthly share no more than one tenth of the share outside this month. Both shares use the corresponding total bird records. Counts pool all years. A strong crop requires visual and masked leaders to agree, visual and detector scores of at least 0.8 each, and no tentative, suspected fragment, split or clipped flag. These are review prompts. Check for taxonomy splits, synonyms, reporting bias and model errors before treating a suggestion as an unusual sighting.

For sparse or partial caches each positive monthly count n multiplies visual evidence by 1 + 3n/(n + 20) before normalization. This heuristic reaches 2.5× at 20 records and approaches 4×. Unlisted species keep a multiplier of one. Counts pool all available years and reflect reporting effort. They have no checklist denominator. A missing capture month or missing month in the area file keeps visual suggestions unchanged. The review exposes both rankings, the place, data revision and source. Existing GPS-based site and grid formats still require coordinates.

## Seasonal evidence

Without `--occurrences`, there is no location lookup. The CLI only reads local files. For site-specific reporting frequency, export matching observation and sampling-event files from the [eBird Basic Dataset](https://support.ebird.org/en/support/solutions/articles/48000838205-download-ebird-data). Use the same region and years and include all species of interest. Unpack both tab-separated files. No downloads occur in the importer.

```powershell
.\target\release\birdpipe-ebird.exe --observations assets/ebd.txt --sampling assets/sampling.txt --latitude 48.21 --longitude 11.73 --radius-km 25 --revision "local extract 2025-12" --output assets/site.json
.\target\release\birdpipe.exe --backend cuda16 --detector mask --manifest photos.json --occurrences assets/site.json --report reports/day2
```

The importer scans for complete checklists inside the radius, collapses shared group IDs, and counts each approved species once per visit. Species, subspecies groups and forms are matched at the binomial level. Complete visits without a report of a given species still contribute to the denominator. The importer pools calendar months across the years supplied. Restrict the input extract to the desired years and record them in the revision. The cache omits observers, comments and individual checklist coordinates.

The site format is provider-neutral. Here is a synthetic example, also suitable for approved monthly aggregates from other providers.

```json
{
  "version": 1, "source": "Example", "revision": "2015-2025",
  "latitude": 48.21, "longitude": 11.73, "radius_km": 25,
  "months": {
    "2": { "checklists": 40, "counts": { "Fulica atra": 10, "Anas platyrhynchos": 28 } }
  }
}
```

The example gives Eurasian coot a reporting frequency of 10/40 = 25% in February. This describes the share of complete checklists in the selected area. Observer effort, habitat, reporting bias and incomplete taxonomic coverage all affect this statistic. It cannot establish presence at one point or the identity of a photographed bird.

For a matched scientific name reported on k of N complete visits the ranking multiplier is `1 + 3k/(N+20)`. This exploratory choice caps the boost below 4× and reduces the influence of sparse samples. It gives the example coot a 1.5× multiplier. Missing names keep a factor of one. No species is excluded. We adjust the full label set before selecting five alternatives. A different top choice or an unlisted visual winner triggers review. Check for taxonomy synonyms and differences in species splits before interpreting an unlisted name.

The site file only applies within its radius. To reuse multiple sites or existing GBIF presence lists, point `--occurrences` to a directory. Lookup rounds latitude and longitude to the nearest half degree, ties to even, then uses a filename such as `48.0_11.5_2.json`. Files may contain a site object or a legacy array of scientific names. Legacy presence lists provide only a 2× boost for listed names and supply no frequency. Missing GPS, missing month, a cache miss, an invalid file, an out-of-area site or no taxonomy overlap leaves the visual ranking available.

### Online sources and Germany

* The [Ornitho client from DDA](https://github.com/dda-dev/ornitho-client-python) exposes authenticated polygon and period queries. [DDA data access](https://www.dda-web.de/ornitho/datennutzung) requires an application for project use. For a German pilot, request aggregated complete-list totals and per-species positive-list counts for the same sites, months and years. Compare sample size, seasonal gaps and performance on held-out photos against eBird before preferring one provider.
* The [standard eBird API](https://documenter.getpostman.com/view/664302/S1ENwy59?version=latest) exposes sightings. The separate [Status and Trends API](https://ebird.github.io/ebirdst/articles/api.html) offers downloads of [weekly occurrence rasters](https://ebird.github.io/ebirdst/reference/load_raster.html) for supported species and locations. Modeled probabilities would require a distinct evidence type. Do not convert them or rounded bar-chart frequencies into invented checklist counts.
* No API calls, credentials or redistribution rights are assumed. The current importer accepts paired EBD files. Direct API synchronization and raster lookup are outside this version.

## Burst rules

Birdpipe considers adjacent single-region frames in camera-time order and retains the original input order in the output. Missing times or multiple regions break a sequence. It requires the same stream, a gap of at most three seconds, a total span of at most ten seconds, distinct file digests, normalized center displacement of at most 0.35 and no GPS jump above 1 km when comparable. A clipped subject breaks the sequence. A suspected fragment requires a mask prediction agreeing with the frame. In that case the masked embedding substitutes for the crop embedding.

For both the previous and first frame, minimum BioCLIP cosine similarities are 0.75 for the scene and 0.65 for the subject. These checks reduce drift. They cannot establish individual identity. In a group of at least three, visual full-frame leaders scoring at least 0.8 vote with their scores. A suggestion needs two supporting votes and at least 65% of vote weight. Location weighting does not add votes. Original predictions and vote evidence remain visible, including conflicting frames. These thresholds are review heuristics.

## Output contract v1

The root has integer `version` 1, `backend`, `onnxruntime_version`, `model_revision`, `taxonomy_revision` and ordered `results`. Detector mode adds `detector`, `detector_sha256`, threshold and tiling parameters. Consumers should check the version and tolerate new optional fields.

| Field per photo | Meaning |
| --- | --- |
| `photo_id`, `file`, `width`, `height` | Stable ID, input path, oriented pixel dimensions |
| `metadata`, `manifest_overrides` | Effective capture fields above, null where unavailable, and a list of overridden fields |
| `occurrence` | Cache status, key, digest, source, revision, sample size and geographic scope where available |
| `suggestions`, `weighted` | Visual top five and optional weighted top five |
| `suggestion`, `suggestion_source` | Leading candidate for this view and whether the visual or weighted ranking supplied it |
| `regions` | Ordered detections, empty in whole-image mode. Each has a local integer ID, a box, crop, detector score, optional mask and [variant rankings](DETECTION.md). Coordinates are oriented pixels with exclusive right and bottom edges. |
| `burst` | Null or proposed taxon, photo IDs, individual votes, support, vote share, time span and minimum similarities |
| `review_reasons` | Manual queue reasons on photos and detailed warnings on individual regions |
| `photo_fallback`, `report_image`, `overlay` | Optional fallback indication and generated asset paths |

**Cosine similarity** in the JSON compares the image embedding for the selected view with a species label vector. It ranges from −1 to 1 and uses the original vectors without temperature scaling, softmax or place and month adjustments. A species keeps the same cosine in both rankings for that view, even when its position changes.

Every ranked label includes `id`, `scientific`, `common`, `score`, `cosine_similarity` (absent in older reports) and optional `occurrence` with `factor`, `reports` and `frequency`. Scores are relative ranking evidence. Region fields `original`, `masked`, `shadow` retain the visual ranking and `weighted`, `masked_weighted`, `shadow_weighted` contain the corresponding optional weighted ranking. A wider context has its own `suggestions` and `weighted`. A burst recommendation is advisory and never replaces an individual prediction.

## Checks on local data

An 11-photo run used Set1 frames 2380–2388 and the flock and two-skua PNGs. The first four grebe frames agreed. Frames 2385–2387 produced a Little grebe suggestion with two of three votes and 65.4% of vote weight. The New Zealand grebe prediction on 2385 remained visible with a disagreement flag. The tentative 2384 frame stayed separate. Multi-bird frames received no burst. The flock used the existing March cache with 144 names. The seven-image whole-frame CUDA FP16 regression matched all 35 reference positions.

The [Cornell auk example files](https://github.com/CornellLabofOrnithology/auk/tree/master/inst/extdata) exercised the EBD importer independently. With a 40 km test radius around 1.35, 103.82 it found 166 complete January visits and 49 reports of Todiramphus chloris. The example is species-filtered. It tests the calculation and cannot establish coverage in Germany.

## Camera JPEGs from Nikon NEFs

Extract into a new directory without initializing ONNX or developing the sensor data. Use a list of NEFs or pass a version 1 input manifest with NEF paths, stable IDs and optional metadata instead. The generated manifest contains only successful inputs.

~~~powershell
.\target\release\birdpipe.exe --extract-previews previews .\one.NEF .\two.NEF
.\target\release\birdpipe.exe --manifest previews\manifest.json --backend cuda16 --detector mask --recovery-threshold 0.15 --report reports\camera
~~~

The reader handles classic little- and big-endian TIFF headers with Nikon JPEG offset/length entries in IFD0 SubIFDs. It examines the first 2 MiB for directories and EXIF, then reads bounded JPEG candidates by file offset. It picks the largest pixel area with valid JPEG framing and readable dimensions, at least 640 pixels on the long edge, at most 120 megapixels and 64 MiB. It skips thumbnails and unsupported layouts. Compressed image data stays intact. A non-default NEF orientation is supplied in an EXIF segment for display and inference. Camera capture time, subseconds and GPS when available travel in the manifest.

Check extraction.json for per-input errors, dimensions before rotation and elapsed milliseconds. The command fails if all inputs fail. A partial batch can still be analyzed. IDs default to selection positions when no explicit ID is provided. Use stable IDs to match results across runs. Keep these outputs private just like the review folder.

## Photo verdict

With detection enabled, each photo has a separate `verdict`. The original frame `suggestion`, alternatives and region predictions remain accessible. The verdict is a review heuristic. It has no probability score and uses no historical labels.

- A tentative center box can qualify as recovered when it is isolated, unclipped, free of fragment and split flags, and beats the non-bird alternative by at least 5. Require matching visual and final leaders at 0.90 or higher plus a matching mask or wider view at 0.90. Alternatively require the original and shadow-lifted views to agree at 0.98 or higher with the same final leader at 0.90. For recovered boxes, keep mask disagreements visible without withholding the crop species. These cutoffs are experimental.
- Exclude all other tentative boxes, rejected regions and suspected fragments. Retain a possible split only with detector score at least 0.90 and a shared visual leader across crop, mask and wider context scoring at least 0.50, 0.80 and 0.80 respectively. Keep supported genus labels and species suggestions scoring at least 0.5 after any local weighting.
- A single eligible region supplies the verdict. Multiple eligible regions can support the same label or supply several distinct labels. `taxa` lists them in subject order. With no usable localization, show the frame suggestion or withhold it for a likely non-bird. A localized bird with uncertain species does not trigger a frame fallback. Mark a fragment with matching mask support separately.
- Order eligible regions by detector score divided by 1 + (center distance / 0.30) squared. Apply a factor of 0.8 for clipping and 1.25 for an identification repeated by at least two non-overlapping regions. The latter is capped regardless of flock size. The first region determines `primary` and `primary_region`. Subject selection leaves each species ranking intact.
- `regions` lists eligible IDs. `center_candidate` points to a tentative central detection for review. `unlisted` flags verdict species missing from the monthly cache when available. Absence from the cache does not rule out a species.

### Species uncertainty

A non-tentative, non-rejected region without a fragment or split warning can have an unresolved identity. Withhold a species if the leading score is below 0.50, the lead over the next candidate is below 0.15, weighting changes a visual winner scoring at least 0.80, or the mask favors another species at 0.60 or more. When monthly coverage is available, also withhold an unlisted regional species below 0.80. Stronger unlisted candidates remain eligible. These are review thresholds on ranking scores, not calibrated probabilities.

Keep the shared genus if the competing leaders agree on it, both the original and selected rankings give the genus at least 0.80 combined top-five support, and no strong mask contradicts it. The existing crop and mask genus rule also remains in effect. Otherwise a localized but unidentifiable bird has a null region suggestion and an unresolved source. With no other usable identification the verdict method is unresolved. The region uncertainty object records candidates and reasons. The visual and weighted lists remain available.

A mask with foreground covering at least a quarter of one boundary continuously may cut off the subject. Suppress its species veto only if detection reaches 0.80, the original crop leader scores at least 0.65, the weighted crop retains that species at 0.90 or higher, and the weighted mask agrees at 0.60 or higher. Mark the region for inspection with `mask_edge_contact`. This does not repair the segmentation.

The initial view opens the primary region. For region-based verdicts, photo diagnostics reflect eligible and unresolved birds. Frame diagnostics are available separately in `frame_review_reasons` and the Whole frame view. For frame fallback, retain the frame diagnostics in the photo review queue.

### Manual review queue

With detection enabled, any accepted species clears the photo if its final crop score is at least 0.90 and the same species led the visual crop at 0.50 or higher. These are experimental cutoffs. The whole frame cannot clear a photo or veto a clear bird. A genus alone cannot clear it either.

The report records the qualifying box in `clear_region` and the queue decision in `needs_review`. A cleared photo has empty `review_reasons`. The previous aggregate remains in `diagnostics`. Per-region details, label differences and surprise filters remain available on cleared photos.

### Portable place lookup

The Rust CLI resolves a name without loading models. Example for macOS or Linux, using a writable cache directory. Omit --online for offline use.

    birdpipe --resolve-place "Queensland, AU" --area-only --place-cache "$HOME/.cache/birdpipe" --online
    birdpipe --resolve-place "Queensland, AU" --place-cache "$HOME/.cache/birdpipe" --online

The first command prints the selected area. The second prints a file path for --occurrences. ISO country codes take precedence over abbreviations. First-level regions use the global [GBIF administrative index](https://api.gbif.org/v1/geocode/gadm/search?gadmLevel=1&limit=1). Unmatched names use [Photon](https://github.com/komoot/photon) and [OpenStreetMap contributors](https://www.openstreetmap.org/copyright) data. These areas are approximate rectangles covering the feature extent and at least about 25 km in each direction from its center. Qualify names with a parent region or country when ambiguous. A new empty cache forces fresh resolution and observation counts. Cache the index, query mapping and counts together for offline use.

The macOS workflow builds binaries and tests the engine without model downloads. See the [Apple silicon detector benchmark](DETECTION.md#m1-pro-field-example-benchmark).

### Desktop batches

Run birdpipe --batch /path/to/run/000001 against a fresh numbered directory containing job.json. This optional protocol supports external callers. For ordinary command-line use, pass image paths or a manifest directly. This entry point needs no shell scripts or Java. The engine launches its own worker client using the installed binary path. It ignores launcher values in older jobs. The model layout defaults to assets/models, assets/birds and assets beside the executable. For [ONNX Runtime 1.32.0](SETUP.md#onnx-runtime-1320), batch jobs check the configured runtime path first, then ORT_DYLIB_PATH, then assets/onnxruntime/1.32.0/lib beside the executable, then the executable directory itself. Development trials record the loaded version in batches.csv. A trusted birdpipe.json beside the executable can override models, bundle, detector_dir, runtime, library_dirs (an array), cache and cuda_cache. Relative paths start at the executable directory. Use a user-writable cache.

Legacy desktop jobs without a `detector` field keep Mask R-CNN. Set `"detector":"rfdetr"` to select the standalone default with a local RF-DETR graph. A minimal job for a rendered input looks like this.

~~~json
{"mode":"lightroom","backend":"cpu","photos":[{"id":"frame-1","file":"/absolute/path/photo.jpg","metadata":{}}]}
~~~

For embedded mode supply original instead of file. Set trial to true for CSV evaluation and optional post-inference reference labels. Paired trials also set compare to true and use matching numbered folders under embedded and lightroom. Run embedded first. Render failures carry an error string. The engine writes processed.txt after report and summary completion. Use a fresh folder to retry a failed job. Never share job files, cached labels or report photos without checking their metadata.

## Browser regression tests

The Windows workflow exercises the release server in headless Edge. Tests create temporary reports with synthetic photos and check visible choices, persisted feedback and exported evidence. They require no models or personal photographs. The browser driver is a development dependency only.

```sh
cargo build --locked --release --bin birdpipe
npm --prefix tests/ui ci --ignore-scripts
npm --prefix tests/ui test
```

Use Node.js 20 or newer. The suite uses Edge on Windows and Chrome elsewhere. Set `BIRDPIPE_BROWSER` or `BIRDPIPE_BIN` to an absolute executable path to override either.
