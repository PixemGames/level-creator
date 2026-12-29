//! Resolve the clicked entity's links once, using external level summaries.
//! Navigation uses the stable IID, never an index captured while the menu was open.
use super::*;
use entity_inspector::{EntityLink, entity_links};
use ldtk_core::EntityMatch;

pub(super) enum Target {
    Entity { iid: String, local: Option<Hit> },
    Level(String),
}

impl Target {
    pub(super) fn preview(&self) -> Option<Hit> {
        match self {
            Self::Entity { local, .. } => *local,
            Self::Level(_) => None,
        }
    }

    pub(super) fn follow(&self, app: &mut EditorApp) {
        match self {
            Self::Entity { iid, .. } => {
                app.follow_entity(iid);
            }
            Self::Level(iid) => {
                if let Some((key, _)) = app.project.as_ref().and_then(|p| p.level_by_iid(iid)) {
                    app.navigate_level(key, true);
                    app.show_panel(Some(Panel::Level));
                }
            }
        }
    }
}

fn labeled_links<'a>(
    project: &'a Project,
    owner: &'a Value,
) -> impl Iterator<Item = EntityLink<'a>> {
    let defs = if owner["defUid"].is_number() {
        search::entity_field_defs(project, owner)
    } else {
        &project.json["defs"]["levelFields"]
    };
    entity_links(owner).map(move |mut link| {
        if let Some(def) = canvas::values(defs)
            .iter()
            .find(|d| d["identifier"] == link.field)
        {
            link.field = definition_names::label(def, link.field);
        }
        link
    })
}

pub(super) fn menu(
    ctx: &egui::Context,
    project: &Project,
    index: &mut reference_index::ReferenceIndex,
    key: LevelKey,
    entity: &Value,
    links: &mut Vec<Target>,
) -> Row<Command> {
    let iid = text(entity, "iid", "");
    index.refresh(project);
    let mut items = Vec::new();
    for link in labeled_links(project, entity) {
        let found = index.find(project, link.iid);
        items.push(row(ctx, project, key, &link, found.as_ref(), false, links));
    }
    for found in index.sources(project, iid) {
        for link in labeled_links(project, found.entity).filter(|link| link.iid == iid) {
            items.push(row(ctx, project, key, &link, Some(&found), true, links));
        }
    }
    // Level fields also support EntityRef. Summary reads keep tile buffers cold.
    if canvas::values(&project.json["defs"]["levelFields"])
        .iter()
        .any(|f| matches!(f["__type"].as_str(), Some("EntityRef" | "Array<EntityRef>")))
    {
        for level in project
            .iter_level_keys()
            .filter_map(|k| project.level_summary(k))
        {
            for link in labeled_links(project, level).filter(|link| link.iid == iid) {
                let mut item = Row::new(link_name(ctx, &link, true), Command::Follow(links.len()));
                item.detail = Some(format!(
                    "{} · {}",
                    crate::app::definition_names::label(level, ""),
                    locale::tr_ctx(ctx, "Level properties")
                ));
                links.push(Target::Level(text(level, "iid", "").into()));
                items.push(item);
            }
        }
    }
    let name = if items.is_empty() {
        "No entity references"
    } else {
        "Entity references"
    };
    Row::submenu(label(ctx, name), items).icon(egui::include_image!("../../assets/icons/link.svg"))
}

fn link_name(ctx: &egui::Context, link: &EntityLink<'_>, incoming: bool) -> String {
    let direction = locale::tr_ctx(
        ctx,
        if incoming {
            "Referenced by"
        } else {
            "References"
        },
    );
    let mut name = format!("{direction} · {}", link.field);
    if let Some(i) = link.index {
        name.push_str(&format!("[{i}]"));
    }
    name
}

fn row(
    ctx: &egui::Context,
    project: &Project,
    key: LevelKey,
    link: &EntityLink<'_>,
    found: Option<&EntityMatch<'_>>,
    incoming: bool,
    links: &mut Vec<Target>,
) -> Row<Command> {
    let name = link_name(ctx, link, incoming);
    let mut row = Row::new(name, Command::Follow(links.len()));
    let Some(found) = found else {
        row.enabled = false;
        row.detail = Some(format!(
            "{} · {}",
            locale::tr_ctx(ctx, "Missing target"),
            link.iid
        ));
        return row;
    };
    let level = project
        .level_summary(found.level)
        .expect("entity from level summary");
    let e = found.entity;
    let description = format!(
        "{} · {}  ({}, {})",
        crate::app::definition_names::label(level, ""),
        entity_title(project, e),
        e["__grid"][0],
        e["__grid"][1]
    );
    row.detail = Some(description);
    links.push(Target::Entity {
        iid: text(e, "iid", "").into(),
        local: (key == found.level).then_some(Hit {
            layer: found.layer_index,
            cell: [0; 2],
            element: Element::Entity(found.entity_index),
        }),
    });
    row
}
