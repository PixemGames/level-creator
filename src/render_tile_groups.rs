use super::{pair, tile_anchor};
use eframe::egui::{Pos2, Rect};
use ldtk_core::{LevelKey, Project};
use serde_json::Value;
use std::{
    cell::{RefCell, RefMut},
    collections::HashMap,
    ops::{Deref, DerefMut},
};

pub(crate) const MIN_INDEXED_TILES: usize = 2048;
const GROUP_SIZE: usize = 128;

/// A borrowed tile slice identifies its bounds only while the document is unchanged.
#[derive(Default)]
pub(crate) struct TileGroups {
    bounds: RefCell<HashMap<usize, Vec<Rect>>>,
    pub(super) overview: RefCell<super::overview::Cache>,
}

/// Each bound encloses the anchors, not the tile images. The caller tests it in its
/// own coordinate space; the yielded slices keep the original stacking order.
/// Without a usable index, pass the whole slice through without testing bounds.
pub(super) fn visible_chunks<'a>(
    cache: Option<&'a TileGroups>,
    tiles: &'a [Value],
    visible: impl Fn(Rect) -> bool + 'a,
) -> impl DoubleEndedIterator<Item = &'a [Value]> + 'a {
    let bounds = cache
        .filter(|_| tiles.len() >= MIN_INDEXED_TILES)
        .map(|cache| {
            RefMut::map(cache.bounds.borrow_mut(), |groups| {
                groups.entry(tiles.as_ptr() as usize).or_insert_with(|| {
                    tiles
                        .chunks(GROUP_SIZE)
                        .map(|group| {
                            group.iter().fold(Rect::NOTHING, |bounds, tile| {
                                bounds.union(Rect::from_pos(Pos2::from(pair(
                                    tile_anchor(tile),
                                    [0.; 2],
                                ))))
                            })
                        })
                        .collect()
                })
            })
        });
    let chunk_size = if bounds.is_some() {
        GROUP_SIZE
    } else {
        tiles.len().max(1)
    };
    tiles
        .chunks(chunk_size)
        .enumerate()
        .filter_map(move |(i, chunk)| {
            bounds
                .as_ref()
                .is_none_or(|b| visible(b[i]))
                .then_some(chunk)
        })
}

/// Layer-local rectangles and occupancy for the current selection only.
/// Projection and clipping still depend on the viewport on every frame.
pub(crate) type SelectionCells = HashMap<(LevelKey, usize), Vec<(Rect, bool)>>;

/// Keep the index with the live editor document, outside saved files and undo snapshots.
pub(crate) struct EditorProject {
    model: Project,
    trimming: bool,
    pub(crate) tile_groups: TileGroups,
    pub(crate) selected_cells: RefCell<SelectionCells>,
}

impl EditorProject {
    pub(crate) fn release_unused_levels(&mut self, mark: bool) {
        const BATCH: usize = 4;
        if !mark && !self.trimming {
            return;
        }
        let released = self.model.external_levels.release_unused_batch(mark, BATCH);
        self.trimming = released == BATCH;
        // Tile groups are keyed by the address of each decoded array.
        if released > 0 {
            self.tile_groups.bounds.get_mut().clear();
        }
    }
}

impl From<Project> for EditorProject {
    fn from(model: Project) -> Self {
        Self {
            model,
            trimming: false,
            tile_groups: TileGroups::default(),
            selected_cells: RefCell::default(),
        }
    }
}

impl Deref for EditorProject {
    type Target = Project;
    fn deref(&self) -> &Project {
        &self.model
    }
}

impl DerefMut for EditorProject {
    fn deref_mut(&mut self) -> &mut Project {
        self.tile_groups.bounds.get_mut().clear();
        self.selected_cells.get_mut().clear();
        &mut self.model
    }
}
