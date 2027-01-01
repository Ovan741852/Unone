// How long a painted frame may keep the game waiting for a picture it still misses.
export function createPictureWait({now=()=>performance.now(), limitMs=1000}={}) {
  let since=null;
  return {
    // A picture that failed for good is not late: there is nothing to wait for.
    over(late) {
      if (!late) return true;
      since??=now();
      return now()-since>=limitMs;
    },
    reset() { since=null; },
  };
}
// A surface may disappear without ending the game. The scheduler owns time,
// the renderer owns the GPU, and only this controller combines the reasons
// why a live session cannot advance. Startup owns its own first-frame gate.
// `setAway` hears when the player puts the game away and when they are back: a hidden or cached page and the host's own
// pause. A lost surface and a developer's pause stop the clock too, but the player is still there.
export function createPlaybackLifecycle({visible=true, setMode, setInteractive, setAway=()=>{}, refreshViewport, now}) {
  let started=false, disposed=false, cached=false, available=true;
  let hostPaused=false, frozen=false, needsFrame=!visible, generation=0;
  let mode=null, away=false;
  const wait=createPictureWait({now});

  function reconcile() {
    if (!started || disposed) return;
    const next=(!visible || cached || !available) ? 'stopped'
      : (needsFrame || hostPaused || frozen) ? 'draw' : 'play';
    if (next===mode) return;
    const before=mode;
    mode=next;
    // Release on both edges. Input received while there was no visible
    // scene must never become a gesture on the first playable frame.
    if (next!=='play' && (before===null || before==='play')) setInteractive(false);
    setMode(next);
    if (next==='play') setInteractive(true,before===null);
  }

  const isAway=()=>!visible || cached || hostPaused;
  // Leaving is told once the clock stopped, and a return before it can run again.
  function change(apply) {
    const tell=()=>{ if (started && !disposed && away!==isAway()) setAway(away=!away); };
    if (!isAway()) tell();
    apply();
    if (isAway()) tell();
  }
  function invalidate() {
    generation++;
    needsFrame=true;
    wait.reset();
    reconcile();
  }
  function reveal() {
    if (!started || !visible || cached || !available) return;
    refreshViewport();
    reconcile();
  }

  return {
    start() {
      if (disposed || started) return;
      started=true;
      away=isAway(); // Who opens a game where nobody looks has not left it.
      reconcile();
    },
    setHostPaused(value) { hostPaused=value; change(reconcile); },
    setFrozen(value) { frozen=value; reconcile(); },
    setVisible(value) {
      if (disposed || value===visible) return;
      visible=value;
      change(visible ? reveal : invalidate);
    },
    setCached(value) {
      if (disposed || value===cached) return;
      cached=value;
      change(cached ? invalidate : reveal);
    },
    setSurfaceAvailable(value) {
      if (disposed || value===available) return;
      available=value;
      if (!available) invalidate(); else reveal();
    },
    get generation() { return generation; },
    get canDraw() { return !disposed && (!started || mode!=='stopped'); },
    get canPlay() { return mode==='play'; },
    get needsFrame() { return needsFrame; },
    get canRecover() { return started && !disposed && visible && !cached && !available; },
    // status: 'completed', or 'late' for a painted frame that misses pictures which may still come.
    presented(token,status) {
      if (!needsFrame || mode!=='draw' || token!==generation || !['completed','late'].includes(status)) return;
      if (!wait.over(status==='late')) return;
      needsFrame=false;
      reconcile();
    },
    dispose() {
      if (disposed) return;
      disposed=true;
      generation++;
      const interactive=mode==='play';
      mode='stopped';
      if (started) setMode(mode);
      if (interactive) setInteractive(false);
    },
  };
}
