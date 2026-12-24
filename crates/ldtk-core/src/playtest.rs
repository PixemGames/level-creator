//! Default playtest coordinates are level-local pixels, independent of layers and game fields.
use crate::{Error, LevelKey, Project, Result};
use serde_json::{Value, json};

impl Project {
    pub fn playtest_position(level: &Value) -> Option<[i32; 2]> {
        let [x, y] = level["levelEditor"]["playtestPosition"]
            .as_array()?
            .as_slice()
        else {
            return None;
        };
        let point = [x.as_i64()?.try_into().ok()?, y.as_i64()?.try_into().ok()?];
        inside(point, [level["pxWid"].as_i64()?, level["pxHei"].as_i64()?]).then_some(point)
    }

    pub fn set_playtest_position(&mut self, key: LevelKey, point: Option<[i32; 2]>) -> Result<()> {
        let level = self
            .level_summary_mut(key)
            .ok_or_else(|| Error::Invalid("Level not loaded".into()))?;
        if let Some(p) = point
            && !inside(
                p,
                [
                    level["pxWid"].as_i64().unwrap_or_default(),
                    level["pxHei"].as_i64().unwrap_or_default(),
                ],
            )
        {
            return Err(Error::Invalid("Playtest position outside the level".into()));
        }
        write(level, point)
    }
}

fn inside(p: [i32; 2], size: [i64; 2]) -> bool {
    (0..2).all(|i| (0..size[i]).contains(&i64::from(p[i])))
}

fn write(level: &mut Value, point: Option<[i32; 2]>) -> Result<()> {
    if let Some(extension) = level.get("levelEditor")
        && !extension.is_object()
    {
        return Err(Error::Invalid("Invalid level editor metadata".into()));
    }
    if let Some(point) = point {
        level["levelEditor"]["playtestPosition"] = json!(point);
    } else if let Some(meta) = level.get_mut("levelEditor").and_then(Value::as_object_mut) {
        meta.remove("playtestPosition");
        if meta.is_empty() {
            level.as_object_mut().unwrap().remove("levelEditor");
        }
    }
    Ok(())
}

pub(crate) fn translate(
    level: &mut Value,
    [x, y]: [i32; 2],
    delta: [i64; 2],
    size: [i64; 2],
) -> Result<()> {
    let shifted = [i64::from(x) + delta[0], i64::from(y) + delta[1]];
    let point = (0..2)
        .all(|i| (0..size[i]).contains(&shifted[i]))
        .then(|| shifted.map(|v| v as i32));
    write(level, point)
}
