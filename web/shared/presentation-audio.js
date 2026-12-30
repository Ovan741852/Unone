// The sounds of the presentation page (web/presentation). The engine decides which sound starts, which one an exclusive
// category stops, and how far into a fade each frame is; this owns the decoded clips, the playing loops and their gain.

// Every "audio" asset the manifest declares, decoded once up front.
//
// A missing or undecodable clip is reported rather than silently skipped: an
// engine that says a sound played and a page that quietly plays nothing is the
// one audio bug nothing else can catch.
export async function createPresentationAudio(manifest, config, projectRoot) {
  const declared = (manifest?.assets ?? []).filter((asset) => asset.kind === "audio");
  if (declared.length === 0) return null;
  // The declared bus levels. The engine only publishes the mix once the game
  // has moved one of them, so the starting levels come from the project.
  const declaredLevels = Object.fromEntries(
    Object.entries(config?.audio?.categories ?? {}).map(([name, rules]) => [
      name,
      rules.volume ?? 1,
    ])
  );
  const context = new (window.AudioContext ?? window.webkitAudioContext)();
  const master = context.createGain();
  master.connect(context.destination);
  const buffers = new Map();
  const failures = [];
  await Promise.all(
    declared.map(async (asset) => {
      try {
        const response = await fetch(new URL(asset.source, projectRoot));
        if (!response.ok) throw new Error(`HTTP ${response.status}`);
        buffers.set(asset.id, await context.decodeAudioData(await response.arrayBuffer()));
      } catch (error) {
        failures.push(`${asset.id}: ${error.message ?? error}`);
      }
    })
  );
  const live = new Map(), missing = new Set();

  function bufferOf(assetId) {
    const buffer = buffers.get(assetId);
    if (buffer) return buffer;
    if (!missing.has(assetId)) {
      missing.add(assetId);
      console.warn(`audio asset '${assetId}' is not declared in the asset manifest`);
    }
    return null;
  }

  // The bus level a sound in this category is played at, the way a mixer group
  // multiplies into a source's own volume.
  function busGain(world, category) {
    const mix = world.audio_mix ?? null;
    const master = mix?.master ?? 1;
    if (!category) return master;
    const level =
      mix?.categories?.[category] ?? declaredLevels[category] ?? 1;
    return master * level;
  }

  // How loud this loop should be right now.
  //
  // The engine publishes the phase and how many frames into it we are, so the
  // host never has to schedule a ramp or guess when a fade ends — it reads the
  // gain off the frame it is drawing.
  function loopGain(world, source) {
    if (source.paused) return 0;
    const bus = source.volume * busGain(world, source.category);
    if (source.phase_frames === 0) return bus;
    const elapsed = Math.min(
      Math.max(world.frame - source.phase_started_frame, 0),
      source.phase_frames
    );
    const progress = elapsed / source.phase_frames;
    if (source.phase === "fading_in") return bus * progress;
    if (source.phase === "fading_out") return bus * (1 - progress);
    return bus;
  }

  // The engine owns which sounds exist; this only mirrors that decision.
  function sync(world) {
    // Web Audio permits nodes to be scheduled while the context is suspended;
    // dropping a one-shot here would make a gesture's sound disappear before
    // the unlock promise resolves. Only a closed context is unusable.
    if (context.state === "closed") return;

    for (const event of world.audio_events ?? []) {
      if (event.kind !== "play" || event.loop) continue;
      const buffer = bufferOf(event.asset);
      if (!buffer) continue;
      const node = context.createBufferSource();
      node.buffer = buffer;
      node.playbackRate.value = event.speed;
      const gain = context.createGain();
      gain.gain.value = event.volume * busGain(world, event.category);
      node.connect(gain).connect(master);
      node.start();
    }

    const wanted = new Map((world.audio_loops ?? []).map((source) => [source.handle, source]));
    for (const [handle, playing] of [...live]) {
      if (wanted.has(handle)) continue;
      playing.node.stop();
      live.delete(handle);
    }
    for (const [handle, source] of wanted) {
      let playing = live.get(handle);
      if (!playing) {
        const buffer = bufferOf(source.asset);
        if (!buffer) continue;
        const node = context.createBufferSource();
        node.buffer = buffer;
        node.loop = true;
        node.playbackRate.value = source.speed;
        const gain = context.createGain();
        node.connect(gain).connect(master);
        node.start();
        playing = { node, gain };
        live.set(handle, playing);
      }
      playing.gain.gain.value = loopGain(world, source);
    }
  }

  // Browsers keep an AudioContext suspended until a real gesture. The game stays
  // playable while it is locked; this only unlocks it when the player acts.
  function unlock() {
    if (context.state === "suspended") {
      context.resume().catch((error) => {
        failures.push(`AudioContext resume failed: ${error.message ?? error}`);
      });
    }
  }

  function status(world) {
    if (failures.length > 0) return `audio load failed: ${failures.join("; ")}`;
    if (context.state !== "running") return "audio locked until you click";
    return `audio loops ${world.audio_loops?.length ?? 0}`;
  }

  // A page cannot be asked whether it is audible, so it reports what it can
  // check: which clips decoded, what the context is doing, and the gain it
  // set for each live loop.
  function report() {
    return {
      assets: buffers.size,
      failures,
      missing: [...missing],
      state: context.state,
      live: [...live].map(([handle, playing]) => ({
        handle,
        gain: playing.gain.gain.value,
      })),
    };
  }

  return { sync, unlock, status, report };
}
