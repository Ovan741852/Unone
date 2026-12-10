use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
    process::ExitCode,
};

use anyhow::{Context, Result};
use clap::{Parser, Subcommand};
use unone_engine::{
    AssetSpec, BundleManager, EngineResult, EngineRuntime, InputFrame, Vec3, api_describe,
    api_search_result, asset_usages, describe_asset, init_asset_manifest, init_project,
    inspect_assets, inspect_assets_strict, inspect_project, inspect_systems, pack_project,
    read_asset, search_systems, set_system,
};

mod capabilities;
mod diagnostics_replay;
mod export;
mod export_bundles;
mod find;
mod font_subset;
mod truetype_subset;
mod web_dependencies;
mod hosts;
mod marketplace;
mod sdk;
mod mcp;
mod plugins;
mod prepare;
mod preview;
mod session;
mod sync;
mod test_memory;
mod test_runs;
#[cfg(test)]
mod ui_preview_tests;

#[derive(Debug, Subcommand)]
enum ExportCommand {
    /// Pack an existing export's content/ into indexed, content-addressed Unone archives.
    Bundles {
        #[arg(long)] package: PathBuf,
        /// Additional exported content path needed at first play (repeatable).
        #[arg(long)] startup: Vec<String>,
    },
    /// Plan a file-level update between two export.json inventories.
    Diff {
        #[arg(long)] from: PathBuf,
        #[arg(long)] to: PathBuf,
    },
    /// Select a compatible precompiled runtime from a portable SDK.
    Platform {
        #[arg(long)] target: String,
        #[arg(long)] output: PathBuf,
        #[arg(long)] runtime_id: Option<String>,
        #[arg(long)] development: bool,
    },
    Web {
        #[arg(long)]
        output: PathBuf,
        #[arg(long)]
        runtime: Option<PathBuf>,
        /// Include development inspection APIs and the human debug panel.
        #[arg(long)]
        development: bool,
    },
}

#[derive(Debug, Subcommand)]
enum SdkCommand {
    /// Validate the SDK and list installed runtimes and target support.
    Inspect,
    /// Publisher-only: package this release CLI, host templates and runtimes.
    Pack {
        #[arg(long)] source_root: PathBuf,
        #[arg(long, required=true)] runtime: Vec<PathBuf>,
        #[arg(long)] output: PathBuf,
    },
}

#[derive(Debug, Parser)]
#[command(name = "game", version, about = "Unone AI-native game developer CLI")]
struct Cli {
    /// Portable SDK root (otherwise environment or executable-relative discovery).
    #[arg(long, global=true)]
    sdk: Option<PathBuf>,
    #[arg(long, default_value = ".", global = true)]
    project: PathBuf,
    #[arg(long, global = true)]
    json: bool,
    #[command(subcommand)]
    command: Command,
}

#[derive(Debug, Subcommand)]
enum Command {
    Sdk { #[command(subcommand)] command: SdkCommand },
    /// Export one game with the separately compiled release player.
    Export {
        #[command(subcommand)]
        command: ExportCommand,
    },
    /// Deterministically sample a native particle definition at a frame.
    Particle {
        #[arg(long)]
        file: PathBuf,
        #[arg(long, default_value_t = 0)]
        frame: u64,
        #[arg(long, default_value_t = 42)]
        seed: u64,
    },
    /// Inspect/export a structural JSON Schema generated from the runtime Rust types.
    Schema {
        name: String,
        #[arg(long)]
        output: Option<PathBuf>,
    },
    Project {
        #[command(subcommand)]
        command: ProjectCommand,
    },
    Asset {
        #[command(subcommand)]
        command: AssetCommand,
    },
    Api {
        #[command(subcommand)]
        command: ApiCommand,
    },
    /// Run every gate a game must pass and report one verdict.
    Verify,
    /// Record a run, or replay a recording to find what changed.
    Replay {
        #[command(subcommand)]
        command: ReplayCommand,
    },
    /// Measure where a frame's time goes, against the project's performance targets.
    Perf {
        #[arg(long, default_value_t = 600)]
        frames: u64,
        #[arg(long, default_value_t = 42)]
        seed: u64,
        #[arg(long)]
        input_sequence: Option<PathBuf>,
    },
    /// Inspect native UI or import a view from an HTML/CSS authoring source.
    Ui {
        #[command(subcommand)]
        command: UiCommand,
    },
    /// Inspect, search and switch the engine systems this project runs.
    Systems {
        #[command(subcommand)]
        command: SystemsCommand,
    },
    Platform {
        #[command(subcommand)]
        command: PlatformCommand,
    },
    Check {
        #[arg(long, help = "Also run the official luau-analyze tool")]
        types: bool,
    },
    Run {
        #[arg(long, default_value_t = 60)]
        frames: u64,
        #[arg(long, default_value_t = 42)]
        seed: u64,
        #[arg(long)]
        action: Option<String>,
        #[arg(long, conflicts_with = "action")]
        input_sequence: Option<PathBuf>,
    },
    /// Run the project's deterministic tests: all, or those chosen.
    Test {
        /// Only tests whose name or project-relative path contains this text; repeat for more.
        #[arg(long)]
        filter: Vec<String>,
        /// Only shard K of N (for example 2/4) of the tests chosen: every N-th from the K-th.
        #[arg(long, value_parser = parse_shard)]
        shard: Option<(usize, usize)>,
        /// Run up to this many tests at once, each in its own process; 0 is one per processor. Fewer run while the machine lacks the memory (shared with every game test on it).
        #[arg(long, default_value_t = 1)]
        jobs: usize,
        /// List the tests chosen (path, name, frames) without running them.
        #[arg(long)]
        list: bool,
        /// Exactly this project-relative test file; what a worker of --jobs runs.
        #[arg(long, hide = true)]
        file: Vec<String>,
        /// Roll back this many ticks before every tick (checkpoint, predicted input, restore) and fail where the run differs from the straight one; see docs/rollback.md.
        #[arg(long, value_parser = clap::value_parser!(u32).range(1..=64))]
        rollback: Option<u32>,
    },
    Observe,
    Preview {
        #[arg(long, help = "Reload the entry Luau script when its file changes")]
        watch: bool,
        #[arg(
            long,
            default_value_t = 8190,
            help = "Loopback companion panel/API port for this native runtime"
        )]
        tools_port: u16,
    },
    Bundle {
        #[command(subcommand)]
        command: BundleCommand,
    },
    /// Discover and call optional AI-facing plugins.
    Plugin {
        #[command(subcommand)]
        command: PluginCommand,
    },
    /// Before writing new code, find an engine API, render pass, system, official package, local plugin or marketplace plugin that already does it.
    Find {
        #[arg(help = "What you need, in plain words and any language, such as \"distance fog\" or \"雙指縮放\"")]
        need: String,
        /// Skip the plugin marketplace; search only this engine and local plugins.
        #[arg(long)]
        offline: bool,
        /// Candidates per source, 1 to 20 (default 5).
        #[arg(long)]
        limit: Option<usize>,
    },
    /// Serve the existing Developer Protocol over MCP stdio.
    Mcp,
    /// Stateful developer protocol: one JSON request and EngineResult per line on stdio.
    Session {
        #[arg(
            long,
            help = "Print the request JSON schema instead of starting a session transport"
        )]
        schema: bool,
    },
}

#[derive(Debug, Subcommand)]
enum ProjectCommand {
    Inspect,
    /// Pack, verify, and activate every project bundle in the required order.
    Sync,
    /// Read-only target/runtime/system/presentation compatibility check for prepare.
    Preflight {
        #[arg(long, value_parser = ["web", "windows"])]
        target: String,
        #[arg(long)]
        runtime_id: Option<String>,
        #[arg(long)]
        development: bool,
    },
    /// Verify, synchronize, export, and return a trusted Web/native launch descriptor.
    Prepare {
        #[arg(long, value_parser = ["web", "windows"])]
        target: String,
        #[arg(long)]
        output: PathBuf,
        #[arg(long)]
        runtime_id: Option<String>,
        #[arg(long)]
        development: bool,
    },
    /// Create an official-player starter with declarative particles, authoring instructions and two movement smoke tests in a new or truly empty directory.
    Init {
        #[arg(long, help = "Project name written to project.unone.json")]
        name: String,
    },
}

#[derive(Debug, Subcommand)]
enum AssetCommand {
    /// Inspect static scene asset references against the game-owned manifest.
    Inspect {
        #[arg(long, help = "Turn unresolved static references into a failing gate")]
        strict: bool,
    },
    /// Describe one declared asset's authoring, references, active bytes, and next actions.
    Describe {
        #[arg(long, help = "Declared asset id, for example asset://characters/hero")]
        id: String,
    },
    /// Find source usages across project pages and templates without executing scripts.
    Usages {
        #[arg(long, help = "Declared asset id or primary source path; omit to build the complete source index")]
        id: Option<String>,
    },
    /// Read one declared asset out of the active bundle generation.
    Read {
        #[arg(long, help = "Declared asset id, for example asset://characters/hero")]
        id: String,
        #[arg(
            long,
            help = "Read one declared companion file instead of the asset source"
        )]
        file: Option<String>,
        #[arg(long, help = "Write the verified asset bytes to this path")]
        output: Option<PathBuf>,
    },
    /// Create an empty manifest or add one explicit asset declaration.
    Init {
        #[arg(long, help = "Manifest path relative to the project root")]
        output: Option<PathBuf>,
        #[arg(long, help = "Stable asset id, for example asset://characters/hero")]
        id: Option<String>,
        #[arg(long, help = "Source path relative to the project root")]
        source: Option<String>,
        #[arg(long, default_value = "texture2d")]
        kind: String,
        #[arg(long, default_value = "content")]
        bundle: String,
        #[arg(
            long,
            help = "Companion project-relative sources this asset needs, such as a Spine atlas"
        )]
        file: Vec<String>,
    },
}

#[derive(Debug, Subcommand)]
enum ReplayCommand {
    /// Embedded usage, schemas and Luau adapter example (no source checkout needed).
    Describe,
    /// Content fingerprints for the current headless project and executable.
    Fingerprint,
    /// Isolated, version-checked scenario replay. Request never changes the source capture.
    Scenario { #[arg(long)] request: PathBuf },
    #[command(hide = true)]
    ScenarioWorker { #[arg(long)] request: PathBuf, #[arg(long)] output: PathBuf, #[arg(long)] timeout_ms: u64 },
    /// Run the project and write every frame to a recording file.
    Record {
        #[arg(long)]
        output: PathBuf,
        #[arg(long, default_value_t = 60)]
        frames: u64,
        #[arg(long, default_value_t = 42)]
        seed: u64,
        #[arg(long)]
        input_sequence: Option<PathBuf>,
    },
    /// Replay a recording against the project as it is now.
    Diff {
        #[arg(long)]
        baseline: PathBuf,
    },
}

#[derive(Debug, Subcommand)]
enum UiCommand {
    /// Import an HTML element as native assets, layout and action regions. See import-html --help.
    #[command(disable_help_flag = true)]
    ImportHtml {
        #[arg(trailing_var_arg = true, allow_hyphen_values = true, value_name = "IMPORTER_ARGS")]
        args: Vec<std::ffi::OsString>,
    },
    /// Run the project, then draw the published UI tree as a character grid.
    Preview {
        #[arg(long, default_value_t = 1, help = "Frames to run before drawing")]
        frames: u64,
        #[arg(long, default_value_t = 42)]
        seed: u64,
        #[arg(long)]
        input_sequence: Option<PathBuf>,
        #[arg(long, help = "Tool-only project-relative JSON save restored before Game.start; never exported")]
        save_fixture: Option<String>,
        #[arg(long, default_value_t = unone_engine::DEFAULT_LAYOUT_COLS)]
        cols: usize,
        #[arg(long, default_value_t = unone_engine::DEFAULT_LAYOUT_ROWS)]
        rows: usize,
        #[arg(long, help = "Turn structural layout findings into a failing gate")]
        strict: bool,
        #[arg(long, help = "Explicit per-screen background-image or panel overlap intents (JSON)")]
        overlap_policy: Option<PathBuf>,
    },
}

#[derive(Debug, Subcommand)]
enum SystemsCommand {
    /// Report every declared engine system and whether this project runs it.
    List,
    /// Find systems by meaning, for example "物理" or "存檔".
    Search { meaning: String },
    /// Turn one system on or off in project.unone.json.
    Set {
        #[arg(long, help = "System id, for example physics2d")]
        id: String,
        #[arg(
            long,
            action = clap::ArgAction::Set,
            help = "true to enable, false to disable"
        )]
        enabled: bool,
    },
}

#[derive(Debug, Subcommand)]
enum ApiCommand {
    /// Search public engine APIs by meaning; `game api search ""` lists the complete public API index.
    Search {
        #[arg(
            help = "Natural-language intent; use \"\" to list the complete public engine API index"
        )]
        meaning: String,
    },
    Describe {
        name: String,
    },
    /// Print canonical Luau types, write a contract file, or refresh an explicitly marked script block.
    Typings {
        #[arg(long, conflicts_with = "update_script", help = "Write the type contract to a new file; use --update-script for existing game scripts")]
        output: Option<PathBuf>,
        #[arg(long, conflicts_with = "output", help = "Refresh exactly one marked API type block in this existing project-relative script")]
        update_script: Option<String>,
    },
}

#[derive(Debug, Subcommand)]
enum PlatformCommand {
    Capabilities,
    /// Aggregate platform, renderer, runtime and plugin readiness for AI use.
    Snapshot,
}

#[derive(Debug, Subcommand)]
enum BundleCommand {
    /// Generate the minimal project/script/scene manifest and configure the project.
    Pack {
        #[arg(long, help = "Manifest path relative to the project root")]
        output: Option<PathBuf>,
    },
    Inspect,
    Install {
        #[arg(value_name = "ID", help = "Bundle id from the project manifest")]
        id: Option<String>,
        #[arg(
            long,
            help = "Select every bundle in the manifest (mutually exclusive with ID)"
        )]
        all: bool,
    },
}

#[derive(Debug, Subcommand)]
enum PluginCommand {
    /// List plugins visible to this project and engine package.
    List,
    /// Inspect one plugin manifest and its AI-facing tools.
    Inspect {
        #[arg(long, help = "Plugin id, for example org.unone.blender")]
        id: String,
    },
    /// Run a plugin's deterministic self-test.
    Test {
        #[arg(long, help = "Plugin id, for example org.unone.blender")]
        id: String,
    },
    /// Call one plugin tool with a JSON object from a file.
    Call {
        #[arg(long, help = "Plugin id")]
        id: String,
        #[arg(long, help = "Tool name declared by the plugin")]
        tool: String,
        #[arg(long, help = "JSON input file; omitted input is {}")]
        input: Option<PathBuf>,
    },
}

fn main() -> ExitCode {
    match run() {
        Ok(code) => code,
        Err(err) => {
            eprintln!("unone: {err:#}");
            ExitCode::from(2)
        }
    }
}

/// A successful export or SDK result, with the warnings its report carries.
fn exported(value: serde_json::Value) -> EngineResult<serde_json::Value> {
    let warnings = font_subset::diagnostics(&value);
    let mut result = EngineResult::success(value);
    result.diagnostics.extend(warnings);
    result
}

fn print_sdk_result(result: Result<serde_json::Value>, json:bool)->Result<ExitCode>{
    match result {
        Ok(value)=>print_result(exported(value),json),
        Err(error)=>print_result(EngineResult::<serde_json::Value>::failure(unone_engine::Diagnostic::error("SDK_OPERATION_FAILED","SDK operation failed",format!("{error:#}"))),json),
    }
}

fn run() -> Result<ExitCode> {
    let cli = Cli::parse();
    match cli.command {
        Command::Sdk { command } => {
            let result=match command {
                SdkCommand::Inspect=>sdk::inspect(cli.sdk.as_deref()),
                SdkCommand::Pack{source_root,runtime,output}=>sdk::pack(&source_root,&runtime,&output),
            };
            print_sdk_result(result,cli.json)
        }
        Command::Export {command:ExportCommand::Platform{target,output,runtime_id,development}} => {
            print_sdk_result(sdk::export(&cli.project,&output,cli.sdk.as_deref(),&target,runtime_id.as_deref(),development),cli.json)
        }
        Command::Export { command: ExportCommand::Bundles { package, startup } } => {
            print_sdk_result(export_bundles::export(&package, &startup), cli.json)
        }
        Command::Export { command: ExportCommand::Diff { from, to } } => {
            let previous = fs::read_to_string(from)?;
            let next = fs::read_to_string(to)?;
            print_sdk_result(unone_engine::export_update::plan(&next, &[&previous]), cli.json)
        }

        Command::Export {
            command:
                ExportCommand::Web {
                    output,
                    runtime,
                    development,
                },
        } => {
            let result = if let Some(root)=cli.sdk.as_deref() {
                sdk::template_root(Some(root)).and_then(|templates| export::web_with_templates(&cli.project,&output,runtime.as_deref(),development,&templates))
            } else { export::web(&cli.project, &output, runtime.as_deref(), development) };
            match result {
                Ok(value) => print_result(exported(value), cli.json),
                Err(error) => print_result(
                    EngineResult::<serde_json::Value>::failure(unone_engine::Diagnostic::error(
                        "EXPORT_FAILED",
                        "Web export failed",
                        format!(
                            "{error:#}. Build the player with scripts/build-web-live.ps1 -Player, correct the reported input, and retry game export web with an empty output directory."
                        ),
                    )),
                    cli.json,
                ),
            }
        }
        Command::Particle { file, frame, seed } => {
            let definition: unone_engine::ParticleDefinition =
                serde_json::from_slice(&fs::read(file)?)?;
            let samples = definition
                .sample(seed, frame, Vec3::default())
                .map_err(|e| anyhow::anyhow!(e))?;
            print_result(EngineResult::success(samples), cli.json)
        }
        Command::Schema { name, output } => {
            let Some(schema) = unone_engine::contract_schema(&name) else {
                return print_result(
                    EngineResult::<serde_json::Value>::failure(unone_engine::Diagnostic::error(
                        "SCHEMA_UNKNOWN",
                        "Unknown schema",
                        format!("Choose one of: {}", unone_engine::SCHEMA_NAMES.join(", ")),
                    )),
                    cli.json,
                );
            };
            if let Some(path) = output {
                fs::write(
                    &path,
                    format!("{}\n", serde_json::to_string_pretty(&schema)?),
                )?;
                print_result(
                    EngineResult::success(serde_json::json!({"schema":name,"output":path})),
                    cli.json,
                )
            } else {
                print_result(EngineResult::success(schema), cli.json)
            }
        }
        Command::Project { command } => match command {
            ProjectCommand::Inspect => print_result(inspect_project(&cli.project), cli.json),
            ProjectCommand::Sync => print_result(sync::sync_project(&cli.project), cli.json),
            ProjectCommand::Preflight {
                target,
                runtime_id,
                development,
            } => print_result(
                prepare::project_preflight(
                    &cli.project,
                    cli.sdk.as_deref(),
                    &target,
                    runtime_id.as_deref(),
                    development,
                ),
                cli.json,
            ),
            ProjectCommand::Prepare {
                target,
                output,
                runtime_id,
                development,
            } => print_result(
                prepare::project_prepare(
                    &cli.project,
                    cli.sdk.as_deref(),
                    &target,
                    &output,
                    runtime_id.as_deref(),
                    development,
                ),
                cli.json,
            ),
            ProjectCommand::Init { name } => {
                print_result(init_project(&cli.project, &name), cli.json)
            }
        },
        Command::Asset { command } => match command {
            AssetCommand::Inspect { strict } => print_result(
                if strict {
                    inspect_assets_strict(&cli.project)
                } else {
                    inspect_assets(&cli.project)
                },
                cli.json,
            ),
            AssetCommand::Describe { id } => {
                print_result(describe_asset(&cli.project, &id), cli.json)
            }
            AssetCommand::Usages { id } => print_result(asset_usages(&cli.project, id.as_deref()), cli.json),
            AssetCommand::Read { id, file, output } => print_result(
                read_asset(&cli.project, &id, file.as_deref(), output.as_deref()),
                cli.json,
            ),
            AssetCommand::Init {
                output,
                id,
                source,
                kind,
                bundle,
                file,
            } => {
                let new_asset = match (id, source) {
                    (None, None) => None,
                    (Some(id), Some(source)) => Some(AssetSpec {
                        id,
                        source,
                        kind,
                        bundle,
                        files: file,
                        encoding: None, import: None,
                    }),
                    (None, Some(_)) => {
                        return print_result(
                            EngineResult::<serde_json::Value>::failure(
                                unone_engine::Diagnostic::error(
                                    "ASSET_INIT_ARGUMENT_INVALID",
                                    "asset init received --source without --id",
                                    "Use --source together with --id. Without an id, asset init only creates an empty manifest.",
                                ),
                            ),
                            cli.json,
                        );
                    }
                    (Some(_), None) => {
                        return print_result(
                            EngineResult::<serde_json::Value>::failure(
                                unone_engine::Diagnostic::error(
                                    "ASSET_INIT_ARGUMENT_INVALID",
                                    "asset init received --id without --source",
                                    "Adding an asset declaration requires both --id and --source.",
                                ),
                            ),
                            cli.json,
                        );
                    }
                };
                print_result(
                    init_asset_manifest(&cli.project, output.as_deref(), new_asset),
                    cli.json,
                )
            }
        },
        Command::Verify => print_result(unone_engine::verify(&cli.project), cli.json),
        Command::Replay { command } => match command {
            ReplayCommand::Describe => print_result(EngineResult::success(diagnostics_replay::describe()), cli.json),
            ReplayCommand::Fingerprint => print_result(diagnostics_replay::fingerprint_result(&cli.project), cli.json),
            ReplayCommand::Scenario { request } => print_result(diagnostics_replay::run(&cli.project, &request), cli.json),
            ReplayCommand::ScenarioWorker { request, output, timeout_ms } => {
                let report = diagnostics_replay::worker(&cli.project, &request, timeout_ms);
                fs::write(output, serde_json::to_vec(&report)?)?;
                Ok(ExitCode::SUCCESS)
            },
            ReplayCommand::Record {
                output,
                frames,
                seed,
                input_sequence,
            } => {
                let sequence = match input_sequence {
                    Some(path) => match read_input_frames(&path) {
                        Ok(sequence) => sequence,
                        Err(diagnostic) => {
                            return print_result(
                                EngineResult::<serde_json::Value>::failure(*diagnostic),
                                cli.json,
                            );
                        }
                    },
                    None => Vec::new(),
                };
                let result = unone_engine::record_run(&cli.project, frames, seed, &sequence);
                let Some(recording) = result.value.as_ref() else {
                    return print_result(result, cli.json);
                };
                let text = match serde_json::to_string(recording) {
                    Ok(text) => text,
                    Err(error) => {
                        return print_result(
                            EngineResult::<serde_json::Value>::failure(
                                unone_engine::Diagnostic::error(
                                    "RECORDING_WRITE_FAILED",
                                    "Could not serialize the recording",
                                    error.to_string(),
                                ),
                            ),
                            cli.json,
                        );
                    }
                };
                if let Some(parent) = output.parent()
                    && !parent.as_os_str().is_empty()
                    && let Err(error) = fs::create_dir_all(parent)
                {
                    return print_result(
                        EngineResult::<serde_json::Value>::failure(
                            unone_engine::Diagnostic::error(
                                "RECORDING_WRITE_FAILED",
                                "Could not create the recording directory",
                                format!("{}: {}", parent.display(), error),
                            ),
                        ),
                        cli.json,
                    );
                }
                if let Err(error) = fs::write(&output, text) {
                    return print_result(
                        EngineResult::<serde_json::Value>::failure(
                            unone_engine::Diagnostic::error(
                                "RECORDING_WRITE_FAILED",
                                "Could not write the recording",
                                format!("{}: {}", output.display(), error),
                            ),
                        ),
                        cli.json,
                    );
                }
                let mut summary = EngineResult::success(serde_json::json!({
                    "output": output.display().to_string(),
                    "frames": recording.frames,
                    "seed": recording.seed,
                    "observation_digest": recording.observation_digest,
                }));
                summary
                    .effects
                    .push(format!("recording written to {}", output.display()));
                print_result(summary, cli.json)
            }
            ReplayCommand::Diff { baseline } => {
                let recording = match unone_engine::read_recording(&baseline) {
                    Ok(recording) => recording,
                    Err(diagnostic) => {
                        return print_result(
                            EngineResult::<serde_json::Value>::failure(*diagnostic),
                            cli.json,
                        );
                    }
                };
                let result = unone_engine::diff_run(&cli.project, &recording);
                if cli.json {
                    return print_result(result, true);
                }
                if let Some(report) = result.value.as_ref() {
                    println!("{}", unone_engine::diff_markdown(report));
                }
                for diagnostic in &result.diagnostics {
                    eprintln!("{}: {}", diagnostic.code, diagnostic.explanation);
                }
                Ok(if result.ok {
                    ExitCode::SUCCESS
                } else {
                    ExitCode::from(1)
                })
            }
        },
        Command::Perf {
            frames,
            seed,
            input_sequence,
        } => {
            let mut runtime = match EngineRuntime::load_with_seed(&cli.project, seed) {
                Ok(runtime) => runtime,
                Err(diagnostic) => {
                    return print_result(
                        EngineResult::<serde_json::Value>::failure(*diagnostic),
                        cli.json,
                    );
                }
            };
            // A profile should measure what a host actually pays, including
            // handing the observation across the boundary. Only this command
            // asks for it, so `run` and `test` stay free of it.
            runtime.measure_serialization(true);
            let run = match input_sequence {
                Some(path) => {
                    let sequence = match fs::read_to_string(&path)
                        .map_err(|error| format!("{}: {}", path.display(), error))
                        .and_then(|text| {
                            serde_json::from_str::<Vec<InputFrame>>(&text)
                                .map_err(|error| format!("{}: {}", path.display(), error))
                        }) {
                        Ok(sequence) => sequence,
                        Err(error) => {
                            return print_result(
                                EngineResult::<serde_json::Value>::failure(
                                    unone_engine::Diagnostic::error(
                                        "INPUT_SEQUENCE_INVALID",
                                        "Could not read the input sequence",
                                        error,
                                    ),
                                ),
                                cli.json,
                            );
                        }
                    };
                    runtime.run_with_input_sequence(frames, seed, &sequence)
                }
                None => runtime.run(frames, seed),
            };
            let Some(report) = run.value.as_ref() else {
                return print_result(run, cli.json);
            };
            // The project's targets: a warning for each one missed, naming where the time goes.
            let review = runtime.performance_review(&report.performance, unone_engine::PerformanceReview::Measure);
            if cli.json {
                let mut result = EngineResult::success(report.performance.clone());
                result.diagnostics = run.diagnostics;
                result.diagnostics.extend(review);
                return print_result(result, true);
            }
            println!(
                "{}",
                unone_engine::performance_markdown(&report.performance)
            );
            if !review.is_empty() {
                println!("## Targets\n");
                for diagnostic in &review {
                    println!("- {}: {}\n  {}", diagnostic.code, diagnostic.summary, diagnostic.explanation);
                    for action in &diagnostic.suggested_actions {
                        println!("  next: {}", action.description);
                    }
                }
            }
            Ok(ExitCode::SUCCESS)
        }
        Command::Ui { command } => match command {
            UiCommand::ImportHtml { args } => {
                let tool = sdk::root(cli.sdk.as_deref())?.join("tools/html-view/cli.mjs");
                anyhow::ensure!(tool.is_file(), "HTML_VIEW_TOOL_MISSING: {}", tool.display());
                let status = std::process::Command::new("node")
                    .arg(&tool)
                    .args(args)
                    .status()
                    .with_context(|| format!("Could not start Node.js for {}", tool.display()))?;
                Ok(ExitCode::from(status.code().and_then(|n| u8::try_from(n).ok()).unwrap_or(1)))
            }
            UiCommand::Preview {
                frames,
                seed,
                input_sequence,
                save_fixture,
                cols,
                rows,
                strict,
                overlap_policy,
            } => {
                let mut runtime = match EngineRuntime::load_ui_preview(&cli.project, seed, save_fixture.as_deref()) {
                    Ok(runtime) => runtime,
                    Err(diagnostic) => {
                        return print_result(
                            EngineResult::<serde_json::Value>::failure(*diagnostic),
                            cli.json,
                        );
                    }
                };
                let run = match input_sequence {
                    Some(path) => {
                        let sequence = match fs::read_to_string(&path)
                            .map_err(|error| format!("{}: {}", path.display(), error))
                            .and_then(|text| {
                                serde_json::from_str::<Vec<InputFrame>>(&text)
                                    .map_err(|error| format!("{}: {}", path.display(), error))
                            }) {
                            Ok(sequence) => sequence,
                            Err(error) => {
                                return print_result(
                                    EngineResult::<serde_json::Value>::failure(
                                        unone_engine::Diagnostic::error(
                                            "INPUT_SEQUENCE_INVALID",
                                            "Could not read the input sequence",
                                            error,
                                        ),
                                    ),
                                    cli.json,
                                );
                            }
                        };
                        runtime.run_with_input_sequence(frames, seed, &sequence)
                    }
                    None => runtime.run(frames, seed),
                };
                if !run.ok {
                    return print_result(run, cli.json);
                }
                let Some(tree) = runtime.observe().presented_ui() else {
                    return print_result(
                        EngineResult::<serde_json::Value>::failure(
                            unone_engine::Diagnostic::error(
                                "UI_TREE_NOT_PUBLISHED",
                                "The game has not published a UI tree",
                                format!(
                                    "After {frames} frames the observation still has no ui; the game must call api.ui.setRoot first."
                                ),
                            ),
                        ),
                        cli.json,
                    );
                };
                let mut report = unone_engine::inspect_layout(&tree, cols, rows);
                if let Some(path)=overlap_policy {
                    let policy:serde_json::Value=serde_json::from_slice(&fs::read(path)?)?;
                    if let Err(error)=unone_engine::apply_overlap_policy(&mut report,&policy) {
                        return print_result(EngineResult::<serde_json::Value>::failure(unone_engine::Diagnostic::error("UI_OVERLAP_POLICY_INVALID","Unsafe or stale overlap policy",error)),cli.json);
                    }
                }
                let findings = report.findings.clone();
                let markdown = unone_engine::layout_markdown(&report);
                let mut result = EngineResult::success(report);
                for finding in &findings {
                    let mut diagnostic = if strict {
                        unone_engine::Diagnostic::error(
                            finding.code.clone(),
                            "The UI layout has structural findings",
                            finding.detail.clone(),
                        )
                    } else {
                        unone_engine::Diagnostic::warning(
                            finding.code.clone(),
                            "The UI layout has structural findings",
                            finding.detail.clone(),
                        )
                    };
                    diagnostic.facts = serde_json::json!({"nodes": finding.nodes});
                    diagnostic
                        .suggested_actions
                        .push(unone_engine::ActionSuggestion {
                            action: "resolve_layout_finding".to_string(),
                            description: finding.resolution.clone(),
                            command: Some("game ui preview --strict".to_string()),
                        });
                    result.diagnostics.push(diagnostic);
                }
                if strict && !findings.is_empty() {
                    result.ok = false;
                }
                if cli.json {
                    return print_result(result, true);
                }
                println!("{markdown}");
                Ok(if result.ok {
                    ExitCode::SUCCESS
                } else {
                    ExitCode::from(1)
                })
            }
        },
        Command::Systems { command } => match command {
            SystemsCommand::List => print_result(inspect_systems(&cli.project), cli.json),
            SystemsCommand::Search { meaning } => {
                let matches = search_systems(&meaning);
                let mut result = EngineResult::success(unone_engine::SystemSearchReport {
                    query: meaning,
                    matches,
                });
                if result
                    .value
                    .as_ref()
                    .is_some_and(|report| report.matches.is_empty())
                {
                    result.diagnostics.push(unone_engine::Diagnostic::warning(
                        "SYSTEM_SEARCH_EMPTY",
                        "No system matched",
                        "Try a different purpose keyword, or run game systems list for the complete list.",
                    ));
                }
                print_result(result, cli.json)
            }
            SystemsCommand::Set { id, enabled } => {
                print_result(set_system(&cli.project, &id, enabled), cli.json)
            }
        },
        Command::Api { command } => match command {
            ApiCommand::Search { meaning } => {
                print_result(api_search_result(&cli.project, &meaning), cli.json)
            }
            ApiCommand::Typings { output, update_script } => {
                if let Some(script) = update_script {
                    return print_result(unone_engine::update_api_typings(&cli.project, &script), cli.json);
                }
                let types = unone_engine::api_typings();
                let Some(path) = output else {
                    if cli.json {
                        return print_result(
                            EngineResult::success(serde_json::json!({"typings": types})),
                            true,
                        );
                    }
                    println!("{types}");
                    return Ok(ExitCode::SUCCESS);
                };
                if let Some(parent) = path.parent()
                    && !parent.as_os_str().is_empty()
                    && let Err(error) = fs::create_dir_all(parent)
                {
                    return print_result(
                        EngineResult::<serde_json::Value>::failure(
                            unone_engine::Diagnostic::error(
                                "API_TYPINGS_WRITE_FAILED",
                                "Could not create the type contract output directory",
                                format!("{}: {}", parent.display(), error),
                            ),
                        ),
                        cli.json,
                    );
                }
                let write_result = fs::OpenOptions::new().write(true).create_new(true).open(&path)
                    .and_then(|mut file| file.write_all(types.as_bytes()));
                if let Err(error) = write_result {
                    return print_result(
                        EngineResult::<serde_json::Value>::failure(
                            unone_engine::Diagnostic::error(
                                if error.kind() == std::io::ErrorKind::AlreadyExists { "API_TYPINGS_OUTPUT_EXISTS" } else { "API_TYPINGS_WRITE_FAILED" },
                                "Could not write the type contract",
                                format!("{}: {}. Output must be a new file; use --update-script to refresh a marked game script without replacing gameplay.", path.display(), error),
                            ),
                        ),
                        cli.json,
                    );
                }
                let mut result = EngineResult::success(serde_json::json!({
                    "output": path.display().to_string(),
                    "bytes": types.len(),
                }));
                result.effects.push(format!(
                    "engine type contract written to {}",
                    path.display()
                ));
                print_result(result, cli.json)
            }
            ApiCommand::Describe { name } => match api_describe(&name) {
                Some(descriptor) => print_result(EngineResult::success(descriptor), cli.json),
                None => print_result(
                    EngineResult::<serde_json::Value>::failure(unone_engine::Diagnostic::error(
                        "API_NOT_FOUND",
                        "No such Engine API",
                        format!(
                            "The public API has no '{}'; run game api search <meaning> to see available capabilities.",
                            name
                        ),
                    )),
                    cli.json,
                ),
            },
        },
        Command::Platform { command } => match command {
            PlatformCommand::Capabilities => {
                print_result(unone_engine::platform_capabilities(), cli.json)
            }
            PlatformCommand::Snapshot => {
                print_result(capabilities::snapshot(&cli.project), cli.json)
            }
        },
        Command::Check { types } => {
            let result = if types {
                EngineRuntime::check_with_types(&cli.project)
            } else {
                EngineRuntime::check(&cli.project)
            };
            print_result(result, cli.json)
        }
        Command::Run {
            frames,
            seed,
            action,
            input_sequence,
        } => {
            let mut runtime = match EngineRuntime::load_with_seed(&cli.project, seed) {
                Ok(runtime) => runtime,
                Err(diagnostic) => {
                    return print_result(
                        EngineResult::<serde_json::Value>::failure(*diagnostic),
                        cli.json,
                    );
                }
            };
            if let Some(path) = input_sequence {
                let text = match fs::read_to_string(&path) {
                    Ok(text) => text,
                    Err(error) => {
                        return print_result(
                            EngineResult::<serde_json::Value>::failure(
                                unone_engine::Diagnostic::error(
                                    "INPUT_SEQUENCE_READ_FAILED",
                                    "Could not read the input sequence",
                                    format!("{}: {}", path.display(), error),
                                ),
                            ),
                            cli.json,
                        );
                    }
                };
                let sequence: Vec<InputFrame> = match serde_json::from_str(&text) {
                    Ok(sequence) => sequence,
                    Err(error) => {
                        return print_result(
                            EngineResult::<serde_json::Value>::failure(
                                unone_engine::Diagnostic::error(
                                    "INPUT_SEQUENCE_INVALID",
                                    "The input sequence is not a valid JSON array of input frames",
                                    format!("{}: {}", path.display(), error),
                                ),
                            ),
                            cli.json,
                        );
                    }
                };
                let result = runtime.run_with_input_sequence(frames, seed, &sequence);
                print_result(runtime.reviewed(result), cli.json)
            } else {
                if let Some(action) = action {
                    runtime.set_input(action, true);
                }
                let result = runtime.run(frames, seed);
                print_result(runtime.reviewed(result), cli.json)
            }
        }
        Command::Test { filter, shard, jobs, list, file, rollback } => {
            // A worker of --jobs (given --file) leaves the times and the memory to the run that started it.
            let worker = !file.is_empty();
            let selection = unone_engine::TestSelection { filters: filter, files: file, shard, rollback };
            if list {
                return print_result(EngineRuntime::list_tests(&cli.project, &selection), cli.json);
            }
            let jobs = test_runs::workers(jobs);
            let result = if jobs > 1 {
                test_runs::run(&cli.project, cli.sdk.as_deref(), &selection, jobs)
            } else if worker {
                EngineRuntime::run_tests_with(&cli.project, &selection)
            } else {
                test_runs::run_here(&cli.project, &selection)
            };
            let passed = result.ok
                && result
                    .value
                    .as_ref()
                    .map(|report| report.passed)
                    .unwrap_or(false);
            let code = print_result(result, cli.json)?;
            Ok(if passed { code } else { ExitCode::from(1) })
        }
        Command::Observe => {
            let runtime = match EngineRuntime::load(&cli.project) {
                Ok(runtime) => runtime,
                Err(diagnostic) => {
                    return print_result(
                        EngineResult::<serde_json::Value>::failure(*diagnostic),
                        cli.json,
                    );
                }
            };
            print_result(EngineResult::success(runtime.observe()), cli.json)
        }
        Command::Preview { watch, tools_port } => preview::run(&cli.project, watch, tools_port),
        Command::Bundle { command } => {
            if let BundleCommand::Pack { output } = command {
                return print_result(pack_project(&cli.project, output.as_deref()), cli.json);
            }
            let manager = match BundleManager::from_project(&cli.project) {
                Ok(manager) => manager,
                Err(diagnostic) => {
                    return print_result(
                        EngineResult::<serde_json::Value>::failure(*diagnostic),
                        cli.json,
                    );
                }
            };
            match command {
                BundleCommand::Pack { .. } => unreachable!("bundle pack was handled above"),
                BundleCommand::Inspect => print_result(manager.inspect(), cli.json),
                BundleCommand::Install { id, all } => {
                    print_result(manager.install_selected(id.as_deref(), all), cli.json)
                }
            }
        }
        Command::Find { need, offline, limit } => {
            print_result(find::find(&cli.project, &need, limit, find::Marketplace::from_env(offline)), cli.json)
        }
        Command::Plugin { command } => match command {
            PluginCommand::List => print_result(plugins::list(&cli.project), cli.json),
            PluginCommand::Inspect { id } => {
                print_result(plugins::inspect(&cli.project, &id), cli.json)
            }
            PluginCommand::Test { id } => print_result(plugins::test(&cli.project, &id), cli.json),
            PluginCommand::Call { id, tool, input } => {
                let input = match input {
                    Some(path) => match fs::read_to_string(&path)
                        .map_err(|error| format!("{}: {}", path.display(), error))
                        .and_then(|text| {
                            serde_json::from_str::<serde_json::Value>(&text)
                                .map_err(|error| format!("{}: {}", path.display(), error))
                        }) {
                        Ok(value) => value,
                        Err(error) => {
                            return print_result(
                                EngineResult::<serde_json::Value>::failure(
                                    unone_engine::Diagnostic::error(
                                        "PLUGIN_INPUT_INVALID",
                                        "The plugin input is not valid JSON",
                                        error,
                                    ),
                                ),
                                cli.json,
                            );
                        }
                    },
                    None => serde_json::json!({}),
                };
                print_result(plugins::call(&cli.project, &id, &tool, input), cli.json)
            }
        },
        Command::Mcp => mcp::serve(&cli.project),
        Command::Session { schema } => session::serve(&cli.project, schema),
    }
}

/// `K/N` with 1 <= K <= N.
fn parse_shard(text: &str) -> std::result::Result<(usize, usize), String> {
    let (k, n) = text.split_once('/').ok_or_else(|| format!("'{text}' is not K/N, for example 2/4"))?;
    let k: usize = k.trim().parse().map_err(|_| format!("'{text}': K is not a whole number"))?;
    let n: usize = n.trim().parse().map_err(|_| format!("'{text}': N is not a whole number"))?;
    if k == 0 || k > n {
        return Err(format!("'{text}': give 1 <= K <= N"));
    }
    Ok((k, n))
}

fn print_result<T: serde::Serialize>(result: EngineResult<T>, json: bool) -> Result<ExitCode> {
    if json {
        println!("{}", unone_engine::pretty_json(&result)?);
    } else if result.ok {
        if let Some(value) = result.value {
            println!("{}", unone_engine::pretty_json(&value)?);
        }
        for diagnostic in result.diagnostics {
            eprintln!(
                "[{:?}] {}: {}",
                diagnostic.severity, diagnostic.code, diagnostic.summary
            );
        }
    } else {
        for diagnostic in &result.diagnostics {
            eprintln!(
                "[{:?}] {}: {}\n{}",
                diagnostic.severity, diagnostic.code, diagnostic.summary, diagnostic.explanation
            );
        }
    }
    Ok(if result.ok {
        ExitCode::SUCCESS
    } else {
        ExitCode::from(1)
    })
}

/// Read a per-frame input sequence file.
fn read_input_frames(path: &Path) -> Result<Vec<InputFrame>, Box<unone_engine::Diagnostic>> {
    fs::read_to_string(path)
        .map_err(|error| format!("{}: {}", path.display(), error))
        .and_then(|text| {
            serde_json::from_str::<Vec<InputFrame>>(&text)
                .map_err(|error| format!("{}: {}", path.display(), error))
        })
        .map_err(|error| {
            Box::new(unone_engine::Diagnostic::error(
                "INPUT_SEQUENCE_INVALID",
                "Could not read the input sequence",
                error,
            ))
        })
}

#[cfg(test)]
mod tests {
    use super::{BundleCommand, Cli, Command};
    use clap::Parser;

    fn install_selection(args: &[&str]) -> (Option<String>, bool) {
        let mut argv = vec!["game"];
        argv.extend_from_slice(args);
        let cli = Cli::try_parse_from(argv).expect("bundle install arguments should parse");
        match cli.command {
            Command::Bundle {
                command: BundleCommand::Install { id, all },
            } => (id, all),
            _ => panic!("expected bundle install command"),
        }
    }

    #[test]
    fn bundle_install_cli_preserves_all_selection_shapes_for_core() {
        assert_eq!(
            install_selection(&["bundle", "install", "content"]),
            (Some("content".to_string()), false)
        );
        assert_eq!(
            install_selection(&["bundle", "install", "content", "--all"]),
            (Some("content".to_string()), true)
        );
        assert_eq!(
            install_selection(&["bundle", "install", "--all"]),
            (None, true)
        );
        assert_eq!(install_selection(&["bundle", "install"]), (None, false));
    }
}
