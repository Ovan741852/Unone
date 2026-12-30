// The page around the player. A package replaces this file to join its own code to the player
// (docs/player-export.md, "Joining a page to the player"). Every export is optional:
//   saveKey                the localStorage key of the save
//   restore(text|null)     the save to begin with, as JSON text or null; may be a promise
//   page()                 what the site adds to what Game.start hears: {lang, can}; may be a promise
//   update(observations)   after every accepted state of the game, before it is drawn
//   actions(hostActions)   returns the host actions the game gets; may wrap or keep them
//   assetUrl(asset)        where a picture is fetched from, in place of content/<source>; may be a promise
//   drawn()                after every drawn frame
export {};
