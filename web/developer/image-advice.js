// Tells whoever develops the game, without being asked, that its images cost memory the screen never shows. The
// development player measures from its first frame and says it on the console and in the developer API's answers.
// It is advice: nothing fails, and a production page has none of this. docs/texture-cache.md says what to do.

// One drawn frame in EVERY is measured: developing a game must not change how it runs much.
export const EVERY = 15;
// An effect is born small: an image in the world counts after it was on screen in this many measured frames. The
// interface shows its images at their size at once, and one that stands still is measured once.
const SEEN = 8;
const LARGER = 2, WASTED = 1024 * 1024, NAMED = 5;
const mb = bytes => `${Math.round(bytes / 1048576 * 10) / 10} MB`;
const list = (items, text) => items.slice(0, NAMED).map(text).join('; ') + (items.length > NAMED ? `; and ${items.length - NAMED} more` : '');
const sum = (items, value) => items.reduce((total, item) => total + value(item), 0);

/** What an image fit report asks for, as diagnostics: an empty list when the images suit the screen. */
export function adviseOnImages(report) {
  const found = [], wasted = image => image.bytes - image.bytes / Math.max(1, image.width / image.drawn_width) / Math.max(1, image.height / image.drawn_height);
  const large = report.images.filter(image => (image.seen_frames >= SEEN || image.drawn_in.includes('ui')) && image.larger_by >= LARGER && wasted(image) >= WASTED)
    .sort((a, b) => wasted(b) - wasted(a));
  if (large.length) found.push({code: 'IMAGES_LARGER_THAN_DRAWN',
    explanation: `${large.length === 1 ? 'An image holds' : `${large.length} images hold`} about ${mb(sum(large, wasted))} of GPU memory that the screen has not shown in this run: `
      + list(large, image => `${image.id} is ${image.width}x${image.height}, drawn at most ${image.drawn_width}x${image.drawn_height}${image.through_shader ? ' (by a shader that may scale or repeat it, so look first)' : ''}`)
      + '. Unless another scene shows them larger, resize the files to about the size they are drawn.',
    facts: {wasted_bytes_estimate: Math.round(sum(large, wasted)), images: large.map(image => ({id: image.id, width: image.width, height: image.height, drawn_width: image.drawn_width, drawn_height: image.drawn_height,
      larger_by: image.larger_by, wasted_bytes_estimate: Math.round(wasted(image)), through_shader: image.through_shader}))}});
  const again = image => image.bytes - image.bytes / image.copies, twice = report.images.filter(image => image.copies > 1 && again(image) >= WASTED).sort((a, b) => again(b) - again(a));
  if (twice.length) found.push({code: 'IMAGES_STORED_TWICE',
    explanation: `${twice.length === 1 ? 'An image is' : `${twice.length} images are`} in GPU memory more than once, about ${mb(sum(twice, again))} extra: ${list(twice, image => `${image.id} ${image.copies} times`)}. `
      + 'Each way of sampling one (as a sprite, on a mesh, in the UI) keeps its own copy: draw it one way, and release a sprite resource that nothing draws.',
    facts: {wasted_bytes_estimate: Math.round(sum(twice, again)), images: twice.map(image => ({id: image.id, copies: image.copies, wasted_bytes_estimate: Math.round(again(image))}))}});
  const {cache} = report;
  if (cache && cache.in_use_bytes_estimate > cache.max_bytes) found.push({code: 'IMAGES_OVER_BUDGET',
    explanation: `The images on screen need ${mb(cache.in_use_bytes_estimate)} and texture_cache.max_bytes in player.presentation.json is ${mb(cache.max_bytes)}, so nothing else stays in memory and every other image loads again when it is next drawn. `
      + (found.length ? 'Deal with the images named beside this first; if the scene still needs that much, raise max_bytes above it.' : 'No image is much larger than it is drawn, so the scene needs that much: raise max_bytes above it.'),
    facts: {cache}});
  return found;
}

/** Starts measuring each renderer once, and warns when an image joins a finding. `getImageFit` is null without the official renderer. */
export function createImageAdvice({getImageFit, warn}) {
  const started = new WeakSet(), said = new Set();
  let findings = [], unheard = [];
  const key = (finding, image) => `${finding.code} ${image?.id ?? ''}`;
  return {
    poll() {
      const fit = getImageFit(); if (!fit) return;
      if (!started.has(fit)) { started.add(fit); fit.start({every: EVERY}); return; }
      findings = adviseOnImages(fit.report());
      for (const finding of findings) {
        const keys = (finding.facts.images ?? [null]).map(image => key(finding, image));
        if (keys.every(name => said.has(name))) continue;
        for (const name of keys) said.add(name);
        unheard = [...unheard.filter(other => other.code !== finding.code), finding];
        warn(`${finding.code}: ${finding.explanation}`);
      }
    },
    // Every finding there is now.
    read() { unheard = []; return findings; },
    // Those no answer carried yet.
    news() { const news = unheard; unheard = []; return news; },
  };
}
