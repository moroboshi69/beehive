// The dancing bee: while music plays, the logo at the top left dances to its beat.
// player.js passes the music through an analyser (player.an); here each frame of it is
// turned into onsets (sudden rises in sound), a tempo and a loudness. A beat clock,
// nudged by the onsets, starts each move on a beat; the move is picked by tempo and
// loudness, and the big ones (Kaboom, Beat drop…) are kept for the loudest moments.
// Settings › Dancing bee turns it off, and so does the Mac's Reduce motion.

const DANCE_PARTS = `<g id="dz-wl"><rect x="1" y="4" width="2" height="1" fill="#7fb8dc"/><rect x="0" y="5" width="1" height="1" fill="#7fb8dc"/><rect x="1" y="5" width="2" height="1" fill="#eaf6ff"/><rect x="0" y="6" width="1" height="1" fill="#7fb8dc"/><rect x="1" y="6" width="2" height="1" fill="#eaf6ff"/><rect x="1" y="7" width="2" height="1" fill="#7fb8dc"/></g><g id="dz-wr"><rect x="13" y="4" width="2" height="1" fill="#7fb8dc"/><rect x="13" y="5" width="2" height="1" fill="#eaf6ff"/><rect x="15" y="5" width="1" height="1" fill="#7fb8dc"/><rect x="13" y="6" width="2" height="1" fill="#eaf6ff"/><rect x="15" y="6" width="1" height="1" fill="#7fb8dc"/><rect x="13" y="7" width="2" height="1" fill="#7fb8dc"/></g><g id="dz-ka"><rect x="4" y="0" width="1" height="1" fill="#2b1d0e"/><rect x="11" y="0" width="1" height="1" fill="#2b1d0e"/><rect x="5" y="1" width="1" height="1" fill="#2b1d0e"/><rect x="10" y="1" width="1" height="1" fill="#2b1d0e"/></g><g id="dz-kb"><rect x="4" y="2" width="8" height="1" fill="#2b1d0e"/><rect x="3" y="3" width="1" height="1" fill="#2b1d0e"/><rect x="4" y="3" width="8" height="1" fill="#f6b40f"/><rect x="12" y="3" width="1" height="1" fill="#2b1d0e"/></g><g id="dz-kc"><rect x="3" y="4" width="1" height="1" fill="#2b1d0e"/><rect x="4" y="4" width="1" height="1" fill="#f6b40f"/><rect x="3" y="5" width="1" height="1" fill="#2b1d0e"/><rect x="4" y="5" width="1" height="1" fill="#f6b40f"/><rect x="5" y="5" width="1" height="1" fill="#fffaf0"/><rect x="6" y="5" width="1" height="1" fill="#2b1d0e"/><rect x="7" y="5" width="2" height="1" fill="#fffaf0"/><rect x="3" y="6" width="1" height="1" fill="#2b1d0e"/><rect x="4" y="6" width="1" height="1" fill="#f6b40f"/><rect x="3" y="7" width="1" height="1" fill="#2b1d0e"/><rect x="4" y="7" width="1" height="1" fill="#f6b40f"/><rect x="5" y="7" width="2" height="1" fill="#fffaf0"/><rect x="7" y="7" width="2" height="1" fill="#d98c00"/></g><g id="dz-kd"><rect x="5" y="4" width="6" height="1" fill="#fffaf0"/><rect x="11" y="4" width="1" height="1" fill="#f6b40f"/><rect x="12" y="4" width="1" height="1" fill="#2b1d0e"/><rect x="9" y="5" width="1" height="1" fill="#2b1d0e"/><rect x="10" y="5" width="1" height="1" fill="#fffaf0"/><rect x="11" y="5" width="1" height="1" fill="#f6b40f"/><rect x="12" y="5" width="1" height="1" fill="#2b1d0e"/><rect x="5" y="6" width="6" height="1" fill="#fffaf0"/><rect x="11" y="6" width="1" height="1" fill="#f6b40f"/><rect x="12" y="6" width="1" height="1" fill="#2b1d0e"/><rect x="9" y="7" width="2" height="1" fill="#fffaf0"/><rect x="11" y="7" width="1" height="1" fill="#f6b40f"/><rect x="12" y="7" width="1" height="1" fill="#2b1d0e"/></g><g id="dz-ke"><rect x="3" y="8" width="1" height="1" fill="#2b1d0e"/><rect x="4" y="8" width="4" height="1" fill="#f6b40f"/><rect x="3" y="9" width="1" height="1" fill="#2b1d0e"/><rect x="4" y="9" width="4" height="1" fill="#f6b40f"/><rect x="3" y="10" width="5" height="1" fill="#2b1d0e"/><rect x="3" y="11" width="1" height="1" fill="#2b1d0e"/><rect x="4" y="11" width="4" height="1" fill="#f6b40f"/><rect x="3" y="12" width="5" height="1" fill="#2b1d0e"/><rect x="3" y="13" width="1" height="1" fill="#2b1d0e"/><rect x="4" y="13" width="4" height="1" fill="#f6b40f"/><rect x="4" y="14" width="4" height="1" fill="#2b1d0e"/></g><g id="dz-kf"><rect x="8" y="8" width="4" height="1" fill="#f6b40f"/><rect x="12" y="8" width="1" height="1" fill="#2b1d0e"/><rect x="8" y="9" width="4" height="1" fill="#f6b40f"/><rect x="12" y="9" width="1" height="1" fill="#2b1d0e"/><rect x="8" y="10" width="5" height="1" fill="#2b1d0e"/><rect x="8" y="11" width="4" height="1" fill="#f6b40f"/><rect x="12" y="11" width="1" height="1" fill="#2b1d0e"/><rect x="8" y="12" width="5" height="1" fill="#2b1d0e"/><rect x="8" y="13" width="4" height="1" fill="#f6b40f"/><rect x="12" y="13" width="1" height="1" fill="#2b1d0e"/><rect x="8" y="14" width="4" height="1" fill="#2b1d0e"/></g><g id="dz-lids"><rect x="6" y="5" width="1" height="1" fill="#fffaf0"/><rect x="9" y="5" width="1" height="1" fill="#fffaf0"/><rect x="5" y="6" width="2" height="1" fill="#2b1d0e"/><rect x="9" y="6" width="2" height="1" fill="#2b1d0e"/></g><g id="dz-guitar"><rect x="10" y="9" width="5" height="1" fill="#7a4a1e"/><rect x="15" y="8" width="1" height="2" fill="#2b1d0e"/><rect x="5" y="9" width="5" height="4" fill="#d6452f"/><rect x="6" y="10" width="2" height="2" fill="#2b1d0e"/><rect x="4" y="10" width="1" height="2" fill="#d6452f"/></g>`;

// Each move: how many beats one round of it takes, and whether it's a big one.
const DANCE_MOVES = {
  bob: { beats: 1 }, bounce: { beats: 1 }, sway: { beats: 2 }, jelly: { beats: 1 },
  robot: { beats: 4 }, moon: { beats: 8 }, disco: { beats: 4 }, glitch: { beats: 2 },
  conga: { beats: 4 }, airg: { beats: 4 }, surf: { beats: 8 }, splits: { beats: 2 },
  dizzy: { beats: 2 }, sleepy: { beats: 8 },
  wild: { beats: 8, big: true }, headspin: { beats: 8, big: true }, kaboom: { beats: 8, big: true },
  heli: { beats: 8, big: true }, melt: { beats: 8, big: true }, drop: { beats: 8, big: true },
};

const dance = {
  node: null, raf: 0, freq: null, prev: null, wave: null,
  fluxAvg: 0, lastOnset: -1, onsets: [],
  period: 0.55, tempoKnown: false, tempoAt: 0, candidate: 0, votes: 0,
  beatT: 0, beatN: 0, moveEnd: 0, move: null, recent: [],
  fast: 0, slow: 0, peak: 0.02, bigAt: -1e9, startAt: 0, now: 0,
  sleepTimer: 0, forced: null,
};
const danceReduce = window.matchMedia ? matchMedia("(prefers-reduced-motion: reduce)") : { matches: false };

function danceBee() {
  const svg = (cls) => {
    const pieces = ["a", "b", "c", "d", "e", "f"].map((k) => `<g class="k k${k}"><use href="#dz-k${k}"/></g>`).join("");
    return `<svg class="dz-bee ${cls}" viewBox="-1 -2 18 18" shape-rendering="crispEdges"><g class="body">` +
      `<g class="wl"><use href="#dz-wl"/></g><g class="wr"><use href="#dz-wr"/></g>${pieces}` +
      `<g class="lids"><use href="#dz-lids"/></g><g class="guitar"><use href="#dz-guitar"/></g></g></svg>`;
  };
  return `<svg width="0" height="0" style="position:absolute"><defs>${DANCE_PARTS}</defs></svg>` +
    `<span class="dz-tile"></span><span class="dz-crew">${svg("dz-ghost dz-g2")}${svg("dz-ghost dz-g1")}${svg("dz-lead")}</span>` +
    `<span class="dz-stars"><i>✦</i><i>✧</i><i>✦</i></span><span class="dz-zz"><i>z</i><i>z</i><i>z</i></span>`;
}

// Swaps the header's logo picture for the bee that can dance.
function danceSetup() {
  const img = document.querySelector(".brand .logo");
  if (!img) return;
  const n = document.createElement("span");
  n.className = "logo dance";
  n.id = "dance";
  n.setAttribute("aria-hidden", "true");
  n.innerHTML = danceBee();
  img.replaceWith(n);
  dance.node = n;
  document.addEventListener("visibilitychange", danceUpdate);
  if (danceReduce.addEventListener) danceReduce.addEventListener("change", danceUpdate);
  danceUpdate();
}

const danceOn = () => !!settings.danceBee && !danceReduce.matches;

// Shows `move` (or the plain logo for null), starting it now, at the current beat.
function danceShow(move) {
  const n = dance.node;
  if (!n) return;
  dance.move = move;
  n.className = "logo dance";
  void n.offsetWidth; // so the same move starts again from its beginning
  n.style.setProperty("--beat", `${(move === "sleepy" ? 0.9 : 60 / danceBpm()).toFixed(3)}s`);
  if (move) n.classList.add("on", `m-${move}`);
  n.classList.toggle("paused", document.hidden);
}

// The beat as the moves use it: the tempo found, read as faster or slower when the
// music is much busier or emptier than that tempo suggests.
function danceBpm() {
  const bpm = 60 / dance.period;
  const busy = dance.onsets.filter((t) => t > dance.now - 4).length / 4;
  if (bpm < 100 && busy > 3.5) return bpm * 2;
  if (bpm > 135 && busy < 1.6) return bpm / 2;
  return bpm;
}

// Loudness, 0 to 1: against this track's loudest so far, and against loud music.
function danceLevel() {
  const rel = dance.fast / Math.max(dance.peak, 0.02);
  return Math.min(1, 0.6 * rel + 0.4 * Math.min(1, dance.slow / 0.15));
}

function dancePick() {
  if (dance.forced) return dance.forced;
  if (!dance.tempoKnown) return "bob";
  if (dance.move === "headspin") return "dizzy";
  const bpm = danceBpm(), lvl = danceLevel(), t = dance.now;
  const surge = dance.fast > dance.slow * 1.4 && lvl > 0.6;
  const bigOk = t - dance.bigAt > 18 && t - dance.startAt > 6;
  if (bigOk && (surge || (lvl > 0.75 && Math.random() < 0.2))) {
    const big = bpm < 92 ? ["melt", "headspin", "heli"]
      : bpm < 126 ? ["headspin", "heli", "kaboom", "drop", "melt"]
      : ["wild", "kaboom", "drop", "heli", "headspin"];
    dance.bigAt = t;
    return danceChoose(big);
  }
  let pool;
  if (lvl < 0.3) pool = ["bob", "sway"];
  else if (bpm < 92) pool = ["bob", "sway", "jelly", "moon", "surf"];
  else if (bpm < 126) pool = ["bounce", "sway", "robot", "moon", "jelly", "disco", "conga", "splits", "surf"];
  else pool = ["bounce", "robot", "disco", "glitch", "conga", "splits", ...(lvl > 0.6 ? ["airg"] : [])];
  return danceChoose(pool);
}

// A move from `pool`, not one of the last two.
function danceChoose(pool) {
  const fresh = pool.filter((m) => !dance.recent.includes(m));
  const list = fresh.length ? fresh : pool;
  const m = list[Math.floor(Math.random() * list.length)];
  dance.recent = [m, ...dance.recent].slice(0, 2);
  return m;
}

// Each beat: when the move has had its turn, the next one starts on this beat.
function danceBeat() {
  dance.beatN++;
  if (dance.fast < 0.003) { // silence between tracks
    if (dance.move) danceShow(null);
    dance.moveEnd = dance.beatN;
    return;
  }
  if (dance.move && dance.beatN < dance.moveEnd) return;
  const m = dancePick();
  const info = DANCE_MOVES[m];
  const beats = info.big ? info.beats : m === "dizzy" ? 4
    : Math.max(info.beats, Math.random() < 0.5 ? 8 : 16);
  // The move's beats in the clock's beats (half as many when the music is read as twice as fast).
  const k = 60 / danceBpm() / dance.period;
  dance.moveEnd = dance.beatN + Math.max(1, Math.round(beats * k));
  danceShow(m);
}

// One look at the music: `t` in seconds, `flux` how much the sound just rose,
// `rms` how loud it is.
function danceStep(t, flux, rms) {
  dance.now = t;
  // Loudness, quick and slow, and the loudest lately.
  dance.fast += (rms - dance.fast) * 0.12;
  dance.slow += (rms - dance.slow) * 0.004;
  dance.peak = Math.max(rms, dance.peak * 0.9997, 0.02);
  // An onset: the sound rises well above its usual rise.
  const onset = flux > dance.fluxAvg * 1.5 + 0.01 && t - dance.lastOnset > 0.2;
  dance.fluxAvg += (flux - dance.fluxAvg) * 0.08;
  if (onset) {
    dance.lastOnset = t;
    dance.onsets.push(t);
    while (dance.onsets.length && dance.onsets[0] < t - 10) dance.onsets.shift();
    // Keep the beat clock in step with the music.
    if (dance.beatT) {
      const e = t - dance.beatT, p = dance.period;
      if (e < 0.3 * p) dance.beatT += e * 0.3;
      else if (e > 0.7 * p) dance.beatT -= (p - e) * 0.3;
    }
  }
  if (t - dance.tempoAt > 1) { dance.tempoAt = t; danceTempo(); }
  // The beat clock.
  if (!dance.beatT || t - dance.beatT > 2 * dance.period) { dance.beatT = t; danceBeat(); }
  while (t >= dance.beatT + dance.period) { dance.beatT += dance.period; danceBeat(); }
}

// The tempo: the gap between onsets that comes up most, read between 80 and 160 BPM.
function danceTempo() {
  const o = dance.onsets, lo = 0.375, hi = 0.75, bins = new Array(38).fill(0);
  let votes = 0;
  for (let i = 0; i < o.length; i++) {
    for (let j = i + 1; j < o.length && j <= i + 4; j++) {
      let d = o[j] - o[i];
      if (d < 0.2 || d > 2) continue;
      while (d < lo) d *= 2;
      while (d >= hi) d /= 2;
      const b = Math.floor((d - lo) / 0.01);
      bins[b] += 1;
      if (b > 0) bins[b - 1] += 0.5;
      if (b < bins.length - 1) bins[b + 1] += 0.5;
      votes++;
    }
  }
  if (votes < 6) return;
  let best = 0;
  for (let b = 1; b < bins.length; b++) if (bins[b] > bins[best]) best = b;
  const est = lo + (best + 0.5) * 0.01;
  if (!dance.tempoKnown) { dance.period = est; dance.tempoKnown = true; return; }
  if (Math.abs(est - dance.period) / dance.period < 0.08) { dance.period += (est - dance.period) * 0.3; return; }
  // A different tempo has to come up a few times before the bee changes to it.
  if (Math.abs(est - dance.candidate) / est < 0.05) dance.votes++;
  else { dance.candidate = est; dance.votes = 1; }
  if (dance.votes >= 3) { dance.period = est; dance.votes = 0; }
}

function danceFrame(ts) {
  dance.raf = requestAnimationFrame(danceFrame);
  const an = player.an;
  if (!an) return;
  if (!dance.freq) {
    dance.freq = new Uint8Array(an.frequencyBinCount);
    dance.prev = new Uint8Array(an.frequencyBinCount);
    dance.wave = new Float32Array(an.fftSize);
  }
  an.getByteFrequencyData(dance.freq);
  an.getFloatTimeDomainData(dance.wave);
  // How much the sound rose since the last look, up to about 8 kHz, bass counted twice.
  const top = Math.min(dance.freq.length, Math.round(8000 / (player.ctx.sampleRate / an.fftSize)));
  let flux = 0;
  for (let i = 1; i < top; i++) {
    const d = dance.freq[i] - dance.prev[i];
    if (d > 0) flux += i < 6 ? 2 * d : d;
  }
  dance.prev.set(dance.freq);
  let sum = 0;
  for (let i = 0; i < dance.wave.length; i++) sum += dance.wave[i] * dance.wave[i];
  danceStep(ts / 1000, flux / (top * 255), Math.sqrt(sum / dance.wave.length));
}

// Starts or stops the dancing to match the player and the setting. player.js calls
// it whenever playing starts or stops.
function danceUpdate() {
  if (!dance.node) return;
  const go = danceOn() && player.playing && !document.hidden;
  if (go && !dance.raf) {
    dance.startAt = performance.now() / 1000;
    dance.beatT = 0;
    danceShow(null);
    dance.raf = requestAnimationFrame(danceFrame);
  } else if (!go && dance.raf) {
    cancelAnimationFrame(dance.raf);
    dance.raf = 0;
  }
  dance.node.classList.toggle("paused", document.hidden);
  clearTimeout(dance.sleepTimer);
  if (!danceOn()) { if (dance.move) danceShow(null); return; }
  if (!player.playing && dance.move !== "sleepy") {
    // Paused: he rests, and dozes off when it's been a while.
    if (dance.move) danceShow(null);
    if (player.current()) dance.sleepTimer = setTimeout(() => { if (!player.playing && danceOn()) danceShow("sleepy"); }, 20000);
  }
}

danceSetup();
