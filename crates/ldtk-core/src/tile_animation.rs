use crate::workflow::invalid;
use crate::{Error, Project, Result};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Direction {
    Up,
    Down,
    Left,
    Right,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "startMode", deny_unknown_fields)]
pub enum StartMode {
    #[default]
    Sync,
    RandomStart,
    Directional {
        direction: Direction,
        #[serde(rename = "cellsPerCycle")]
        cells_per_cycle: u32,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AnimationFrame {
    pub tile_id: i64,
    pub duration_ms: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TileAnimation {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub display_name: Option<String>,
    pub tileset_uid: i64,
    pub base_tile_id: i64,
    #[serde(flatten)]
    pub start_mode: StartMode,
    pub frames: Vec<AnimationFrame>,
}

#[derive(Debug)]
pub struct AnimationDiagnostic {
    pub tileset_uid: Option<i64>,
    pub base_tile_id: Option<i64>,
    pub reason: String,
}

#[derive(Default, Debug)]
pub struct TileAnimations {
    pub animations: Vec<TileAnimation>,
    pub diagnostics: Vec<AnimationDiagnostic>,
    pub read_only: bool,
}

impl TileAnimations {
    pub fn has_unknown_references(&self, uid: i64) -> bool {
        self.diagnostics
            .iter()
            .any(|d| d.tileset_uid.is_none_or(|id| id == uid))
    }

    fn check_editable(&self, uid: i64, base: i64) -> Result<()> {
        if let Some(d) = self.diagnostics.iter().find(|d| {
            self.read_only || (d.tileset_uid == Some(uid) && d.base_tile_id == Some(base))
        }) {
            return Err(Error::Invalid(d.reason.clone()));
        }
        Ok(())
    }
}

fn key(record: &Value) -> Option<(i64, i64)> {
    Some((
        record["tilesetUid"].as_i64()?,
        record["baseTileId"].as_i64()?,
    ))
}

fn validate(atlas: &Value, animation: &TileAnimation) -> Result<()> {
    let count = atlas["__cWid"]
        .as_i64()
        .and_then(|w| w.checked_mul(atlas["__cHei"].as_i64()?));
    // Unresolved images have no dimensions. Keep their IDs until the image is available.
    let valid_id = |id: i64| id >= 0 && count.filter(|n| *n > 0).is_none_or(|n| id < n);
    if !valid_id(animation.base_tile_id) || animation.frames.iter().any(|f| !valid_id(f.tile_id)) {
        return Err(invalid("animation tile ID outside its tileset"));
    }
    if animation.frames.is_empty() || animation.frames.iter().any(|f| f.duration_ms == 0) {
        return Err(invalid("animation needs frames with positive durations"));
    }
    if matches!(
        animation.start_mode,
        StartMode::Directional {
            cells_per_cycle: 0..=1,
            ..
        }
    ) {
        return Err(invalid(
            "directional animation needs at least two cells per cycle",
        ));
    }
    Ok(())
}

impl Project {
    /// Only recognized v1 records are playable. Unrecognized input stays in the project JSON.
    pub fn tile_animations(&self) -> TileAnimations {
        let mut result = TileAnimations::default();
        let Some(extension) = self.json.get("levelEditor") else {
            return result;
        };
        let section = || -> std::result::Result<&[Value], String> {
            let object = extension
                .as_object()
                .ok_or("levelEditor must be an object")?;
            if !object.contains_key("version") && !object.contains_key("tileAnimations") {
                return Ok(&[]);
            }
            if extension["version"].as_u64() != Some(1) {
                return Err(format!(
                    "unsupported levelEditor version {}",
                    extension["version"]
                ));
            }
            match object.get("tileAnimations") {
                None => Ok(&[]),
                Some(v) => v
                    .as_array()
                    .map(Vec::as_slice)
                    .ok_or_else(|| "tileAnimations must be an array".into()),
            }
        };
        let records = match section() {
            Ok(records) => records,
            Err(reason) => {
                result.read_only = true;
                result.diagnostics.push(AnimationDiagnostic {
                    tileset_uid: None,
                    base_tile_id: None,
                    reason,
                });
                return result;
            }
        };
        if records.is_empty() {
            return result;
        }
        let mut seen = HashSet::new();
        let duplicates: HashSet<_> = records
            .iter()
            .filter_map(key)
            .filter(|k| !seen.insert(*k))
            .collect();
        let atlases: HashMap<_, _> = self.json["defs"]["tilesets"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|atlas| Some((atlas["uid"].as_i64()?, atlas)))
            .collect();
        for (index, raw) in records.iter().enumerate() {
            let parse = || -> Result<TileAnimation> {
                if key(raw).is_some_and(|k| duplicates.contains(&k)) {
                    return Err(invalid("duplicate tile animation"));
                }
                let animation =
                    TileAnimation::deserialize(raw).map_err(|e| Error::Invalid(e.to_string()))?;
                // serde also accepts positional arrays for a struct. On disk each frame
                // must be an object, and extra per-record payload must survive untouched.
                let fields = match animation.start_mode {
                    StartMode::Directional { .. } => 6,
                    _ => 4,
                };
                if raw.as_object().is_none_or(|r| {
                    r.len() != fields + usize::from(animation.display_name.is_some())
                }) {
                    return Err(invalid("unrecognized tile animation fields"));
                }
                if raw["frames"]
                    .as_array()
                    .is_none_or(|frames| frames.iter().any(|f| !f.is_object()))
                {
                    return Err(invalid("animation frames must be objects"));
                }
                let atlas = atlases
                    .get(&animation.tileset_uid)
                    .ok_or_else(|| invalid("animation tileset is missing"))?;
                validate(atlas, &animation)?;
                Ok(animation)
            };
            match parse() {
                Ok(animation) => result.animations.push(animation),
                Err(error) => result.diagnostics.push(AnimationDiagnostic {
                    tileset_uid: raw["tilesetUid"].as_i64(),
                    base_tile_id: raw["baseTileId"].as_i64(),
                    reason: format!("tileAnimations[{index}]: {error}"),
                }),
            }
        }
        result
    }

    fn animation_atlas_for_edit(
        &self,
        uid: i64,
        base: i64,
        catalog: &TileAnimations,
    ) -> Result<&Value> {
        let atlas = self
            .tileset(uid)
            .ok_or_else(|| invalid("animation tileset is missing"))?;
        if !atlas["embedAtlas"].is_null() {
            return Err(invalid("embedded tilesets are read-only"));
        }
        catalog.check_editable(uid, base)?;
        Ok(atlas)
    }

    /// The first frame creates the definition. Removing its last frame deletes it.
    pub fn set_tile_animation(&mut self, animation: &TileAnimation) -> Result<()> {
        let (uid, base) = (animation.tileset_uid, animation.base_tile_id);
        if animation.frames.is_empty() {
            return self.remove_tile_animation(uid, base);
        }
        let atlas = self.animation_atlas_for_edit(uid, base, &self.tile_animations())?;
        validate(atlas, animation)?;
        self.json["levelEditor"]["version"] = json!(1);
        let section = &mut self.json["levelEditor"]["tileAnimations"];
        if section.is_null() {
            *section = json!([]);
        }
        let records = section
            .as_array_mut()
            .expect("validated tile animation section");
        if let Some(raw) = records.iter_mut().find(|raw| key(raw) == Some((uid, base))) {
            *raw = json!(animation);
        } else {
            records.push(json!(animation));
        }
        Ok(())
    }

    pub fn remove_tile_animation(&mut self, uid: i64, base: i64) -> Result<()> {
        self.animation_atlas_for_edit(uid, base, &self.tile_animations())?;
        if let Some(records) = self.animation_records_mut()
            && let Some(index) = records.iter().position(|raw| key(raw) == Some((uid, base)))
        {
            records.remove(index);
            self.omit_empty_animation_section();
        }
        Ok(())
    }

    pub fn reorder_tile_animation(&mut self, uid: i64, base: i64, index: usize) -> Result<()> {
        let catalog = self.tile_animations();
        self.animation_atlas_for_edit(uid, base, &catalog)?;
        let valid: HashSet<_> = catalog
            .animations
            .into_iter()
            .filter(|a| a.tileset_uid == uid)
            .map(|a| (uid, a.base_tile_id))
            .collect();
        let records = self
            .animation_records_mut()
            .ok_or_else(|| invalid("tile animation missing"))?;
        let slots: Vec<_> = records
            .iter()
            .enumerate()
            .filter_map(|(i, r)| valid.contains(&key(r)?).then_some(i))
            .collect();
        let old = slots
            .iter()
            .position(|&i| key(&records[i]) == Some((uid, base)))
            .ok_or_else(|| invalid("tile animation missing"))?;
        if index >= slots.len() {
            return Err(invalid("animation list index out of range"));
        }
        if index < old {
            for i in (index..old).rev() {
                records.swap(slots[i], slots[i + 1]);
            }
        } else {
            for i in old..index {
                records.swap(slots[i], slots[i + 1]);
            }
        }
        Ok(())
    }

    fn animation_records_mut(&mut self) -> Option<&mut Vec<Value>> {
        self.json
            .get_mut("levelEditor")?
            .get_mut("tileAnimations")?
            .as_array_mut()
    }
    fn omit_empty_animation_section(&mut self) {
        if self.json["levelEditor"]["tileAnimations"]
            .as_array()
            .is_some_and(Vec::is_empty)
        {
            self.json["levelEditor"]
                .as_object_mut()
                .unwrap()
                .remove("tileAnimations");
        }
    }

    pub(crate) fn copy_tile_animations(&mut self, uid: i64, new_uid: i64) {
        let catalog = self.tile_animations();
        let copies = catalog
            .animations
            .into_iter()
            .filter(|a| a.tileset_uid == uid)
            .map(|a| {
                json!(TileAnimation {
                    tileset_uid: new_uid,
                    ..a
                })
            });
        if let Some(records) = self.animation_records_mut() {
            records.extend(copies);
        }
    }

    /// Use the catalog captured before changing geometry so cropped IDs are still recognized.
    pub(crate) fn remap_animation_tiles(
        &mut self,
        catalog: TileAnimations,
        uid: i64,
        allow_loss: bool,
        map: impl Fn(i64) -> Option<i64>,
    ) -> Result<usize> {
        if !allow_loss && catalog.has_unknown_references(uid) {
            return Err(invalid(
                "continuing may invalidate preserved animation references",
            ));
        }
        let mut recognized: HashMap<_, _> = catalog
            .animations
            .into_iter()
            .filter(|a| a.tileset_uid == uid)
            .map(|a| (a.base_tile_id, a))
            .collect();
        if recognized.is_empty() {
            return Ok(0);
        }
        let records = self
            .animation_records_mut()
            .expect("recognized records have an array");
        let mut lost = 0;
        records.retain_mut(|record| {
            let Some((owner, base)) = key(record) else {
                return true;
            };
            if owner != uid {
                return true;
            }
            let Some(mut a) = recognized.remove(&base) else {
                return true;
            };
            let Some(mapped) = map(base) else {
                lost += 1 + a.frames.len();
                return false;
            };
            a.base_tile_id = mapped;
            let old_len = a.frames.len();
            a.frames.retain_mut(|f| {
                if let Some(tile_id) = map(f.tile_id) {
                    f.tile_id = tile_id;
                    true
                } else {
                    false
                }
            });
            lost += old_len - a.frames.len();
            if a.frames.is_empty() {
                lost += 1;
                return false;
            }
            *record = json!(a);
            true
        });
        if lost > 0 && !allow_loss {
            return Err(invalid(
                "atlas remap would discard tile animation references",
            ));
        }
        self.omit_empty_animation_section();
        Ok(lost)
    }
}
