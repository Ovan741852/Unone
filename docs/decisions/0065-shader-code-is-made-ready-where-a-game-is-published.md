# 0065: Shader code is made ready where a game is published

Status: implemented in the native player for iOS and macOS. How to make the file: [player export](../player-export.md#shader-code-made-ready-for-iphones).

## The gap

A game stood still for 80 to 250 ms, two to four times in its first seconds, whenever something was drawn for the first
time. A package has its shaders as text. The device translated each text to Metal's language, Apple's compiler read that,
and only then the driver made a program of it. The first two are the same for every phone and take most of the time.

Three things were tried on an M4 with shader texts it had never seen, before anything was designed:

- **Give way: let the frames go on and compile more cleverly beside them.** No use. What hides the picture behind it has to
  be waited for, whatever the order.
- **Wait for all of it behind the first picture.** The halts are gone and the first picture comes after 480 to 760 ms
  instead of 90 to 120, more on a phone. It stays the way for hosts that take only text (the browser).
- **Hand the driver compiled code.** The halts are gone and nothing waits.

## Decision

**All code of the graphics card goes through one door**, `gpu_code.rs`. A caller has a text (the engine's WGSL, a game's
GLSL) and the bind groups it is used with, and gets a `Program` to make pipelines of. Whether its code was ready or is
compiled now, nobody else knows. Another host's way (SPIR-V, a pipeline cache) belongs behind the same door.

**Code is found by what it was made from**: a hash of the text, of the places of what it reads and of how the translation is
done. No list of a game's shaders is kept by hand, no version is compared, and code can be missing but not wrong.

**The player that draws the game makes the file.** `--ready-code` runs the game the way a phone will, with a `ReadyCode` that
collects each text that would have been compiled. So the two cannot disagree about what is needed.

**Without the file, with half of it or with a damaged one the game plays as before.** Both stages of a program come from the
same side, for wgpu checks one against the other only when it translated both.

## What made it possible without a changed wgpu

`create_shader_module_passthrough` takes a `metallib`. wgpu-hal gives buffers, textures and samplers their places by
counting them group by group, in the order of their numbers, for each stage alone; `make::places` counts the same way, and
the GPU test `a_text_is_made_ready_for_the_places_wgpu_gives_what_it_reads` holds it to that. Vertices are read by the
vertex descriptor instead of naga's own code, which is safe because every index was checked when its mesh was made. A
storage buffer would need its size from wgpu: a text with one is left out and compiled on the device.

## Measured

An M4, texts it had never seen, 150 frames of each game's start; frames that took 50 ms or more after the first picture:

| | text | ready |
|---|---|---|
| Smash Circuit | 215, 146, 219, 165 ms | none |
| Sea Fortress | 170, 190, 244, 180 ms | none |
| Clap Track | 244, 253 ms | none |
| Lantern Brawl | 82, 88 ms | none |

The pictures of eight games at two moments are the same to the byte. In the ninth, Jianghu Xiaoxiami, 16 pixels of 890,000
differ at the edges of things: the two compilers round differently. The GPU's time is the same. A real phone was not
measured yet.

## Elsewhere

Android's Vulkan takes SPIR-V. That could be made ready too, but most of the work after it is the driver's own, and its
result fits only the same driver (not measured here). A phone can keep it for the next time (`PIPELINE_CACHE`), nobody can bring it along. WebGL and WebGPU take
text only; compiled code was turned down for the Web because a browser cannot check it ([gpuweb #14](https://github.com/gpuweb/gpuweb/issues/14)).
