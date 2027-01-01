import assert from "node:assert/strict";
import test from "node:test";
import { createAudioPlayback, heardInSilentMode } from "./audio-playback.js";

function fakeContext() {
  const log = [];
  const param = (value = 0) => ({ value });
  const context = {
    state: "running",
    destination: {},
    log,
    createGain: () => ({ gain: param(1), connect(next) { return next; } }),
    createStereoPanner: () => {
      const panner = { pan: param(0), connect(next) { return next; } };
      log.push({ made: "panner", panner });
      return panner;
    },
    createBufferSource: () => {
      const node = {
        playbackRate: param(1),
        loop: false,
        buffer: null,
        connect(next) { return next; },
        start() { log.push({ started: node }); },
        stop() { log.push({ stopped: node }); },
      };
      return node;
    },
    decodeAudioData: async (bytes) => ({ decoded: bytes.byteLength }),
  };
  return context;
}

const wav = { format: "wav", mime: "audio/wav", decoder: "audio" };

async function playback(assets, loads = []) {
  const context = fakeContext();
  const state = await createAudioPlayback({
    assetManifest: { assets },
    audioContextFactory: () => context,
    loadAssetBytes: async (asset) => {
      loads.push(asset.id);
      return new Uint8Array(4);
    },
  });
  await state.settled;
  return { state, context };
}

const started = (context) => context.log.filter((entry) => entry.started).map((entry) => entry.started);
const settle = () => new Promise((resolve) => setTimeout(resolve, 0));

test("a category is as loud as the project declares it, until the game sets it", async () => {
  const levels = [];
  const context = fakeContext();
  const makeGain = context.createGain;
  context.createGain = () => { const node = makeGain(); levels.push(node.gain); return node; };
  const state = await createAudioPlayback({
    assetManifest: { assets: [{ id: "a", kind: "audio", source: "a.wav", encoding: wav }] },
    categories: { sfx: { volume: 0.25 } },
    audioContextFactory: () => context,
    loadAssetBytes: async () => new Uint8Array(4),
  });
  await state.settled;
  const play = (frame, handle) => ({ frame, audio_events: [{ kind: "play", asset: "a", handle, volume: 1, speed: 1, category: "sfx" }] });
  state.sync(play(1, "h1"));
  assert.equal(levels.at(-1).value, 0.25);
  state.sync({ ...play(2, "h2"), audio_mix: { master: 1, categories: { sfx: 0.5 } } });
  assert.equal(levels.at(-1).value, 0.5);
});

test("an on-demand asset is not decoded until something plays it", async () => {
  const loads = [];
  const { state, context } = await playback([
    { id: "a", kind: "audio", source: "a.wav", encoding: wav },
    { id: "b", kind: "audio", source: "b.wav", encoding: { ...wav, on_demand: true } },
  ], loads);
  assert.deepEqual(loads, ["a"]);
  state.sync({ frame: 1, audio_events: [{ kind: "play", asset: "b", handle: "h1", volume: 1, speed: 1 }] });
  assert.equal(started(context).length, 0);
  await settle();
  assert.deepEqual(loads, ["a", "b"]);
  assert.equal(started(context).length, 1, "the one-shot that asked waits for its decode");
  assert.deepEqual(state.report().missing, []);
});

test("sounds wait for the first frame, a few at a time; one that plays before it comes at once", async () => {
  const context = fakeContext(), asked = [], arrive = {};
  let shown;
  const state = await createAudioPlayback({
    assetManifest: { assets: Array.from({ length: 9 }, (_, i) => ({ id: `s${i}`, kind: "audio", source: `s${i}.wav`, encoding: wav })) },
    audioContextFactory: () => context, projectRoot: "https://game.test/content/",
    after: new Promise((resolve) => { shown = resolve; }),
    fetchImpl: (url, { priority }) => {
      const id = String(url).split("/").pop().split(".")[0];
      asked.push(`${id}${priority ? ` ${priority}` : ""}`);
      return new Promise((resolve) => { arrive[id] = () => resolve({ ok: true, arrayBuffer: async () => new ArrayBuffer(4) }); });
    },
  });
  await settle();
  assert.deepEqual(asked, []);
  state.sync({ frame: 1, audio_events: [{ kind: "play", asset: "s4", handle: "h1", volume: 1, speed: 1 }] });
  assert.deepEqual(asked, ["s4"]);
  shown();
  await settle();
  assert.deepEqual(asked.slice(1), ["s0 low", "s1 low", "s2 low", "s3 low", "s5 low", "s6 low"], "six at a time, none twice");
  let done = false;
  state.settled.then(() => { done = true; });
  for (let i = 0; i < 9; i++) { arrive[`s${i}`]?.(); await settle(); }
  await settle();
  assert.equal(asked.length, 9);
  assert.equal(started(context).length, 1);
  assert.equal(done, true);
});

test("playing a sound marks a download urgent, including one already loading in the background", async () => {
  const asked = [], urgent = [], context = fakeContext();
  let show, finish;
  const state = await createAudioPlayback({
    assetManifest: { assets: ["a", "b"].map(id => ({ id, kind: "audio", source: id + ".wav", encoding: wav })) },
    audioContextFactory: () => context, projectRoot: "https://game.test/content/",
    after: new Promise(resolve => { show = resolve; }),
    urgent: url => urgent.push(url.pathname),
    fetchImpl: (url, { priority }) => {
      asked.push([url.pathname, priority]);
      return priority === "high" ? new Response("sound") : new Promise(resolve => { finish = resolve; });
    },
  });
  const play = (frame, asset) => state.sync({ frame, audio_events: [{ kind: "play", asset, handle: asset }] });
  play(1, "a");show();await settle();play(2, "b");
  assert.deepEqual(asked, [["/content/a.wav", "high"], ["/content/b.wav", "low"]]);
  assert.deepEqual(urgent, ["/content/b.wav"]);
  finish(new Response("sound"));await state.settled;state.dispose();
});

test("nothing waits for the sounds; one asked for early plays when it arrives", async () => {
  const context = fakeContext();
  const arrive = {};
  const state = await createAudioPlayback({
    assetManifest: { assets: ["a", "b"].map((id) => ({ id, kind: "audio", source: id + ".wav", encoding: wav })) },
    audioContextFactory: () => context,
    loadAssetBytes: ({ id }) => new Promise((resolve, reject) => { arrive[id] = { resolve, reject }; }),
  });
  assert.deepEqual(Object.keys(arrive), ["a", "b"]);
  state.sync({ frame: 1, audio_events: [{ kind: "play", asset: "a", frame: 1 }] });
  assert.equal(started(context).length, 0);
  arrive.a.resolve(new Uint8Array(4));
  arrive.b.reject(Error("gone"));
  await state.settled;
  assert.equal(started(context).length, 1);
  assert.deepEqual(state.report().failures, ["b: gone"]);
});

test("a voice plays once, follows pan and volume, and stops with its handle", async () => {
  const { state, context } = await playback([{ id: "a", kind: "audio", source: "a.wav", encoding: wav }]);
  const voice = { handle: "v", asset: "a", volume: 0.5, speed: 1, pan: -0.5, once: true, phase: "playing" };
  state.sync({ frame: 1, audio_loops: [voice] });
  const [node] = started(context);
  assert.equal(node.loop, false);
  const playing = state.live.get("v");
  assert.equal(playing.panner.pan.value, -0.5);
  assert.equal(playing.gain.gain.value, 0.5);
  state.sync({ frame: 2, audio_loops: [{ ...voice, pan: 0.25, volume: 0.1 }] });
  assert.equal(playing.panner.pan.value, 0.25);
  assert.equal(playing.gain.gain.value, 0.1);
  state.sync({ frame: 3, audio_loops: [] });
  assert.ok(context.log.some((entry) => entry.stopped === node));
});

test("a paused sound stands still where it is and goes on from there", async () => {
  const { state, context } = await playback([{ id: "talk", kind: "audio", source: "talk.wav", encoding: wav }]);
  const talk = { handle: "h1", asset: "talk", volume: 1, speed: 1.5, once: true };
  state.sync({ audio_loops: [{ ...talk, paused: true }] });
  const [node] = started(context);
  assert.equal(node.playbackRate.value, 0, "paused from the start");
  state.sync({ audio_loops: [talk] });
  assert.equal(node.playbackRate.value, 1.5);
  state.sync({ audio_loops: [{ ...talk, paused: true }] });
  assert.equal(node.playbackRate.value, 0);
  assert.equal(state.live.get("h1").gain.gain.value, 0);
  assert.equal(started(context).length, 1, "it is not started anew");
});

test("a loop still loops and an on-demand voice starts when decoded", async () => {
  const { state, context } = await playback([
    { id: "a", kind: "audio", source: "a.wav", encoding: { ...wav, on_demand: true } },
  ]);
  const loop = { handle: "l", asset: "a", volume: 1, speed: 1, phase: "playing" };
  state.sync({ frame: 1, audio_loops: [loop] });
  assert.equal(started(context).length, 0);
  await settle();
  state.sync({ frame: 2, audio_loops: [loop] });
  const [node] = started(context);
  assert.equal(node.loop, true);
});

test("a browser without a panner still plays", async () => {
  const context = fakeContext();
  delete context.createStereoPanner;
  const state = await createAudioPlayback({
    assetManifest: { assets: [{ id: "a", kind: "audio", source: "a.wav", encoding: wav }] },
    audioContextFactory: () => context,
    loadAssetBytes: async () => new Uint8Array(4),
  });
  await state.settled;
  state.sync({ frame: 1, audio_events: [{ kind: "play", asset: "a", handle: "h", pan: 1 }] });
  assert.equal(started(context).length, 1);
});
test("a group's sounds load when it is held, go when it is released, and play on demand otherwise", async () => {
  const context = fakeContext(), loads = [];
  let finish = null;
  const sound = (id) => ({ id, kind: "audio", source: `${id}.wav`, encoding: wav });
  const state = await createAudioPlayback({
    assetManifest: { assets: ["click", "bell", "roar", "bad"].map(sound) },
    grouped: ["bell", "roar", "bad"],
    audioContextFactory: () => context,
    loadAssetBytes: async (asset) => {
      loads.push(asset.id);
      if (asset.id === "bad" && loads.filter((id) => id === "bad").length === 1) throw new Error("offline");
      if (asset.id === "roar") await new Promise((resolve) => { finish = resolve; });
      return new Uint8Array(4);
    },
  });
  const settle = () => new Promise((resolve) => setTimeout(resolve, 0));
  await state.settled;
  assert.deepEqual(loads, ["click"], "only the sound in no group loads at the start");
  state.holdSounds(["bell", "bad"]);
  await settle();
  assert.deepEqual([state.soundStatus(["bell"]).ready, state.soundStatus(["bell", "bad"]).error], [1, "offline"]);
  state.retrySounds(["bell", "bad"]);
  await settle();
  assert.deepEqual([state.soundStatus(["bell", "bad"]).ready, state.soundStatus(["bad"]).error], [2, null]);
  state.holdSounds(["roar"]);
  assert.equal(state.soundStatus(["bell"]).ready, 0, "released");
  state.holdSounds([]);
  finish();
  await settle();
  assert.equal(state.soundStatus(["roar"]).ready, 0, "a release during the load wins");
  state.sync({ frame: 1, audio_events: [{ kind: "play", asset: "bell", frame: 1 }] });
  await settle();
  assert.equal(started(context).length, 1, "a released sound still plays when asked for");
  assert.deepEqual(state.report().played, ["bell"]);
});

test("a phone in silent mode still plays the game, as loud as its volume", async () => {
  const session = { type: "auto" };
  const before = Object.getOwnPropertyDescriptor(globalThis, "navigator");
  Object.defineProperty(globalThis, "navigator", { configurable: true, value: { audioSession: session } });
  try {
    await playback([{ id: "a", kind: "audio", source: "a.wav", encoding: wav }]);
    assert.equal(session.type, "playback");
    session.type = "auto";
    await createAudioPlayback({ assetManifest: { assets: [] } });
    assert.equal(session.type, "auto", "a game without sounds changes nothing");
  } finally {
    if (before) Object.defineProperty(globalThis, "navigator", before); else delete globalThis.navigator;
  }
});

test("a browser that knows nothing of silent mode, or refuses, plays as before", () => {
  heardInSilentMode(undefined);
  heardInSilentMode({ set type(_value) { throw new TypeError("no such type"); } });
});

/** A browser's sound clock: changes take a moment, and it can be taken away from outside. */
function clockContext(state = "running") {
  const context = fakeContext(), listeners = [], waiting = [];
  context.state = state;
  context.currentTime = 1;
  context.calls = [];
  context.addEventListener = (_name, listener) => listeners.push(listener);
  context.become = (next) => { context.state = next; for (const listener of listeners) listener(); };
  for (const [name, next] of [["resume", "running"], ["suspend", "suspended"]]) {
    context[name] = () => { context.calls.push(name); return new Promise((done) => waiting.push(() => { context.become(next); done(); })); };
  }
  context.answer = async () => { while (waiting.length) { waiting.shift()(); await settle(); } };
  return context;
}
async function heard(context) {
  const state = await createAudioPlayback({
    assetManifest: { assets: [{ id: "a", kind: "audio", source: "a.wav", encoding: wav }] },
    audioContextFactory: () => context, loadAssetBytes: async () => new Uint8Array(4),
  });
  await state.settled;
  return state;
}

test("sound comes back with the page", async (t) => {
  await t.test("after a suspend that was done", async () => {
    const context = clockContext(), state = await heard(context);
    state.setVisibility(false); await context.answer();
    assert.equal(context.state, "suspended");
    state.setVisibility(true); await context.answer();
    assert.equal(context.state, "running");
    state.dispose();
  });
  await t.test("when the page is back before the suspend was done", async () => {
    const context = clockContext(), state = await heard(context);
    state.setVisibility(false); state.setVisibility(true); await context.answer();
    assert.equal(context.state, "running");
    state.dispose();
  });
  await t.test("when it is hidden again before the resume was done", async () => {
    const context = clockContext("suspended"), state = await heard(context);
    state.setVisibility(true); state.setVisibility(false); await context.answer();
    assert.equal(context.state, "suspended");
    state.dispose();
  });
  await t.test("when Safari interrupted it meanwhile", async () => {
    const context = clockContext(), state = await heard(context);
    state.setVisibility(false); context.become("interrupted");
    state.setVisibility(true); await context.answer();
    assert.equal(context.state, "running");
    state.dispose();
  });
  await t.test("with the next touch when Safari does not answer before one", async () => {
    const context = clockContext(), state = await heard(context);
    context.become("interrupted");
    context.resume = () => new Promise(() => {});
    state.setVisibility(true); await settle();
    assert.equal(context.state, "interrupted");
    context.resume = async () => context.become("running");
    assert.equal(await state.unlock(), true);
    state.dispose();
  });
  await t.test("when the phone call is over", async () => {
    const context = clockContext(), state = await heard(context);
    context.become("interrupted"); assert.deepEqual(context.calls, [], "nothing is asked for during the call");
    context.become("suspended"); await context.answer();
    assert.equal(context.state, "running");
    state.dispose();
  });
  await t.test("when it says it runs and stands still", async () => {
    const context = clockContext(), state = await heard(context);
    state.setVisibility(true);
    await new Promise((done) => setTimeout(done, 450)); await context.answer(); await context.answer();
    assert.deepEqual(context.calls.slice(0, 2), ["suspend", "resume"]);
    assert.equal(context.state, "running");
    state.dispose();
  });
});

test("a touch on a page that is put away starts no sound", async () => {
  const context = clockContext(), state = await heard(context);
  state.setVisibility(false); await context.answer();
  assert.equal(await state.unlock(), false);
  assert.equal(context.state, "suspended");
  state.dispose();
});
