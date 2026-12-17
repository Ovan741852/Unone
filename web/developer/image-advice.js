// Tells whoever develops the game, without being asked, that its images cost memory the screen never shows. The
// development player measures from its first frame and says it on the console and in the developer API's answers.
// It is advice: nothing fails, and a production page has none of this. docs/texture-cache.md says what to do.

// One drawn frame in EVERY is measured: developing a game must not change how it runs much.
export const EVERY = 15;
// An effect is born small: an image in the world counts after it was on screen in this many measured frames. The
// interface shows its images at their size at once, and one that stands still is measured once.
const SEEN = 8;
const LARGER = 2, WASTED = 1024 * 1024, NAMED = 5, RELOADED = 8;
const mb = bytes => `${Math.round(bytes / 1048576 * 10) / 10} MB`;
const list = (items, text) => items.slice(0, NAMED).map(text).join('; ') + (items.length > NAMED ? `; and ${items.length - NAMED} more` : '');
const sum = (items, value) => items.reduce((total, item) => total + value(item), 0);

/**
 * What an image fit report asks for, as diagnostics: an empty list when the images suit the screen. `told` holds
 * the names (nameOf) of what was said before, which is left out.
 */
export function adviseOnImages(report, told = new Set()) {
  const found = [], wasted = image => image.bytes - image.bytes / Math.max(1, image.width / image.drawn_width) / Math.max(1, image.height / image.drawn_height);
  const larger = report.images.filter(image => (image.seen_frames >= SEEN || image.drawn_in.includes('ui')) && image.larger_by >= LARGER && wasted(image) >= WASTED)
    .sort((a, b) => wasted(b) - wasted(a));
  // A shader may show one frame of a sheet at a time or repeat the image over the ground: only its author can tell
  // whether such an image is too large, so it is counted below and not called a waste.
  const large = larger.filter(image => !image.through_shader), unsure = larger.length - large.length;
  const again = image => image.bytes - image.bytes / image.copies, twice = report.images.filter(image => image.copies > 1 && again(image) >= WASTED).sort((a, b) => again(b) - again(a));
  const news = (code, images) => images.filter(image => !told.has(nameOf(code, image)));
  const newlyLarge = news('IMAGES_LARGER_THAN_DRAWN', large), newlyTwice = news('IMAGES_STORED_TWICE', twice);
  if (newlyLarge.length) found.push({code: 'IMAGES_LARGER_THAN_DRAWN',
    explanation: `${newlyLarge.length === 1 ? 'An image holds' : `${newlyLarge.length} images hold`} about ${mb(sum(newlyLarge, wasted))} of GPU memory that the screen has not shown in this run: `
      + list(newlyLarge, image => `${image.id} is ${image.width}x${image.height}, drawn at most ${image.drawn_width}x${image.drawn_height}`)
      + '. Unless another scene shows them larger, resize the files to about the size they are drawn.',
    facts: {wasted_bytes_estimate: Math.round(sum(newlyLarge, wasted)), images: newlyLarge.map(image => ({id: image.id, width: image.width, height: image.height, drawn_width: image.drawn_width, drawn_height: image.drawn_height,
      larger_by: image.larger_by, wasted_bytes_estimate: Math.round(wasted(image))}))}});
  if (newlyTwice.length) found.push({code: 'IMAGES_STORED_TWICE',
    explanation: `${newlyTwice.length === 1 ? 'An image is' : `${newlyTwice.length} images are`} in GPU memory more than once, about ${mb(sum(newlyTwice, again))} extra: ${list(newlyTwice, image => `${image.id} ${image.copies} times`)}. `
      + 'Each way of sampling one (as a sprite, on a mesh, in the UI) keeps its own copy: draw it one way, and release a sprite resource that nothing draws.',
    facts: {wasted_bytes_estimate: Math.round(sum(newlyTwice, again)), images: newlyTwice.map(image => ({id: image.id, copies: image.copies, wasted_bytes_estimate: Math.round(again(image))}))}});
  // What too little spare memory costs is this, so it is counted and not guessed from sizes: an image dropped while
  // off screen and wanted again moments later is uploaded again, in the frame that needs it.
  const {cache} = report;
  if (cache?.reloaded >= RELOADED && !told.has(nameOf('IMAGES_LOADED_AGAIN'))) found.push({code: 'IMAGES_LOADED_AGAIN',
    explanation: `${cache.reloaded} times an image (${mb(cache.reloaded_bytes_estimate)} in all) was dropped from GPU memory while off screen and needed again within seconds, which costs 2 to 12 ms in that frame. `
      + `Images off screen may keep ${mb(cache.max_idle_bytes)} (${mb(cache.in_use_bytes_estimate)} more is on screen). `
      + (unsure ? `${unsure === 1 ? 'One image a shader samples is' : `${unsure} images that shaders sample are`} larger than the shape ${unsure === 1 ? 'it is' : 'they are'} drawn on, which a shader may need: look at them in the developer API's images. ` : '')
      + (large.length || twice.length ? 'Deal first with the images that are larger than drawn or stored twice; if it goes on, raise' : 'Raise') + ' texture_cache.max_idle_bytes in player.presentation.json.',
    facts: {cache, shader_sampled_larger: unsure}});
  return found;
}
const nameOf = (code, image) => image ? `${code} ${image.id}` : code;

/** Starts measuring each renderer once, and warns of each image once. `getImageFit` is null without the official renderer. */
export function createImageAdvice({getImageFit, warn}) {
  const started = new WeakSet(), warned = new Set(), answered = new Set();
  let report = {images: []};
  const news = told => {
    const found = adviseOnImages(report, told);
    for (const {code, facts} of found) for (const image of facts.images ?? [null]) told.add(nameOf(code, image));
    return found;
  };
  return {
    poll() {
      const fit = getImageFit(); if (!fit) return;
      if (!started.has(fit)) { started.add(fit); fit.start({every: EVERY}); return; }
      report = fit.report();
      for (const finding of news(warned)) warn(`${finding.code}: ${finding.explanation}`);
    },
    // Every finding there is now.
    read() { news(answered); return adviseOnImages(report); },
    // What no answer carried yet.
    news() { return news(answered); },
  };
}
