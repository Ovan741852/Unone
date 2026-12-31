// What the page knows about the player before the game begins. The player hands it to Game.start as host data on the channel
// "page", where modules/page.luau reads it: no game has to put it into a save, or find it out again.

/** pc, tablet or phone, by what the player points with and how large the screen is. */
export function deviceKind(view = globalThis) {
  if (!view.matchMedia?.('(pointer: coarse)').matches) return 'pc';
  return Math.min(view.screen?.width ?? 0, view.screen?.height ?? 0) >= 600 ? 'tablet' : 'phone';
}

/**
 * The host data of a start. How the computer is set up is none of a game's business (presentation-policy.mjs): Windows on "best
 * performance" asks every page for less motion, and a game that heard it looked broken. `say`: what the page around the game adds or knows better: { lang, can: { ... } }.
 * `newly` is true when it speaks another language than at the last visit: then a language chosen in the game before is out of date.
 */
export function startHostData(key, say = {}, view = globalThis) {
  const page = {
    device: deviceKind(view), now: Date.now(), zone: -new Date().getTimezoneOffset(),
    ...say,
  };
  if (page.lang) try {
    const at = `${key}:language`, before = view.localStorage.getItem(at);
    page.newly = !!before && before !== page.lang;
    if (before !== page.lang) view.localStorage.setItem(at, page.lang);
  } catch { /* no storage: nobody knows what it spoke before */ }
  return { page };
}
