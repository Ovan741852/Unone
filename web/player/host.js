// The page around the player. A package replaces this file to join its own code to the player
// (docs/player-export.md, "Joining a page to the player"). Every export is optional:
//   saveKey                the localStorage key of the save
//   restore(text|null)     the save to begin with, as JSON text or null; may be a promise
//   update(observations)   after every accepted state of the game, before it is drawn
//   actions(hostActions)   returns the host actions the game gets; may wrap or keep them
//   drawn()                after every drawn frame
export {};
