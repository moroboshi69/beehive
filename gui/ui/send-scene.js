// Beehive · the Library's Send to Device animation (see HANDOVER.md).
//   const s = new SendScene(document.getElementById("send-scene"));
//   s.start(total)   a send begins, total games     s.game(i)       game i (0-based) starts copying
//   s.fraction(f)    the current game's bytes, 0..1  s.done()        every game is on the card
//   s.stop(reason)   it ended early: "user" (Stop, the default), "removed" (card pulled out), "failed"
"use strict";
(() => {
const SLOTS = [22, 34, 46, 58, 70, 88, 28, 64, 40, 94, 52, 76];
const NS = "http://www.w3.org/2000/svg";
const motionless = matchMedia("(prefers-reduced-motion: reduce)");
const reduced = () => motionless.matches;

class SendScene {
  constructor(el) {
    this.el = el; this.timers = []; this.total = 1; this.current = -1; this.flowers = 0; this.pendingTired = 0;
    this.bars = el.querySelectorAll(".bar").length;
    document.addEventListener("visibilitychange", () => el.classList.toggle("paused", document.hidden));
    el.querySelector(".a-bee").addEventListener("animationiteration", (e) => {
      if (e.animationName.endsWith("send-fly") && el.dataset.tired !== String(this.pendingTired)) el.dataset.tired = this.pendingTired;
    });
  }
  q(s) { return this.el.querySelector(s); }
  qa(s) { return [...this.el.querySelectorAll(s)]; }
  later(ms, fn) { this.timers.push(setTimeout(fn, ms)); }
  reset() {
    this.timers.forEach(clearTimeout); this.timers = [];
    this.qa("*").forEach((n) => n.getAnimations && n.getAnimations().forEach((a) => !(a instanceof CSSAnimation) && a.effect?.target === n && a.cancel()));
    this.qa(".a-bee, .mini, .cloud, .hh").forEach((n) => (n.style.transform = ""));
    this.q(".garden").replaceChildren(); this.q(".dropped").replaceChildren();
    this.el.classList.remove("idle", "leaving", "done", "stopped", "shrug", "putdown", "carrying", "raining", "dizzy", "level", "run");
    this.flowers = 0;
  }
  start(total) {
    this.reset();
    this.total = Math.max(1, total); this.current = -1;
    Object.assign(this.el.dataset, { tod: 0, tired: 0, bar: 0 });
    this.pendingTired = 0;
    void this.el.offsetWidth;
    this.el.classList.add("run");
  }
  game(i) {
    while (this.current >= 0 && this.current < i) { this.current++; this.sent(); }
    this.current = i;
    this.el.dataset.bar = 0;
    this.overall(i / this.total);
  }
  fraction(f) {
    f = Math.max(0, Math.min(1, f));
    this.el.dataset.bar = Math.round(f * this.bars);
    this.overall((Math.max(0, this.current) + f) / this.total);
  }
  overall(p) {
    this.el.dataset.tod = Math.min(4, Math.floor(p * 5));
    this.pendingTired = p < 1 / 3 ? 0 : p < 2 / 3 ? 1 : 2;
  }
  // A game is on the card: a tick on the handheld's screen, a flower by the fence.
  sent() {
    this.el.classList.add("level");
    this.later(1200, () => this.el.classList.remove("level"));
    const x = SLOTS[this.flowers % SLOTS.length], c = ["fa", "fb", "fc", "fy"][this.flowers % 4];
    this.flowers++;
    const g = document.createElementNS(NS, "g");
    g.setAttribute("class", "nf");
    const r = (x, y, cls) => `<rect x="${x}" y="${y}" width="1" height="1" class="${cls}"/>`;
    g.innerHTML = `<g class="f1">${r(x, 27, "grass2")}${r(x, 26, "grass2")}</g>`
      + `<g class="f2">${r(x, 27, "grass2")}${r(x, 26, "grass2")}${r(x, 25, "grass2")}${r(x, 24, "grasshi")}</g>`
      + `<g class="f3">${r(x, 27, "grass2")}${r(x, 26, "grass2")}${r(x, 25, "grass2")}${r(x, 23, c)}${r(x - 1, 22, c)}${r(x + 1, 22, c)}${r(x - 1, 24, c)}${r(x + 1, 24, c)}${r(x, 21, c)}${r(x, 22, "fcore")}${r(x - 1, 23, c)}${r(x + 1, 23, c)}${r(x, 24, c)}</g>`;
    this.q(".garden").append(g);
  }
  freeze() {
    const carrying = getComputedStyle(this.q(".held")).opacity === "1";
    const parts = this.qa(".a-bee, .mini, .cloud").map((n) => [n, getComputedStyle(n).transform]);
    this.el.classList.remove("run", "level");
    for (const [n, t] of parts) n.style.transform = t === "none" ? "" : t;
    return carrying;
  }
  pos(n) { const m = new DOMMatrixReadOnly(getComputedStyle(n).transform); return [Math.round(m.e), Math.round(m.f)]; }
  path(n, pts, speed, then, iterations = 1) {
    const frames = [], lens = [];
    let total = 0;
    for (let i = 1; i < pts.length; i++) { const d = Math.max(1, Math.abs(pts[i][0] - pts[i - 1][0]), Math.abs(pts[i][1] - pts[i - 1][1])); lens.push(d); total += d; }
    let acc = 0;
    pts.forEach((p, i) => {
      frames.push({ transform: `translate(${p[0]}px, ${p[1]}px)`, offset: acc / total, easing: i < lens.length ? `steps(${lens[i]})` : "linear" });
      if (i < lens.length) acc += lens[i];
    });
    const a = n.animate(frames, { duration: reduced() ? 0 : (total / speed) * 1000, fill: "forwards", iterations: reduced() ? 1 : iterations });
    if (then) a.finished.then(then, () => {});
    return a;
  }
  done() {
    if (!this.el.classList.contains("run")) return;
    if (this.current >= 0) this.sent();
    this.el.dataset.bar = this.bars;
    this.freeze();
    this.el.classList.add("done");
    const bee = this.q(".a-bee"), [bx, by] = this.pos(bee);
    // a victory loop beside the handheld
    // a smooth round loop beside the handheld: points on a circle, so no step is more than a pixel or two
    const LOOPS = 5, loop = [];
    for (let k = 0; k <= 20; k++) { const a = Math.PI / 2 + (k / 20) * 2 * Math.PI; loop.push([Math.round(85 + 6 * Math.cos(a)), Math.round(3 + 4 * Math.sin(a))]); }
    this.path(bee, [[bx, by], loop[0]], 30, () => this.path(bee, loop, 22, null, LOOPS));
    // the handheld hops for joy
    if (!reduced()) this.q(".hh").animate([0, -3, -4, -3, 0, 0, -2, 0].map((y) => ({ transform: `translateY(${y}px)` })),
      { duration: 1100, easing: "step-end", delay: 300, iterations: 5, endDelay: 300 });
    // every small bee circles it
    const minis = this.qa(".mini"), ring = [];
    for (let k = 0; k < 12; k++) { const a = (k / 12) * 2 * Math.PI; ring.push([Math.round(107 + 13 * Math.cos(a)), Math.round(13 + 9 * Math.sin(a))]); }
    minis.forEach((m, i) => {
      const s = Math.round((i * 12) / minis.length), spin = [];
      for (let k = 0; k <= 12; k++) spin.push(ring[(s + k) % 12]);
      this.path(m, [this.pos(m), spin[0]], 30, () => this.path(m, spin, 30, null, 4));
    });
    this.later(reduced() ? 2200 : 8500, () => this.fadeOut());
  }
  stop(reason = "user") {
    if (!this.el.classList.contains("run")) return;
    const carrying = this.freeze();
    this.el.classList.add("stopped");
    if (reason === "removed") this.el.classList.add("dizzy");
    if (reason === "failed") this.el.classList.add("raining");
    const bee = this.q(".a-bee"), [bx, by] = this.pos(bee);
    const shrug = () => {
      this.el.classList.add("shrug");
      if (!reduced()) this.q(".upper").animate([{ transform: "none" }, { transform: "translateY(-1px)" }, { transform: "none" }, { transform: "translateY(-1px)" }, { transform: "none" }],
        { duration: 700, easing: "step-end", delay: 150 });
      this.later(reason === "failed" ? 3600 : 1700, () => this.fadeOut());
    };
    if (carrying) {
      this.el.classList.add("carrying");
      const x = Math.max(16, Math.min(bx, 78));
      this.path(bee, [[bx, by], [x, 10]], 30, () => {
        this.el.classList.add("putdown");
        const g = document.createElementNS(NS, "g");
        g.innerHTML = this.q(".held").innerHTML;
        g.setAttribute("transform", `translate(${x} 10)`);
        g.querySelectorAll(".helper").forEach((h) => h.remove());
        this.q(".dropped").append(g);
        this.path(bee, [[x, 10], [x, 5]], 20, shrug);
      });
    } else shrug();
  }
  fadeOut() {
    this.el.classList.add("leaving");
    this.later(reduced() ? 0 : 400, () => { this.reset(); this.el.classList.add("idle"); this.el.dataset.tod = 1; });
  }
}

window.SendScene = SendScene;
})();
