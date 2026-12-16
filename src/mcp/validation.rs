//! Read-only preflight over the live session. Game-specific rules are opt-in.
use super::{Arguments, Session, ToolResult, dimensions, items};
use ldtk_core::{LevelKey, Project};
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};

struct Area<'a> {
    iid: &'a str,
    left: i64,
    top: i64,
    right: i64,
    bottom: i64,
}
impl<'a> Area<'a> {
    fn new(iid: &'a str, e: &Value, layer: &Value) -> Self {
        let [x, y] = [0, 1].map(|i: usize| e["px"][i].as_i64().unwrap_or(0));
        let [w, h] = dimensions(e, ["width", "height"]);
        let [dx, dy] = dimensions(layer, ["__pxTotalOffsetX", "__pxTotalOffsetY"]);
        let left = x
            .saturating_add(dx)
            .saturating_sub((w as f64 * e["__pivot"][0].as_f64().unwrap_or(0.)).round() as i64);
        let top = y
            .saturating_add(dy)
            .saturating_sub((h as f64 * e["__pivot"][1].as_f64().unwrap_or(0.)).round() as i64);
        Self {
            iid,
            left,
            top,
            right: left.saturating_add(w),
            bottom: top.saturating_add(h),
        }
    }
    fn overlaps(&self, b: &Self) -> bool {
        self.left < b.right && self.right > b.left && self.top < b.bottom && self.bottom > b.top
    }
}

fn report_fields(
    p: &Project,
    key: LevelKey,
    owner: &Value,
    entity: Option<&str>,
    defs: &Value,
    diagnose: bool,
    report: &mut impl FnMut(&str, String),
) {
    let values = &owner["fieldInstances"];
    for def in items(defs) {
        let Some(uid) = def["uid"].as_i64() else {
            continue;
        };
        let name = def["identifier"].as_str().unwrap_or("?");
        let Some(field) = items(values).find(|f| f["defUid"] == uid) else {
            report("missing_field", name.to_owned());
            continue;
        };
        if field["__type"] != def["__type"] || field["__identifier"] != def["identifier"] {
            report("field_definition_mismatch", name.to_owned());
        }
        if diagnose {
            match p.field_value_errors(key, entity, uid) {
                Ok(errors) => {
                    for message in errors {
                        report("field_value", format!("{name}: {message}"));
                    }
                }
                Err(e) => report("field_value", e.to_string()),
            }
        }
    }
    for f in items(values) {
        if !items(defs).any(|d| d["uid"] == f["defUid"]) {
            report("unknown_field", f["__identifier"].to_string());
        }
    }
}

impl Session {
    pub(super) fn preflight(&self, args: &Arguments) -> Result<(), String> {
        if args.get("validate") == Some(&Value::Bool(true)) || args.contains_key("checks") {
            let report = self.validate(args)?;
            if report["valid"] == false {
                return Err(format!("Project validation failed: {report}"));
            }
        }
        Ok(())
    }
    pub(super) fn validate(&self, args: &Arguments) -> ToolResult {
        let p = &self.project;
        let checks = args.get("checks").unwrap_or(&Value::Null);
        let names = |k: &str| {
            items(&checks[k])
                .filter_map(Value::as_str)
                .collect::<HashSet<_>>()
        };
        let unique = names("unique_fields");
        let aligned = names("grid_aligned");
        let overlaps = names("non_overlapping");
        let defs = &p.json["defs"];
        let entities = items(&defs["entities"])
            .filter_map(|d| Some((d["uid"].as_i64()?, d)))
            .collect::<HashMap<_, _>>();
        for name in aligned.union(&overlaps) {
            if !entities.values().any(|d| d["identifier"] == **name) {
                return Err(format!("unknown entity type in checks: {name}"));
            }
        }
        for name in &unique {
            if !entities
                .values()
                .any(|d| items(&d["fieldDefs"]).any(|f| f["identifier"] == **name))
            {
                return Err(format!("unknown entity field in checks: {name}"));
            }
        }
        let group_by = checks["group_by_level_field"].as_str();
        if let Some(name) = group_by
            && !items(&defs["levelFields"]).any(|f| f["identifier"] == name)
        {
            return Err(format!("unknown grouping field: {name}"));
        }
        let mut expected = HashMap::new();
        for rule in items(&checks["expected_fields"]) {
            let iid = rule["entity_iid"].as_str().expect("validated IID");
            if expected
                .insert(iid, rule["fields"].as_object().expect("validated fields"))
                .is_some()
            {
                return Err(format!("multiple expected_fields entries for {iid}"));
            }
        }
        let mut issues = vec![];
        let mut seen = HashSet::new();
        let mut unique_values = HashMap::new();
        let mut counts = HashMap::new();
        let mut diagnose = p.entity_field_validator();
        for key in p.iter_level_keys() {
            let level = p.level(key).ok_or("level is not loaded")?;
            let level_iid = &level["iid"];
            let group = group_by
                .and_then(|name| {
                    items(&level["fieldInstances"]).find(|f| f["__identifier"] == name)
                })
                .map(|f| f["__value"].to_string());
            let mut areas = Vec::<Area>::new();
            report_fields(
                p,
                key,
                level,
                None,
                &defs["levelFields"],
                true,
                &mut |code, message| {
                    issues.push(json!({"code":code,"level_iid":level_iid,"message":message}));
                },
            );
            for layer in items(&level["layerInstances"]) {
                let layer_iid = &layer["iid"];
                for e in items(&layer["entityInstances"]) {
                    let iid = e["iid"].as_str().unwrap_or("");
                    let mut report = |code: &str, message: String| {
                        issues.push(json!({"code":code,"level_iid":level_iid,
                        "layer_iid":layer_iid,"entity_iid":iid,"message":message}))
                    };
                    if let Some(fields) = expected.remove(iid) {
                        for (name, value) in fields {
                            if !items(&e["fieldInstances"]).any(|f| {
                                f["__identifier"] == name.as_str() && f["__value"] == *value
                            }) {
                                report("unexpected_value", format!("expected {name}={value}"));
                            }
                        }
                    }
                    if iid.is_empty() || !seen.insert(iid) {
                        report("invalid_iid", "Missing or duplicate entity IID".into());
                    }
                    let Some(def) = e["defUid"].as_i64().and_then(|uid| entities.get(&uid)) else {
                        report(
                            "missing_definition",
                            format!("Unknown entity type {}", e["defUid"]),
                        );
                        continue;
                    };
                    let kind = def["identifier"].as_str().unwrap_or("");
                    if !p.layer_accepts_entity(layer, def) {
                        report(
                            "layer_filter",
                            format!("{kind} is not allowed on this layer"),
                        );
                    }
                    if let Some(max) = def["maxCount"].as_i64().filter(|n| *n > 0) {
                        let scope = match def["limitScope"].as_str() {
                            Some("PerWorld") => (key.world, None, None),
                            Some("PerLayer") => (key.world, Some(key.level), layer_iid.as_str()),
                            _ => (key.world, Some(key.level), None),
                        };
                        let count = counts.entry((kind, scope)).or_insert(0i64);
                        *count += 1;
                        if *count > max {
                            report(
                                "count_limit",
                                format!("{kind} exceeds its maximum count of {max}"),
                            );
                        }
                    }
                    report_fields(
                        p,
                        key,
                        e,
                        Some(iid),
                        &def["fieldDefs"],
                        diagnose(e, def),
                        &mut report,
                    );
                    for f in items(&e["fieldInstances"]) {
                        let name = f["__identifier"].as_str().unwrap_or("");
                        let v = &f["__value"];
                        if unique.contains(name)
                            && !v.is_null()
                            && v != ""
                            && let Some(first) =
                                unique_values.insert((group.clone(), name, v.to_string()), iid)
                        {
                            report(
                                "duplicate_value",
                                format!("{name}={v} also used by {first}"),
                            );
                        }
                    }
                    let [w, h] = dimensions(e, ["width", "height"]);
                    if w <= 0 || h <= 0 {
                        report("invalid_size", "Dimensions must be positive".into());
                    }
                    if aligned.contains(kind) || overlaps.contains(kind) {
                        let rect = Area::new(iid, e, layer);
                        let grid = layer["__gridSize"].as_i64().unwrap_or(0);
                        if aligned.contains(kind)
                            && (grid <= 0
                                || [rect.left, rect.top, w, h].iter().any(|n| n % grid != 0))
                        {
                            report(
                                "grid_alignment",
                                format!("{kind} must align to the {grid} px grid"),
                            );
                        }
                        if overlaps.contains(kind) {
                            if let Some(other) = areas.iter().find(|other| other.overlaps(&rect)) {
                                report("overlap", format!("{kind} overlaps {}", other.iid));
                            }
                            areas.push(rect);
                        }
                    }
                }
            }
        }
        for iid in expected.keys() {
            issues.push(json!({"code":"missing_entity","entity_iid":iid,"message":"Expected entity is missing"}));
        }
        Ok(json!({"valid":issues.is_empty(),"issues":issues,"dirty":self.dirty}))
    }
}
