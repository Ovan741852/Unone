mod application;
mod shared;
pub use shared::{Shared, pretty_json};
pub mod export_update;
mod network;
pub use network::{NetworkCommand, NETWORK_MAX_TEXT};
pub use application::set_host_presenting;
pub use application::{ApplicationState, EscapeBehavior};
mod script_bytecode;
#[cfg(feature = "dev-tools")]
mod script_data;
#[cfg(feature = "dev-tools")]
pub use script_data::string_literal_texts;
mod suggest;
#[cfg(feature = "dev-tools")]
mod input_actions;
pub use script_bytecode::{ScriptBytecode, ScriptBytecodeDecl, ScriptModuleBytecode, ScriptModuleBytecodeDecl, compile_production_modules,
    compile_production_script, script_bytecode_format, MAX_SCRIPT_BYTECODE_BYTES, SCRIPT_BYTECODE_DATA_ID, SCRIPT_MODULE_BYTECODE_DATA_ID};
mod shader;
mod sprite_resources;
mod sprite_appearance;
pub use sprite_resources::{AssetCatalogEntry, SpriteAppearance, SpriteAppearanceMetadata,
    SpriteResourcePlan, SpriteResourcePlanUpdate, SpriteResourceReceipt, SpriteResourceState,
    SpriteAppearanceReceipt, SpriteSubmissionState, PresentationResourceInput,
    MAX_SPRITE_RESOURCES, MAX_PRESENTATION_RECEIPTS, MAX_SPRITE_RESOURCE_BYTES, MAX_PRESENTATION_INTEGER};
/// Backend-independent packed geometry batches and reference query semantics.
pub mod spatial;
pub use shader::{ShaderAttribute, ShaderInterpolation, ShaderMaterialDefinition, ShaderSampler, ShaderSamplerType, ShaderTextureSource, ShaderUniform, ShaderVarying};
mod mesh;
pub use mesh::{MeshAsset, MeshLod, validate_mesh_geometry};
mod heightfield;
mod geometry3d;
mod data_texture;
pub use data_texture::{DataTexture, DataTextureFormat, DataTextureRegion, MAX_DATA_TEXTURES, MAX_DATA_TEXTURE_BYTES, MAX_DATA_TEXTURE_SIZE, MAX_WORLD_DATA_TEXTURE_BYTES};
pub use geometry3d::{Geometry3D, Geometry3DPlacement, Geometry3DAddress, Geometry3DBillboard, Geometry3DBlend, Geometry3DContent, Geometry3DFilter, Geometry3DMaterial,
    GEOMETRY3D_FORMAT, GEOMETRY3D_VERTEX_BYTES, GEOMETRY3D_BILLBOARD_FORMAT, GEOMETRY3D_BILLBOARD_VERTEX_BYTES,
    GEOMETRY3D_ATTRIBUTE_FORMAT, MAX_GEOMETRY3D_VERTEX_BYTES,
    MAX_GEOMETRY3D_MESHES, MAX_GEOMETRY3D_VERTICES, MAX_GEOMETRY3D_INDICES, MAX_GEOMETRY3D_INSTANCES};
pub use heightfield::{Heightfield, HeightfieldDefinition, HeightfieldPatch};
mod projected;
pub use projected::{ProjectedBatch,ProjectedViewport,ProjectedScissor,ProjectedColorMode,ProjectedFilter,ProjectedSamplingSpace,ProjectedAddressMode,ProjectedAlphaCompare,ProjectedBlend,PROJECTED_FORMAT};
mod projected_frame;
mod physical_input;
mod physical_input_validation;
mod physical_input_session;
pub use physical_input::{PhysicalBatch,PhysicalEvent,PhysicalReceipt};
pub use projected_frame::{ProjectedFrame,ProjectedFrameDraw,PROJECTED_FRAME_PROFILE,PROJECTED_FRAME_GOURAUD_PROFILE};
mod projected_frame_material;
pub use projected_frame_material::*;
mod projected_frame_validation;
#[cfg(feature = "dev-tools")]
mod api;
#[cfg(feature = "dev-tools")]
mod api_typing_authoring;
#[cfg(feature = "dev-tools")]
mod asset;
#[cfg(feature = "dev-tools")]
mod asset_workflow;
#[cfg(feature = "dev-tools")]
mod asset_usage;
mod audio;
mod data_assets;
mod render_pipeline;
mod lighting;
pub mod material;
pub use material::Material;
pub use lighting::{AmbientLight, Environment, HemisphereLight, Lighting, MAX_POINT_LIGHTS, PointLight, SHADOW_MAP_SIZES, Shadows, SunLight};
pub use render_pipeline::{BUILTIN_RENDER_PASSES, RENDER_PASS_GUIDE, RenderParam, RenderPass, RenderPassGuide, RenderPipeline};
pub use data_assets::{BUILTIN_DATA_LOADERS, DataAssetDecl, DataAssetReceipt};
#[cfg(feature = "dev-tools")]
pub use data_assets::decl_for as data_asset_decl;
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
mod rigid3d;
mod runtime;
mod runtime_packages;
pub use runtime_packages::{compiled_runtime_packages, runtime_package_manifests};
#[cfg(feature = "dev-tools")]
pub use runtime_packages::runtime_package_files;
#[cfg(feature = "preview-tools")]
pub use runtime::{DebugControl, DebugTab, PreviewRequest};
#[cfg(feature = "dev-tools")]
pub use runtime::import_nodes::{ImportNodeDefinition, ImportPortType, ImportValue, describe_import_nodes, run_import_node};
#[cfg(feature = "dev-tools")]
mod flac;
#[cfg(feature = "dev-tools")]
mod mp3;
#[cfg(feature = "dev-tools")]
mod import;
#[cfg(feature = "dev-tools")]
pub use import::{ImportReport, prepare_imports};
mod scene;
#[cfg(feature = "dev-tools")]
mod schema;
mod systems;
mod ui;
mod ui_cursor;
pub use ui_cursor::{UiCursor,CursorFilter};
pub use ui::{UiImageBatchDefinition,UiImageBatchResource,UiImageTransform,UiPublishError,UiRejection};
mod error_policy;
pub use error_policy::{ErrorPolicy, RecoveredErrors, ScriptErrorPolicy, ScriptErrorRecord, UiCapacityPolicy};
mod startup_theme;
pub use startup_theme::{STARTUP_DARK, StartupTheme, hex_color, parse_hex_color};
mod windows_gpu_memory;
pub use windows_gpu_memory::WindowsGpuMemory;
mod image_groups;
pub use image_groups::{ImageGroupPlanUpdate, ImageGroupReceipt, ImageGroupRequest, ImageGroupState, ImagePreloadDeclarations,
    IMAGE_PLAN_FILE, MAX_IMAGE_GROUPS, MAX_IMAGE_GROUP_NAME_BYTES};
#[cfg(feature = "dev-tools")]
pub use image_groups::{image_group_names, image_preload_declarations};
#[cfg(feature = "dev-tools")]
mod verify;
mod world;
mod observation_fields;
pub use observation_fields::ObservationFields;
mod observation_scope;
pub use observation_scope::{ObservationKeys, host_observation_keys, set_host_observation_keys};

#[cfg(feature = "dev-tools")]
pub use api::{
    ApiDescriptor, ApiParameter, ApiSearchAction, ApiSearchReport, api_search_result,
    describe as api_describe, search as api_search, typings as api_typings,
};
#[cfg(feature = "dev-tools")]
pub use api_typing_authoring::{ApiTypingsUpdateReport, api_typings_block, update_api_typings};
#[cfg(feature = "dev-tools")]
pub use asset::{
    AssetCompanion, AssetEncoding, AssetImport, AssetInitReport, AssetInspectBlocker, AssetInspectReport,
    AssetManifest, AssetReadReport, AssetReference, AssetSpec, ResolvedAssetBytes,
    SUPPORTED_ASSET_KINDS, StaticReferenceScope, init_asset_manifest, inspect as inspect_assets,
    inspect_strict as inspect_assets_strict, manifest as load_asset_manifest, read as read_asset,
    resolve_asset_bytes,
};
#[cfg(feature = "dev-tools")]
pub use asset_workflow::{
    AssetActiveFileReport, AssetActiveReport, AssetAuthoringFileReport, AssetAuthoringReport,
    AssetDescribeReference, AssetDescribeReport, AssetPublicationReport, AssetReferenceScope,
    AssetWorkflowAction, describe_asset,
};
#[cfg(feature = "dev-tools")]
pub use asset_usage::{AssetUsageIndex, AssetUsageFile, AssetUsageReference, AssetUsageScope, asset_usages};
pub use audio::{
    AudioBus, AudioCategory, AudioConfig, AudioEvent, AudioEventKind, AudioLoop, AudioOptions,
    AudioPhase, IMPLEMENTED_AUDIO_RULES, MAX_LIVE_AUDIO_LOOPS,
};
#[cfg(feature = "dev-tools")]
pub use bundle::{
    ASSET_ARCHIVE_VERSION, AssetArchiveEntry, BundleFetcher, BundleManager, BundleManifest,
    BundlePackReport, BundleReport, BundleSpec, BundleVerification, BundleVerifier, pack_project,
    build_bundle_archive, read_asset_from_archive,
};
#[cfg(feature = "dev-tools")]
pub use developer::{
    Change, DeveloperProtocol, DeveloperRequest, DeveloperSession, EnactOperation, Selector,
    developer_request_schema,
};
pub use diagnostics::{
    ActionSuggestion, Diagnostic, DiagnosticSeverity, EngineResult, SourceLocation,
    EngineDiagnostic, EngineDiagnosticContext, EngineDiagnosticRecovery,
};
#[cfg(feature = "dev-tools")]
pub use diff::{
    DiffReport, FieldDifference, RecordedFrame, Recording, diff as diff_run, read_recording,
    record as record_run, to_markdown as diff_markdown,
};
pub use host::{HostInputState, HostProject, host_error, parse_input_frame};
#[cfg(feature = "dev-tools")]
pub use layout::{
    apply_overlap_policy,
    DEFAULT_LAYOUT_COLS, DEFAULT_LAYOUT_ROWS, LayoutBackgroundEvidence, LayoutFinding, LayoutNode, LayoutReport,
    LayoutWorldLabelEvidence,
    draw as draw_layout, inspect as inspect_layout, to_markdown as layout_markdown,
};
pub use performance::{
    CounterTotal, FrameCounts, FrameSpan, MAX_FRAME_SPANS, MAX_PROFILE_MARKS, MAX_SLOWEST_FRAMES, PerformanceReport, PhaseCost, ProfileMark, ProfileMarksUpdate, SlowestFrame, SpanCost, StartupCost,
    to_markdown as performance_markdown,
};
pub use performance_targets::{
    DEFAULT_MEASURED_FRAMES, MIN_COMPARED_FRAMES, PerformanceTargets, Review as PerformanceReview, missed as performance_targets_missed,
    review as review_performance,
};
pub use platform::{PlatformCapabilities, capabilities as platform_capabilities};
pub use project::{AspectMode, DisplayConfig, PixelUnit};
pub use project::{valid_host_data_channel, HOST_DATA_MAX_BYTES, HOST_DATA_MAX_CHANNELS};
pub use project::{
    AnimationAssertion, AudioAssertion, EffectsAssertion, GAMEPAD_BUTTONS, GAMEPAD_SLOTS, GamepadInput, InputFrame, ObservationAssertion,
    PointerInput, SliderInteraction, SliderPhase, TextInputInteraction, TextInputPhase, ProjectConfig, ProjectFileStatus, ProjectInitAction, ProjectInitFile,
    ProjectInitReport, ProjectInspectReport, ProjectPaths, TestAssertion, TestSpec, UiAssertion,
    UiPreviewSpec, ImportConfig, ImporterSpec, ImportRoot,
};
pub use runtime::{
    CheckReport, Checkpoint, EngineRuntime, MAX_SCRIPT_MODULES, RunReport, ScriptModuleSources, SourceProject, SpatialTask, TestCaseReport, TestSuiteReport,
    TypeCheckReport, encode_observation, observation_digest,
};
#[cfg(feature = "dev-tools")]
pub use runtime::{SelectedTest, TestSelection, read_script_modules, test_suite_diagnostics};
pub use scene::parse_scene_fragment;
#[cfg(feature = "dev-tools")]
pub use schema::{SCHEMA_NAMES, contract_schema};
pub use systems::{
    SystemDescriptor, SystemReport, SystemSearchReport, SystemSetReport, SystemSettings,
    SystemState, SystemStatus, compiled_systems, describe as describe_system,
    search as search_systems,
};
pub use ui::{UI_DESIGN_HEIGHT, UI_DESIGN_WIDTH, UiBackgroundScope, UiImageFit, UiImageQuad, UiNode, UiRect, UiTree, UiSlice, UiBudget, UiUsage, UiStyle, UiInsets, UiTextAlign, UiVerticalAlign, UiTextWrap, UiTextOverflow, UiTextShadow, UiSliderAxis, UiSliderDrag, ui_contract};
#[cfg(feature = "dev-tools")]
pub use verify::{DEFAULT_VERIFY_STEPS, StepStatus, VerifyReport, VerifyStep, verify};
pub use world::{
    AnimationData, AnimationSnapshot, Camera2DData, Camera3DData, CameraHandedness, CameraRect, Contact, EffectInstance,
    EntitySnapshot, Mesh3DData, PhysicsSettings, RigidBody2DData, RigidBodySnapshot, RigidBodyType,
    SceneFile, SpriteAnimationData, SpriteData, SpriteSheet, Transform2DData, Transform3DData, Vec2,
    Vec3, WorldSnapshot,
};

#[cfg(feature = "dev-tools")]
pub use project::{init as init_project, inspect as inspect_project};
#[cfg(feature = "dev-tools")]
pub use systems::{inspect as inspect_systems, set as set_system};

/// Player binaries assert this is false at compile time.
pub const DEV_TOOLS_ENABLED: bool = cfg!(feature = "dev-tools");

mod particle;
pub use particle::{
    ParticleDefinition, ParticleEmissionShape, ParticleEmitter, ParticleEasing,
    ParticleSnapshot, ParticleSpriteShape, ParticleVelocityMode,
};

mod canonical_hash;
pub use canonical_hash::{CanonicalHashWork, CanonicalHasher};
mod host_time;
pub use host_time::{HostTimeConfig, HostTimeSample, HostTimeTape, HostTimeTransaction};
