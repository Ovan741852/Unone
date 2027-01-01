// Unone native player embedded in an iOS or Android host app (crates/unone-native-player/src/embed.rs).
// iOS: link the static library built with:
//   cargo rustc --release --lib --crate-type staticlib --target aarch64-apple-ios --manifest-path crates/unone-native-player/Cargo.toml
// Android: ship the shared library built with the NDK's clang (API 26 or later) as linker, and the NDK's libc++_shared.so:
//   cargo build --release --lib --target aarch64-linux-android --manifest-path crates/unone-native-player/Cargo.toml
// All calls but unone_player_prepare must come from one thread: on iOS the main thread, on Android any one thread with a Looper.
// Windows: a host written in Rust uses the crate itself (unone_native_player::embed).
#ifndef UNONE_PLAYER_H
#define UNONE_PLAYER_H

#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

typedef struct EmbeddedPlayer UnonePlayer;

// Starts the exported game in package_dir (content/, export.json, native-player.json) inside view (iOS: a UIView*,
// ideally one whose layer is a CAMetalLayer; Android: an ANativeWindow*, which has to stay until suspend or stop), at width x height physical pixels and the given scale. The save
// and reports go under data_dir. Returns NULL and sets *error (free with unone_player_free_string) on failure.
UnonePlayer *unone_player_start(void *view, uint32_t width, uint32_t height, double scale,
                                const char *package_dir, const char *data_dir, char **error);
// For an installed package, load startup files first and look up the rest on demand.
// bundle_cache may be NULL for an installed directory export.
// The game may start before all of it is downloaded: put every file that is not a texture2d, audio or on-demand
// data asset of content/assets.json into package_dir, and those textures its mesh assets name, then an empty file
// "arriving", and start the installed package. Move each other file to its place whole (rename), and remove "arriving" after the last.
// Until its file is there a picture is not drawn, a sound is silent and requested data stays "loading".
UnonePlayer *unone_player_start_installed(void *view, uint32_t width, uint32_t height, double scale,
                                         const char *package_dir, const char *data_dir,
                                         const char *bundle_cache, char **error);
// Lends the players that start from now on the fonts (ttf, otf) in this folder of the App's, for text whose package names
// no font and for characters its own fonts lack. They stand before the device's fonts on iOS, whose Chinese font only the
// system itself can read, and after them elsewhere. NULL: none any more. The files stay where they are while players run.
void unone_player_lend_fonts(const char *folder);
// Makes an installed package ready before the player opens it: runs it for a moment without a view, a sound or a save
// written, sees what its first pictures are drawn with and builds those shader programs, which take a phone seconds the
// first time. The next unone_player_start_installed of that package takes them over, also while this still runs, and
// waits only for what is not done. Returns when it is through: call it on a background thread. A call for another
// package ends the one before, and only the package made ready last is kept.
// Two good moments: while the player looks at the game's page; and during a download, once package_dir holds
// export.json, native-player.json, "arriving", project.json, presentation.json, assets.json, the scripts and the data
// assets that are not on demand (so bring the fonts last).
// False, with *error set (free with unone_player_free_string), when it could not; the game opens all the same.
// iOS: with the game's "ready-code.bin" in package_dir (docs/player-export.md) most of that work was done on a Mac. It is no
// part of export.json, can be put there, replaced or left out at any time before the game is opened, and may have been made by
// another version of the engine: what does not fit is not used.
bool unone_player_prepare(const char *package_dir, const char *data_dir, const char *bundle_cache, char **error);
// The files the game asked for since the last call that are not there yet, one path a line: download these first.
// NULL for none. Free with unone_player_free_string.
char *unone_player_wanted_files(UnonePlayer *player);
// The files of the pictures the last frame lacked because they are still on their way, like unone_player_wanted_files.
// Those of the first frames are what a cover over a starting game waits for; a game may show new ones at any time.
char *unone_player_pictures_coming(const UnonePlayer *player);
bool unone_player_game_presented(const UnonePlayer *player);
// Counts successful game frame submissions. Surface retries and loading frames do not increment it.
uint64_t unone_player_presented_frames(const UnonePlayer *player);
// One display frame (call from a CADisplayLink). Returns false once the game quit or failed to start.
bool unone_player_frame(UnonePlayer *player);
// Delivers the latest JSON on this channel at the next simulation tick. False while loading or for invalid data.
bool unone_player_set_host_data(UnonePlayer *player, const char *channel, const char *json);
// Supplies a picture for UI image nodes under an id starting with "host://": PNG, JPEG or WebP, at most 2 MiB and
// 2048 px a side, 128 pictures. A node whose picture has not arrived draws nothing; setting an id again redraws it.
// length 0 removes it. False while loading or for a refused picture. Pictures end with the player.
bool unone_player_set_host_image(UnonePlayer *player, const char *id, const uint8_t *bytes, size_t length);
// Returns a JSON value from the last simulation tick, or NULL for an unknown key. Free with unone_player_free_string.
char *unone_player_observation(const UnonePlayer *player, const char *key);
uint64_t unone_player_tick(const UnonePlayer *player);
// Per-slot (1..4) held physical state. Buttons use XInput's packed layout; sticks have positive y up.
void unone_player_gamepad(UnonePlayer *player, uint8_t slot, bool connected, uint16_t buttons,
                          int16_t lx, int16_t ly, int16_t rx, int16_t ry, uint8_t lt, uint8_t rt);
void unone_player_resize(UnonePlayer *player, uint32_t width, uint32_t height, double scale);
// Sets the full drawable size and its unobstructed edges together (all values in physical pixels).
// Call once after start, before the first frame, then for resize/rotation and inset-only updates.
bool unone_player_set_viewport(UnonePlayer *player, uint32_t width, uint32_t height, double scale,
                               double left, double top, double right, double bottom);
// phase: 0 began, 1 moved, 2 ended, 3 cancelled. x, y in the view's physical pixels.
void unone_player_touch(UnonePlayer *player, uint64_t id, uint32_t phase, double x, double y);
// The player leaves, by rest or by suspend, and is back with resume. A game with onHide hears of it, and has saved, before the
// first of the two returns; one with onShow hears how long the player was away before its next tick (docs/put-away.md).
// The app goes to the background. The view's surface is let go and nothing is drawn; pictures, text and programs stay on the
// GPU, so that the game is there at once after resume.
void unone_player_rest(UnonePlayer *player);
// At rest, when the system is about to stop the app: from now on it may take the game's pictures if it needs their memory, where
// it would otherwise end the app. Apple's systems do; nothing happens on the others.
void unone_player_offer_pictures(UnonePlayer *player);
// Something else takes the game's place for a while, or its memory is needed: nothing of it stays on the GPU. Also after rest.
void unone_player_suspend(UnonePlayer *player);
// True when the pictures of before are still there. After false, set the images of unone_player_set_host_image again.
bool unone_player_resume(UnonePlayer *player);
#ifdef __ANDROID__
// Before the first start: the JavaVM* and a global reference to the application's Context, which the sound output needs.
void unone_player_android_context(void *java_vm, void *context);
// Android takes the window away while the app is in the background. Let it rest or suspend it before that; when there is a new one, hand it
// over with this and resume.
void unone_player_set_window(UnonePlayer *player, void *window);
#endif
// The error that stopped the game, or NULL. Free with unone_player_free_string.
char *unone_player_error(UnonePlayer *player);
// What the package's error policy recovered from while the game went on (docs/player-export.md#runtime-errors), as JSON:
// {"ui_rejections","last_ui_rejection","ui_repairs","last_ui_repair","script_errors","consecutive_script_errors","last_script_error"}; the counts are
// cumulative. NULL until the first recovery and under a strict policy. Free with unone_player_free_string.
char *unone_player_recovered_errors(const UnonePlayer *player);
// What the game asks of the device, as JSON: {"gpu_ms","gpu_ms_most","draws","world_share","gpu_speed","script_bytes","picture_and_buffer_bytes","process_bytes"}.
// The GPU's time of a frame is that of one frame of four since this was asked last, from the first time on; the rest is now. "gpu_speed" is how
// fast the GPU ran of the fastest it can: little to do makes it slower, so 14 ms at 0.4 are a light frame. What
// the system does not tell is null. NULL while there is no game. Free with unone_player_free_string.
char *unone_player_load(UnonePlayer *player);
void unone_player_stop(UnonePlayer *player);
// Thread-safe. Plan from export.json and an array of installed export.json objects.
// Returns plan JSON or NULL and sets *error. Free either string with unone_player_free_string.
char *unone_player_plan_update(const char *next, const char *installed, char **error);
void unone_player_free_string(char *text);

#ifdef __cplusplus
}
#endif

#endif
