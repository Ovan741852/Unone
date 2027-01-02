
param(
    # Where Emscripten lives. Defaults to $env:UNONE_EMSDK_ROOT, then $env:EMSDK.
    [switch]$Player,
    [switch]$Development,
    # Diagnostic spans with production opt2 and no VM/function callbacks.
    [switch]$PhaseProfile,
    # Separate opt2 diagnostic with the existing safe-point sampler/VM probes.
    [switch]$SamplingProfile,
    [string]$Project,
    [string]$OutputRoot,
    # Explicit current publisher CLI; defaults to the checkout's debug build.
    [string]$Cli,
    [ValidateRange(1000,3600000)][int]$ParityTimeoutMs = 120000,
    [string]$BinaryenRoot = $env:UNONE_BINARYEN_ROOT,
    [string]$EmsdkRoot = $(if ($env:UNONE_EMSDK_ROOT) { $env:UNONE_EMSDK_ROOT } elseif ($env:EMSDK) { $env:EMSDK } else { '' })
)

$ErrorActionPreference = 'Stop'
if ($Project -and -not $Player) { throw '-Project requires -Player' }
if ($Development -and -not $Player) { throw '-Development requires -Player' }
if ($PhaseProfile -and -not $Player) { throw '-PhaseProfile requires -Player' }
if ($SamplingProfile -and -not $Player) { throw '-SamplingProfile requires -Player' }
if (([int][bool]$Development+[int][bool]$PhaseProfile+[int][bool]$SamplingProfile) -gt 1) { throw 'Choose -PhaseProfile, -SamplingProfile or -Development' }
$diagnosticPlayer = $Development -or $PhaseProfile -or $SamplingProfile
$parityNode = if ($Player) { (Get-Command node -ErrorAction Stop).Source } else { $null }

# The SDK path belongs to the machine, not to this repository. It used to be one
# hardcoded Unity install path, so on any other machine this script set bogus
# environment variables and the failure surfaced as a confusing linker error
# rather than "you do not have Emscripten".
if (-not $EmsdkRoot) {
    # One known local layout, used only when it actually exists.
    $unityEmscripten = 'C:\Program Files\Unity\Hub\Editor\6000.0.47f1\Editor\Data\PlaybackEngines\WebGLSupport\BuildTools\Emscripten'
    if (Test-Path -LiteralPath $unityEmscripten -PathType Container) {
        $EmsdkRoot = $unityEmscripten
    }
}
if (-not $EmsdkRoot) {
    throw @'
Emscripten not found. The Web runtime needs it; native development does not.

Set one of these to your emsdk (or Unity WebGL BuildTools) directory and re-run:
  $env:UNONE_EMSDK_ROOT = 'D:/path/to/emsdk'
  $env:EMSDK            = 'D:/path/to/emsdk'
or pass it directly:
  powershell -File scripts/build-web-live.ps1 -EmsdkRoot D:/path/to/emsdk

Setup and the verified Emscripten version are in docs/platform-toolchain.md.
'@
}
if (-not (Test-Path -LiteralPath $EmsdkRoot -PathType Container)) {
    throw "Emscripten root does not exist: $EmsdkRoot. See docs/platform-toolchain.md."
}

$emsdkRoot = [IO.Path]::GetFullPath($EmsdkRoot)
$emscriptenRoot = Join-Path $emsdkRoot 'emscripten'
if (-not (Test-Path -LiteralPath (Join-Path $emscriptenRoot 'emcc.bat') -PathType Leaf)) {
    throw "No emcc.bat under $emscriptenRoot. That does not look like an Emscripten install; see docs/platform-toolchain.md."
}
$env:EMSDK = $emsdkRoot
$env:EM_CONFIG = Join-Path $emsdkRoot '.emscripten'
$env:EMSDK_PYTHON = Join-Path $emsdkRoot 'python\python.exe'
$env:PATH = "$emscriptenRoot;$emsdkRoot\node;$emsdkRoot\python;$emsdkRoot\binaryen;$env:PATH"
$env:CC_wasm32_unknown_emscripten = Join-Path $emscriptenRoot 'emcc.bat'
$env:CXX_wasm32_unknown_emscripten = Join-Path $emscriptenRoot 'em++.bat'
$env:AR_wasm32_unknown_emscripten = Join-Path $emscriptenRoot 'emar.bat'
$env:CXXFLAGS_wasm32_unknown_emscripten = '-fwasm-exceptions'
$env:RUSTFLAGS = '-C link-arg=--export=unone_web_init -C link-arg=--export=unone_web_alloc -C link-arg=--export=unone_web_stage_data -C link-arg=--export=unone_web_bundle_begin -C link-arg=--export=unone_web_bundle_write -C link-arg=--export=unone_web_bundle_finish -C link-arg=--export=unone_web_load_project -C link-arg=--export=unone_web_set_save_payload -C link-arg=--export=unone_web_reload_script -C link-arg=--export=unone_web_set_pointer -C link-arg=--export=unone_web_set_input_frame -C link-arg=--export=unone_web_set_viewport_aspect -C link-arg=--export=unone_web_set_viewport_size -C link-arg=--export=unone_web_set_viewport_safe_area -C link-arg=--export=unone_web_set_presenting -C link-arg=--export=unone_web_set_screen_pointer -C link-arg=--export=unone_web_tick -C link-arg=--export=unone_web_ui_request -C link-arg=--export=unone_web_observation_ptr -C link-arg=--export=unone_web_observation_len -C link-arg=--export=unone_web_developer_request'

$env:RUSTFLAGS += ' -C link-arg=--export=unone_web_spatial_request'
$env:RUSTFLAGS += ' -C link-arg=--export=unone_web_data_requests -C link-arg=--export=unone_web_deferred_reserve'
$env:RUSTFLAGS += ' -C link-arg=--export=unone_web_host_time_request'
$env:RUSTFLAGS += ' -C link-arg=--export=unone_web_sprite_resources_request'
$env:RUSTFLAGS += ' -C link-arg=--export=unone_web_image_groups_request'
$env:RUSTFLAGS += ' -C link-arg=--export=unone_web_profile_marks_revision'
$env:RUSTFLAGS += ' -C link-arg=--export=unone_web_profile_marks_request'
$env:RUSTFLAGS += ' -C link-arg=--export=unone_web_luau_heap_bytes'
$env:RUSTFLAGS += ' -C link-arg=--export=unone_web_collect_a_little'
$env:RUSTFLAGS += ' -C link-arg=--export=unone_web_visibility_hooks'
$env:RUSTFLAGS += ' -C link-arg=--export=unone_web_set_ui_transport'
$env:RUSTFLAGS += ' -C link-arg=--export=unone_web_set_entity_transport'
$env:RUSTFLAGS += ' -C link-arg=--export=unone_web_set_particle_transport'
$env:RUSTFLAGS += ' -C link-arg=--export=unone_web_world_tables_read'
$env:RUSTFLAGS += ' -C link-arg=--export=unone_web_set_observation_digest'
$env:RUSTFLAGS += ' -C link-arg=--export=unone_web_set_observation_keys'
$env:RUSTFLAGS += ' -C link-arg=--export=unone_web_unload_project'

if ($Player) {
    $repoRoot = [IO.Path]::GetFullPath((Join-Path $PSScriptRoot '..'))
    if (-not $BinaryenRoot) {
        $candidate = Join-Path $repoRoot '.toolcache/binaryen-version_131'
        if (Test-Path (Join-Path $candidate 'bin/wasm-opt.exe')) { $BinaryenRoot = $candidate }
    }
    if ($BinaryenRoot) { $env:EM_BINARYEN_ROOT = [IO.Path]::GetFullPath($BinaryenRoot) }
    $exports = @('init','alloc','stage_data','load_project','unload_project','set_save_payload','set_input_frame','set_viewport_aspect','set_viewport_size','set_viewport_safe_area','set_presenting','set_instance_transport','set_ui_transport','set_entity_transport','set_particle_transport','world_tables_read','set_observation_digest','set_observation_keys','tick','ui_request','jobs_request','jobs_binary','spatial_request','host_time_request','sprite_resources_request','image_groups_request','profile_marks_revision','profile_marks_request','luau_heap_bytes','collect_a_little','visibility_hooks','observation_ptr','observation_len')
    $exports += @('data_requests','deferred_reserve')
    if ($diagnosticPlayer) { $exports += 'developer_request' }
    $cli = if ($Cli) { [IO.Path]::GetFullPath($Cli) } else { Join-Path $repoRoot 'target/debug/game.exe' }
    if (-not (Test-Path -LiteralPath $cli)) { throw 'Build the current CLI first: cargo build -p unone-cli' }
    $systemsProject = if ($Project) { [IO.Path]::GetFullPath($Project) } else { Join-Path $repoRoot 'tests/host-parity-project' }
    $systemJson = & $cli --project $systemsProject systems list --json
    if ($LASTEXITCODE -ne 0) { throw "Cannot resolve project systems: $systemJson" }
    $systemReport = $systemJson | ConvertFrom-Json
    if (-not $systemReport.ok) { throw "Cannot resolve project systems: $systemJson" }
    $selected = @($systemReport.value.systems | Where-Object { (-not $Project) -or $_.enabled })
    $compiledSystems = @($selected | ForEach-Object { $_.id } | Sort-Object)
    if ($compiledSystems -contains 'particle') {
        $exports += @('particle_alloc', 'particle_sample', 'particle_output_ptr', 'particle_output_len')
    }
    $runtimePackages = @{}
    $gesturesPackage = Get-Content -LiteralPath (Join-Path $repoRoot 'packages/unone-gestures/package.unone.json') -Raw | ConvertFrom-Json
    if ($gesturesPackage.name -ne '@unone/gestures' -or [string]::IsNullOrWhiteSpace($gesturesPackage.version)) { throw 'Invalid canonical gestures runtime package manifest' }
    $runtimePackages[$gesturesPackage.name] = [string]$gesturesPackage.version
    if ($compiledSystems -contains 'ui') {
        $uiPackage = Get-Content -LiteralPath (Join-Path $repoRoot 'packages/unone-ui/package.unone.json') -Raw | ConvertFrom-Json
        if ($uiPackage.name -ne '@unone/ui' -or [string]::IsNullOrWhiteSpace($uiPackage.version)) { throw 'Invalid canonical UI runtime package manifest' }
        $runtimePackages[$uiPackage.name] = [string]$uiPackage.version
        $skeletonPackage = Get-Content -LiteralPath (Join-Path $repoRoot 'packages/unone-skeleton/package.unone.json') -Raw | ConvertFrom-Json
        if ($skeletonPackage.name -ne '@unone/skeleton' -or [string]::IsNullOrWhiteSpace($skeletonPackage.version)) { throw 'Invalid canonical skeleton runtime package manifest' }
        $runtimePackages[$skeletonPackage.name] = [string]$skeletonPackage.version
    }
    $features = @($selected | Where-Object { $_.build_feature } | ForEach-Object { $_.build_feature } | Sort-Object -Unique)
    if ($PhaseProfile) { $features += 'phase-profile' }
    elseif ($SamplingProfile) { $features += 'sampling-profile' }
    elseif ($Development) { $features += 'preview-tools' }
    $featureArgs = @('--no-default-features')
    if ($features.Count) { $featureArgs += @('--features', ($features -join ',')) }
    $env:RUSTFLAGS = (($exports | ForEach-Object { "-C link-arg=--export=unone_web_$_" }) -join ' ') + ' -C link-arg=-sENVIRONMENT=web -C link-arg=-sALLOW_MEMORY_GROWTH=1 -C link-arg=-sASSERTIONS=1'
    # Emscripten's default stack is 64 KiB and lies just above static data, so an overflow silently overwrites
    # vtables and fails later as "null function or function signature mismatch". Reading one large scene took
    # 35 KiB before fx_kinds and more than 64 KiB with one (2026-12-19). The development player also checks every
    # stack move, so an overflow there stops at once and says so.
    $env:RUSTFLAGS += ' -C link-arg=-sSTACK_SIZE=1048576'
    if ($Development) { $env:RUSTFLAGS += ' -C link-arg=-sSTACK_OVERFLOW_CHECK=2' }
    . (Join-Path $PSScriptRoot 'source-paths.ps1')
    $env:RUSTFLAGS += -join (Get-SourcePathFlags $repoRoot)
    cargo build --manifest-path (Join-Path $repoRoot 'crates/unone-player/Cargo.toml') --target-dir (Join-Path $repoRoot 'target/player') --release --target wasm32-unknown-emscripten @featureArgs
    if ($LASTEXITCODE -ne 0) { throw 'Player release build failed; no debug fallback is allowed.' }
    $releaseRoot = Join-Path $repoRoot 'target/player/wasm32-unknown-emscripten/release'
    $wasm = Get-ChildItem -LiteralPath $releaseRoot -Filter '*.wasm' | Select-Object -First 1
    $javascript = Get-ChildItem -LiteralPath $releaseRoot -Filter '*.js' | Select-Object -First 1
    if (-not $wasm -or -not $javascript) { throw 'Release output missing.' }
    # Luau's checks carry their file names (vendor/luau0-src/UNONE.md, Assertions).
    if ([Text.Encoding]::ASCII.GetString([IO.File]::ReadAllBytes($wasm.FullName)).Contains('lvmexecute.cpp')) {
        throw 'The player was built with Luau assertions. Define NDEBUG in vendor/luau0-src/src/lib.rs.'
    }
    if (-not $OutputRoot) {
        $variant = if ($PhaseProfile) { 'player-phase-profile-runtime' } elseif ($SamplingProfile) { 'player-sampling-profile-runtime' } elseif ($Development) { 'player-development-runtime' } else { 'player-runtime' }
        $OutputRoot = if ($Project) { Join-Path $systemsProject "dist/$variant" } else { Join-Path $repoRoot "artifacts/$variant" }
    }
    $outputRoot = [IO.Path]::GetFullPath($OutputRoot)
    New-Item -ItemType Directory -Force $outputRoot | Out-Null
    Copy-Item -LiteralPath $wasm.FullName -Destination $outputRoot -Force
    Copy-Item -LiteralPath $javascript.FullName -Destination $outputRoot -Force
    $report = @{ compiled_systems=$compiledSystems; runtime_packages=$runtimePackages; cargo_features=$features; profile='release'; dev_tools=$false; preview_tools=[bool]$diagnosticPlayer; phase_profile=[bool]$PhaseProfile; sampling_profile=[bool]$SamplingProfile;
        bytecode_optimization_level=$(if($Development){1}else{2});
        profile_mode=$(if($PhaseProfile){'phase-only'}elseif($SamplingProfile){'opt2-sampling'}elseif($Development){'development-vm'}else{'none'}); javascript=$javascript.Name; wasm=$wasm.Name;
        wasm_bytes=$wasm.Length; wasm_sha256=(Get-FileHash $wasm.FullName -Algorithm SHA256).Hash.ToLowerInvariant();
        javascript_sha256=(Get-FileHash $javascript.FullName -Algorithm SHA256).Hash.ToLowerInvariant();
        exports=$exports; source_commit=(git -C $repoRoot rev-parse HEAD); source_dirty=[bool](git -C $repoRoot status --porcelain) }
    [IO.File]::WriteAllText((Join-Path $outputRoot 'runtime.json'), ($report | ConvertTo-Json -Depth 6), [Text.UTF8Encoding]::new($false))
    # Run the actual export gate with Node selected before the SDK changed PATH.
    [string[]]$parityArgs = if ($diagnosticPlayer) { @('--development') } else { @() }
    if ($Project) { $parityArgs += @('--fixture', $systemsProject) }
    & $parityNode (Join-Path $repoRoot 'scripts/verify-player-parity.mjs') --cli $cli --runtime $outputRoot --timeout-ms $ParityTimeoutMs @parityArgs
    if ($LASTEXITCODE -ne 0) { throw 'Player artifact parity failed. Build the current native CLI with cargo build -p unone-cli, fix any mismatch, then rerun this player build.' }
    Write-Output ($report | ConvertTo-Json -Depth 6)
} else {
    cargo build --quiet -p unone-web-live-smoke --target wasm32-unknown-emscripten
    if ($LASTEXITCODE -ne 0) { throw 'Web live bridge build failed; no usable artifact was produced' }
    Write-Output 'built Web live bridge: target/wasm32-unknown-emscripten/debug/deps/unone_web_live_smoke.js'
}
