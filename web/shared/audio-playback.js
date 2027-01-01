import { requireAssetEncoding } from "./asset-encoding.js";
function audioError(message) {
  return message instanceof Error ? message.message : String(message);
}

function bytesAsArrayBuffer(value) {
  if (value instanceof ArrayBuffer) return value.slice(0);
  if (ArrayBuffer.isView(value)) {
    return value.buffer.slice(value.byteOffset, value.byteOffset + value.byteLength);
  }
  return value;
}

function unavailableState(declared, reason) {
  return {
    available: false,
    declared,
    buffers: new Map(),
    live: new Map(),
    failures: reason ? [reason] : [],
    missing: new Set(),
    settled: Promise.resolve(),
    sync() {},
    unlock() { return Promise.resolve(false); },
    // Nothing can play, so nothing is left to load.
    holdSounds() {},
    retrySounds() {},
    soundStatus(ids) { return { ready: ids.length, bytes: 0, error: null }; },
    setVisibility() {},
    dispose() {},
    reset() {},
    report() {
      return {
        available: false,
        assets: 0,
        declared_assets: declared.length,
        failures: [...this.failures],
        missing: [...this.missing],
        state: "unavailable",
        live: [],
      };
    },
  };
}

function systemAudioContext() {
  if (globalThis.AudioContext) return () => new globalThis.AudioContext();
  return globalThis.webkitAudioContext ? () => new globalThis.webkitAudioContext() : null;
}

/**
 * An iPhone treats the sound of a page like the click of a button: gone while the ring switch is off, however loud the volume.
 * A game is heard whenever the volume is up. Safari listens to the outermost page only, so a page that shows a game in a
 * frame says the same itself (docs/audio-voices.md).
 */
export function heardInSilentMode(session = globalThis.navigator?.audioSession) {
  try { if (session) session.type = "playback"; } catch (_error) { /* a browser without that type plays as before */ }
}

/** Fetches one declared sound and decodes it. A failure comes back as `error`, never as a rejection. */
function soundDecoder({ context, loadAssetBytes, projectRoot, fetchImpl }) {
  async function read(asset, priority) {
    if (loadAssetBytes) return loadAssetBytes(asset);
    if (typeof fetchImpl !== "function" || !projectRoot) throw new Error("no audio asset loader is configured");
    const response = await fetchImpl(new URL(asset.source, projectRoot), { cache: "no-store", ...(priority ? { priority } : {}) });
    if (!response.ok) throw new Error(`HTTP ${response.status}`);
    return new Uint8Array(await response.arrayBuffer());
  }
  return async (asset, priority) => {
    try {
      requireAssetEncoding(asset, "audio");
      const buffer = await context.decodeAudioData(bytesAsArrayBuffer(await read(asset, priority)));
      return { buffer, error: null };
    } catch (error) {
      return { buffer: null, error: audioError(error) };
    }
  };
}

/** The decoded sounds: which are here, which are on their way, and what waits to be played when they come. */
function createSoundStore({ declared, grouped, after, projectRoot, urgent, decode, usable, fail }) {
  const buffers = new Map(), missing = new Set(), played = new Set();
  const onDemand = new Map(
    declared.filter((asset) => asset?.encoding?.on_demand === true).map((asset) => [asset.id, asset])
  );
  // Everything not marked on_demand or in a group loads by itself, and nobody waits for it: `settled` says when it is done.
  const groupedIds = new Set(grouped);
  const groupedAssets = new Map(declared.filter((asset) => groupedIds.has(asset.id)).map((asset) => [asset.id, asset]));
  for (const [id, asset] of groupedAssets) onDemand.set(id, asset);
  const early = [...declared].filter((asset) => !onDemand.has(asset.id));
  for (const asset of early) onDemand.set(asset.id, asset);

  // Any other asset starts decoding the first time it is asked for. A voice
  // or loop retries on the next sync; a one-shot waits here until it is decoded.
  const decoding = new Set();
  const waitingOneShots = new Map();
  let heldSounds = new Set();
  const letGo = new Set(), soundErrors = new Map();
  function decodeOnDemand(assetId, priority) {
    if (decoding.has(assetId)) return null;
    decoding.add(assetId);
    return decode(onDemand.get(assetId), priority).then((result) => {
      onDemand.delete(assetId);
      decoding.delete(assetId);
      const waiting = waitingOneShots.get(assetId) ?? [];
      // Its group was released while it loaded, and nothing waits to play it.
      if (letGo.delete(assetId) && !waiting.length) { onDemand.set(assetId, groupedAssets.get(assetId)); return; }
      if (result.buffer) buffers.set(assetId, result.buffer);
      else { soundErrors.set(assetId, result.error); fail(`${assetId}: ${result.error}`); }
      waitingOneShots.delete(assetId);
      if (result.buffer && usable()) for (const play of waiting) play(result.buffer);
    });
  }
  // After a first frame they come a few at a time and give way to whatever the game asks for.
  async function rest() {
    const queue = early.map((asset) => asset.id);
    const next = async () => { while (queue.length) { const id = queue.shift(); if (onDemand.has(id)) await decodeOnDemand(id, "low"); } };
    await Promise.all(Array.from({ length: 6 }, next));
  }
  return {
    buffers,
    missing,
    played,
    settled: after ? Promise.resolve(after).then(rest) : Promise.all(early.map((asset) => decodeOnDemand(asset.id))).then(() => {}),
    busy: () => decoding.size > 0,
    /** The sound to play now, or null: then it is on its way, or no such sound is declared. */
    ask(assetId) {
      played.add(assetId);
      const buffer = buffers.get(assetId);
      if (buffer) return buffer;
      if (onDemand.has(assetId)) {
        if (decoding.has(assetId)) urgent?.(new URL(onDemand.get(assetId).source, projectRoot));
        else decodeOnDemand(assetId, urgent ? "high" : undefined);
        return null;
      }
      missing.add(assetId);
      return null;
    },
    /** Play it once it is decoded, if it is on its way. */
    whenDecoded(assetId, play) {
      if (!decoding.has(assetId)) return;
      if (!waitingOneShots.has(assetId)) waitingOneShots.set(assetId, []);
      waitingOneShots.get(assetId).push(play);
    },
    // Keep exactly these grouped sounds decoded. A playing sound keeps its own buffer, so letting go never cuts it.
    hold(ids) {
      const wanted = new Set(ids);
      for (const id of heldSounds) if (!wanted.has(id)) {
        if (decoding.has(id)) letGo.add(id);
        else if (buffers.delete(id)) onDemand.set(id, groupedAssets.get(id));
      }
      heldSounds = wanted;
      for (const id of wanted) { letGo.delete(id); if (onDemand.has(id)) decodeOnDemand(id); }
    },
    retry(ids) {
      for (const id of ids) if (soundErrors.delete(id)) { onDemand.set(id, groupedAssets.get(id)); decodeOnDemand(id); }
    },
    status: (ids) => ({
      ready: ids.filter((id) => buffers.has(id)).length,
      bytes: decodedBytes(ids.flatMap((id) => buffers.get(id) ?? [])) ?? 0,
      error: ids.map((id) => soundErrors.get(id)).find(Boolean) ?? null,
    }),
  };
}

/** What sounds now: one-shots started once per published event, and the loops that follow their published source. */
function createVoices({ context, master, declaredLevels, sounds, fail }) {
  const live = new Map(), processedEvents = new Set();
  let processedEventFrame = null;

  // Volume, then pan where this browser has a panner.
  function route(node, level, pan) {
    const gain = context.createGain();
    gain.gain.value = level;
    const panner = context.createStereoPanner?.() ?? null;
    if (panner) {
      panner.pan.value = pan ?? 0;
      node.connect(gain).connect(panner).connect(master);
    } else {
      node.connect(gain).connect(master);
    }
    return { gain, panner };
  }

  function playEvents(world) {
    // `audio_events` are frame-scoped. Keep duplicate protection for repeated
    // publication of the current snapshot (for example when unlocking the
    // browser audio context), but do not retain one key per frame forever.
    const frame = world.frame ?? null;
    if (processedEventFrame !== frame) {
      processedEvents.clear();
      processedEventFrame = frame;
    }

    for (const [index, event] of (world.audio_events ?? []).entries()) {
      if (event.kind !== "play" || (event.loop ?? event.looping)) continue;
      const eventKey = `${event.frame ?? world.frame ?? 0}:${index}:${event.handle ?? ""}:${event.asset ?? ""}`;
      if (processedEvents.has(eventKey)) continue;
      processedEvents.add(eventKey);
      const level = (event.volume ?? 1) * audioBusGain(world, event.category, declaredLevels);
      const play = (buffer) => {
        try {
          const node = context.createBufferSource();
          node.buffer = buffer;
          node.playbackRate.value = event.speed ?? 1;
          route(node, level, event.pan);
          node.start();
        } catch (error) {
          fail(`one-shot ${event.asset}: ${audioError(error)}`);
        }
      };
      const buffer = sounds.ask(event.asset);
      if (buffer) play(buffer);
      else sounds.whenDecoded(event.asset, play);
    }
  }

  /** The playing loop of a source, or null while its sound is not there or cannot start. */
  function startLoop(handle, source) {
    const buffer = sounds.ask(source.asset);
    if (!buffer) return null;
    try {
      const node = context.createBufferSource();
      node.buffer = buffer;
      node.loop = source.once !== true;
      node.playbackRate.value = source.speed ?? 1;
      const { gain, panner } = route(node, 0, source.pan);
      node.start();
      const playing = { node, gain, panner };
      live.set(handle, playing);
      return playing;
    } catch (error) {
      fail(`loop ${source.asset}: ${audioError(error)}`);
      return null;
    }
  }

  function followLoops(world) {
    const wanted = new Map((world.audio_loops ?? []).map((source) => [source.handle, source]));
    for (const [handle, playing] of [...live]) {
      if (wanted.has(handle)) continue;
      try { playing.node.stop(); } catch (_error) { /* already stopped */ }
      live.delete(handle);
    }
    for (const [handle, source] of wanted) {
      let playing = live.get(handle);
      if (!playing) {
        playing = startLoop(handle, source);
        if (!playing) continue;
      }
      // Paused, it stands still where it is. Only silent it would play on, and a voice would be over when it is resumed.
      if (playing.node.playbackRate) playing.node.playbackRate.value = source.paused ? 0 : source.speed ?? 1;
      playing.gain.gain.value = audioLoopGain(world, source, declaredLevels);
      if (playing.panner) playing.panner.pan.value = source.pan ?? 0;
    }
  }

  return {
    live,
    follow(world) { playEvents(world); followLoops(world); },
    stop() {
      for (const playing of live.values()) {
        try { playing.node.stop(); } catch (_error) { /* already stopped */ }
      }
      live.clear();
    },
    /** The next world may publish a frame that was already played. */
    forget() { processedEvents.clear(); processedEventFrame = null; },
  };
}

/**
 * Sound runs while the page is seen and stands still while it is hidden.
 *
 * A browser takes sound away in its own ways. It starts suspended until the player touches the page; Safari calls it
 * "interrupted" when the page goes to the background or the phone rings, and does not always give it back by itself; and a
 * suspend that is still under way when the page is seen again ends suspended. So what is wanted is kept here, and every
 * change, touch and return is measured against it, whatever the state is called.
 */
const STANDS_STILL_MS = 400;
function createSoundClock(context, fail) {
  let wanted = true, changing = null, watch = null;
  const closed = () => context.state === "closed", running = () => context.state === "running";

  async function change(name) {
    try { await context[name]?.(); } catch (error) {
      if (!closed()) fail(`AudioContext ${name} failed: ${audioError(error)}`);
    }
  }
  /** One change at a time; when it is done, what is wanted by then is looked at again. */
  function settle() {
    if (closed() || changing || wanted === running()) return;
    const name = wanted ? "resume" : "suspend", asked = wanted;
    const own = changing = change(name).then(() => {
      if (changing !== own) return;
      changing = null;
      if (wanted !== asked) settle();
    });
  }
  /** Safari can come back "running" with its clock standing still: nothing is heard. Stopped and started, it goes on. */
  function looksAlive() {
    clearTimeout(watch);
    const from = context.currentTime;
    if (!Number.isFinite(from)) return;
    watch = setTimeout(async () => {
      if (!wanted || !running() || context.currentTime !== from) return;
      await change("suspend");
      if (wanted) await change("resume");
    }, STANDS_STILL_MS);
  }
  // The browser gave it back, or let go of it, on its own.
  context.addEventListener?.("statechange", () => {
    if (!changing && !(wanted && context.state === "interrupted")) settle();
  });
  return {
    /** From a player's touch, which is the one moment every browser lets sound start. */
    async touch() {
      if (closed()) return false;
      if (running()) return true;
      if (!wanted) return false;
      // A resume asked for without a touch may never be answered: this one does not wait for it.
      changing = null;
      await change("resume");
      return running();
    },
    follow(visible) {
      wanted = visible;
      if (!visible) clearTimeout(watch);
      // What was asked before and never answered does not hold up what is wanted now.
      else if (!running()) changing = null;
      settle();
      if (visible) looksAlive();
    },
    dispose() { clearTimeout(watch); },
  };
}
/**
 * Decode and play the audio decisions published by the engine.
 *
 * This is deliberately a Web-host concern. Rust/Luau publishes one-shot
 * events, looping-source state, fade phase and mixer levels; this module only
 * maps those values to Web Audio nodes. `loadAssetBytes` lets a runner resolve
 * content-addressed bundle assets without making the engine know URL layout.
 * `grouped` names the sounds of the project's asset groups: they load when their
 * group is held (`holdSounds`) or when they first play, not at the start.
 * `after`: a promise the other sounds wait for, so that they do not share the line with what the first frame needs.
 * One that plays before that is fetched at once.
 * `categories`: `audio.categories` of the project, whose volumes hold until the game sets others.
 */
export async function createAudioPlayback({
  assetManifest = null,
  categories = {},
  loadAssetBytes = null,
  projectRoot = null,
  fetchImpl = globalThis.fetch,
  urgent,
  audioContextFactory = null,
  grouped = [],
  after = null,
} = {}) {
  const declared = (assetManifest?.assets ?? []).filter((asset) => asset?.kind === "audio");
  if (declared.length === 0) return null;

  const contextFactory = audioContextFactory ?? systemAudioContext();
  if (!contextFactory) {
    return unavailableState(declared, "AudioContext is unavailable in this browser");
  }

  let context;
  let master;
  heardInSilentMode();
  try {
    context = await contextFactory();
    master = context.createGain();
    master.connect(context.destination);
  } catch (error) {
    return unavailableState(declared, `AudioContext setup failed: ${audioError(error)}`);
  }

  const declaredLevels = Object.fromEntries(
    Object.entries(categories ?? {}).map(([name, rules]) => [name, rules?.volume ?? 1])
  );
  const failures = [];
  const fail = (message) => { if (!failures.includes(message)) failures.push(message); };
  const usable = () => context.state !== "closed";
  const decode = soundDecoder({ context, loadAssetBytes, projectRoot, fetchImpl });
  const sounds = createSoundStore({ declared, grouped, after, projectRoot, urgent, decode, usable, fail });
  const voices = createVoices({ context, master, declaredLevels, sounds, fail });
  const clock = createSoundClock(context, fail);
  let lastWorld = null;
  function sync(world = {}) {
    lastWorld = world;
    if (usable()) voices.follow(world);
  }

  return {
    available: true,
    declared,
    buffers: sounds.buffers,
    live: voices.live,
    failures,
    missing: sounds.missing,
    settled: sounds.settled,
    holdSounds: sounds.hold,
    retrySounds: sounds.retry,
    soundStatus: sounds.status,
    busy: sounds.busy,
    sync,
    // What was published while nothing could be heard is played once it can.
    async unlock() {
      if (context.state === "running") return true;
      const awake = await clock.touch();
      if (awake && lastWorld) sync(lastWorld);
      return awake;
    },
    setVisibility(visible) { if (usable()) clock.follow(visible); },
    reset() {
      voices.stop();
      voices.forget();
      lastWorld = null;
    },
    dispose() {
      clock.dispose();
      voices.stop();
      master.disconnect?.();
      context.close?.();
    },
    report() {
      return {
        available: true,
        assets: sounds.buffers.size,
        decoded_bytes_estimate: decodedBytes(sounds.buffers.values()),
        declared_assets: declared.length,
        failures: [...failures],
        missing: [...sounds.missing].sort(),
        played: [...sounds.played],
        state: context.state,
        live: [...voices.live].map(([handle, playing]) => ({ handle, gain: playing.gain.gain.value })),
      };
    },
  };
}

// Decoded PCM held as 32-bit float per channel; WebAudio internals are extra.
// null when a buffer does not say its length, never a partial sum.
function decodedBytes(buffers) {
  let sum = 0;
  for (const buffer of buffers) {
    if (!Number.isSafeInteger(buffer?.length) || !Number.isSafeInteger(buffer?.numberOfChannels)) return null;
    sum += buffer.length * buffer.numberOfChannels * 4;
  }
  return sum;
}

export function audioBusGain(world = {}, category, declaredLevels = {}) {
  const mix = world.audio_mix ?? null;
  const master = mix?.master ?? 1;
  if (!category) return master;
  return master * (mix?.categories?.[category] ?? declaredLevels[category] ?? 1);
}

export function audioLoopGain(world = {}, source = {}, declaredLevels = {}) {
  if (source.paused) return 0;
  const bus = (source.volume ?? 1) * audioBusGain(world, source.category, declaredLevels);
  if (!source.phase_frames) return bus;
  const elapsed = Math.min(
    Math.max((world.frame ?? 0) - (source.phase_started_frame ?? 0), 0),
    source.phase_frames,
  );
  const progress = elapsed / source.phase_frames;
  if (source.phase === "fading_in") return bus * progress;
  if (source.phase === "fading_out") return bus * (1 - progress);
  return bus;
}
