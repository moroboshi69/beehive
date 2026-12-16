// Beehive · short sound effects, made here with Web Audio: little tunes as an old console's
// chip wrote them, played soft and round.
//
//   Sfx.play(ctx, out, name, at)   one of Sfx.NAMES: its length in seconds
"use strict";

const Sfx = (() => {
  const hz = (m) => 440 * Math.pow(2, (m - 69) / 12);

  // One blip, soft: `m` (a MIDI note, or [from, to] for a slide) from `at`,
  // a round tone (a sine with a little of its second and third
  // harmonics) an octave below the note, through a gentle low-pass; it
  // swells in over 12 ms and dies away. `vol` as loud as written, halved
  function blip(ctx, out, at, m, len, vol = 0.12, low = -12) {
    const o = ctx.createOscillator();
    o.setPeriodicWave(ctx.createPeriodicWave(new Float32Array(4), new Float32Array([0, 1, 0.25, 0.08])));
    const [a, b] = Array.isArray(m) ? m : [m, m];
    o.frequency.setValueAtTime(hz(a + low), at);
    if (b !== a) o.frequency.exponentialRampToValueAtTime(hz(b + low), at + len);
    const lp = ctx.createBiquadFilter();
    lp.type = "lowpass";
    lp.frequency.value = 3000;
    lp.Q.value = 0.5;
    const g = ctx.createGain();
    const v = vol * SOFT;
    g.gain.setValueAtTime(0.0001, at);
    g.gain.exponentialRampToValueAtTime(v, at + ATTACK);
    g.gain.exponentialRampToValueAtTime(0.0001, at + ATTACK + len * TAIL);
    o.connect(g).connect(lp).connect(out);
    o.start(at);
    o.stop(at + ATTACK + len * TAIL + 0.02);
    return ATTACK + len * TAIL;
  }
  const SOFT = 0.55, ATTACK = 0.012, TAIL = 1.4, SPACE = 1.1;

  // Each: a list of [when, note or slide, length, loudness]
  const SOUNDS = {
    // Next: a bright pickup, up a major arpeggio, ringing at the top
    next: [[0, 81, 0.045], [0.045, 85, 0.045], [0.09, 88, 0.22]],
    // Back: two notes down, softer
    back: [[0, 84, 0.05, 0.08], [0.05, 79, 0.12, 0.08]],
    // A tick box or a choice: one tiny tick
    tick: [[0, 96, 0.03, 0.06, 0.5]],
    // A card put in: a rising run, a power-up
    cardIn: [[0, 64, 0.04], [0.04, 68, 0.04], [0.08, 71, 0.04], [0.12, 76, 0.04], [0.16, 80, 0.04], [0.2, 83, 0.16]],
    // A card taken out: down the same run, quicker
    cardOut: [[0, 83, 0.04], [0.04, 76, 0.04], [0.08, 71, 0.04], [0.12, 64, 0.12]],
    // A game finished (compressed, or on the card): a little pop
    gameDone: [[0, [84, 96], 0.05, 0.09, 0.5], [0.06, 91, 0.08, 0.06, 0.5]],
    // A warning, a question to answer: a low double bonk
    warn: [[0, [52, 47], 0.1, 0.16, 0.5], [0.13, [52, 47], 0.14, 0.16, 0.5]],
    // Paused: a step down; resumed: a step up
    pause: [[0, 76, 0.06, 0.1], [0.07, 69, 0.1, 0.1]],
    resume: [[0, 69, 0.06, 0.1], [0.07, 76, 0.1, 0.1]],
  };

  function play(ctx, out, name, at = ctx.currentTime + 0.01) {
    const s = SOUNDS[name];
    if (!s) return 0;
    let end = 0;
    for (const [t, m, len, vol] of s) {
      // The warning stays where it is written: low already
      const took = blip(ctx, out, at + t * SPACE, m, len * SPACE, name === "warn" ? vol * 0.8 : vol, name === "warn" ? 0 : -12);
      end = Math.max(end, t * SPACE + took);
    }
    return end;
  }

  return { play, NAMES: Object.keys(SOUNDS) };
})();
