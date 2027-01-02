mod application;
mod shared;
pub use shared::{Shared, pretty_json};
pub mod export_update;
mod network;
pub use application::set_host_presenting;
pub use application::{ApplicationState, EscapeBehavior};
pub use network::{NETWORK_MAX_TEXT, NetworkCommand};
mod script_bytecode;
#[cfg(feature = "dev-tools")]
mod script_data;
#[cfg(feature = "dev-tools")]
pub use script_data::string_literal_texts;
#[cfg(feature = "dev-tools")]
mod input_actions;
mod suggest;
pub use script_bytecode::{
    BytecodeEncoding, MAX_SCRIPT_BYTECODE_BYTES, SCRIPT_BYTECODE_DATA_ID, SCRIPT_MODULE_BYTECODE_DATA_ID, ScriptBytecode,
    ScriptBytecodeDecl, ScriptModuleBytecode, ScriptModuleBytecodeDecl, compile_production_modules, compile_production_script,
    encode_bytecode, script_bytecode_format,
};
mod shader;
mod sprite_resources;
pub use sprite_resources::{
    AssetCatalogEntry, MAX_PRESENTATION_RECEIPTS, MAX_SPRITE_RESOURCE_BYTES, MAX_SPRITE_RESOURCES, PresentationResourceInput,
    SpriteAppearance, SpriteAppearanceMetadata, SpriteAppearanceReceipt, SpriteResourcePlan, SpriteResourcePlanUpdate,
    SpriteResourceReceipt, SpriteResourceState, SpriteSubmissionState,
};
/// Backend-independent packed geometry batches and reference query semantics.
pub mod spatial;
pub use shader::{
    MeshLook, ScenePicture, ShaderAttribute, ShaderInterpolation, ShaderLook, ShaderMaterialDefinition, ShaderSampler, ShaderSamplerType,
    ShaderTextureSource, ShaderUniform, ShaderVarying,
};
mod lua;
mod mesh;
pub use mesh::{MeshAsset, MeshLod, validate_mesh_geometry};
mod blend;
mod data_texture;
mod geometry3d;
mod heightfield;
pub use blend::Geometry3DBlend;
pub use data_texture::{
    DataTexture, DataTextureFormat, DataTextureRegion, MAX_DATA_TEXTURE_BYTES, MAX_DATA_TEXTURE_SIZE, MAX_DATA_TEXTURES,
    MAX_WORLD_DATA_TEXTURE_BYTES,
};
pub use geometry3d::{
    GEOMETRY3D_ATTRIBUTE_FORMAT, GEOMETRY3D_BILLBOARD_FORMAT, GEOMETRY3D_BILLBOARD_VERTEX_BYTES, GEOMETRY3D_FORMAT,
    GEOMETRY3D_INSTANCE_BYTES, GEOMETRY3D_INSTANCE_FORMAT, GEOMETRY3D_VERTEX_BYTES, Geometry3D, Geometry3DAddress, Geometry3DBillboard,
    Geometry3DBounds, Geometry3DContent, Geometry3DFilter, Geometry3DInstances, Geometry3DLevel, Geometry3DMaterial, Geometry3DPlacement,
    MAX_GEOMETRY3D_INDICES, MAX_GEOMETRY3D_INSTANCES, MAX_GEOMETRY3D_LEVELS, MAX_GEOMETRY3D_MESHES, MAX_GEOMETRY3D_VERTEX_BYTES,
    MAX_GEOMETRY3D_VERTICES,
};
pub mod batch;
pub mod picture;
pub mod sight;
pub use heightfield::{Heightfield, HeightfieldDefinition, HeightfieldPatch};
mod projected;
pub use projected::{
    PROJECTED_FORMAT, ProjectedAddressMode, ProjectedAlphaCompare, ProjectedBatch, ProjectedBlend, ProjectedColorMode, ProjectedFilter,
    ProjectedSamplingSpace, ProjectedScissor, ProjectedViewport,
};
mod physical_input;
mod physical_input_session;
mod projected_frame;
pub use physical_input::{PhysicalBatch, PhysicalEvent, PhysicalReceipt};
pub use projected_frame::{PROJECTED_FRAME_GOURAUD_PROFILE, PROJECTED_FRAME_PROFILE, ProjectedFrame, ProjectedFrameDraw};
mod projected_frame_material;
pub use projected_frame_material::*;
/// Every name in the API index, one per line, for hosts built without the index itself.
pub const API_NAMES: &str = include_str!("api/names.txt");
#[cfg(feature = "dev-tools")]
mod api;
#[cfg(feature = "dev-tools")]
mod api_typing_authoring;
#[cfg(feature = "dev-tools")]
mod asset;
#[cfg(feature = "dev-tools")]
mod asset_manifest;
#[cfg(feature = "dev-tools")]
mod asset_usage;
#[cfg(feature = "dev-tools")]
mod asset_workflow;
mod audio;
mod data_assets;
mod lighting;
pub mod material;
mod render_pipeline;
pub use data_assets::{BUILTIN_DATA_LOADERS, DataAssetDecl, DataAssetReceipt, DataFile, FILE_ARRIVING};
pub use lighting::{
    AmbientLight, Environment, HemisphereLight, Lighting, MAX_POINT_LIGHTS, PointLight, SHADOW_MAP_SIZES, Shadows, SunLight,
};
pub use material::Material;
pub use render_pipeline::{BUILTIN_RENDER_PASSES, RENDER_PASS_GUIDE, RenderParam, RenderPass, RenderPassGuide, RenderPipeline};
#[cfg(feature = "physics2d")]
mod broadphase;
#[cfg(feature = "dev-tools")]
mod bundle;
#[cfg(feature = "dev-tools")]
mod developer;
mod diagnostics;
mod execution;
pub use execution::{ExecutionMode, execution_mode};
#[cfg(feature = "dev-tools")]
mod diff;
mod host;
mod instances3d;
#[cfg(feature = "dev-tools")]
mod layout;
mod performance;
mod performance_targets;
#[cfg(feature = "physics3d")]
mod physics3d;
mod platform;
mod project;
#[cfg(feature = "dev-tools")]
mod project_files;
mod project_paths;
mod rigid3d;
mod runtime;
mod runtime_packages;
#[cfg(feature = "dev-tools")]
mod ui_preview_fixture;
#[cfg(feature = "dev-tools")]
pub use import::nodes::{ImportNodeDefinition, ImportPortType, ImportValue, describe_import_nodes, run_import_node};
#[cfg(feature = "preview-tools")]
pub use runtime::{DebugControl, DebugTab, PreviewRequest};
#[cfg(feature = "dev-tools")]
pub use runtime_packages::runtime_package_files;
pub use runtime_packages::{compiled_runtime_packages, runtime_package_manifests};
#[cfg(feature = "dev-tools")]
mod flac;
#[cfg(feature = "dev-tools")]
mod import;
#[cfg(feature = "dev-tools")]
mod mp3;
#[cfg(feature = "dev-tools")]
pub use import::{ImportReport, prepare_imports};
mod scene;
#[cfg(feature = "dev-tools")]
mod schema;
mod systems;
mod ui;
mod ui_cursor;
mod values;
pub use ui::{UiImageBatchDefinition, UiImageBatchResource, UiImageTransform, UiPublishError, UiRejection, UiRepair};
pub use ui_cursor::{CursorFilter, UiCursor};
mod coded_error;
pub use coded_error::CodedError;
mod error_policy;
pub use error_policy::{ErrorPolicy, RecoveredErrors, ScriptErrorPolicy, ScriptErrorRecord, UiCapacityPolicy};
mod startup_theme;
pub use startup_theme::{STARTUP_DARK, StartupTheme, hex_color, parse_hex_color};
mod windows_gpu_memory;
pub use windows_gpu_memory::WindowsGpuMemory;
mod image_groups;
pub use image_groups::{
    IMAGE_PLAN_FILE, ImageGroupPlanUpdate, ImageGroupReceipt, ImageGroupRequest, ImageGroupState, ImagePreloadDeclarations,
    MAX_IMAGE_GROUP_NAME_BYTES, MAX_IMAGE_GROUPS,
};
#[cfg(feature = "dev-tools")]
pub use image_groups::{image_group_names, image_preload_declarations};
mod observation_fields;
#[cfg(feature = "dev-tools")]
mod verify;
mod world;
#[cfg(feature = "dev-tools")]
mod world_edits;
pub use observation_fields::ObservationFields;
mod observation_scope;
pub use observation_scope::{ObservationKeys, host_observation_keys, set_host_observation_keys};

#[cfg(feature = "dev-tools")]
pub use api::{
    ApiDescriptor, ApiParameter, ApiSearchAction, ApiSearchReport, api_search_result, api_typings_block, describe as api_describe,
    search as api_search, typings as api_typings, used_by as api_used_by,
};
#[cfg(feature = "dev-tools")]
pub use api_typing_authoring::{ApiTypingsUpdateReport, update_api_typings};
#[cfg(feature = "dev-tools")]
pub use asset::{
    AssetInitReport, AssetInspectBlocker, AssetInspectReport, AssetReadReport, ImageReport, ImageWeight, ResolvedAssetBytes,
    data_asset_decl, init_asset_manifest, inspect as inspect_assets, inspect_strict as inspect_assets_strict, read as read_asset,
    resolve_asset_bytes,
};
#[cfg(feature = "dev-tools")]
pub use asset_manifest::{
    AssetCompanion, AssetEncoding, AssetImport, AssetManifest, AssetReference, AssetSpec, SUPPORTED_ASSET_KINDS, StaticReferenceScope,
    manifest as load_asset_manifest,
};
#[cfg(feature = "dev-tools")]
pub use asset_usage::{AssetUsageFile, AssetUsageIndex, AssetUsageReference, AssetUsageScope, asset_usages};
#[cfg(feature = "dev-tools")]
pub use asset_workflow::{
    AssetActiveFileReport, AssetActiveReport, AssetAuthoringFileReport, AssetAuthoringReport, AssetDescribeReference, AssetDescribeReport,
    AssetPublicationReport, AssetReferenceScope, AssetWorkflowAction, describe_asset,
};
pub use audio::{
    AudioBus, AudioCategory, AudioConfig, AudioEvent, AudioEventKind, AudioLoop, AudioOptions, AudioPhase, IMPLEMENTED_AUDIO_RULES,
    MAX_LIVE_AUDIO_LOOPS,
};
#[cfg(feature = "dev-tools")]
pub use bundle::{
    ASSET_ARCHIVE_VERSION, AssetArchiveEntry, BundleFetcher, BundleManager, BundleManifest, BundlePackReport, BundleReport, BundleSpec,
    BundleVerification, BundleVerifier, build_bundle_archive, pack_project, read_asset_from_archive,
};
#[cfg(feature = "dev-tools")]
pub use developer::{DeveloperProtocol, DeveloperRequest, DeveloperSession};
pub use diagnostics::{
    ActionSuggestion, Diagnostic, DiagnosticSeverity, EngineDiagnostic, EngineDiagnosticContext, EngineDiagnosticRecovery, EngineResult,
    SourceLocation,
};
#[cfg(feature = "dev-tools")]
pub use diff::{
    DiffReport, FieldDifference, RecordedFrame, Recording, diff as diff_run, read_recording, record as record_run,
    to_markdown as diff_markdown,
};
pub use host::{HostInputState, HostProject, host_error, parse_input_frame};
#[cfg(feature = "dev-tools")]
pub use layout::{
    DEFAULT_LAYOUT_COLS, DEFAULT_LAYOUT_ROWS, LayoutBackgroundEvidence, LayoutFinding, LayoutNode, LayoutReport, LayoutWorldLabelEvidence,
    apply_overlap_policy, draw as draw_layout, inspect as inspect_layout, to_markdown as layout_markdown,
};
pub use performance::{
    CounterTotal, FrameCounts, FrameSpan, MAX_FRAME_SPANS, MAX_PROFILE_MARKS, MAX_SLOWEST_FRAMES, PerformanceReport, PhaseCost,
    PresentationChurn, ProfileMark, ProfileMarksUpdate, SlowestFrame, SpanCost, StartupCost, UiChurnGroup, UiChurnReport,
    to_markdown as performance_markdown,
};
pub use performance_targets::{
    DEFAULT_MEASURED_FRAMES, MIN_COMPARED_FRAMES, PerformanceTargets, Review as PerformanceReview, missed as performance_targets_missed,
    review as review_performance,
};
pub use platform::{PlatformCapabilities, capabilities as platform_capabilities};
pub use project::{
    AnimationAssertion, AudioAssertion, EffectsAssertion, GAMEPAD_BUTTONS, GAMEPAD_SLOTS, GamepadInput, ImportConfig, ImportRoot,
    ImporterSpec, InputFrame, ObservationAssertion, PointerInput, ProjectConfig, ProjectFileStatus, ProjectInitAction, ProjectInitFile,
    ProjectInitReport, ProjectInspectReport, SliderInteraction, SliderPhase, TestAssertion, TestSpec, TextInputInteraction, TextInputPhase,
    UiAssertion, UiPreviewSpec, Visibility,
};
pub use project::{AspectMode, DisplayConfig, PixelUnit};
pub use project::{HOST_DATA_MAX_BYTES, HOST_DATA_MAX_CHANNELS, valid_host_data_channel};
pub use runtime::{
    CheckReport, Checkpoint, DataHost, EngineRuntime, HostTimeReading, JobsHost, MAX_SCRIPT_MODULES, ProfileMarks, RunReport, ScriptHeap,
    ScriptModuleSources, SourceProject, SpatialHost, SpatialTask, TestCaseReport, TestFailure, TestSuiteReport, TypeCheckReport,
    encode_observation, observation_digest,
};
#[cfg(feature = "dev-tools")]
pub use runtime::{ReplayAdapter, SelectedTest, TestSelection, read_script_modules, test_suite_diagnostics};
pub use scene::{
    AnimationData, Camera2DData, Camera3DData, CameraHandedness, CameraRect, Mesh3DData, PhysicsSettings, RigidBody2DData, RigidBodyType,
    SceneFile, SpriteAnimationData, SpriteData, SpriteSheet, parse_scene_fragment,
};
#[cfg(feature = "dev-tools")]
pub use schema::{SCHEMA_NAMES, contract_schema, developer_request_schema};
pub use systems::{
    SystemDescriptor, SystemReport, SystemSearchReport, SystemSetReport, SystemSettings, SystemState, SystemStatus, compiled_systems,
    describe as describe_system, search as search_systems,
};
pub use ui::{
    UI_DESIGN_HEIGHT, UI_DESIGN_WIDTH, UiBackgroundScope, UiBudget, UiImageFit, UiImageQuad, UiInsets, UiNode, UiRect, UiScroll, UiSlice,
    UiSliderAxis, UiSliderDrag, UiStyle, UiTextAlign, UiTextOverflow, UiTextShadow, UiTextWrap, UiTree, UiUsage, UiVerticalAlign,
    ui_contract,
};
#[cfg(feature = "dev-tools")]
pub use ui_preview_fixture::load_ui_preview;
pub use values::{MAX_PRESENTATION_INTEGER, Transform2DData, Transform3DData, Vec2, Vec3};
#[cfg(feature = "dev-tools")]
pub use verify::{DEFAULT_VERIFY_STEPS, StepStatus, VERIFY_STEPS, VerifyReport, VerifyStep, check_layouts, verify};
pub use world::{AnimationSnapshot, Contact, EffectInstance, EntitySnapshot, RigidBodySnapshot, WorldSnapshot};
#[cfg(feature = "dev-tools")]
pub use world_edits::{Change, EnactOperation, Selector};

#[cfg(feature = "dev-tools")]
pub use project_files::{init as init_project, inspect as inspect_project};
pub use project_paths::ProjectPaths;
#[cfg(feature = "dev-tools")]
pub use systems::{inspect as inspect_systems, set as set_system};

/// Player binaries assert this is false at compile time.
pub const DEV_TOOLS_ENABLED: bool = cfg!(feature = "dev-tools");

pub mod fx;
pub use fx::{FxKind, FxSettings};

pub mod tween;

mod particle;
pub use particle::{
    ParticleDefinition, ParticleEasing, ParticleEmissionShape, ParticleEmitter, ParticleLayer, ParticleLimits, ParticleSnapshot,
    ParticleSpriteShape, ParticleVelocityMode,
};

mod canonical_hash;
pub use canonical_hash::{CanonicalHashWork, CanonicalHasher};
mod host_time;
pub use host_time::{HostTimeConfig, HostTimeSample, HostTimeTape, HostTimeTransaction};
