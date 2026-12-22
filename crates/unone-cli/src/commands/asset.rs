//! `game asset`: the game-owned asset manifest and the active bundle's bytes.
use std::{path::PathBuf, process::ExitCode};

use anyhow::Result;
use clap::Subcommand;

use super::{Globals, print_failure, print_result};
use unone_engine::{AssetSpec, asset_usages, describe_asset, init_asset_manifest, inspect_assets, inspect_assets_strict, read_asset};

#[derive(Debug, Subcommand)]
pub(crate) enum AssetCommand {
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
        #[arg(long, help = "Read one declared companion file instead of the asset source")]
        file: Option<String>,
        #[arg(long, help = "Write the verified asset bytes to this path")]
        output: Option<PathBuf>,
    },
    /// Convert PNG images to KTX2 textures that take a quarter of the GPU memory in the Web player.
    ///
    /// Reports each file's size, its GPU memory against an uncompressed upload, and how
    /// close it decodes to the source (PSNR), so the project can choose which images to
    /// convert. Declare a converted image with a .ktx2 source; see docs/ktx2-textures.md.
    Ktx2 {
        #[arg(required = true, help = "PNG files to convert")]
        inputs: Vec<PathBuf>,
        #[arg(long, help = "Output file for a single input")]
        output: Option<PathBuf>,
        #[arg(long, help = "Directory that receives <name>.ktx2 for each input")]
        output_dir: Option<PathBuf>,
        #[arg(long, value_enum, default_value = "uastc")]
        mode: crate::ktx2::Ktx2Mode,
        #[arg(long, default_value_t = 75, help = "1 (smallest) to 100 (closest to the source)")]
        quality: u8,
        #[arg(long, default_value_t = 2, help = "0 (fastest) to 10 (slowest, slightly smaller)")]
        effort: u8,
        #[arg(long, help = "The image holds data such as masks or normals, not sRGB colour")]
        linear: bool,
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
        #[arg(long, help = "Companion project-relative sources this asset needs, such as a Spine atlas")]
        file: Vec<String>,
    },
}

pub(crate) fn run(globals: &Globals, command: AssetCommand) -> Result<ExitCode> {
    match command {
        AssetCommand::Inspect { strict } => {
            print_result(if strict { inspect_assets_strict(&globals.project) } else { inspect_assets(&globals.project) }, globals.json)
        }
        AssetCommand::Describe { id } => print_result(describe_asset(&globals.project, &id), globals.json),
        AssetCommand::Usages { id } => print_result(asset_usages(&globals.project, id.as_deref()), globals.json),
        AssetCommand::Read { id, file, output } => {
            print_result(read_asset(&globals.project, &id, file.as_deref(), output.as_deref()), globals.json)
        }
        AssetCommand::Ktx2 { inputs, output, output_dir, mode, quality, effort, linear } => print_result(
            crate::ktx2::run(crate::ktx2::Ktx2Request { inputs, output, output_dir, mode, quality, effort, linear }),
            globals.json,
        ),
        AssetCommand::Init { output, id, source, kind, bundle, file } => {
            let new_asset = match (id, source) {
                (None, None) => None,
                (Some(id), Some(source)) => Some(AssetSpec { id, source, kind, bundle, files: file, encoding: None, import: None }),
                (None, Some(_)) => {
                    return print_failure(
                        unone_engine::Diagnostic::error(
                            "ASSET_INIT_ARGUMENT_INVALID",
                            "asset init received --source without --id",
                            "Use --source together with --id. Without an id, asset init only creates an empty manifest.",
                        ),
                        globals.json,
                    );
                }
                (Some(_), None) => {
                    return print_failure(
                        unone_engine::Diagnostic::error(
                            "ASSET_INIT_ARGUMENT_INVALID",
                            "asset init received --id without --source",
                            "Adding an asset declaration requires both --id and --source.",
                        ),
                        globals.json,
                    );
                }
            };
            print_result(init_asset_manifest(&globals.project, output.as_deref(), new_asset), globals.json)
        }
    }
}
