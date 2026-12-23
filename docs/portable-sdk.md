# Portable Core SDK

Core publishers build the CLI and platform runtimes privately. Consumers receive
binaries, Web host templates and `sdk.json`; Web export requires no Rust sources,
Cargo, Emscripten, Node or original checkout. This is release tooling, not an Editor.

## Consumer workflow

```powershell
& ./sdk/bin/game.exe sdk inspect --json
& ./sdk/bin/game.exe --project ./my-game export platform --target web --output ./game-web --json
& ./sdk/bin/game.exe --project ./my-game export platform --target web --development --output ./game-dev --json
```

Discovery: explicit `--sdk`, then `UNONE_SDK_ROOT`, then executable-relative
`sdk.json` (beside the binary or one directory above). An invalid selected SDK
never falls back to checkout files. The supplied CLI's exact hash must match.
The legacy `export web --runtime ...` command remains available with SDK templates;
source developers can run it from the checkout root without an SDK. No compiled-in
checkout path is used. Plugin discovery also uses executable-relative paths.

If `SDK_CLI_MISMATCH` appears, run the `bin/game` from the selected SDK
directory. CLI builds can report the same version number and have different
hashes. Install a matching SDK when you need commands added in a later build.

`sdk inspect --json` verifies the manifest version, CLI version and host,
confined paths, file hashes/sizes, runtime metadata and template inventory.
It lists installed runtimes and supported/unavailable targets for AI or Editor use.
`sources` additionally records the resolved SDK/CLI/template/runtime paths, file
hashes and each runtime's complete descriptor. These are hash-verified declarations,
not GPU execution evidence. Plugins are separate from the SDK manifest and not
automatically version-pinned or certified by this report.
Selection requires the requested target, development/production variant and all
enabled project systems. Smallest matching runtime wins, then runtime ID; use
`--runtime-id` to pin one. Incompatible systems or missing targets fail before
creating output. The CLI response includes `sdk_selection`; normal export.json
retains the selected runtime/content hashes.

### Starter projects and limited runtimes

`project init` declares a general starter's systems; it does not infer which
runtime packs the publisher included in your SDK. A minimal Web pack may omit
systems such as `camera3d`, `physics2d` or `save` that are enabled by the starter.
Keep the game's explicit choices and inspect compatibility before preparing an
output:

```powershell
& ./sdk/bin/game.exe sdk inspect --json
& ./sdk/bin/game.exe --project ./my-game systems list --json
& ./sdk/bin/game.exe --project ./my-game project preflight --target web --json
```

`SDK_RUNTIME_UNAVAILABLE` reports the requested target, production/development
variant, optional runtime ID and required systems. For each installed runtime it
reports target/variant/ID match flags, compiled systems and concrete missing
systems under `diagnostics[].facts.runtime_selection`. Missing systems are
computed for each candidate independently; a candidate can also have the wrong
target, variant or pinned ID even when its system list is sufficient.

Review whether each enabled system is used by the game. Explicitly disable only
unused systems through the documented systems commands, or obtain a compatible
trusted runtime pack. The CLI never disables systems or switches variants for
you. The generated Luau type prelude describes the complete public API; inspect
executable calls and scene content when deciding which systems the game uses.
Re-run preflight with the same runtime ID and `--development` choice after
repairing compatibility. Its recovery actions retain read-only SDK/system
inspection and a concrete preflight retry; they do not create an output or offer
a prepare command with a placeholder destination.

Hashes detect corruption, not publisher authenticity. Use a trusted distribution
channel. Capability matching does not by itself prove renderer/decoder parity.

Web launch uses `release_root` from export.json: index points to a content-addressed
generation containing host modules, JS/WASM and project assets. Publish that full
directory before index, revalidate index, and retain old generations for open
clients. Unversioned aliases remain for older CLI consumers, not browser launch.
See [warm-cache acceptance](reviews/2026-09-10-warm-cache.md).

### File-level updates

```sh
game export diff --from previous/export.json --to next/export.json --json
```

The plan lists the requested generation's files in manifest order.
`reuse` points to an installed inventory index and source path when the
SHA-256 and byte length match, including renamed files. A null `reuse`
means the file has to be fetched. `download_bytes` and `reuse_bytes`
count file payloads. Plan results assume all listed local files are intact.

Embedded iOS hosts can call `unone_player_plan_update` with the next
inventory and a JSON array of installed inventories. The host verifies the
candidate on disk, fetches the requested file if the candidate fails
verification, and makes the new generation available after verifying all
files. Files absent from the new inventory stay in the old generation.

On an existing export, both `game export bundles --package <export>` and
`game export diff` work directly on files without loading an SDK. Use the
export's two `export.json` inventories to compare individual files. To
estimate bundle transfers, compare `manifest.bundles[].sha256` in the two
`unone-bundles/manifest.json` files and add `size_bytes` for the missing
hashes. See [native delivery and installed startup](player-export.md#optional-native-delivery-bundles).

## Publisher workflow

Build the desired production/development release runtimes with
`scripts/build-web-live.ps1 -Player [-Development] -Project ...`, then:

```powershell
cargo build --release -p unone-cli
./target/release/game.exe sdk pack --source-root . --runtime ./dist/player-runtime --runtime ./dist/player-development-runtime --output ./dist/core-sdk --json
```

Repeat `--runtime` for installed variants/system combinations. IDs are stable for
a fixed input order. The new output directory contains `bin/`, `templates/web/`,
`runtimes/` and `sdk.json`. Host templates use an explicit allowlist: no Rust source,
Cargo cache, games or test files are bundled. Developer panel templates support
development exports but are excluded from production game exports. Vendor Web
license files accompany their code. Final publisher licensing/notices and signing
remain distribution responsibilities; this command does not publish anything or
change repository visibility.

The SDK host equals the publisher CLI's OS/architecture. This is not a
cross-compiler: a Windows SDK exporting Web does not imply native Windows game
export. Validate supplied runtime builds against intended games before releasing.

## Platform extension boundary

The manifest separates SDK host from game target, variant, capabilities and files.
Game Luau and declared assets are shared. Presentation overlays and GPU/runtime
files are host-specific; UI font settings are shared by Web and native.
`sdk inspect --json` lists every target with the same capability
shape (`family`, `exportable`, `renderer`, `presentation`, `decoders`).

| Target | Family | Export | Notes |
|---|---|---|---|
| `web` | web-wasm | `export platform --target web` | WASM + JS player. `player.presentation.json` is this overlay. |
| `windows` | native-wgpu | `export platform --target windows` | mesh/instances/particles/sprites (PNG, JPEG, WebP, KTX2 or static SVG), Bloom, audio and non-DOM UI in matching runtimes. Spine/Effekseer still require a dedicated host runtime. |
| `android-x86_64` | native-wgpu | `export platform --target android-x86_64` | NativeActivity + wgpu. BlueStacks evidence only. |
| `android-arm64` | native-wgpu | `export platform --target android-arm64` | Packager exists. No device evidence. |
| `android-webview` | webview-wraps-web | **not** this command | `scripts/build-android-player.ps1` after a web export. System WebView, not wgpu. |
| `ios` | native-wgpu | not implemented | ABI only. |

Native export rejects enabled `spine`/`effekseer` and non-default web-only overlay keys in `player.presentation.json` (`runtime_backend=worker`, `simulate_ahead`, interpolation, show_performance, non-default `job_policy`). `bloom` is a shared native/WGPU presentation primitive and is accepted; changing it still takes effect on the next launch. Native audio is a rodio/cpal host adapter and reports device/asset failures instead of failing silently. `sdk inspect --json` splits those as `export_blocked_systems` vs `runtime_blocked_systems`. Android packaging requires a platform runtime plus SDK/Java/signing tools.

The current native host supports non-DOM UI and PNG images. JPEG (`.jpg` and
`.jpeg`), WebP, KTX2 and self-contained static SVG are available when the **selected runtime**
lists the corresponding `jpeg`, `webp`, `ktx2` or `svg-static` capability in `ui.images`.
The target catalog describes current host code;
`sources.runtimes[].descriptor` records the installed bytes' declared capabilities.
Older runtimes do not gain UI/SVG support merely by using a new CLI. Windows
SVG/UI evidence is in the [compatibility ledger](reviews/2026-09-10-svg-sdk.md);
BlueStacks x86_64 UI/Bloom release evidence is tracked separately; physical arm64/iOS coverage remains device-specific. See [UI contract](formal-ui-host.md).
See [native validation](native-battle.md).

| Target | Work needed |
|---|---|
| Windows native | Implemented; wgpu native renderer and verified content package |
| Android native | NativeActivity packager implemented; x86_64 tested on BlueStacks, arm64 not device-tested |
| Android WebView | Separate APK that embeds a web export; not a native renderer |
| iOS | iOS host/runtime and rendering integration, Xcode/macOS, provisioning/signing |

Add versioned packager code and report toolchain prerequisites. Do not execute
arbitrary manifest-provided shell commands. Core gameplay contracts remain shared.

## Acceptance

```powershell
python scripts/verify-portable-sdk.py --sdk ./dist/core-sdk --project ./_Games/jobs-lab --output <new-directory-outside-checkout>
```

Copies only the SDK/game into a new directory and runs the packaged CLI from an
empty cwd. Checks both Web variants, unsupported targets, missing runtime ID,
missing physics capability, corrupt files and unknown manifest keys. Outputs and
JSON evidence remain for review. Browser acceptance separately exercises the
exported host payload in real Workers and compares its digests with packaged CLI.
