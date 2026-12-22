// The History screen: the selected GPU's last hour as graphs (MON-6), drawn with uPlot. The GUI
// core keeps the readings and works out every value and summary; this only draws them (ADR 0005).
//
// The graphs are canvases, so a screen reader skips them and reads each line's summary below
// them instead. A canvas doesn't take the system's forced colours by itself: its colours come from
// the stylesheet's variables, resolved here, and the graphs are drawn again when the theme
// changes. Lines differ by dash as well as colour.

import uPlot from "./vendor/uPlot.esm.js";
import { el, setText, uniqueId } from "./components.js";

const HEIGHT = 170;
/** Each line's dash, by its place on its graph: solid, dashed, dotted, dash-dot. */
const DASHES = [[], [7, 4], [2, 3], [10, 3, 2, 3]];
const LINES = DASHES.length;

/** A stylesheet colour as the canvas needs it: resolved to rgb(). */
function resolve(probe, colour) {
  probe.style.color = colour;
  return getComputedStyle(probe).color;
}

function palette() {
  const probe = el("span", "visually-hidden chart-probe");
  document.body.append(probe);
  const colours = {
    text: resolve(probe, "var(--chart-text)"),
    grid: resolve(probe, "var(--chart-grid)"),
    lines: [1, 2, 3, 4].map((n) => resolve(probe, `var(--chart-line-${n})`)),
  };
  probe.remove();
  return colours;
}

function options(chart, width, colours) {
  const axis = {
    stroke: colours.text,
    grid: { stroke: colours.grid, width: 1 },
    ticks: { stroke: colours.grid, width: 1 },
  };
  return {
    width,
    height: HEIGHT,
    legend: { show: false },
    // No drag-to-zoom: each poll redraws the hour.
    cursor: { drag: { x: false, y: false } },
    scales: {
      x: { time: true },
      // The core says when a graph spans a fixed range (percentages); otherwise it fits.
      y: chart.range === null ? {} : { range: chart.range },
    },
    axes: [axis, { ...axis, size: 56 }],
    series: [
      {},
      ...chart.series.map((s, i) => ({
        label: s.label,
        stroke: colours.lines[i % LINES],
        dash: DASHES[i % LINES],
        width: 1.5,
        // A missing reading is a gap, never a line drawn across it.
        spanGaps: false,
      })),
    ],
  };
}

/** One graph: its heading, the canvas, and each line's summary in words. */
class Chart {
  constructor(title) {
    const headingId = uniqueId("chart");
    this.figure = el("figure", "history-chart");
    this.figure.setAttribute("role", "group");
    this.figure.setAttribute("aria-labelledby", headingId);
    this.heading = el("h3");
    this.heading.id = headingId;
    // The summaries say what the canvas shows.
    this.canvas = el("div", "history-plot");
    this.canvas.setAttribute("aria-hidden", "true");
    this.none = el("p", "quiet");
    this.legend = el("ul", "history-legend");
    this.figure.append(this.heading, this.canvas, this.none, this.legend);
    this.title = title;
    this.plot = null;
    this.key = null;
  }

  update(chart, times, colours) {
    setText(this.heading, `${chart.title} (${chart.unit})`);
    const empty = chart.empty_note !== null;
    this.none.hidden = !empty;
    setText(this.none, chart.empty_note ?? "");
    this.updateLegend(chart);

    // The lines change rarely (a fan first reported): only then is the graph built again.
    const key = chart.series.map((s) => s.label).join("\n");
    if (empty || key !== this.key) this.destroy();
    if (empty) return;
    const data = [times, ...chart.series.map((s) => s.values)];
    if (this.plot === null) {
      this.plot = new uPlot(options(chart, this.width(), colours), data, this.canvas);
      this.key = key;
    } else {
      this.plot.setData(data);
    }
  }

  updateLegend(chart) {
    const rows = chart.series.map((s, i) => [i % LINES, `${s.label}: ${s.summary}`, s.summary.startsWith("n/a")]);
    const joined = rows.map(([n, text]) => `${n}${text}`).join("\n");
    if (this.legend.dataset.rows === joined) return;
    this.legend.replaceChildren(
      ...rows.map(([n, text, unavailable]) => {
        const li = el("li");
        li.append(el("span", `history-swatch history-line-${n + 1}`), el("span", unavailable ? "unavailable" : "", text));
        return li;
      }),
    );
    this.legend.dataset.rows = joined;
  }

  width() {
    return Math.max(200, this.figure.clientWidth);
  }

  fit() {
    if (this.plot) this.plot.setSize({ width: this.width(), height: HEIGHT });
  }

  destroy() {
    if (this.plot) this.plot.destroy();
    this.plot = null;
    this.key = null;
  }
}

/** Every graph for the selected GPU, or why there are none. */
class HistoryGraphs extends HTMLElement {
  connectedCallback() {
    if (this.note) return;
    this.note = el("p", "quiet");
    this.list = el("div", "history-charts");
    this.append(this.note, this.list);
    this.charts = new Map();
    this.last = null;
    this.colours = palette();
    new ResizeObserver(() => this.charts.forEach((c) => c.fit())).observe(this.list);
    // A new theme, or high contrast on or off: draw everything again in its colours.
    for (const query of ["(prefers-color-scheme: dark)", "(forced-colors: active)"]) {
      matchMedia(query).addEventListener("change", () => this.restyle());
    }
  }

  update(view) {
    this.last = view;
    if (view === null) {
      setText(this.note, "No history for this GPU yet. It fills from the next reading.");
      this.charts.forEach((c) => c.destroy());
      this.charts.clear();
      this.list.replaceChildren();
      return;
    }
    setText(
      this.note,
      `${view.name}: the last hour, recorded while the GUI runs, with this window open or not. A gap is a time with no reading.`,
    );
    const wanted = view.charts.map((chart) => {
      let c = this.charts.get(chart.title);
      if (!c) {
        c = new Chart(chart.title);
        this.charts.set(chart.title, c);
      }
      return [c, chart];
    });
    for (const [title, c] of this.charts) {
      if (!view.charts.some((chart) => chart.title === title)) {
        c.destroy();
        this.charts.delete(title);
      }
    }
    const order = wanted.map(([c]) => c.figure);
    if (order.length !== this.list.children.length || order.some((f, i) => this.list.children[i] !== f)) {
      this.list.replaceChildren(...order);
    }
    for (const [c, chart] of wanted) c.update(chart, view.times, this.colours);
  }

  restyle() {
    this.colours = palette();
    this.charts.forEach((c) => c.destroy());
    if (this.last !== null) this.update(this.last);
  }
}

customElements.define("sol-history", HistoryGraphs);
