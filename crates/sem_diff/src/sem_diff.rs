use sem_core::model::change::ChangeType;
use sem_core::parser::differ::compute_semantic_diff as sem_compute;
use sem_core::parser::plugins::create_default_registry;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

/// Result of a semantic diff computation.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct SemDiffResult {
    pub entities: Vec<SemEntityChange>,
    pub file_count: usize,
    pub added_count: usize,
    pub modified_count: usize,
    pub deleted_count: usize,
    pub moved_count: usize,
    pub renamed_count: usize,
}

impl SemDiffResult {
    pub fn is_empty(&self) -> bool {
        self.entities.is_empty()
    }

    pub fn entities_for_path(&self, path: &str) -> Vec<&SemEntityChange> {
        self.entities
            .iter()
            .filter(|e| e.file_path.to_str() == Some(path))
            .collect()
    }

    /// Short summary like "6 added, 11 modified, 4 deleted"
    pub fn summary(&self) -> String {
        let mut parts = Vec::new();
        if self.added_count > 0 {
            parts.push(format!("{} added", self.added_count));
        }
        if self.modified_count > 0 {
            parts.push(format!("{} modified", self.modified_count));
        }
        if self.deleted_count > 0 {
            parts.push(format!("{} deleted", self.deleted_count));
        }
        if self.moved_count > 0 {
            parts.push(format!("{} moved", self.moved_count));
        }
        if self.renamed_count > 0 {
            parts.push(format!("{} renamed", self.renamed_count));
        }
        if parts.is_empty() {
            "No semantic changes".to_string()
        } else {
            parts.join(", ")
        }
    }

    /// Detailed breakdown grouped by status then kind, e.g.:
    /// Added: [(Function, 3), (Struct, 1)], Modified: [(Function, 1)], ...
    pub fn grouped_changes(&self) -> Vec<(EntityStatus, Vec<(EntityKind, usize)>)> {
        use std::collections::BTreeMap;

        let mut by_status: BTreeMap<EntityStatus, BTreeMap<EntityKind, usize>> = BTreeMap::new();
        for entity in &self.entities {
            *by_status
                .entry(entity.status)
                .or_default()
                .entry(entity.kind)
                .or_default() += 1;
        }

        by_status
            .into_iter()
            .map(|(status, kinds)| (status, kinds.into_iter().collect()))
            .collect()
    }
}

/// A single entity-level change detected by semantic diff.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SemEntityChange {
    pub name: String,
    pub kind: EntityKind,
    pub status: EntityStatus,
    pub file_path: PathBuf,
    pub old_file_path: Option<PathBuf>,
    pub start_line: Option<u32>,
    pub end_line: Option<u32>,
    pub structural_change: bool,
}

impl SemEntityChange {
    pub fn display_label(&self) -> String {
        let kind_prefix = match self.kind {
            EntityKind::Function => "fn",
            EntityKind::Method => "method",
            EntityKind::Class => "class",
            EntityKind::Struct => "struct",
            EntityKind::Enum => "enum",
            EntityKind::Interface => "trait",
            EntityKind::Module => "mod",
            EntityKind::Constant => "const",
            EntityKind::Variable => "var",
            EntityKind::Type => "type",
            EntityKind::Other => "entity",
        };
        format!("{} {} ({})", kind_prefix, self.name, self.status.label())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum EntityKind {
    Function,
    Method,
    Class,
    Struct,
    Enum,
    Interface,
    Module,
    Constant,
    Variable,
    Type,
    Other,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum EntityStatus {
    Added,
    Modified,
    Deleted,
    Moved,
    Renamed,
}

impl EntityStatus {
    pub fn label(&self) -> &'static str {
        match self {
            EntityStatus::Added => "Added",
            EntityStatus::Modified => "Modified",
            EntityStatus::Deleted => "Deleted",
            EntityStatus::Moved => "Moved",
            EntityStatus::Renamed => "Renamed",
        }
    }
}

/// Computes a semantic diff from a list of file changes.
///
/// Callers are responsible for providing file content (before/after) and running
/// this on a background thread, since parsing can be slow for large diffs.
pub fn compute_diff(file_changes: &[FileChange]) -> SemDiffResult {
    if file_changes.is_empty() {
        return SemDiffResult::default();
    }

    let registry = create_default_registry();
    let diff_result = sem_compute(file_changes, &registry, None, None);

    let entities: Vec<SemEntityChange> = diff_result
        .changes
        .iter()
        .map(|change| {
            let status = match change.change_type {
                ChangeType::Added => EntityStatus::Added,
                ChangeType::Modified => EntityStatus::Modified,
                ChangeType::Deleted => EntityStatus::Deleted,
                ChangeType::Moved => EntityStatus::Moved,
                ChangeType::Renamed => EntityStatus::Renamed,
            };
            let kind = parse_entity_kind(&change.entity_type);

            SemEntityChange {
                name: change.entity_name.clone(),
                kind,
                status,
                file_path: PathBuf::from(&change.file_path),
                old_file_path: change.old_file_path.as_ref().map(PathBuf::from),
                start_line: change.start_line.map(|l| l as u32),
                end_line: change.end_line.map(|l| l as u32),
                structural_change: change.structural_change.unwrap_or(true),
            }
        })
        .collect();

    SemDiffResult {
        file_count: diff_result.file_count,
        added_count: diff_result.added_count,
        modified_count: diff_result.modified_count,
        deleted_count: diff_result.deleted_count,
        moved_count: diff_result.moved_count,
        renamed_count: diff_result.renamed_count,
        entities,
    }
}

/// Convenience: build a FileChange for a modified file from before/after content.
pub fn file_change_modified(
    path: impl Into<String>,
    before: impl Into<String>,
    after: impl Into<String>,
) -> FileChange {
    FileChange {
        file_path: path.into(),
        status: FileStatus::Modified,
        old_file_path: None,
        before_content: Some(before.into()),
        after_content: Some(after.into()),
    }
}

/// Convenience: build a FileChange for an added file.
pub fn file_change_added(path: impl Into<String>, content: impl Into<String>) -> FileChange {
    FileChange {
        file_path: path.into(),
        status: FileStatus::Added,
        old_file_path: None,
        before_content: None,
        after_content: Some(content.into()),
    }
}

/// Convenience: build a FileChange for a deleted file.
pub fn file_change_deleted(path: impl Into<String>, content: impl Into<String>) -> FileChange {
    FileChange {
        file_path: path.into(),
        status: FileStatus::Deleted,
        old_file_path: None,
        before_content: Some(content.into()),
        after_content: None,
    }
}

pub use sem_core::git::types::{FileChange, FileStatus};

fn parse_entity_kind(entity_type: &str) -> EntityKind {
    match entity_type.to_lowercase().as_str() {
        "function" | "fn" => EntityKind::Function,
        "method" => EntityKind::Method,
        "class" => EntityKind::Class,
        "struct" | "structure" => EntityKind::Struct,
        "enum" | "enumeration" => EntityKind::Enum,
        "interface" | "trait" => EntityKind::Interface,
        "module" | "mod" | "namespace" => EntityKind::Module,
        "constant" | "const" => EntityKind::Constant,
        "variable" | "var" | "let" => EntityKind::Variable,
        "type" | "typedef" | "type_alias" => EntityKind::Type,
        _ => EntityKind::Other,
    }
}
