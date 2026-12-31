mod autotile;
pub mod clipboard;
mod composite;
mod definitions;
mod edit;
pub mod enum_sync;
pub mod exports;
mod field_edit;
mod grid_presence;
mod history;
pub mod imports;
pub mod ldtk_string;
mod naming;
mod playtest;
mod project;
mod selection;
mod selection_group;
mod tile_animation;
mod workflow;

pub use autotile::{
    DeferredAutoLayers, auto_rule_pattern_is_symmetric, auto_rule_perlin_value,
    trim_auto_rule_pattern,
};
pub use definitions::{AnimationRemapRisk, BakeMode, TilesetRemap};
pub use edit::{EntityPlacement, TilePaint, constrained_area_size};
pub use field_edit::{CutLinks, FieldArrayEdit, FieldEnumLookup};
pub use history::History;
pub use project::{
    BackupInfo, EntityMatch, ExternalLevels, FilesystemSnapshot, LevelKey, LevelRevision, Project,
    SaveReport, SaveStage, WorldLayer, WorldTile, local_timestamp,
};
pub use selection_group::{SelectionDragReport, selection_group_is_entity_only};
pub use tile_animation::{
    AnimationDiagnostic, AnimationFrame, Direction, StartMode, TileAnimation, TileAnimations,
};
pub use workflow::{
    SplitConflict, check_identifier, constrained_entity_size, display_name, set_display_name,
    snapped_entity_position, valid_identifier,
};

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("{path}: {source}")]
    Io {
        path: std::path::PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error("Invalid JSON in {path}: {source}")]
    Json {
        path: std::path::PathBuf,
        #[source]
        source: serde_json::Error,
    },
    #[error("Invalid LDtk data: {0}")]
    Invalid(String),
    #[error("files changed outside the editor: {}", .0.iter().map(|p| p.display().to_string()).collect::<Vec<_>>().join(", "))]
    FilesChanged(Vec<std::path::PathBuf>),
    #[error("Unsupported operation: {0}")]
    Unsupported(String),
}

pub type Result<T> = std::result::Result<T, Error>;
