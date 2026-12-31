use std::{path::PathBuf, process::ExitCode};

use anyhow::Result;
use clap::{Parser, Subcommand};

/// An error `project prepare` reports under its code: `coded!("CODE")` reads
/// `CODE`, and `coded!("CODE", "detail {x}", ...)` reads `CODE: detail ...`.
/// Use it with `bail!`, `ensure!` and `with_context` as a message.
macro_rules! coded {
    ($code:literal $(,)?) => {
        unone_engine::CodedError::bare($code)
    };
    ($code:literal, $($detail:tt)+) => {
        unone_engine::CodedError::new($code, format_args!($($detail)+))
    };
}

mod capabilities;
mod commands;
mod diagnostics_replay;
mod export;
mod export_bundles;
mod find;
mod font_subset;
mod hosts;
mod ktx2;
mod marketplace;
mod mcp;
mod modules;
mod plugins;
mod prepare;
mod preview;
mod sdk;
mod session;
mod sound_length;
mod sync;
mod test_memory;
mod test_runs;
mod truetype_subset;
#[cfg(test)]
mod ui_preview_tests;
mod web_dependencies;

use commands::{
    Globals, api::ApiCommand, asset::AssetCommand, bundle::BundleCommand, export::ExportCommand, platform::PlatformCommand,
    plugin::PluginCommand, print_result, project::ProjectCommand, replay::ReplayCommand, sdk::SdkCommand, systems::SystemsCommand,
    ui::UiCommand,
};

#[derive(Debug, Parser)]
#[command(name = "game", version, about = "Unone AI-native game developer CLI")]
struct Cli {
    /// Portable SDK root (otherwise environment or executable-relative discovery).
    #[arg(long, global = true)]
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
    /// Inspect the portable SDK: its players, targets and file hashes.
    Sdk {
        #[command(subcommand)]
        command: SdkCommand,
    },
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
    /// Create, inspect, check and prepare a game project for release.
    Project {
        #[command(subcommand)]
        command: ProjectCommand,
    },
    /// Inspect declared assets: missing files, image weight, which images load late, where each is used.
    Asset {
        #[command(subcommand)]
        command: AssetCommand,
    },
    /// Search and describe the Luau engine API, and write its type declarations.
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
    /// What each platform, renderer and runtime supports.
    Platform {
        #[command(subcommand)]
        command: PlatformCommand,
    },
    /// Compile the project's scripts and check the entry points, without running the game.
    Check {
        #[arg(long, help = "Also run the official luau-analyze tool")]
        types: bool,
    },
    /// Run the game headless for a number of frames and report the final world.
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
    /// Load the game and report the world after Game.start.
    Observe,
    /// Open the game in a native window, optionally reloading its script on change.
    Preview {
        #[arg(long, help = "Reload the entry Luau script when its file changes")]
        watch: bool,
        #[arg(long, default_value_t = 8190, help = "Loopback companion panel/API port for this native runtime")]
        tools_port: u16,
    },
    /// Verified local content generations for tools and the native player (uncompressed; not a Web download format).
    Bundle {
        #[command(subcommand)]
        command: BundleCommand,
    },
    /// Discover and call optional AI-facing plugins.
    Plugin {
        #[command(subcommand)]
        command: PluginCommand,
    },
    /// Before writing new code, find an engine API, render pass, system, official package, command, guide, local plugin or marketplace plugin that already does it.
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
        #[arg(long, help = "Print the request JSON schema instead of starting a session transport")]
        schema: bool,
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

fn run() -> Result<ExitCode> {
    let Cli { sdk, project, json, command } = Cli::parse();
    let globals = &Globals { sdk, project, json };
    match command {
        Command::Sdk { command } => commands::sdk::run(globals, command),
        Command::Export { command } => commands::export::run(globals, command),
        Command::Particle { file, frame, seed } => commands::play::particle(globals, file, frame, seed),
        Command::Schema { name, output } => commands::schema::run(globals, name, output),
        Command::Project { command } => commands::project::run(globals, command),
        Command::Asset { command } => commands::asset::run(globals, command),
        Command::Verify => print_result(unone_engine::verify(&globals.project), globals.json),
        Command::Replay { command } => commands::replay::run(globals, command),
        Command::Perf { frames, seed, input_sequence } => commands::play::perf(globals, frames, seed, input_sequence),
        Command::Ui { command } => commands::ui::run(globals, command),
        Command::Systems { command } => commands::systems::run(globals, command),
        Command::Api { command } => commands::api::run(globals, command),
        Command::Platform { command } => commands::platform::run(globals, command),
        Command::Check { types } => commands::play::check(globals, types),
        Command::Run { frames, seed, action, input_sequence } => commands::play::run(globals, frames, seed, action, input_sequence),
        Command::Test { filter, shard, jobs, list, file, rollback } => {
            let selection = unone_engine::TestSelection { filters: filter, files: file, shard, rollback };
            commands::play::test(globals, selection, jobs, list)
        }
        Command::Observe => commands::play::observe(globals),
        Command::Preview { watch, tools_port } => preview::run(&globals.project, watch, tools_port),
        Command::Bundle { command } => commands::bundle::run(globals, command),
        Command::Find { need, offline, limit } => {
            print_result(find::find(&globals.project, &need, limit, find::Marketplace::from_env(offline)), globals.json)
        }
        Command::Plugin { command } => commands::plugin::run(globals, command),
        Command::Mcp => mcp::serve(&globals.project),
        Command::Session { schema } => session::serve(&globals.project, schema),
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

#[cfg(test)]
mod tests {
    use super::{BundleCommand, Cli, Command};
    use clap::Parser;

    fn install_selection(args: &[&str]) -> (Option<String>, bool) {
        let mut argv = vec!["game"];
        argv.extend_from_slice(args);
        let cli = Cli::try_parse_from(argv).expect("bundle install arguments should parse");
        match cli.command {
            Command::Bundle { command: BundleCommand::Install { id, all } } => (id, all),
            _ => panic!("expected bundle install command"),
        }
    }

    #[test]
    fn bundle_install_cli_preserves_all_selection_shapes_for_core() {
        assert_eq!(install_selection(&["bundle", "install", "content"]), (Some("content".to_string()), false));
        assert_eq!(install_selection(&["bundle", "install", "content", "--all"]), (Some("content".to_string()), true));
        assert_eq!(install_selection(&["bundle", "install", "--all"]), (None, true));
        assert_eq!(install_selection(&["bundle", "install"]), (None, false));
    }
}
