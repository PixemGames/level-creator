# 用 Level Creator MCP 编辑实体与定义

用 [README 中的启动命令](../README.md#让-ai-助手编辑关卡mcp)连接 Rust 版编辑器。先查 `tools/list` 获得当前版本的参数、可选枚举值和属性范围。以下示例只列工具的 `arguments`，请把示例 UID 和 IID 换成实际返回值。

## 从工程定义开始

用 `get_definitions` 读取工程定义。定义用数字 UID 标识，关卡、图层和实体实例用字符串 IID 标识。创建后直接使用响应中的 UID。更新只提交要修改的属性。

| 对象 | 创建 | 修改 | 删除 | ID 参数 |
| --- | --- | --- | --- | --- |
| 实体类型 | `add_entity_definition` | `update_entity_definition` | `remove_entity_definition` | `def_uid` |
| 实体或关卡字段 | `add_field_definition` | `update_field_definition` | `remove_field_definition` | `field_uid` |
| 本地枚举 | `add_enum_definition` | `update_enum_definition` | `remove_enum_definition` | `enum_uid` |

1. 用 `add_enum_definition` 创建一组能力。可选的 `colors` 按 ID 设置 RGB 整数，传 `null` 清除对应颜色。

```json
{"identifier":"Ability","values":["WALL_CLIMB","DASH"],"colors":{"DASH":16756736}}
```

2. 用 `add_entity_definition` 新建装置。宽高为像素，轴心使用 0 到 1 的比例。

```json
{"identifier":"ability_device","width":40,"height":40,"properties":{"pivotX":0.5,"pivotY":1,"color":"#77ECE0"}}
```

3. 假设上一步返回的 `def_uid` 为 31，调用 `add_field_definition` 给它增加能力字段。

```json
{
  "def_uid":31,
  "identifier":"ability",
  "type":"LocalEnum.Ability",
  "default":"WALL_CLIMB",
  "properties":{"canBeNull":false,"editorDisplayMode":"ValueOnly","editorDisplayPos":"Above","editorAlwaysShow":true}
}
```

- 创建关卡字段时省略 `def_uid`。数组使用元素类型配合 `is_array: true`，如 `type: "Point"`。默认值使用单个元素的类型。修改默认值时传 `default`，清除默认值时传 `null`。
- 更新实体或字段名称时把新 `identifier` 放入 `properties`。UID、字段类型和内部存储结构受保护。
- `update_enum_definition` 接受新的 `identifier`、完整有序的 `values` 或 `colors`。已有选项按 ID 保留图标、颜色等元数据。改名时用 `rename_enum_value`，如 `{"enum_uid":30,"old":"DASH","new":"SPRINT"}`，一并更新使用它的字段和默认值。外部枚举由外部源维护。
- 删除有实例的类型、已填写的字段、被引用的枚举或枚举项时，工具默认拒绝会丢失数据的操作。确认需要连同数据删除时才传 `allow_loss: true`。如果其他字段限定只能引用这个实体类型，先调整这些引用限制。

## 原地转换和批量放置

用 `list_levels`、`get_level` 和 `get_layer` 获取各级 IID。已知实体 IID 可直接用 `get_entity`。原地转换前，在新类型上创建需要沿用的同名同类型字段，例如 `game_id`。

用 `convert_entity` 把旧装置转成上面的类型，再指定该实例解锁的能力。

```json
{"level_iid":"level-a","layer_iid":"actors-a","entity_iid":"old-device","def_uid":31,"fields":{"ability":"DASH"}}
```

转换保留 IID、轴心坐标、实例顺序以及兼容字段的显式赋值。新尺寸遵循目标定义。未匹配的已填字段默认阻止转换，明确要丢弃时传 `allow_field_loss: true`。引用类型、图层标签或数量限制冲突会阻止转换。涉及双向引用时先断开相关连接，转换后重新建立。

`edit_entities` 按顺序接受 `add_entity`、`move_entity`、`resize_entity`、`set_entity_fields`、`convert_entity` 和 `remove_entity`。可操作不同关卡。批次内禁止嵌套批次、保存或重载。以下示例假定工程已有可拉伸的教学区域类型 32。

```json
{
  "operations":[
    {"tool":"set_entity_fields","arguments":{"level_iid":"level-a","layer_iid":"actors-a","entity_iid":"old-device","fields":{"ability":"WALL_CLIMB"}}},
    {"tool":"add_entity","arguments":{"level_iid":"level-b","layer_iid":"actors-b","def_uid":32,"x":1056,"y":312,"width":192,"height":120,"fields":{"game_id":"teach_climb_wall","tutorial":"WALL_CLIMB","direction":"AUTO"}}}
  ],
  "checks":{"grid_aligned":["tutorial_zone"],"non_overlapping":["tutorial_zone"]}
}
```

返回的 `results` 与操作一一对应，新建实例的 IID 位于相应结果中。报错中的 `operations[i]` 从 0 开始计数。执行失败或末尾校验失败时，整批撤回，保留该批次之前的会话状态。成功后仍需调用 `save_project` 写入磁盘。

## 保存前校验

`validate_project` 读取会话内的最新数据，不写磁盘。检查字段与定义、引用、实体 IID、图层标签和数量限制等。返回 `valid`、`issues` 与 `dirty`。每条问题包括代码、说明和可用的定位 IID。

```json
{
  "checks":{
    "unique_fields":["game_id"],
    "group_by_level_field":"map_id",
    "grid_aligned":["tutorial_zone"],
    "non_overlapping":["tutorial_zone"],
    "expected_fields":[{"entity_iid":"old-device","fields":{"ability":"WALL_CLIMB"}}]
  }
}
```

- `unique_fields` 逐字段检查实体非空值的唯一性，默认范围为整个工程。指定 `group_by_level_field` 后，拥有相同关卡字段值的关卡共用一个检查范围。
- `grid_aligned` 用图层网格检查指定类型的左上角和宽高。`non_overlapping` 检查同一关卡内所列类型的矩形，边缘相接允许。几何计算包含轴心和图层偏移。
- `expected_fields` 按 IID 核对关键实例的字段，实例丢失也会报告。每个 IID 写一条，可同时核对多个字段。
- `edit_entities` 和 `save_project` 传 `validate: true` 执行基础检查，传入 `checks` 自动启用基础检查和所列附加条件。每次调用独立指定，省略时沿用原有流程。保存校验失败时，磁盘不变，未保存编辑仍可继续修正。游戏内部的房间边界和通关条件仍需要项目自身的构建和测试。
