// Exercise the compiled server in a browser using only synthetic review data.
const { test, before, after } = require("node:test");
const assert = require("node:assert/strict");
const { spawn } = require("node:child_process");
const { once } = require("node:events");
const fs = require("node:fs");
const path = require("node:path");
const os = require("node:os");
const { chromium } = require("playwright-core");

const binary = process.env.BIRDPIPE_BIN || path.resolve(__dirname, "../../target/release",
  process.platform === "win32" ? "birdpipe.exe" : "birdpipe");

const species = (id, common) => ({ id, common, scientific: "Test " + id, score: 0.75 });
const first = species("alpha", "First bird");
const second = species("beta", "Second bird");
const frame = species("gamma", "Frame bird");
const genus = { id: "genus:Test", rank: "genus", common: "Test", scientific: "Test sp." };
function region(id, suggestion) {
  const box = [id * 150, 100, id * 150 + 100, 250];
  return { id, box, crop: box, tile: box, shadow_gamma: 1, detection_score: 0.9,
    flags: [], review_reasons: [], suggestion, original: [first, second],
    masked: [second, first], weighted: [second, first], masked_weighted: [first, second] };
}
function photo(id, mixed) {
  const lead = mixed ? genus : first;
  const single = { ...first, rank: "species" };
  return {
    photo_id: id, file: id + ".png", report_image: "photos/" + id + ".png",
    metadata: {}, width: 800, height: 500, occurrence: { status: "unavailable" },
    review_reasons: [], manifest_overrides: [], needs_review: mixed,
    suggestion: frame, suggestions: [frame, second], weighted: [frame, first],
    regions: mixed ? [region(1, lead), region(2, second)] : [region(1, lead)],
    verdict: {
      method: mixed ? "multiple_taxa" : "single_region", primary_region: 1,
      primary: mixed ? genus : single, regions: mixed ? [1, 2] : [1],
      taxa: mixed ? [genus, { ...second, rank: "species" }] : [single],
    },
  };
}

let browser;
before(async () => {
  browser = await chromium.launch(process.env.BIRDPIPE_BROWSER
    ? { executablePath: process.env.BIRDPIPE_BROWSER }
    : { channel: process.platform === "win32" ? "msedge" : "chrome" });
});
after(async () => { await browser?.close(); });

async function open(t, taxonomy_revision = "fixture", configure = () => ({})) {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), "birdpipe-ui-"));
  const file = name => path.join(dir, name);
  const read = name => JSON.parse(fs.readFileSync(file(name)));
  const results = [photo("one", false), photo("two", true), photo("three", false)];
  results[0].occurrence.place = "Namibia";
  results[0].metadata.month = 7;
  results[1].occurrence.place = "Costa Rica";
  results[1].metadata.month = 7;
  results[1].metadata.month_estimated = true;
  results[1].regions[0].original = [{ ...first, score: 0.41 }, { ...second, score: 0.27 }];
  results[1].regions[0].weighted = [{ ...second, score: 0.9 }, { ...first, score: 0.1 }];
  results[1].regions[0].masked = [{ ...second, score: 0.2 }, { ...first, score: 0.2 }];
  const raw = JSON.stringify({ version: 1, results, taxonomy_revision, ...configure(results,file) });
  fs.writeFileSync(file("bundle.json"), JSON.stringify({taxonomy_revision, labels: [first, second]}));
  fs.writeFileSync(file("german.json"), JSON.stringify({names: {"Test beta": "Zweiter Vogel"}}));
  fs.writeFileSync(file("results.json"), raw);
  fs.mkdirSync(file("photos"));
  for (const p of results) {
    fs.writeFileSync(file(p.report_image), Buffer.from(
      "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNk+A8AAQUBAScY42YAAAAASUVORK5CYII=", "base64"));
  }

  const proc = spawn(binary, ["review", dir, "--no-open", "--bundle", dir],
    { windowsHide: true, cwd: dir, stdio: ["ignore", "pipe", "inherit"] });
  const errors = [];
  const context = await browser.newContext({ viewport: { width: 1440, height: 960 } });
  const page = await context.newPage();
  page.on("pageerror", e => errors.push(e.message));
  page.setDefaultTimeout(5000);
  t.after(async () => {
    await context.close();
    if (proc.exitCode === null && proc.signalCode === null) {
      const stopped = once(proc, "exit");
      proc.kill();
      await stopped;
    }
    const original = fs.readFileSync(file("results.json"), "utf8");
    fs.rmSync(dir, { recursive: true, force: true, maxRetries: 3 });
    assert.equal(original, raw);
    assert.deepEqual(errors, []);
  });
  const url = await Promise.race([
    once(proc.stdout, "data").then(([b]) => b.toString().trim()),
    once(proc, "exit").then(() => { throw Error("Server failed to start"); }),
  ]);
  await page.goto(url + "#photo=1");
  await page.waitForSelector(".edit");
  const button = name => page.getByRole("button", { name, exact: true }).first().click();
  const select = k => page.locator('#strip [data-subject="' + k + '"]').click();
  const saved = async () => {
    await page.waitForFunction(() => document.querySelector(".save").textContent === "Saved");
    return read("feedback.json");
  };
  return { page, select, button, saved,
    csvRows: () => fs.readFileSync(file("observations.csv"), "utf8").trim().split(/\r?\n/).slice(1),
    observations: () => read("observations.json").observations };
}

test("visual support uses all labels and stays visual when weighting changes the leader", async t => {
  const { page, select } = await open(t);
  await select(1);
  const panel = page.locator("#visualMatch");
  assert.match(await panel.innerText(), /14.0 points ahead/);
  assert.deepEqual(await panel.locator(".share span").allTextContents(), ["41.0%", "27.0%", "32.0%"]);
  assert.match(await panel.locator(".share.first").innerText(), /First bird/);
  const initial = await panel.innerText();
  await page.selectOption("#weight", "1");
  assert.equal(await panel.innerText(), initial);
  await page.selectOption("#variant", "1");
  assert.match(await panel.innerText(), /Tied/);
  assert.equal(await panel.locator(".share.rest span").innerText(), "60.0%");
});

test("filter by place or month without a capture date or coordinates", async t => {
  const { page } = await open(t);
  const filter = page.locator("#filter");
  await filter.selectOption("place:Namibia");
  assert.equal(await page.locator("#counter").innerText(), "1 / 1");
  assert.match(await page.locator("#meta").innerText(), /Namibia · July/);
  await filter.selectOption("month:7");
  assert.equal(await page.locator(".thumb").count(), 2);
  await page.locator("#next").click();
  assert.match(await page.locator("#meta").innerText(), /Costa Rica · July \(estimated\)/);
  await filter.selectOption("all");
  assert.equal(await page.locator(".thumb").count(), 3);
});

test("correcting a genus, excluding a detection and rejecting frame taxa stay independent", async t => {
  const { page, select, button, saved, observations } = await open(t);
  await page.keyboard.press("1"); // weighted lead for region 1, also predicted in region 2
  await select("2");
  await button("Non-bird");
  await select("frame");
  await page.locator(".edit").getByRole("button", { name: "Reject", exact: true }).click();
  await page.keyboard.press("2");
  await page.keyboard.press("x");
  const check = async () => {
    const { regions } = (await saved()).photos.two;
    assert.equal(regions["1"].accepted.id, second.id);
    assert.equal(regions["2"].status, "non_bird");
    assert.equal(regions["2"].accepted, null);
    assert.deepEqual(regions.frame.rejected.map(x => x.id), [frame.id, first.id]);
    assert.deepEqual(observations().map(o => o.evidence.map(e => e.region_id)), [["1"]]);
    const summary = await page.locator(".confirm").innerText();
    assert.match(summary, /Region 1 · Second bird/);
    assert.match(summary, /Region 2 · Non-bird/);
    assert.match(summary, /Whole frame · ID rejected/);
    assert.doesNotMatch(summary, /Region 2 · Second bird/);
    assert.equal(await page.locator("#verdict").isVisible(), false);
    assert.match(await page.locator('.thumb[aria-current="true"]').innerText(), /Region 1 · Second bird/);
    await select("2");
    assert.doesNotMatch(await page.locator("article").innerText(), /Second bird/);
    assert.equal(await page.locator(".edit input").count(), 0);
    await page.keyboard.press("1");
    assert.equal((await saved()).photos.two.regions["2"].status, "non_bird");
  };
  await check();
  await page.reload();
  await check();
  await button("Finish photo & next");
  await saved();
  assert.deepEqual(observations().map(o => [o.photo_id, o.taxon.id, o.evidence.map(e => e.region_id)]),
    [["two", second.id, ["1"]]]);
});

test("mute, undo and restoration keep the right subject and evidence", async t => {
  const { page, select, saved, button } = await open(t);
  await select("2");
  await page.selectOption("#variant", "1");
  await page.selectOption("#weight", "1");
  await page.locator("#rank .choice").first().getByText("Reject").click();
  assert.equal(await page.inputValue("#variant"), "1");
  assert.equal(await page.inputValue("#weight"), "1");
  assert.equal((await saved()).photos.two.regions["2"].rejected[0].id, second.id);
  await page.keyboard.press("m");
  await page.keyboard.press("Control+z");
  assert.equal(await page.locator('#strip [aria-pressed="true"]').getAttribute("data-subject"), "2");
  await button("Mute");
  await page.keyboard.press("2");
  assert.equal((await saved()).photos.two.regions["2"].status, "muted");
  await button("Bird");
  await page.keyboard.press("2");
  assert.equal((await saved()).photos.two.regions["2"].accepted.id, first.id);
});

test("manual box, alternative ID and confidence persist after navigation", async t => {
  const { page, saved, button, observations } = await open(t);
  await button("＋ Draw region");
  const { x, y, width, height } = await page.locator("#image").boundingBox();
  await page.mouse.move(x + width * .8, y + height * .7);
  await page.mouse.down();
  await page.mouse.move(x + width * .4, y + height * .1);
  await page.mouse.up();
  await page.fill(".edit input", "Second bird");
  await page.locator(".matches button").first().click();
  await page.selectOption(".edit select", "probable");
  await button("Finish photo & next");
  await saved();
  await page.reload();
  await page.locator("#prev").click();
  assert.equal(await page.locator(".hand").count(), 1);
  const [e] = observations()[0].evidence;
  assert.equal(e.confidence, "probable");
  assert.equal(e.predicted, null);
  assert(e.manual && Math.abs(e.box[0] - .4) < .01 && Math.abs(e.box[3] - .7) < .01);
});

test("bulk preview omits ambiguous photos and undo restores unreviewed state", async t => {
  const { page, button, saved, observations } = await open(t);
  await button("Review clear IDs…");
  assert.equal(await page.locator("dialog li").count(), 2);
  await button("Confirm 2");
  await saved();
  assert.deepEqual(observations().map(o => o.photo_id).sort(), ["one", "three"]);
  await button("Undo");
  assert.deepEqual((await saved()).photos, {});
  assert.deepEqual(observations(), []);
});

test("a stale tab cannot overwrite another review", async t => {
  const { page, button, saved } = await open(t);
  const other = await page.context().newPage();
  await other.goto(page.url());
  await button("Non-bird");
  const firstSave = await saved();
  await other.getByRole("button", { name: "Mute", exact: true }).click();
  await other.getByText("Save failed", { exact: true }).waitFor({ timeout: 5000 });
  assert.deepEqual(await saved(), firstSave);
  await other.close();
});

test("rejecting an identical frame candidate preserves a confirmed region after reload", async t => {
  const { page, select, button, saved, observations } = await open(t);
  await page.keyboard.press("2"); // first bird, on the selected region
  await select("frame");
  await page.locator("#rank .choice").nth(1).getByText("Reject").click();
  const { regions } = (await saved()).photos.two;
  assert.equal(regions["1"].accepted.id, first.id);
  assert.equal(regions.frame.rejected[0].id, first.id);
  await button("Finish photo & next");
  await saved();
  await page.reload();
  await page.locator("#filter").selectOption("human_confirmed");
  assert.match(await page.locator(".edit").innerText(), /First bird/);
  assert.equal(await page.locator(".confirm .pill").count(), 1);
  assert.deepEqual(observations().map(o => [o.taxon.id, o.evidence.map(e => e.region_id)]),
    [[first.id, ["1"]]]);
  await select("frame");
  assert.match(await page.locator(".edit .rejected").innerText(), /First bird/);
});

test("acceptance updates both exports without finishing the photo", async t => {
  const { page, button, select, saved, observations, csvRows } = await open(t);
  const check = async (ids, status = "draft") => {
    assert.equal((await saved()).photos.two.status, status);
    assert.deepEqual(observations().map(o => o.taxon.id).sort(), ids);
    assert.equal(csvRows().length, ids.length);
    for (const id of ids) assert(csvRows().some(row => row.includes("," + id + ",")));
  };
  await page.keyboard.press("1");
  await check(["beta"]);
  await page.keyboard.press("2");
  await check(["alpha"]);
  await select("2");
  await button("Non-bird");
  await check(["alpha"]);
  await button("Bird");
  await page.keyboard.press("1");
  await check(["alpha", "beta"]);
  await button("Clear");
  await check(["alpha"]);
  await button("Undo");
  await check(["alpha", "beta"]);
  await page.keyboard.press("m");
  await check(["alpha"]);
  await button("Skip");
  await check(["alpha"], "skipped");
  await page.reload();
  await page.locator("#prev").click();
  await check(["alpha"], "skipped");
  await button("Unresolved");
  await check(["alpha"], "unresolved");
  await page.reload();
  await page.locator("#prev").click();
  await select("1");
  await button("Clear");
  await check([]);
});

test("same-tab anchors navigate photos, regions, views and browser history", async t => {
  const { page } = await open(t);
  const expectPhoto = async name => {
    await page.waitForFunction(n => document.getElementById("frameName").textContent === n, name);
    assert.equal(await page.locator("#image").getAttribute("src"), "photos/" + name);
  };
  await expectPhoto("two.png");
  await page.evaluate(() => { location.hash = "photo=0"; });
  await expectPhoto("one.png");
  await page.evaluate(() => { location.hash = "photo=1&region=2&view=mask"; });
  await expectPhoto("two.png");
  assert.equal(await page.locator('#strip [aria-pressed="true"]').getAttribute("data-subject"), "2");
  assert.equal(await page.inputValue("#variant"), "1");
  await page.goBack();
  await expectPhoto("one.png");
  await page.goForward();
  await expectPhoto("two.png");
  await page.locator("#next").click();
  await expectPhoto("three.png");
  assert.equal(new URL(page.url()).hash, "#photo=2");
  await page.evaluate(() => { location.hash = "photo=1&region=2&view=mask"; });
  await expectPhoto("two.png");
});

test("photo links escape a filtered review queue and use absolute photo positions", async t => {
  const { page } = await open(t);
  await page.evaluate(() => { location.hash = "review"; });
  await page.waitForFunction(() => document.getElementById("filter").value === "review");
  assert.equal(await page.locator("#counter").innerText(), "1 / 1");
  await page.evaluate(() => { location.hash = "photo=2"; });
  await page.waitForFunction(() => document.getElementById("filter").value === "all");
  assert.equal(await page.locator("#frameName").innerText(), "three.png");
  assert.equal(await page.locator("#counter").innerText(), "3 / 3");
});

test("German search and Wikipedia lookups retain scientific names and photo nodes", async t => {
  const { page, saved, observations } = await open(t);
  await page.waitForSelector("#rail canvas[data-ready]");
  assert.equal(await page.locator("#coverageKey").isVisible(), false);
  const line = page.locator("#rank .speciesLine").first();
  assert.equal(await line.locator(".deName").innerText(), "Zweiter Vogel");
  const link = line.locator("a");
  const url = new URL(await link.getAttribute("href"));
  assert.equal(await link.innerText(), "Test beta");
  assert.equal(await line.locator("i").count(), 0);
  assert.equal(await link.getAttribute("target"), "_blank");
  assert.equal(url.host, "en.wikipedia.org");
  assert.equal(url.pathname, "/wiki/Special:Search");
  assert.equal(url.searchParams.get("search"), "Test beta");
  assert.equal(await link.getAttribute("rel"), "noopener noreferrer");
  const box = await page.locator(".box.active").elementHandle();
  await page.fill(".edit input", "zweiter");
  assert.equal(await page.locator(".matches button a, .subject a").count(), 0);
  await page.locator(".matches button").first().click();
  await saved();
  assert.equal(observations()[0].taxon.scientific, "Test beta");
  assert.equal(await box.evaluate(e => e.isConnected), true);
  assert.equal(await page.locator(".edit .deName").innerText(), "Zweiter Vogel");
  await page.keyboard.press("x");
  await saved();
  assert.equal(await box.evaluate(e => e.isConnected), true);
  assert.equal(observations().length, 0);
});

test("coverage uses the pinned catalog and handles thresholds and unknown names", async t => {
  const { page } = await open(t, "5f2dc493b3dc0e544438a04038ab15faa646b749");
  assert.ok(await page.locator("#coverageKey").isVisible());
  assert.equal(await page.locator("#rank .coverage").count(), 0);
  const names = ["Actinodura egertoni", "Abeillia abeillei", "Theristicus caerulescens",
    "Chlorestes candida", "Tockus damarensis", "Halcyon leucocephala"];
  const lights = await page.evaluate(names => names.map(scientific => {
    const badge = speciesLine({scientific}).querySelector(".coverage");
    return [badge.classList[1], badge.textContent];
  }), names);
  assert.deepEqual(lights, [
    ["low", "99 training images"], ["medium", "100 training images"],
    ["medium", "999 training images"], ["high", "1,000 training images"],
    ["medium", "216 training images"], ["high", "1,785 training images"],
  ]);
  assert.equal(await page.evaluate(() =>
    speciesLine({scientific: "Tockus damarensis", rank: "genus"}).querySelector(".coverage") === null), true);
});

test("Enter activates the focused Wikipedia link without accepting a verdict", async t => {
  const { page } = await open(t);
  const link = page.locator("#rank a.wiki").first();
  await link.evaluate(a => a.addEventListener("click", e => {
    e.preventDefault();
    a.dataset.activated = "yes";
  }));
  await link.press("Enter");
  assert.equal(await link.getAttribute("data-activated"), "yes");
  assert.equal(await page.locator(".save").innerText(), "Ready");
  assert.equal(await page.locator("#frameName").innerText(), "two.png");
});

test("region report defaults to fused rankings and preserves the accepted ID across diagnostic views",async t=>{
  const { page, select, saved, observations } = await open(t,"fixture",results=>{
    for(const x of results){
      x.trace=x.regions.map(r=>{
        r.fused=[second, {...first,score:0.2}];
        r.suggestion=second;
        return {region:r.id,decision:"tentative",presence:0.9,detector:0.9,bird_factor:1,center_factor:1,
          weights:{crop:0.7,mask:0.3},margin:0.55,winner:second,joint:0.675,priority:0.675};
      });
      x.verdict={primary:second,regions:[1],primary_region:1,method:"region_fusion",taxa:[second]};
    }
    return {policy:"regions-v1",source_report_sha256:"fixture",profile:{fusion:{temperature:1},
      decision:{min_presence:0.3,min_species:0.55,min_margin:0.15,clear_joint:0.8}}};
  });
  assert.equal(await page.locator("#variant option:checked").innerText(),"Fused");
  assert.equal(await page.locator("#weight").isVisible(),false);
  assert.match(await page.locator("#rank strong").first().innerText(),/Second bird/);
  await page.locator("#fusion summary").click();
  assert.match(await page.locator("#fusion").innerText(),/67.5%/);
  assert.match(await page.locator("#fusion").innerText(),/crop 70.0%/);
  await page.keyboard.press("1");
  await saved();
  assert.equal(observations()[0].taxon.id,"beta");
  await page.selectOption("#variant",{label:"Padded crop"});
  await page.selectOption("#weight","1");
  assert.match(await page.locator("#rank strong").first().innerText(),/First bird/);
  await select("frame");
  assert.equal(await page.locator("#fusion").isVisible(),false);
  await select(1);
  assert.equal(await page.locator("#variant option:checked").innerText(),"Fused");
  assert.equal(observations()[0].taxon.id,"beta");
  assert.equal(await page.locator("#verdict").isVisible(),true);
});

test("switching profiles is local to a photo and preserves non-bird marks, zoom and accepted IDs", async t => {
  const { page, select, saved, observations, button } = await open(t,"fixture",(results,file)=>{
    const hash=bytes=>require("node:crypto").createHash("sha256").update(bytes).digest("hex");
    const rows=structuredClone(results);
    const views=[];
    for(const x of rows)for(const r of x.regions){
      r.center_distance=0;
      r.views={crop:x.photo_id+r.id};
      views.push({view:r.views.crop});
    }
    const bytes=Buffer.alloc(views.length*8);
    views.forEach((v,i)=>bytes.writeFloatLE(8,i*8+4));
    const archive=JSON.stringify({version:1,detector:"mask",taxonomy_revision:"fixture",priors:{},results:rows,
      scores:{format:"logits-f32le",sha256:hash(bytes),views,bundle:{labels:[first,second]}}});
    fs.writeFileSync(file("scores.f32"),bytes);
    fs.writeFileSync(file("evidence.json"),archive);
    return { detector:"mask",evidence_version:1,evidence_sha256:hash(archive) };
  });
  const switchTo=n=>page.selectOption("#profile",String(n));
  await select(2);
  await button("View crop");
  await switchTo(1);
  assert.equal(await page.locator(".save").innerText(),"Ready");
  assert.equal(await page.locator("#zoom").innerText(),"Fit photo");
  assert.equal(await page.locator("#scope").innerText(),"REGION 2");
  assert.equal(await page.locator("#variant option:checked").innerText(),"Fused");
  await button("Accept 1");
  await saved();
  await select(1);
  await button("Non-bird");
  const history=await saved();
  await switchTo(0);
  assert.match(await page.locator(".edit .kicker").innerText(),/NON-BIRD/i);
  assert.equal(await page.locator("#variant option:checked").textContent(),"Padded crop");
  await page.click("#next");
  assert.equal(await page.locator("#profile").inputValue(),"0");
  await page.click("#prev");
  await switchTo(1);
  await page.click("#next");
  assert.equal(await page.locator("#profile").inputValue(),"0");
  await page.click("#prev");
  assert.equal(await page.locator("#profile").inputValue(),"1");
  assert.equal(observations()[0].evidence[0].region_id,"2");
  assert.deepEqual(await saved(),history);
});
