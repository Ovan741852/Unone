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
 */
export async function createAudioPlayback({
  assetManifest = null,
  config = null,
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

  const contextFactory = audioContextFactory
    ?? (globalThis.AudioContext
      ? () => new globalThis.AudioContext()
      : globalThis.webkitAudioContext
        ? () => new globalThis.webkitAudioContext()
        : null);
  if (!contextFactory) {
    return unavailableState(declared, "AudioContext is unavailable in this browser");
  }

  let context;
  let master;
  try {
    context = await contextFactory();
    master = context.createGain();
    master.connect(context.destination);
  } catch (error) {
    return unavailableState(declared, `AudioContext setup failed: ${audioError(error)}`);
  }

  const declaredLevels = Object.fromEntries(
    Object.entries(config?.audio?.categories ?? {}).map(([name, rules]) => [name, rules?.volume ?? 1])
  );
  const buffers = new Map();
  const onDemand = new Map(
    declared.filter((asset) => asset?.encoding?.on_demand === true).map((asset) => [asset.id, asset])
  );
  const decodeAsset = async (asset, priority) => {
    try {
      requireAssetEncoding(asset, "audio");
      let bytes;
      if (loadAssetBytes) {
        bytes = await loadAssetBytes(asset);
      } else {
        if (typeof fetchImpl !== "function" || !projectRoot) throw new Error("no audio asset loader is configured");
        const response = await fetchImpl(new URL(asset.source, projectRoot), { cache: "no-store", ...(priority ? { priority } : {}) });
        if (!response.ok) throw new Error(`HTTP ${response.status}`);
        bytes = new Uint8Array(await response.arrayBuffer());
      }
      const buffer = await context.decodeAudioData(bytesAsArrayBuffer(bytes));
      return { asset, buffer, error: null };
    } catch (error) {
      return { asset, buffer: null, error: audioError(error) };
    }
  };
  // Everything not marked on_demand or in a group loads by itself, and nobody waits for it: `settled` says when it is done.
  const groupedIds = new Set(grouped);
  const groupedAssets = new Map(declared.filter((asset) => groupedIds.has(asset.id)).map((asset) => [asset.id, asset]));
  for (const [id, asset] of groupedAssets) onDemand.set(id, asset);
  const early = [...declared].filter((asset) => !onDemand.has(asset.id));
  for (const asset of early) onDemand.set(asset.id, asset);

  const state = {
    available: true,
    context,
    master,
    declared,
    declaredLevels,
    buffers,
    live: new Map(),
    failures: [],
    missing: new Set(),
    runtimeFailures: [],
    processedEvents: new Set(),
    processedEventFrame: null,
    lastWorld: null,
  };

  // Any other asset starts decoding the first time it is asked for. A voice
  // or loop retries on the next sync; a one-shot waits here until it is decoded.
  const decoding = new Set();
  const waitingOneShots = new Map();
  let heldSounds = new Set();
  const letGo = new Set(), soundErrors = new Map();
  function decodeOnDemand(assetId, priority) {
    if (decoding.has(assetId)) return null;
    decoding.add(assetId);
    return decodeAsset(onDemand.get(assetId), priority).then((result) => {
      onDemand.delete(assetId);
      decoding.delete(assetId);
      const waiting = waitingOneShots.get(assetId) ?? [];
      // Its group was released while it loaded, and nothing waits to play it.
      if (letGo.delete(assetId) && !waiting.length) { onDemand.set(assetId, groupedAssets.get(assetId)); return; }
      if (result.buffer) state.buffers.set(assetId, result.buffer);
      else { soundErrors.set(assetId, result.error); recordRuntimeFailure(`${assetId}: ${result.error}`); }
      waitingOneShots.delete(assetId);
      if (result.buffer && contextUsable()) for (const play of waiting) play(result.buffer);
    });
  }
  // After a first frame they come a few at a time and give way to whatever the game asks for.
  async function rest() {
    const queue = early.map((asset) => asset.id);
    const next = async () => { while (queue.length) { const id = queue.shift(); if (onDemand.has(id)) await decodeOnDemand(id, "low"); } };
    await Promise.all(Array.from({ length: 6 }, next));
  }
  state.settled = after ? Promise.resolve(after).then(rest) : Promise.all(early.map((asset) => decodeOnDemand(asset.id))).then(() => {});
  const played = new Set();
  function bufferFor(assetId) {
    played.add(assetId);
    const buffer = state.buffers.get(assetId);
    if (buffer) return buffer;
    if (onDemand.has(assetId)) {
      if (decoding.has(assetId)) urgent?.(new URL(onDemand.get(assetId).source, projectRoot));
      else decodeOnDemand(assetId, urgent ? "high" : undefined);
      return null;
    }
    if (!state.missing.has(assetId)) state.missing.add(assetId);
    return null;
  }

  // Keep exactly these grouped sounds decoded. A playing sound keeps its own buffer, so letting go never cuts it.
  state.holdSounds = (ids) => {
    const wanted = new Set(ids);
    for (const id of heldSounds) if (!wanted.has(id)) {
      if (decoding.has(id)) letGo.add(id);
      else if (state.buffers.delete(id)) onDemand.set(id, groupedAssets.get(id));
    }
    heldSounds = wanted;
    for (const id of wanted) { letGo.delete(id); if (onDemand.has(id)) decodeOnDemand(id); }
  };
  state.retrySounds = (ids) => {
    for (const id of ids) if (soundErrors.delete(id)) { onDemand.set(id, groupedAssets.get(id)); decodeOnDemand(id); }
  };
  state.soundStatus = (ids) => ({
    ready: ids.filter((id) => state.buffers.has(id)).length,
    bytes: decodedBytes(ids.flatMap((id) => state.buffers.get(id) ?? [])) ?? 0,
    error: ids.map((id) => soundErrors.get(id)).find(Boolean) ?? null,
  });

  // Volume, then pan where this browser has a panner.
  function route(contextValue, node, level, pan) {
    const gain = contextValue.createGain();
    gain.gain.value = level;
    const panner = contextValue.createStereoPanner?.() ?? null;
    if (panner) {
      panner.pan.value = pan ?? 0;
      node.connect(gain).connect(panner).connect(state.master);
    } else {
      node.connect(gain).connect(state.master);
    }
    return { gain, panner };
  }

  function recordRuntimeFailure(message) {
    if (!state.runtimeFailures.includes(message)) state.runtimeFailures.push(message);
  }

  function contextUsable() {
    return state.context.state !== "closed";
  }

  state.sync = (world = {}) => {
    state.lastWorld = world;
    if (!contextUsable()) return;
    const contextValue = state.context;

    // `audio_events` are frame-scoped. Keep duplicate protection for repeated
    // publication of the current snapshot (for example when unlocking the
    // browser audio context), but do not retain one key per frame forever.
    const frame = world.frame ?? null;
    if (state.processedEventFrame !== frame) {
      state.processedEvents.clear();
      state.processedEventFrame = frame;
    }

    for (const [index, event] of (world.audio_events ?? []).entries()) {
      if (event.kind !== "play" || (event.loop ?? event.looping)) continue;
      const eventKey = `${event.frame ?? world.frame ?? 0}:${index}:${event.handle ?? ""}:${event.asset ?? ""}`;
      if (state.processedEvents.has(eventKey)) continue;
      state.processedEvents.add(eventKey);
      const level = (event.volume ?? 1) * audioBusGain(world, event.category, state.declaredLevels);
      const play = (buffer) => {
        try {
          const node = contextValue.createBufferSource();
          node.buffer = buffer;
          node.playbackRate.value = event.speed ?? 1;
          route(contextValue, node, level, event.pan);
          node.start();
        } catch (error) {
          recordRuntimeFailure(`one-shot ${event.asset}: ${audioError(error)}`);
        }
      };
      const buffer = bufferFor(event.asset);
      if (buffer) play(buffer);
      else if (decoding.has(event.asset)) {
        if (!waitingOneShots.has(event.asset)) waitingOneShots.set(event.asset, []);
        waitingOneShots.get(event.asset).push(play);
      }
    }

    const live = new Map((world.audio_loops ?? []).map((source) => [source.handle, source]));
    for (const [handle, playing] of [...state.live]) {
      if (live.has(handle)) continue;
      try { playing.node.stop(); } catch (_error) { /* already stopped */ }
      state.live.delete(handle);
    }
    for (const [handle, source] of live) {
      let playing = state.live.get(handle);
      if (!playing) {
        const buffer = bufferFor(source.asset);
        if (!buffer) continue;
        try {
          const node = contextValue.createBufferSource();
          node.buffer = buffer;
          node.loop = source.once !== true;
          node.playbackRate.value = source.speed ?? 1;
          const { gain, panner } = route(contextValue, node, 0, source.pan);
          node.start();
          playing = { node, gain, panner };
          state.live.set(handle, playing);
        } catch (error) {
          recordRuntimeFailure(`loop ${source.asset}: ${audioError(error)}`);
          continue;
        }
      } else if (playing.node.playbackRate) {
        playing.node.playbackRate.value = source.speed ?? 1;
      }
      playing.gain.gain.value = audioLoopGain(world, source, state.declaredLevels);
      if (playing.panner) playing.panner.pan.value = source.pan ?? 0;
    }
  };

  state.unlock = async () => {
    if (state.context.state !== "suspended") return state.context.state === "running";
    try {
      await state.context.resume();
      if (state.lastWorld) state.sync(state.lastWorld);
      return state.context.state === "running";
    } catch (error) {
      recordRuntimeFailure(`AudioContext resume failed: ${audioError(error)}`);
      return false;
    }
  };

  state.setVisibility = (visible) => {
    if (!contextUsable()) return;
    if (visible) {
      if (state.context.state === "suspended") state.context.resume().catch((error) => recordRuntimeFailure(`AudioContext resume failed: ${audioError(error)}`));
    } else if (state.context.state === "running") {
      state.context.suspend?.().catch((error) => recordRuntimeFailure(`AudioContext suspend failed: ${audioError(error)}`));
    }
  };

  state.reset = () => {
    for (const playing of state.live.values()) {try { playing.node.stop(); } catch { /* ended */ }}
    state.live.clear();state.processedEvents.clear();state.processedEventFrame=null;state.lastWorld=null;
  };
  state.dispose = () => {
    for (const playing of state.live.values()) {
      try { playing.node.stop(); } catch (_error) { /* already stopped */ }
    }
    state.live.clear();
    state.master.disconnect?.();
    state.context.close?.();
  };

  state.busy = () => decoding.size > 0;
  state.report = () => ({
    available: true,
    assets: state.buffers.size,
    decoded_bytes_estimate: decodedBytes(state.buffers.values()),
    declared_assets: state.declared.length,
    failures: [...state.failures, ...state.runtimeFailures],
    missing: [...state.missing].sort(),
    played: [...played],
    state: state.context.state,
    live: [...state.live].map(([handle, playing]) => ({
      handle,
      gain: playing.gain.gain.value,
    })),
  });
  return state;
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
