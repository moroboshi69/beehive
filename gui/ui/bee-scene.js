// Beehive · the Compress page's bee animation (see HANDOVER.md).
//   const bee = new BeeScene(document.getElementById("bee-scene"));
//   bee.start()        a run begins            bee.progress(p)   overall fraction, 0..1
//   bee.gameDone()     a game was compressed   bee.gameFailed()  a game failed
//   bee.finish()       the run ended normally  bee.stop()        the user pressed Stop
"use strict";
(() => {
const SLOTS = [24, 33, 41, 48, 56, 63, 70, 77, 86, 91, 28, 45, 60, 73, 37, 66];
const NS = "http://www.w3.org/2000/svg";
const motionless = matchMedia("(prefers-reduced-motion: reduce)");
const reduced = () => motionless.matches;
// The sky's colours, which bee-scene.css gives for each of its five times of day
// (data-tod 0 to 4). During a run they're blended between those, a little more with
// every game, so the day comes on smoothly rather than in five jumps.
const SKY_VARS = ["--sky0", "--sky1", "--sky2", "--sky3", "--sun", "--sun2", "--cloud", "--cloud2", "--hill", "--hill2",
  "--tree", "--tree2", "--treehi", "--trunk", "--grass", "--grass2", "--grasshi"];
const dark = matchMedia("(prefers-color-scheme: dark)");
const rgb = (c) => {
  c = c.trim();
  const m = c.match(/^#([0-9a-f]{6})$/i);
  if (m) return [0, 2, 4].map((i) => parseInt(m[1].slice(i, i + 2), 16));
  const n = c.match(/[\d.]+/g);
  return n ? n.slice(0, 3).map(Number) : [0, 0, 0];
};
const mix = (a, b, t) => a + (b - a) * t;
// The sun's place at each time of day, as bee-scene.css's .sun-g rules give it. (Kept
// here too: the Mac's web view doesn't report an SVG group's CSS transform, so it can't
// be read back from the stylesheet the way the colours are.)
const SUN = {
  light: [[12, 18], [30, 7], [60, 4], [88, 8], [60, 17]],
  dark: [[70, 40], [70, 40], [70, 30], [70, 23], [70, 16]],
};

class BeeScene {
  constructor(el) {
    this.el = el; this.timers = []; this.flowers = 0; this.pendingTired = 0;
    // Tiredness changes only between trips, so the flight never jumps.
    document.addEventListener("visibilitychange", () => el.classList.toggle("paused", document.hidden));
    el.querySelector(".a-bee").addEventListener("animationiteration", (e) => {
      if (e.animationName.startsWith("bee-meadow-fly") && el.dataset.tired !== String(this.pendingTired)) el.dataset.tired = this.pendingTired;
    });
  }
  q(s) { return this.el.querySelector(s); }
  qa(s) { return [...this.el.querySelectorAll(s)]; }
  later(ms, fn) { this.timers.push(setTimeout(fn, ms)); }
  // Each time of day as the stylesheet draws it in the current theme: the colours, the
  // sun's place, and how much of the moon and stars shows.
  stages() {
    const theme = document.documentElement.dataset.theme || "";
    const isDark = theme === "dark" || (theme !== "light" && dark.matches);
    const key = `${theme}|${dark.matches}`;
    if (this.stageKey === key) return this.stageList;
    const moon = this.q(".moon-g"), stars = this.q(".stars");
    const tod = this.el.dataset.tod;
    this.clearSky();
    this.stageList = [0, 1, 2, 3, 4].map((i) => {
      this.el.dataset.tod = i;
      const cs = getComputedStyle(this.el);
      const shown = (n) => { const st = getComputedStyle(n); return st.display === "none" ? 0 : Number(st.opacity); };
      return { colours: SKY_VARS.map((v) => rgb(cs.getPropertyValue(v))), sun: SUN[isDark ? "dark" : "light"][i], moon: shown(moon), stars: shown(stars) };
    });
    this.el.dataset.tod = tod;
    this.stageKey = key;
    return this.stageList;
  }
  // The sky at f, from 0 (night, or morning in the light theme) to 4 (sunrise, or evening).
  sky(f) {
    const st = this.stages();
    const i = Math.min(3, Math.floor(f)), t = Math.min(1, f - i), a = st[i], b = st[i + 1];
    this.el.dataset.tod = Math.round(f);
    SKY_VARS.forEach((v, k) => {
      const c = a.colours[k].map((x, j) => Math.round(mix(x, b.colours[k][j], t)));
      this.el.style.setProperty(v, `rgb(${c.join(",")})`);
    });
    this.q(".sun-g").style.transform = `translate(${mix(a.sun[0], b.sun[0], t)}px, ${mix(a.sun[1], b.sun[1], t)}px)`;
    // From the first game on, the stars fade and the moon sinks, so even the night's
    // early hours move on: the stars are gone by dawn, the moon sets behind the hills.
    const stars = st[0].stars > 0 ? Math.max(0, 1 - f / 2.6) : mix(a.stars, b.stars, t);
    const moon = mix(a.moon, b.moon, t);
    for (const [sel, o] of [[".moon-g", moon], [".stars", stars]]) {
      const n = this.q(sel);
      n.style.display = o > 0.01 ? "inline" : "none";
      n.style.opacity = o;
    }
    this.q(".moon-g").style.transform = `translate(0px, ${Math.min(f, 3) * 4}px)`;
  }
  clearSky() {
    SKY_VARS.forEach((v) => this.el.style.removeProperty(v));
    for (const sel of [".sun-g", ".moon-g", ".stars"]) {
      const n = this.q(sel);
      n.style.transform = ""; n.style.display = ""; n.style.opacity = "";
    }
  }
  reset() {
    this.clearSky();
    this.timers.forEach(clearTimeout); this.timers = [];
    this.qa("*").forEach((n) => n.getAnimations && n.getAnimations().forEach((a) => a.effect?.target === n && !(a instanceof CSSAnimation) && a.cancel()));
    this.qa(".a-bee, .mini, .cloud, .upper").forEach((n) => (n.style.transform = ""));
    this.q(".garden").replaceChildren(); this.q(".dropped").replaceChildren();
    this.el.classList.remove("idle", "leaving", "done", "stopped", "shrug", "putdown", "carrying", "raining", "run");
    this.flowers = 0;
  }
  start() {
    this.reset();
    this.el.dataset.tod = 0; this.el.dataset.tired = 0; this.pendingTired = 0;
    void this.el.offsetWidth;
    this.el.classList.add("run");
  }
  progress(p) {
    this.sky(Math.max(0, Math.min(1, p)) * 4);
    this.pendingTired = p < 1 / 3 ? 0 : p < 2 / 3 ? 1 : 2;
  }
  gameDone() {
    const x = SLOTS[this.flowers % SLOTS.length], c = ["fa", "fb", "fc"][this.flowers % 3];
    this.flowers++;
    const g = document.createElementNS(NS, "g");
    g.setAttribute("class", "nf");
    const r = (x, y, cls) => `<rect x="${x}" y="${y}" width="1" height="1" class="${cls}"/>`;
    g.innerHTML = `<g class="f1">${r(x, 27, "grass2")}</g>`
      + `<g class="f2">${r(x, 27, "grass2")}${r(x, 26, "grass2")}${r(x, 25, "grasshi")}</g>`
      + `<g class="f3">${r(x, 27, "grass2")}${r(x, 26, "grass2")}${r(x, 24, c)}${r(x - 1, 25, c)}${r(x + 1, 25, c)}${r(x, 26, c)}${r(x, 25, "fy")}</g>`;
    this.q(".garden").append(g);
  }
  gameFailed() {
    this.el.classList.remove("raining"); void this.el.offsetWidth;
    this.el.classList.add("raining");
    this.later(4000, () => this.el.classList.remove("raining"));
  }
  // Freeze every moving part where it is, then stop the loop.
  freeze() {
    const carrying = getComputedStyle(this.q(".held")).opacity === "1";
    const parts = this.qa(".a-bee, .mini, .cloud").map((n) => [n, getComputedStyle(n).transform]);
    this.el.classList.remove("run");
    for (const [n, t] of parts) n.style.transform = t === "none" ? "" : t;
    return carrying;
  }
  pos(n) { const m = new DOMMatrixReadOnly(getComputedStyle(n).transform); return [Math.round(m.e), Math.round(m.f)]; }
  // Hop through points in whole pixels at `speed` px per second (Web Animations, one call).
  path(n, pts, speed, then) {
    const frames = [], lens = [];
    let total = 0;
    for (let i = 1; i < pts.length; i++) { const d = Math.max(1, Math.abs(pts[i][0] - pts[i - 1][0]), Math.abs(pts[i][1] - pts[i - 1][1])); lens.push(d); total += d; }
    let acc = 0;
    pts.forEach((p, i) => {
      frames.push({ transform: `translate(${p[0]}px, ${p[1]}px)`, offset: acc / total, easing: i < lens.length ? `steps(${lens[i]})` : "linear" });
      if (i < lens.length) acc += lens[i];
    });
    const a = n.animate(frames, { duration: reduced() ? 0 : (total / speed) * 1000, fill: "forwards" });
    if (then) a.finished.then(then, () => {});
    return a;
  }
  finish() {
    if (!this.el.classList.contains("run")) return;
    this.freeze();
    this.el.classList.add("done");
    this.sky(4);
    const bee = this.q(".a-bee");
    const [bx, by] = this.pos(bee);
    // a victory loop over the hive, then two hops on its top
    const loop = [[bx, by], [92, 6], [95, 5], [97, 1], [100, 0], [103, 1], [105, 4], [104, 8], [100, 10], [96, 8], [95, 5], [99, 1], [99, -1], [99, 1], [99, -1], [99, 1]];
    this.path(bee, loop, 45);
    // every small bee flies in and circles the hive
    const minis = this.qa(".mini"), n = minis.length, ring = [];
    for (let k = 0; k < 12; k++) { const a = (k / 12) * 2 * Math.PI; ring.push([Math.round(106 + 15 * Math.cos(a)), Math.round(13 + 8 * Math.sin(a))]); }
    minis.forEach((m, i) => {
      const start = Math.round((i * 12) / n), spin = [];
      for (let k = 0; k <= 12; k++) spin.push(ring[(start + k) % 12]);
      this.path(m, [this.pos(m), ...spin], 30);
    });
    this.later(reduced() ? 2200 : 3400, () => this.fadeOut());
  }
  stop() {
    if (!this.el.classList.contains("run")) return;
    const carrying = this.freeze();
    this.el.classList.add("stopped");
    const bee = this.q(".a-bee");
    const [bx, by] = this.pos(bee);
    const shrug = () => {
      this.el.classList.add("shrug");
      if (!reduced()) this.q(".upper").animate([{ transform: "none" }, { transform: "translateY(-1px)" }, { transform: "none" }, { transform: "translateY(-1px)" }, { transform: "none" }],
        { duration: 700, easing: "step-end", delay: 150 });
      this.later(reduced() ? 1500 : 1600, () => this.fadeOut());
    };
    if (carrying) {
      this.el.classList.add("carrying");
      const x = Math.max(2, Math.min(bx, 84));
      this.path(bee, [[bx, by], [x, 12]], 30, () => {
        this.el.classList.add("putdown");
        const u = document.createElementNS(NS, "use");
        u.setAttribute("href", "#bee-comb"); u.setAttribute("x", x + 5); u.setAttribute("y", 23);
        this.q(".dropped").append(u);
        this.path(bee, [[x, 12], [x, 8]], 20, shrug);
      });
    } else shrug();
  }
  fadeOut() {
    this.el.classList.add("leaving");
    this.later(reduced() ? 0 : 400, () => { this.reset(); this.el.classList.add("idle"); this.el.dataset.tod = 1; });
  }
}

window.BeeScene = BeeScene;
})();
