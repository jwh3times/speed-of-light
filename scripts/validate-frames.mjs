// Offline acceptance calculations for #225. All event times use 100 ns ticks.
const second = 10_000_000;

function mean(values) {
  return values.reduce((a, b) => a + b, 0) / values.length;
}

// One selected stream, in observation order. Attribute a stall to its end.
export function readings(events, now) {
  const minute = [];
  let lastGap = -Infinity;
  let quiet = false;
  for (const event of events) {
    if (event.end > now || event.end <= now - 60 * second || event.dropped) continue;
    if (event.healthySince !== undefined) {
      quiet = event.end === now && event.healthySince <= now - second && lastGap <= now - second;
    } else if (event.gap || !Number.isSafeInteger(event.duration) || event.duration <= 0) {
      minute.length = 0;
      lastGap = event.end;
      quiet = false;
    } else {
      minute.push(event);
    }
  }
  const recent = minute.filter(e => e.end > now - second).map(e => e.duration);
  const slowest = minute.map(e => e.duration).sort((a, b) => b - a);
  function low(minimum) {
    if (slowest.length < minimum) return null;
    return second / mean(slowest.slice(0, Math.ceil(slowest.length / minimum)));
  }
  return {
    count: minute.length,
    fps: recent.length ? second / mean(recent) : quiet ? 0 : null,
    frameMs: recent.length ? mean(recent) / 10_000 : null,
    low1: low(100),
    low01: low(1000),
  };
}

function ticks(field) {
  if (!/^\d+(?:\.\d{1,4})?$/.test(field)) throw Error("Invalid timestamp");
  const time = Math.round(Number(field) * 10_000);
  if (!Number.isSafeInteger(time)) throw Error("Invalid timestamp");
  return time;
}

// Compare the trial's independently aggregated rates at every receipt. Check
// availability too, so an omitted low can't quietly pass with a smaller sample.
function compareBatches(frames, rates, batches) {
  if (!rates.length) return null; // Uninstrumented #224 transcript.
  if (rates.length !== batches) throw Error("Missing batch rates");
  const worst = { fps: null, low1: null, low01: null };
  const history = [];
  for (const [index, frame] of frames.entries()) {
    const { start, duration, batch } = frame;
    const end = start + duration;
    history.push({ end, duration });
    if (frames[index + 1]?.batch === batch) continue;
    const expected = readings(history, end);
    for (const key of Object.keys(worst)) {
      const value = rates[batch - 1][key];
      if (value === "na" && expected[key] === null) continue;
      if (!(Number(value) > 0 && Number.isFinite(Number(value))) || expected[key] === null) {
        throw Error("Incorrect rate availability");
      }
      const error = 100 * Math.abs(Number(value) - expected[key]) / expected[key];
      worst[key] = Math.max(worst[key] ?? 0, error);
    }
  }
  return worst;
}

function summarize({ read, confirmed, excluded, frames, receipts, rates }) {
  if (read !== confirmed + excluded || confirmed !== frames.length || confirmed < 2) {
    throw Error("Incomplete stream accounting");
  }
  // The final confirmed interval has no confirmed successor to compare with.
  const observed = [];
  const reference = [];
  for (let i = 1; i < frames.length; i++) {
    const { start, duration } = frames[i - 1];
    const end = frames[i].start;
    if (end <= start || Math.abs(end - start - duration) > 1) {
      throw Error("Display discontinuity between confirmed intervals");
    }
    observed.push({ end, duration });
    reference.push({ end, duration: end - start });
  }
  const now = reference.at(-1).end;
  const actual = readings(observed, now);
  const expected = readings(reference, now);
  const errorPercent = {};
  for (const key of ["fps", "low1", "low01"]) {
    errorPercent[key] = expected[key] === null ? null : Math.abs(actual[key] / expected[key] - 1) * 100;
  }
  return {
    ...actual, errorPercent, matched: observed.length, excluded,
    maxErrorPercent: compareBatches(frames, rates, receipts.length),
    meanGapMs: receipts.length > 1 ? (receipts.at(-1) - receipts[0]) / (receipts.length - 1) / 10_000 : null,
    maxAgeMs: Math.max(...frames.map(f => f.age)) / 10_000,
  };
}

// The #224 controller emits relative clocks anew after each reconnect.
export function report(log, { complete = false } = {}) {
  const streams = [];
  const stops = [];
  let stream;
  for (const line of log.split(/\r?\n/)) {
    if (line.startsWith("Queue full")) throw Error("Delivery queue overflow");
    if (/^initial=\w+ handle stop=/.test(line)) {
      if (!line.endsWith("stop=0 after=4201 loss=0")) throw Error("Trace loss or unconfirmed stop");
      stops.push(line.split(" ")[0]);
    }
    if (line.startsWith("Stream read=")) {
      const fields = /^Stream read=(\d+) acknowledged=(\d+) discarded=(\d+) later drain=(\d+) outstanding=0 unconfirmed=(\d+)$/.exec(line);
      if (!fields) throw Error("Invalid stream accounting");
      const [, read, confirmed, cleared, late, interrupted] = fields.map(Number);
      stream = { read, confirmed, excluded: cleared + late + interrupted, frames: [], receipts: [], rates: [] };
      streams.push(stream);
    } else if (line.startsWith("Rates ")) {
      const [, batch, fps, low1, low01] = line.split(" ");
      if (+batch !== stream.rates.length + 1) throw Error("Invalid rate sequence");
      stream.rates.push({ fps, low1, low01 });
    } else if (line.startsWith("BatchClock ")) {
      const [, batch, check, dispatch, receipt, ack] = line.split(" ").map(ticksOrLabel);
      if (batch !== stream.receipts.length + 1 || check < stream.ack ||
          !(check <= dispatch && dispatch <= receipt && receipt <= ack)) {
        throw Error("Invalid batch clock");
      }
      stream.ack = ack;
      stream.dispatch = dispatch;
      stream.depth = 0;
      stream.receipts.push(receipt);
    } else if (line.startsWith("FrameClock ")) {
      const [, batch, start, duration, arrival] = line.split(" ").map(ticksOrLabel);
      const receipt = stream.receipts.at(-1);
      if (++stream.depth > 64) throw Error("Delivery queue overflow");
      if (batch !== stream.receipts.length ||
          !(duration > 0 && start + duration <= arrival + 1 && arrival <= stream.dispatch)) {
        throw Error("Invalid frame clock");
      }
      stream.frames.push({ batch, start, duration, age: receipt - start });
    }
  }
  if (complete && (streams.length !== 2 || stops.join(" ") !== "initial=True initial=False" ||
      !/^Viewer trial complete, independent capture unchanged\r?$/m.test(log))) {
    throw Error("Trial incomplete: check both stops and the peer");
  }
  if (!streams.length) throw Error("No confirmed streams");
  return streams.map(summarize);
}

function ticksOrLabel(field, index) {
  return index < 2 ? Number(field) : ticks(field);
}

export function trial(sample) {
  const { targets, idle, seconds, logical, ticks, misses, controllers, readers } = sample;
  // The early runs measured the stock peer too. Only the later runs split it out.
  const { pipelineMs: cpuMs = sample.cpuMs, pipelinePeak: peakBytes = sample.peakBytes } = sample;
  if (![0, 1, 4].includes(targets) || targets !== readers || targets !== controllers ||
      (idle && targets) || !Number.isInteger(ticks) || ticks <= 0 ||
      !Number.isInteger(misses) || misses < 0 || misses > ticks ||
      ![seconds, logical, cpuMs, peakBytes].every(Number.isFinite) ||
      seconds <= 0 || logical <= 0 || cpuMs < 0 || peakBytes < 0) {
    throw Error("Trial incomplete");
  }
  return {
    mode: idle ? "idle" : { 0: "off", 1: "one", 4: "four" }[targets],
    cpuPercent: 100 * cpuMs / (seconds * 1000 * logical),
    mibPerTarget: targets ? peakBytes / (1024 ** 2 * targets) : null,
    missed: misses,
  };
}

// Game-side proxy only. These are submission intervals, never displayed FPS.
export function game(log) {
  const rows = [...log.matchAll(/^Submission (\d+) (\d+)\r?$/gm)];
  const frequency = Number(rows[0]?.[2]);
  const stamps = rows.map(row => Number(row[1]) - Number(rows[0][1]));
  const summary = /^Standalone hr=00000000 presents=(\d+) occluded=0 /m.exec(log);
  if (!/^Rally returns=\d+ manual=0\r?$/m.test(log) || Number(summary?.[1]) !== rows.length ||
      !(frequency > 0 && stamps.at(-1) >= 5.5 * frequency)) throw Error("Rally run unusable");
  const durations = [];
  for (let i = 1; i < stamps.length; ++i) {
    if (stamps[i] <= stamps[i-1] || Number(rows[i][2]) !== frequency) throw Error("Rally clock unusable");
    if (stamps[i] > 1.5 * frequency && stamps[i] <= 5.5 * frequency) durations.push(stamps[i] - stamps[i-1]);
  }
  durations.sort((a, b) => b - a);
  return {
    samples: durations.length,
    submissionFps: durations.length ? frequency / mean(durations) : null,
    submissionLow1: durations.length >= 100 ? frequency / mean(durations.slice(0, Math.ceil(durations.length / 100))) : null,
  };
}

// Sensitivity check for the paired Rally trials, not the live minute window.
// Exactly 1000 intervals give ten samples for the 1% low and one for the 0.1%.
export function compareWindows(pairs) {
  const metric = () => ({ outside: 0, worstPercent: null });
  const result = { windows: 0, average: metric(), low1: metric(), low01: metric() };
  function compare(stat, limit, measured, reference) {
    // Relative rate error is |reference duration / measured duration - 1|.
    const difference = 100 * Math.abs(reference - measured);
    if (difference > limit * measured) stat.outside++;
    stat.worstPercent = Math.max(stat.worstPercent ?? 0, difference / measured);
  }
  const sum = values => values.reduce((total, ticks) => total + ticks, 0);
  let streak = 0;
  for (const [index, pair] of pairs.entries()) {
    if (pair === null) {
      streak = 0;
      continue;
    }
    // Leave headroom for the sum of 1000 durations scaled by 100.
    if (!Array.isArray(pair) || pair.length !== 2 ||
        !pair.every(t => Number.isInteger(t) && t > 0 && t <= Number.MAX_SAFE_INTEGER / 100_000)) {
      throw Error("Invalid interval pair");
    }
    if (++streak < 1000) continue;
    const window = pairs.slice(index - 999, index + 1);
    const ranked = column => window.map(row => row[column]).sort((a, b) => b - a);
    const measured = ranked(0);
    const reference = ranked(1);
    result.windows++;
    compare(result.average, 1, sum(measured), sum(reference));
    compare(result.low1, 2, sum(measured.slice(0, 10)), sum(reference.slice(0, 10)));
    compare(result.low01, 2, measured[0], reference[0]);
  }
  return result;
}

if (import.meta.main) {
  const { readFileSync } = await import("node:fs");
  for (const path of process.argv.slice(2)) {
    const input = readFileSync(path, "utf8");
    const result = path.endsWith(".pairs.json") ? compareWindows(JSON.parse(input)) :
      path.endsWith(".json") ? trial(JSON.parse(input)) :
      path.endsWith(".txt") ? game(input) : report(input, { complete: true });
    console.log(JSON.stringify(result));
  }
}
