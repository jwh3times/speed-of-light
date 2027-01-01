import test from "node:test";
import { execFileSync } from "node:child_process";
import assert from "node:assert/strict";
import { compareWindows, game, readings, report, trial } from "./validate-frames.mjs";

test("only uninterrupted sets of 1000 paired intervals qualify for both lows", () => {
  const run = Array(999).fill([100, 100]);
  const incomplete = compareWindows([...run, null, ...run]);
  assert.equal(incomplete.windows, 0);
  assert.equal(incomplete.low01.worstPercent, null);
  // The first window passes. The last replaces one 100-tick sample with 200
  // on the reference clock. The slowest ten total 1100 vs 1000 ticks.
  const result = compareWindows([...run, [100, 100], [100, 200]]);
  assert.deepEqual(result, {
    windows: 2,
    average: { outside: 0, worstPercent: 0.1 },
    low1: { outside: 1, worstPercent: 10 },
    low01: { outside: 1, worstPercent: 100 },
  });
});

test("paired clocks rank their tails independently and include the exact limits", () => {
  const rows = [...Array(10).fill([200, 100]), ...Array(10).fill([100, 204]),
    ...Array(970).fill([100, 101]), ...Array(10).fill([100, 100])];
  // 101000 and 102010 ticks. The slowest ten on each clock are disjoint.
  assert.deepEqual(compareWindows(rows), {
    windows: 1,
    average: { outside: 0, worstPercent: 1 },
    low1: { outside: 0, worstPercent: 2 },
    low01: { outside: 0, worstPercent: 2 },
  });
  assert.deepEqual(compareWindows(Array(1000).fill([200, 197])).average,
    { outside: 1, worstPercent: 1.5 });
  for (const bad of ["12", [1], [1, 2, 3], [0, 3], [-1, 1], [2, 1.5], ["1", 2], [1, 2 ** 53]]) {
    assert.throws(() => compareWindows([bad]), /Invalid interval pair/);
  }
});

test("the offline command reproduces the mixed low results after the desktop reader stopped", () => {
  const output = execFileSync(process.execPath, [
    "validate-frames.mjs", "fixtures/capture225/after.pairs.json",
  ], { cwd: import.meta.dirname, encoding: "utf8" });
  const result = JSON.parse(output);
  assert.equal(result.windows, 212);
  assert.equal(result.average.outside, 0);
  assert.equal(result.low1.outside, 167);
  assert.equal(result.low01.outside, 0);
  assert.equal(result.low1.worstPercent.toFixed(3), "3.136");
});

// Synthetic display clock in 100 ns ticks. No timer, graphics driver or ETW.
const ms = 10_000;
function series(count, duration = ms) {
  return Array.from({ length: count }, (_, i) => ({ end: (i + 1) * duration, duration }));
}

test("a full minute at 1000 FPS retains every interval and expires the left edge", () => {
  const events = [{ end: 0, duration: 70 * ms }, ...series(60_000)];
  assert.deepEqual(readings(events, 60_000 * ms), {
    count: 60_000, fps: 1000, frameMs: 1, low1: 1000, low01: 1000,
  });
  // The stall ends exactly one second ago. It affects the lows only.
  assert.equal(readings(events, 1000 * ms).fps, 1000);
  assert.equal(readings(series(99), 99 * ms).low1, null);
  assert.equal(readings(series(100), 100 * ms).low1, 1000);
  assert.equal(readings(series(999), 999 * ms).low01, null);
  assert.equal(readings(series(1000), 1000 * ms).low01, 1000);
});

test("drops preserve stalls, loss resets both lows and only proven inactivity is zero", () => {
  const events = series(1499, 20 * ms);
  events.push({ end: 30_000 * ms, dropped: true }, { end: 30_060 * ms, duration: 80 * ms });
  const sample = readings(events, 30_060 * ms);
  assert.equal(sample.count, 1500);
  assert.equal(sample.low01, 20); // 80 and exactly one of the 20 ms ties.
  assert.equal(sample.low1.toFixed(4), "41.6667"); // 15 frames in 360 ms
  events.push({ end: 30_061 * ms, gap: true });
  assert.equal(readings(events, 30_061 * ms).low1, null);
  assert.equal(readings(events, 32_000 * ms).fps, null);
  events.push({ end: 32_000 * ms, healthySince: 31_000 * ms });
  assert.equal(readings(events, 32_000 * ms).fps, 0);
  assert.equal(readings(events, 32_000 * ms).frameMs, null);
  assert.equal(readings(events, 32_001 * ms).fps, null);
  events.push({ end: 32_061 * ms, duration: 2000 * ms });
  assert.equal(readings(events, 32_061 * ms).fps, 0.5);
  assert.equal(readings([{ end: 1, duration: 0 }], 1).fps, null);
});

test("benchmark reports matched intervals per connection and excludes unconfirmed rows", () => {
  const stream = `Stream read=5 acknowledged=4 discarded=0 later drain=0 outstanding=0 unconfirmed=1
BatchClock 1 100 101 110 111
FrameClock 1 0 10.0001 50
FrameClock 1 10.0001 10 50
FrameClock 1 20.0001 20 60
BatchClock 2 350 352 360 364
FrameClock 2 40.0001 10 110
`;
  const [first, fresh] = report(stream + stream);
  assert.deepEqual(first, fresh);
  assert.equal(first.matched, 3);
  assert.equal(first.excluded, 1);
  assert.equal(first.meanGapMs, 250);
  assert.equal(first.maxAgeMs, 319.9999);
  assert.equal(first.fps.toFixed(4), "74.9998");
  assert.deepEqual(first.errorPercent, { fps: 0, low1: null, low01: null });
  assert.throws(() => report(stream.replace("20.0001", "21.0001")), /discontinuity/);
  assert.throws(() => report(stream.replace("read=5", "read=6")), /accounting/);
  assert.throws(() => report(stream.replace("10.0001 10", "NaN 10")), /timestamp/);
  assert.throws(() => report("Queue full at 65 ms"), /overflow/);
  const complete = "initial=True handle stop=0 after=4201 loss=0\n" + stream +
    "initial=False handle stop=0 after=4201 loss=0\n" + stream +
    "Viewer trial complete, independent capture unchanged\n";
  assert.equal(report(complete, { complete: true }).length, 2);
  assert.throws(() => report(stream, { complete: true }), /incomplete/);
  assert.throws(() => report(complete.replace("initial=False", "initial=True"), { complete: true }), /incomplete/);
  assert.throws(() => report(complete.slice(0, -12), { complete: true }), /incomplete/);
  assert.throws(() => report(stream.replace("40.0001 10", "40.0001 0")), /clock/);
});

test("off and idle stay distinct and live trials report combined CPU, memory and fan misses", () => {
  const base = { targets: 0, idle: false, seconds: 5, logical: 16, cpuMs: 0, peakBytes: 0,
    ticks: 20, misses: 0, controllers: 0, readers: 0 };
  assert.equal(trial(base).mode, "off");
  assert.equal(trial({ ...base, idle: true }).mode, "idle");
  assert.equal(trial({ ...base, targets: 1, controllers: 1, readers: 1 }).mode, "one");
  const four = { ...base, targets: 4, cpuMs: 1600, peakBytes: 209715200, controllers: 4, readers: 4 };
  assert.deepEqual(trial(four), { mode: "four", cpuPercent: 2, mibPerTarget: 50, missed: 0 });
  assert.equal(trial({ ...four, misses: 1 }).missed, 1);
  const pipeline = trial({ ...four, pipelineMs: 800, pipelinePeak: 104857600 });
  assert.equal(pipeline.cpuPercent, 1);
  assert.equal(pipeline.mibPerTarget, 25);
  assert.throws(() => trial({ ...four, readers: 3 }), /incomplete/);
  assert.throws(() => trial({ ...base, ticks: 0 }), /incomplete/);
});

test("Rally costs use a fixed four-second game window and reject manual play", () => {
  // 50 Hz. A 100 ms hitch replaces one 20 ms interval after warm-up.
  const rows = Array.from({ length: 272 }, (_, i) => "Submission " + (i * 20 + (i >= 100 ? 80 : 0)) + " 1000");
  const log = rows.join("\n") + "\nRally returns=2 manual=0\nStandalone hr=00000000 presents=272 occluded=0 displayAdvances=270 resets=1\n";
  assert.deepEqual(game(log), { samples: 196, submissionFps: 49, submissionLow1: 1000 / 60 });
  assert.throws(() => game(log.replace("manual=0", "manual=1")), /unusable/);
  assert.throws(() => game(log.replace("Submission 2200 1000\n", "")), /unusable/);
  assert.throws(() => game(log.slice(4000)), /unusable/);
});

test("rates delivered by the trial are checked independently at every batch", () => {
  const rows = [];
  for (let batch = 1; batch <= 20; batch++) {
    const now = batch * 50;
    const low = batch >= 2 ? "980" : "na";
    rows.push(`Rates ${batch} 990 ${low} ${batch === 20 ? "1021" : "na"}`);
    rows.push(`BatchClock ${batch} ${now} ${now + 1} ${now + 2} ${now + 3}`);
    for (let i = now - 50; i < now; ++i) rows.push(`FrameClock ${batch} ${i} 1 ${now}`);
  }
  const log = [
    "Stream read=1000 acknowledged=1000 discarded=0 later drain=0 outstanding=0 unconfirmed=0",
    ...rows,
  ].join("\n");
  const [sample] = report(log);
  assert.deepEqual(sample.maxErrorPercent, { fps: 1, low1: 2, low01: 2.1 });
  assert.throws(() => report(log.replace("990", "na")), /availability/);
  assert.throws(() => report(log + "\ninitial=True handle stop=0 after=4201 loss=1"), /loss/);
});

test("a batch of 64 is possible but a 65th row or a late arrival invalidates the transcript", () => {
  function log(n) {
    return [
      `Stream read=${n} acknowledged=${n} discarded=0 later drain=0 outstanding=0 unconfirmed=0`,
      "BatchClock 1 90 91 92 93",
      ...Array.from({ length: n }, (_, i) => `FrameClock 1 ${i} 1 80`),
    ].join("\n");
  }
  assert.equal(report(log(64))[0].matched, 63);
  assert.throws(() => report(log(65)), /overflow/);
  assert.throws(() => report(log(64).replace("1 80", "1 92")), /clock/);
  assert.throws(() => report(log(64).replace("63 1 80", "63 10000 80")), /clock/);
  assert.throws(() => report(log(64) + "\nBatchClock 2 90 91 92 93"), /clock/);
});
