// A host's own code in the renderer: what it does before a frame, and what it cleans up at the end.

/** `parts` are the three.js objects a hook may work with: {THREE, scene, renderer, backend, root, camera, camera3d}. */
export function createPresentationHooks(parts){
  const hooks = new Set(),cleanups = [];
  let drawnAt = null;

  function attach(value) {
    const hook = typeof value === "function" ? { beforeRender: value } : value;
    if (typeof hook?.beforeRender !== "function") throw new Error("presentation hook requires beforeRender(context)");
    hooks.add(hook);
    if (typeof hook.onDispose === "function") cleanups.push(hook.onDispose);
    return () => hooks.delete(hook);
  }
  const context = (snapshot, dt) => ({ snapshot, dt, ...parts, attachPresentation: attach });

  return {
    attach,
    /** Whether hooks move the scene themselves. */
    get any() { return hooks.size > 0; },
    /** `dt` in seconds; the time since the last frame where the caller names none. */
    run(snapshot, dt) {
      const now = typeof performance !== "undefined" && typeof performance.now === "function" ? performance.now() : Date.now();
      const passed = drawnAt === null ? 0 : Math.max(0, (now - drawnAt) / 1000);
      drawnAt = now;
      const own = context(snapshot, Number.isFinite(Number(dt)) ? Math.max(0, Number(dt)) : passed);
      for (const hook of hooks) hook.beforeRender(own);
    },
    /** Tells the host once that the renderer is there; what it returns is run at the end. */
    async open(onReady) {
      const own = context(null, 0);
      if (typeof onReady !== "function") return;
      const cleanup = await onReady(own);
      if (typeof cleanup === "function") cleanups.push(cleanup);
      else if (typeof cleanup?.dispose === "function") cleanups.push(() => cleanup.dispose());
    },
    dispose() {
      for (const cleanup of [...cleanups].reverse()) {
        try { cleanup(); } catch { /* disposal must not break host teardown */ }
      }
      cleanups.length = 0;
      hooks.clear();
    },
  };
}
