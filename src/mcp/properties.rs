use super::*;
pub(super) const DEF: Argument = Argument("def_uid", INT32, true);
pub(super) const NAME: Argument = Argument("identifier", Kind::Iid, true);
pub(super) const FIELD_UID: Argument = Argument("field_uid", INT32, true);
pub(super) const ENUM_UID: Argument = Argument("enum_uid", INT32, true);
pub(super) const ALLOW_LOSS: Argument = Argument("allow_loss", Kind::Bool, false);
pub(super) const DEFAULT: Argument = Argument("default", Kind::Any, false);
pub(super) const CHECKS: Argument = Argument(
    "checks",
    Kind::Object(&[
        Argument("unique_fields", Kind::Strings, false),
        opt("group_by_level_field", Kind::Iid),
        opt("expected_fields", Kind::ObjectArray(&[ENTITY, FIELDS])),
        Argument("grid_aligned", Kind::Strings, false),
        Argument("non_overlapping", Kind::Strings, false),
    ]),
    false,
);
pub(super) const ENTITY_PROPERTIES: Kind = Kind::Object(&[
    opt("identifier", Kind::Iid),
    opt("doc", Kind::Nullable(&Kind::Text)),
    opt("tags", Kind::Strings),
    opt("color", Kind::Color),
    opt("width", PIXELS),
    opt("height", PIXELS),
    opt("pivotX", Kind::Unit),
    opt("pivotY", Kind::Unit),
    opt("resizableX", Kind::Bool),
    opt("resizableY", Kind::Bool),
    opt("keepAspectRatio", Kind::Bool),
    opt("minWidth", Kind::Nullable(&PIXELS)),
    opt("minHeight", Kind::Nullable(&PIXELS)),
    opt("maxWidth", Kind::Nullable(&PIXELS)),
    opt("maxHeight", Kind::Nullable(&PIXELS)),
    opt("allowOutOfBounds", Kind::Bool),
    opt("exportToToc", Kind::Bool),
    opt("maxCount", NONNEGATIVE_INT32),
    opt(
        "limitScope",
        Kind::Choice(&["PerLayer", "PerLevel", "PerWorld"]),
    ),
    opt(
        "limitBehavior",
        Kind::Choice(&["PreventAdding", "MoveLastOne", "DiscardOldOnes"]),
    ),
    opt("showName", Kind::Bool),
    opt("hollow", Kind::Bool),
    opt("fillOpacity", Kind::Unit),
    opt("lineOpacity", Kind::Unit),
    opt("tileOpacity", Kind::Unit),
    opt(
        "renderMode",
        Kind::Choice(&["Rectangle", "Ellipse", "Tile", "Cross"]),
    ),
    opt(
        "tileRenderMode",
        Kind::Choice(&[
            "Cover",
            "FitInside",
            "Repeat",
            "Stretch",
            "FullSizeCropped",
            "FullSizeUncropped",
            "NineSlice",
        ]),
    ),
    opt("tilesetId", Kind::Nullable(&INT32)),
    opt("tileRect", Kind::Nullable(&TILE_RECT)),
    opt("uiTileRect", Kind::Nullable(&TILE_RECT)),
]);
pub(super) const TILE_RECT: Kind = Kind::Object(&[
    Argument("tilesetUid", INT32, true),
    Argument("x", NONNEGATIVE_INT32, true),
    Argument("y", NONNEGATIVE_INT32, true),
    Argument("w", PIXELS, true),
    Argument("h", PIXELS, true),
]);
pub(super) const FIELD_PROPERTIES: Kind = Kind::Object(&[
    opt("identifier", Kind::Iid),
    opt("doc", Kind::Nullable(&Kind::Text)),
    opt("canBeNull", Kind::Bool),
    opt("min", Kind::Nullable(&Kind::Number)),
    opt("max", Kind::Nullable(&Kind::Number)),
    opt("arrayMinLength", Kind::Nullable(&NONNEGATIVE_INT32)),
    opt("arrayMaxLength", Kind::Nullable(&NONNEGATIVE_INT32)),
    opt("regex", Kind::Nullable(&Kind::Text)),
    opt("acceptFileTypes", Kind::Nullable(&Kind::Strings)),
    opt(
        "editorDisplayMode",
        Kind::Choice(&[
            "Hidden",
            "ValueOnly",
            "NameAndValue",
            "EntityTile",
            "LevelTile",
            "Points",
            "PointStar",
            "PointPath",
            "PointPathLoop",
            "RadiusPx",
            "RadiusGrid",
            "ArrayCountWithLabel",
            "ArrayCountNoLabel",
            "RefLinkBetweenCenters",
            "RefLinkBetweenPivots",
        ]),
    ),
    opt(
        "editorDisplayPos",
        Kind::Choice(&["Above", "Center", "Beneath"]),
    ),
    opt("editorAlwaysShow", Kind::Bool),
    opt("editorShowInWorld", Kind::Bool),
    opt("editorDisplayColor", Kind::Nullable(&Kind::Color)),
    opt("editorDisplayScale", Kind::Number),
    opt("editorCutLongValues", Kind::Bool),
    opt("editorTextPrefix", Kind::Nullable(&Kind::Text)),
    opt("editorTextSuffix", Kind::Nullable(&Kind::Text)),
    opt("useForSmartColor", Kind::Bool),
    opt("exportToToc", Kind::Bool),
    opt("searchable", Kind::Bool),
    opt("allowOutOfLevelRef", Kind::Bool),
    opt(
        "allowedRefs",
        Kind::Choice(&["Any", "OnlySame", "OnlyTags", "OnlySpecificEntity"]),
    ),
    opt("allowedRefsEntityUid", Kind::Nullable(&INT32)),
    opt("allowedRefTags", Kind::Strings),
    opt("tilesetUid", Kind::Nullable(&INT32)),
]);
pub(super) const fn opt(name: &'static str, kind: Kind) -> Argument {
    Argument(name, kind, false)
}
