# Level Creator

正在进行的全 Rust 原生桌面移植，包含窗口、界面、GPU 画布和编辑核心，无 Electron、WebView、JavaScript 或 Haxe 运行时。

核心编辑、数据和导出链路已实现，原版 icons、字体、图集、发布说明图片及完整 examples 已复用。功能实现、原生 UI 与实际验证分开记录在[功能对照表](docs/status/parity.md)和[验收报告](docs/status/acceptance-report.md)中；测试通过或局部像素一致不代表全部界面状态和平台已完成保真验收。

当前移植对照为 LDtk 1.5.4 预览版，使用 [deepnight/ldtk 的固定提交](https://github.com/deepnight/ldtk/tree/53cfd5392e7cbbf83730cba6ff0330884a6d48d8)。已有的数据语料检查仍使用 [1.5.3 的固定提交](https://github.com/deepnight/ldtk/tree/2b7b5512f2f88fa281cb6492debbb26ead7838d4)。

## 运行

安装 `just` 后，可在项目目录执行：

```sh
just push
just push "提交说明"
just pull
just run
just run examples/original/Typical_TopDown_example.ldtk
```

`just push` 将已有提交推送到当前分支的上游（当前为 `origin/main`）。`just push "提交说明"` 会先暂存全部改动，有改动时提交，再推送。`pull` 仅允许快进更新。`run` 默认编译并启动 debug 版本，保留传入参数；运行状态和错误同时写入终端和应用日志，重复状态不会每帧刷屏。默认开启 `RUST_BACKTRACE=1`，可用已有环境变量覆盖。

也可直接使用脚本：

```sh
scripts/run
scripts/run examples/original/Typical_TopDown_example.ldtk
```

在首页「示例」中打开 [Animated Tiles Molten Spring（熔泉洞窟）](examples/original/Animated_Tiles_Molten_Spring.ldtk)，再勾选关卡左侧「显示」中的「预览图块动画」。池塘水面同步起伏，瀑布高光逐行下移，岩浆冒泡，三支火把的火苗各自摇曳。地形和四组动画共用 `Molten_Spring` 图集。点击 T 右侧的「图块动画」即可编辑帧和时长，火把对应主图块 #220。

[Animated TopDown Willow Lake（柳湾湖）](examples/original/Animated_TopDown_Willow_Lake.ldtk) 是俯视水景示例，图集从提供的 `bJPExY.gif` 拆帧整理而成。在 `Terrain`（F4）选 `Grass` 画草地，选 `Highland` 画高地。相邻高地会连成一片，朝南露出岩壁；切回草地可以削平高地，右键擦除会露出底土。在 `Lake_Water`（F3）选 `Water`，左键画水、右键擦除。编辑器会按相邻水格自动铺出水面、直岸、凸角和凹角。开启「显示 → 预览图块动画」，新画的岸线会随原湖岸一起起伏；高地溪流、瀑布、睡莲与石块也可同时预览。

首页「示例」里还有两张多层视差地图。滚轮放大，按住鼠标中键拖动画布即可观察，不用开启图块动画：

- [俯视视差 · 沉水花园](examples/original/Parallax_TopDown_Sunken_Garden.ldtk)：斜向拖动，观察池底石纹、浮叶和石桥的相对位置。池底和浮叶分别在 X、Y 两轴设置了 55% 和 22% 视差，桥和岸边保持对齐。
- [横版视差 · 雾谷高架桥](examples/original/Parallax_Platformer_Mist_Viaduct.ldtk)：左右拖动，观察远塔（X 80%）、中景水道（X 45%）和前景平台（0%）。所有层的 Y 视差都是 0%。按 **L → 图层常规设置 → 视差** 可调整各层。

脚本使用 `PATH` 上的 Cargo。首次安装 Rust 可运行 `scripts/bootstrap-rust`，rustup 默认使用当前用户的 `~/.cargo` 和 `~/.rustup`。安装后打开新终端即可在各项目中使用。

Linux 的 X11 运行环境还需要 Vulkan 驱动与 `libxkbcommon-x11`；Ubuntu/Debian 对应运行库为 `libvulkan1`、`libxkbcommon-x11-0`。GUI CI 使用独立 Xvfb 显示和 Mesa lavapipe，实际适配器及硬件验收范围见[GUI/GPU 记录](docs/status/gui-platform-acceptance.md)。

在 Mac 上构建便携 ZIP：

```sh
just build
just build -m debug
just build -t mac -m debug
just build -t mac -a arm64
just build -t mac -a x86_64
just build -t win -m release
just build -t linux -m release
```

`-t` 默认是 `all`，依次构建 macOS、Windows 和 Linux。`-m` 默认是 `release`。macOS 默认使用本机工具链的架构，也可通过 `-a arm64` 指定 Apple Silicon，或通过 `-a x86_64` 指定 Intel Mac。`-t all` 搭配 `-a` 时，该参数只选择 macOS 的架构。

构建成功后直接在 `dist/` 生成 ZIP。文件名格式为 `平台-架构-模式-YYYYMMDD-HHMMSS.zip`，时间为命令开始时的本地时间。同一次 `-t all` 构建共用一个时间戳。ZIP 包含可执行文件、原版资源、示例和许可文件。

| `-t` | 构建目标 | 产物示例 |
|---|---|---|
| `mac` | 本机 macOS 架构 | `dist/mac-arm64-debug-20261124-213915.zip` |
| `mac -a x86_64` | Intel Mac | `dist/mac-x86_64-release-20261124-213915.zip` |
| `win` | `x86_64-pc-windows-gnu` | `dist/win-x86_64-release-20261124-213915.zip` |
| `linux` | `x86_64-unknown-linux-gnu`，glibc ≥ 2.28 | `dist/linux-x86_64-release-20261124-213915.zip` |

本机 macOS 构建可以直接使用 Homebrew Rust。跨平台或跨架构构建需要已安装并选中的 Rustup 工具链，脚本会为它按需安装缺少的 Rust target。Windows 使用 [Homebrew MinGW](https://formulae.brew.sh/formula/mingw-w64)，缺少编译器时执行 `brew install mingw-w64`。编译器运行库静态链接。Linux 构建所需的 [cargo-zigbuild](https://github.com/rust-cross/cargo-zigbuild) 0.21.8 和 Zig 0.15.2 会自动安装到 `~/.cargo/cross`，已设置 `CARGO_HOME` 时使用其 `cross` 子目录。其他项目可以通过 Cargo 的 `bin` 目录调用这两个命令。首次安装需要网络，后续构建复用已安装的工具和缓存。

这些命令使用 `Cargo.lock` 构建当前源码并打印最终路径。Linux 运行时仍需 Vulkan 驱动及 X11/Wayland 运行库。Windows/Linux 的交叉编译与目标系统的 GUI 运行分别验收；本地构建记录见 [构建命令验收](docs/status/build-command.md)。

macOS ZIP 解压后，在 Finder 中双击 `Level Creator.app` 即可打开。Windows 和 Linux ZIP 解压后，从 `level-creator/` 内运行 `level-creator.exe` 或 `level-creator`。单独打包本机 Release 应用可运行：

```sh
scripts/package-macos
```

生成 `dist/Level Creator.app`。四平台已通过六场景原生 GUI 和三项 GPU 自动验收，CI 实际使用的虚拟/软件驱动与物理 M6、RTX 2060 验证范围见 [GUI/GPU 记录](docs/status/gui-platform-acceptance.md)。包支持 Finder 打开 .ldtk，并保留原版默认文件关联。

打包后可运行 `scripts/verify-macos-bundle`，使用独立设置和复制的示例检查含空格/中文路径的冷启动、运行时打开文件与进程复用；结束时关闭本次测试创建的进程。

## 用多张 PNG 组成图集

多个图集可以共用源图。工程中的图集路径、UID 和图块编号保持原样。如果路径指向的 PNG 存在，编辑器直接读取它。如果文件不存在，编辑器会查找同目录的 `atlas.json`，按 `atlases` 中匹配的文件名在内存里组合图集。

下面的 `Sheet.png` 有 2 列、2 行，每格 16 像素。第一行来自 32×16 的 `patterns.png`，第二行左侧来自 16×16 的 `detail.png`，右侧留空。

```json
{
  "version": 1,
  "tileSize": 16,
  "columns": 2,
  "rows": 2,
  "sources": {
    "patterns.png": { "columns": 2, "rows": 1, "runs": [[0, 0, 2]] },
    "detail.png": { "columns": 1, "rows": 1, "runs": [[0, 2, 1]] }
  },
  "atlases": { "Sheet.png": ["patterns.png", "detail.png"] }
}
```

`runs` 每项按顺序填写源起始格、目标起始格和连续格数。编号从 0 开始，按各自列数从左到右逐行换行。目标格不能重叠或越界，未填格保持透明。源图须为同目录下的静态 PNG，尺寸要与声明一致，不支持子路径或符号链接。

保存源图或修改组合规则后，相关图集会自动刷新。导出 Tiled 地图时，编辑器在导出目录写出对应的 `<图集标识符>.atlas.png`。其他工具若只支持普通 PNG，需要先生成完整图集。

## 显示名称和标签

「显示名称」可填写中文或其他语言，也可以重名。留空或只填空白时显示原标识符。画布优先显示名称，悬停在文字上可以查看标识符。列表、下拉菜单和搜索结果中同时显示两者时，采用「显示名称 · 标识符」。中点与标识符使用相同的小号灰字，分隔符不会写入工程。项目搜索支持两种名称。

| 对象 | 编辑位置 |
| --- | --- |
| 世界、关卡 | 按 `Shift+W` 打开世界设置，或按 `C` 打开当前关卡属性，在标识符下方填写。切换单世界和多世界布局会保留世界显示名称。 |
| 图层、整数网格分组和网格值 | 按 `L` 打开项目图层。在图层常规设置里改图层名称，在各分组和网格值的标识符旁填写名称。 |
| 实体、实体字段 | 按 `E` 打开项目实体。实体和每个字段的标识符下方都可以填写名称。 |
| 关卡字段 | 在关卡字段定义的常规设置中填写，所有关卡共用。 |
| 枚举、枚举值 | 按 `U` 打开枚举，在枚举标识符下方或枚举值右侧填写。外部枚举的名称保存在本工程中，源文件保持不变。 |
| 图块集、已保存的图块选区 | 按 `T` 打开图块集，在属性面板填写图块集名称，在各选区的图块数量上方填写选区名称。 |
| 实体实例 | 选中画布上的实体，填写「实例备注」。画布、搜索和引用选择优先使用实例备注，留空后依次使用实体显示名称、标识符。 |
| 图块动画 | 按 `M` 打开图块动画，选择项目图集和动画，在动画设置中填写。列表可按名称或图块编号搜索。 |
| 自动规则 | 选中规则，在详情里填写「规则备注」。悬停规则可查看备注，单独修改备注不会重建图层。 |

枚举名和枚举值的标识符只能使用英文字母、数字和下划线，首位不能是数字。例如枚举名用 `Weather`，枚举值用 `LIGHT_RAIN`，显示名称可分别填「天气」「小雨」。输入无效时保留原标识符和引用。

需要把字符串作为标识符使用时，在字段定义中勾选「仅允许英文标识符」。启用后，非空值遵循上面的英文规则。该选项保存在字段定义的 `levelEditor.identifierOnly` 中，普通文本字段默认不启用。

显示名称和备注保存在对应对象的 `levelEditor.displayName` 中，图块动画名称保存在 `levelEditor.tileAnimations[].displayName` 中。独立保存关卡时，关卡名称跟随对应的 `.ldtkl` 文件。修改名称会保留原有的标识符、UID、实例引用、枚举值和文件名。读取游戏数据时继续使用标识符和原始值。

标签可以直接输入各语言的文字、组合音标、十进制数字和下划线，至少需要一个文字或数字。标签区分大小写，不能包含空白字符或其他标点。例如 `角色`、`Quest`、`ABC_Def` 和 `敵_01` 都可用。输入无效标签时，按回车可继续修改。重命名多个定义共用的标签时，可以选择只改当前定义或在同类定义中统一改名。

## 选择和绘制

打开工程或进入其他关卡时默认使用**选择模式**。画布左侧绿色「编辑」区有两个工具，亮框表示当前工具。切换图层时保留当前模式。单层模式下切换图层会清除原选区。

多层模式下，只要有一个选中的元素在切层后变为全透明，编辑器就会取消整个选区。如果原图层只是变为半透明，或选框只覆盖了该层的空白处，选区会保留。隐藏当前实体层时，同时取消实体选择并关闭对应的属性面板。

macOS 的 `Option` 对应 `Alt`，`Cmd` 对应 `Ctrl`。绿色提示条会随工具切换。

| 画布操作 | 选择模式 `V` | 笔刷模式 `B` |
| --- | --- | --- |
| 左键 | 优先选当前图层，拖动已选元素才会移动。点空白处取消选择，从空白处拖动框选 | 单击放置，拖动连续绘制 |
| Shift + 左键 | 加选，拖动追加框选 | 图块和整数网格层单击填充，拖动绘制矩形 |
| Alt + 左键 | 在同一位置连续点击，循环选取重叠元素，可选回起始图层。跳过隐藏、锁定和禁止选取的图层 | 临时拾取 |
| 右键 | 单击打开菜单，拖动平移画布 | 擦除 |
| Alt + 右键 | 打开画布菜单 | 打开画布菜单 |

**拾取印章**　在图块层中，用 `V` 左键或 `B` 按住 `Alt`（macOS 用 `Option`）点左键。第一次点选整枚印章，再用同样的操作点其中一格，只选该格。笔刷模式下，当前层的完整印章优先于遮挡它的其他层元素。两次点击可以间隔任意时间。直接拖动已选印章会整体移动。选区和笔刷同步，包括水平、竖直翻转。

识别依据是图块集里已保存的「印章」和画布上的图块排列。缺块、翻转不一致或任一成员格叠放了其他图块时，按原有规则选单格。印章轮廓中的空位不参与选择。随机选区沿用原有拾取规则。

框选以左键按下和松开的位置为准。点选和框选都会跳过隐藏、锁定、完全透明的图层，以及禁止在非活动状态下选取的图层。

单击调色板中的实体、整数网格值或图块，或按 `I` 从地图成功取样，会切到笔刷。按 `Esc` 返回选择模式。粘贴时左键确认落点，按 `Esc` 取消。

在画布上按住空格立即显示手形，按住左键抓取平移，松开左键恢复手形。先松开空格也会立即停止平移或缩放，恢复当前工具。轻按空格适配视图。中键拖动也能平移，滚轮或空格加右键上下拖动可缩放。

`~` 世界视图，双击关卡进入，`1–0` 选择图层，`G` 网格，`X/Y` 瓦片翻转。Cmd/Ctrl+S 保存，Cmd/Ctrl+Z 撤销，Cmd/Ctrl+Y 或 Cmd/Ctrl+Shift+Z 重做。

新建先选择位置，保存成功后进入编辑器；Home 可导入 Ogmo、打开全部官方示例和最近工程、浏览备份。支持 IntGrid/Tiles/AutoLayer/Entities、自动规则与向导、混合选择/剪贴板、Point/EntityRef/数组默认、多世界、定义和枚举编辑、所有原版导出、自定义命令/钩子、资源重载、备份/崩溃恢复及多语言文本编辑器。重复导入遇到已有同名工程会使用新文件名，保留原文件。

打开工程后，可在「项目导出」中选择 `Tiled JSON (.tmj)` 或 `Tiled TMX`。导出目录包含每个关卡的地图和对应的 `.world` 文件。在 Tiled 中使用「World → Load World」可按原世界坐标查看多张地图。

## 在绘制区使用右键菜单

选择模式下直接单击右键。两种模式都可按住 `Alt`（macOS 用 `Option`）再点右键。菜单以按下右键时的位置为准，打开后可以松开 `Alt`。在笔刷模式直接按右键擦除，按住空格拖动左键仍然平移画布。按 `Esc` 或点菜单外可关闭菜单。菜单打开时，可使用当前菜单中显示的复制、剪切和删除快捷键，操作对象与点击该菜单项一致。

鼠标悬停在省略的文字上可查看完整名称。长列表可以滚动，重新打开菜单会从顶部显示。切换单层模式或仅显示瓦片时，菜单会更新当前可选的对象。

- **重叠和跨层对象**　单个对象的编辑、清除和填充只作用于当前图层。要操作其他层的对象，先展开「选择此处对象」，悬停查看高亮范围，点选后再打开菜单。可以从空心区域框内选中它。隐藏图层和禁止在非活动状态下选择的图层不参与候选。
- **实体**　标题显示实体名称和单值枚举值，优先使用决定实体图标的枚举。可编辑实例属性、打开实体定义、复制名称或 IID。用「选取为画笔」或「创建副本」保留实例配置，移动预览后左键放置，按 `Esc` 退出。
- **地形和瓦片**　取样、清除当前格、用当前画笔填充或选择连续区域，也可选中本层所有同类格。悬停「填充连续区域」可预览范围和格数，点击后才写入。连续区域按上下左右相邻判断，叠放瓦片按整格操作。支持自动规则或图集的图层提供相应入口。
- **选区**　在多选范围内打开菜单，可剪切、复制、创建副本、删除或取消选择。「在此粘贴」使用打开菜单时的位置。跨层粘贴时在子菜单确认目标图层。框选范围内没有选中内容的图层会保留落点原有内容。
- **空白位置**　可打开关卡属性、选择当前层的全部内容。选择实体层后，可按标签或最近使用记录放置实体。

复制粘贴、拖动复制、创建副本和整关复制都会为新实体分配新 IID，并保留自定义字段。若项目要求某个字段的值唯一，请在复制后按项目规则修改并检查。

剪切成功后，编辑器会取消选择并关闭对应的实体属性面板。在同一项目内首次成功粘贴时保留原 IID，再次粘贴会创建副本。跨关卡移动后要撤销，先在目标关卡撤销粘贴，再到原关卡撤销剪切。

「复制坐标」可选当前图层的格坐标、关卡内像素坐标或世界像素坐标。「从这里试玩」使用点击时的关卡内像素坐标。

### 追踪实体引用

在实体上用 `Alt + 右键` 打开「实体引用」。例如开关通过 `target` 字段关联一扇门，点击开关的「引用目标 · target」可找到门，点击门的「引用来源 · target」可回到开关。

- 悬停会高亮当前关卡中的关联实体。点击可跨关卡定位并打开属性面板。若引用来自关卡字段，点击会打开对应的关卡属性。
- 菜单按 IID 解析 `EntityRef` 和 `Array<EntityRef>`，数组下标从 0 开始。找不到目标时，该项会显示缺失的 IID 并禁用。普通字符串和外部文件中的引用不参与追踪。

### 跨关卡查找同类实体

在实体上按 `Alt + 右键`，展开「查找同类」。例如在一个敌人上选「全部 Enemy 实例」，可以看到项目里的所有同类实体。选 `Species = BAT` 则只列出其中的蝙蝠。菜单按实体定义和单值枚举精确匹配，枚举字段无需开启文本搜索。

在结果中输入关卡名、图层名、枚举值、已启用搜索的字段值或 IID 继续筛选。点击结果或用方向键选中后按回车，画布会定位到实例。目标图层已锁定时只定位和高亮。关闭后保留上一次普通项目搜索的关键词。

### 图层快捷操作

左键点眼睛切换显隐。右键点击眼睛或左侧图层行只打开菜单，按 `Esc` 退出会保留原来的显隐状态。也可以在绘制区按 `Alt + 右键` 展开「图层 + 当前图层名」。两处都可以切换可见性、仅显示此图层、显示所有图层和锁定或解锁。显隐沿用眼睛按钮和 `Shift` 单独显示的规则，会保存到当前关卡。每次「仅显示此图层」或「显示所有图层」只需撤销一次即可恢复先前的显隐组合。

锁定后，图层行显示锁图标。在当前锁定的实体层上，仍可通过绘制区菜单查看只读属性、复制标识、追踪引用和查找同类。该层仍然可见，画笔、擦除、框选和全选都会跳过它。如果剪贴板里有内容要写入锁定层，整次粘贴都会取消，解锁后可重新粘贴。锁定只在本次打开项目期间对当前关卡的图层实例生效，不写入地图，也不限制项目定义修改或撤销、重做。

### 从选区创建区域

1. 选择模式从空白处拖动左键，或在任一模式按住 `Alt + Shift` 拖动左键框选一个矩形。保持「选中空白格」开启，可以框选完全空白的位置。macOS 对应 `Option + Shift`。
2. 在框内按 `Alt + 右键`，展开「从选区创建区域」，按目标图层和像素尺寸选择区域。例如选 `light_zone` 创建光照区，或选 `particle_zone` 创建粒子区。
3. 在自动打开的属性面板中配置新区域。原有内容会保留。按一次 `Cmd/Ctrl + Z` 即可撤销创建。

菜单只列出允许放在可选实体图层上、横向和纵向都可调整大小的矩形实体。尺寸或比例不符合定义时该项会禁用。达到数量上限时保留原实例。多块选区和不规则的连续选区没有这个入口。

## 在世界视图新建和复制关卡

右键选择「新建关卡」后，移动鼠标预览新关卡的范围。网格吸附后仍会检查同一世界层的重叠。绿色时左键确认，红色时需换个位置，按 `Esc` 取消。多选关卡时，复制和删除只作用于菜单标明的单个关卡，合并会列出双方名称。

右键关卡选「复制」，或用世界面板里的复制按钮并确认。移动鼠标预览副本的位置。自由布局和 GridVania 以源关卡的实际尺寸检查同一世界层的重叠。绿色表示可以左键放置，红色表示位置被占用，边缘贴齐可以放置。线性布局按插入位置排列。按 `Esc` 取消，原关卡和项目内容保持不变。

## 在世界视图拆分和合并关卡

在「世界」面板使用自由布局（Free）。以下操作是本编辑器的扩展。

- **拆分**　右键单个关卡，选「拆分关卡」。移动鼠标选择网格线，按 `Tab` 在竖切、横切之间切换。绿线时单击预览位置，选择哪一侧保留原关卡名称和 IID，给另一侧命名。按 `Esc` 放弃。
- **处理红线**　切线穿过实体，或把实体与它的路径点分开时，画布会标出冲突，点击无法确认。把切线移到实体外，或退出后调整实体、巡逻点。切线贴着实体边缘可以通过。有大尺寸手绘瓦片时也要对齐该图层的网格。
- **合并**　按住 `Ctrl`（macOS 用 `⌘`）依次点选两个关卡，右键其中一个，选「合并关卡」。确认合并尺寸、补齐范围和保留的关卡，可另填名称。两个关卡必须在同一世界、同一深度，可以错位、大小不同或互不相邻。编辑器取两者的最小外接矩形，空缺处的 IntGrid 填 0，手绘层留空，自动图层按规则重算。原关卡重叠、合并区域占用同层第三个关卡或已绘制的图层无法对齐时，操作会停止。
- **检查结果**　实体的世界位置、IID 和自定义字段都会保留。编辑器更新项目内的实体引用，按位置换算路径点。关卡的单点字段在拆分后只跟随所在一侧，合并时优先使用所选关卡的值，空值可沿用另一关的点。检查两边的试玩出生点、背景、关卡属性，以及外部任务表或脚本里的名称引用。外部文件随项目保存更新。

每次拆分或合并都是一步操作，可立即在世界视图用 `Ctrl+Z` 撤销，按 `Ctrl+Shift+Z` 重做。macOS 用 `⌘` 替换 `Ctrl`。受影响关卡旧的局部绘制历史会清除，避免将旧网格写回新布局。

## 检查项目

桌面版打开已保存的工程，按 `P` 找到「项目检查（仅本机）」。点击齿轮可设置本机信任的程序、工作目录和参数。清空程序后保存可移除配置。配置按工程绝对路径保存在本机，不写入 LDtk 文件。检查程序和试玩程序分别配置，编辑器不会执行工程提供的命令。

点击「检查项目」会先保存改动，等待保存钩子成功，再在后台启动检查程序。请先保存外部表格。参数按双引号分组，`{project}` 表示已保存的工程路径，`{projectDir}` 表示所在目录。程序直接接收展开后的参数，不经过 shell。检查超时为 120 秒。检查期间再次保存工程，或检测到磁盘上的工程文件已更改时，编辑器会提示重新检查，旧结果作废。

只需要通过或失败时，程序成功返回 0 即可。要显示问题列表，可将参数设为 `--input {project} --output {report}`，让检查程序向 `{report}` 对应的临时文件写入 UTF-8 JSON。

```json
{
  "version": 1,
  "issues": [
    {"severity":"error","message":"出生点被挡住","level":"Cave","position":[72,48]},
    {"severity":"warning","message":"奖励说明为空","file":"data/tasks.xlsx","sheet":"tasks","row":7}
  ]
}
```

每项需要 `severity`（`error` 或 `warning`）和非空 `message`。可提供关卡标识符 `level`、实体 IID `entity` 或关卡左上角起算的像素坐标 `position`。点击「定位」优先查找实体。对于表格，`row` 从 1 起算，复制地址后在相应文件的名称框中粘贴即可跳到该行。编辑器不会自动打开报告指定的文件。

没有问题时写入空数组。含错误的报告即使退出码为 0 也显示错误。退出码非零但报告中没有错误、缺少报告、版本不符、超过 2 MiB 或超过 4096 条均按检查失败处理。

**可选的修改影响分析**　使用 `{report}` 的检查程序还可读取同目录下的 `report.changes.json`。编辑器以本次打开工程为基准，正常保存保留基准，重新打开或从磁盘重新加载会重置基准。没有差异时不生成该文件。临时目录随检查结束清理，项目文件与启动参数不变。

文件包含 `version: 1` 以及 `before`、`after` 两个按关卡 IID 索引的对象。每个关卡有 `id`、`world`（世界 X、Y、深度、像素宽高）、`fields`、`playtestPosition`（本关默认试玩点）、`grid`（IntGrid 摘要）、`art`（美术摘要）及以 IID 索引的 `entities`。每个实体含 `kind`、`px`、`size`、`fields`，字段按名称保存实际值。超过 2 MiB 时只传 `{"version":1,"tooLarge":true}`，常规检查仍可进行。

`art` 记录背景路径、图集引用、图层透明度和手绘图块的位置、编号、翻转、透明度与绘制顺序。只传摘要，忽略自动绘制结果和编辑器缓存。替换同路径的 PNG 或保存 Excel 不会改变摘要。

检查程序可在报告顶层追加 `"impacts":[{"severity":"impact","group":"传送门","message":"请验证出口","level":"Cave"}]`。位置字段与问题相同。编辑器按非空 `group` 汇总，点击「查看影响」展开。影响项不计入错误或警告，阻断性问题仍须写到 `issues`。

## 从编辑器启动试玩

打开已保存的工程，点击右上角「试玩」或「重载」旁的齿轮，进入「试玩设置」。填写启动程序、工作目录和参数。可以为同一工程添加多套配置，例如「单关」和「完整世界」。在弹窗下拉框中切换配置，点击「保存」即可记住选择。

**默认试玩点**　在世界视图或选择模式中右键单击关卡内的位置，选择「设为默认试玩点」。笔刷模式用 `Alt + 右键`，macOS 用 `Option + 右键`。按 `C` 打开「当前关卡 → 试玩」，可查看格坐标、修改局部像素坐标或清除。格坐标按项目默认网格计算。坐标随关卡保存，支持撤销与重做。拆分时跟随所在部分，合并时优先使用保留关卡的点，裁出边界会清除。

选中关卡，按 `Cmd+F5`（Windows 和 Linux 用 `Ctrl+F5`）或点击右上角「试玩」从默认出生点启动游戏。首次使用会打开配置，填写后可选择「保存并试玩」。将鼠标悬停在「试玩设置」和「项目检查」各字段旁的 `?` 上可查看说明。配置按工程文件的绝对路径保存在本机，不写入地图。移动或另存工程后需要重新配置。

在世界视图里右键点击关卡内的位置，选择「从这里试玩」。编辑关卡时使用 `Alt + 右键`（macOS 用 `Option + 右键`）打开同一操作，选择模式也可直接单击右键，笔刷模式普通右键仍然擦除。`F1` 到 `F10` 按当前图层列表切换，`F5` 选择第 5 个可见图层。数字键 `1` 到 `0` 按原始顺序切换。

macOS 可能会用 `Cmd+F5` 切换旁白。如果系统截获组合键，可直接点击右上角「试玩」或「重载」。

使用 `{file}` 时，按试玩快捷键和点击「重载」都会沿用同一关卡的启动方式。普通试玩使用已保存的试玩点，未设置时由游戏决定。临时「从这里试玩」沿用上次选中的位置，修改或清除默认点后重载会改用新的设置。重新选点可换位置。换关后重载或关闭试玩再按试玩快捷键，使用默认出生点。

| 设置 | 示例 | 说明 |
| --- | --- | --- |
| 启动程序 | `./bin/my-game` | 可执行文件路径或 PATH 中的命令名。相对路径从工作目录开始解析。路径含空格也无需加引号。 |
| 工作目录 | `..` | 相对工程文件所在目录，留空时使用工程目录。 |
| 启动参数 | `-- --play {file}` | 适用于支持试玩请求文件的 Godot 客户端。其他程序按各自的命令行格式填写。 |

开头单独的 `--` 是 Godot 的分隔符，表示后面的参数交给游戏。游戏用 `--play` 读取编辑器生成的试玩请求文件，`{file}` 会自动替换成文件路径。手动填写时在 `--` 和 `--play` 之间留一个空格。

工程路径、关卡和选点坐标都在请求文件里，无需另填参数。选点以关卡左上角为原点，向右和向下为正，单位为像素。游戏负责吸附到网格并检查碰撞。

有未保存修改时，编辑器会先保存并等待保存钩子结束。若发生文件冲突或保存失败，请解决后重新点击「试玩」。启动后仍可继续编辑，普通配置在程序退出后可以再次启动。外部程序由你选择，请仅运行可信程序和工程。备份预览和 Mac App Store 版本不提供此入口。

### 其他程序的自定义参数

接入其他游戏时，请按其命令行格式设置。可用 `{level}` 和 `{levelUid}` 传递当前关卡的标识符和数字 UID，用 `{project}` 和 `{projectDir}` 传递工程文件和所在目录的绝对路径。游戏支持命令行坐标时可成对使用 `{x}` 和 `{y}`，默认出生点时两者均为 `-1`。

编辑器先按空格和英文双引号拆分参数，再替换占位符。路径中的空格不会拆分成多个参数。启动时直接调用程序，不解析管道、重定向或环境变量。若从桌面打开编辑器后找不到命令，可在「启动程序」中选择可执行文件的完整路径。

### 可选的试玩版本检查

项目可在 `world.ldtk` 旁放置 `world.playtest.json`，声明最低客户端修订号。例如 `{"version":1,"client":"Demo","minRevision":2}`。对应的 `Demo.exe` 或 `Demo.app` 旁放置 `Demo.playtest.json`，例如 `{"version":1,"client":"Demo","revision":3}`。两个文件均为不超过 4 KiB 的 UTF-8 JSON，修订号是正整数。这里的 `version` 表示文件格式。

试玩快捷键、从指定位置试玩、重载和项目检查都复用此规则。工程没有声明时沿用原流程。程序名匹配时缺少版本文件、格式有误或修订号过低都会提示更新。通过名称不同的包装命令启动时，由实际客户端在运行时检查。请完整解压，保留程序原名及旁边的版本文件。

如果客户端支持以下两种命令行格式，可在工程的 `world.playtest.json` 中添加 `"argumentPreset": "godot-playtest-v1"`。选择或粘贴名称和版本匹配的 `.exe` 或 `.app` 后，编辑器会为「试玩设置」补齐 `-- --play {file}`，为「项目检查」补齐 `--headless -- --check-project {project} --report {report}`。已保存的空白参数也会在启动时自动补齐。使用上述检查模板时，程序必须写入本次检查的报告，即使正常退出也不能省略。编辑器会把匹配客户端的旧试玩模板转换为简写，保留末尾的模式和预设选项。其他自定义配置保持原样。确认后点击「保存」才写入本机设置。清单不能指定程序路径或自定义命令行。省略模板或填写未知模板时，只校验版本，保留手动配置。

客户端在程序旁的版本文件中声明 `"shortPlay": true` 后，编辑器直接传递 `--play`。匹配模板的旧客户端未声明此项时，编辑器会在启动时把 `-- --play {file}` 中的 `--play` 换成 `--playtest`。已有配置中的 `{playtestFile}` 仍可用。自定义程序按填写的参数启动。

macOS 上使用此模板时，客户端可在 `.app` 旁的版本文件中声明默认窗口，例如 `"macosWindow": {"width":960,"height":540,"reserveHeight":60,"userDir":"DemoPlaytest"}`。宽高和垂直预留空间以屏幕点为单位。编辑器会根据可用区域和缩放比例，在 Godot 创建窗口前传入像素尺寸。已有 `~/Library/Application Support/DemoPlaytest/preferences/startup_display.cfg`、手填了引擎参数或未声明窗口时，沿用原启动方式。项目检查和运行中重载不设置窗口尺寸。

需要按整数倍选择首次试玩窗口时，可在 `macosWindow` 中设置 `"width":1280,"height":720`，并加入 `"adaptive":{"unit":[640,360],"maxPercent":75,"compact":[960,540]}`。此例在主屏宽高各 75% 以内选择能放入可用区的最大 640×360 整数倍，至少为 1280×720。若扣除 `reserveHeight` 后连 1280×720 也放不下，改用 960×540，并按可用宽高裁小。旧版编辑器会忽略 `adaptive`，继续使用固定宽高。

### 在原窗口重载关卡

支持此协议的游戏可以在参数中使用 `{file}`。编辑器会将它替换为临时 JSON 文件的绝对路径，并把运行期间的「试玩」按钮改为「重载」。游戏在启动时读取该文件，之后监视同一路径。每次重载都会在保存成功后原子替换文件，游戏可通过 `revision` 区分连续两次请求。进程结束后编辑器清理临时文件。切换工程或启动配置前先关闭当前试玩。

```json
{"version":1,"revision":1,"project":"/maps/example.ldtk","level":"cave","levelUid":12,"position":[253,151],"feedback":true}
```

`project` 是已保存工程的绝对路径，`level` 是关卡标识符，`levelUid` 是数字 UID（缺失时为 `null`）。「从这里试玩」和随后同一关卡的重载都会发送 `position`，内容为关卡内的 `[x,y]` 像素坐标。Level 的可选扩展 `levelEditor.playtestPosition` 保存相同格式的默认点，外部关卡写在对应的 `.ldtkl` 中。使用该点时请求同时发送 `position` 和 `"positionSource":"level"`。临时点优先，省略 `position` 时由游戏选择出生点。游戏需要自行支持读取和重载。编辑器不会再次执行外部程序，也不会向游戏发送控制台命令。

### 可选的试玩视口

在「试玩设置」中勾选「显示相机范围和玩家位置」并保存。开关按启动配置保存在本机，默认关闭，需使用 `{file}` 和支持视口回传的客户端。青绿色框表示游戏相机范围，黄色圆点表示玩家位置。切回编辑器时，会根据关卡标识符和 IID 定位到对应的世界和关卡。视口超出画布时平移，原缩放保持不变。关闭开关或退出游戏即可隐藏标记。

协议沿用试玩会话目录。客户端在成功回执里声明 `"viewportSupported":true`。开启时，`playtest.json` 多一个正整数 `viewport`，切回编辑器时更新此编号，关闭时移除此字段。仅该字段变化时更新视口反馈，保留关卡、进度和窗口焦点。只有新的 `revision` 才表示一次重载。

客户端在启动、重载、窗口尺寸稳定、失焦或收到新编号时，将快照原子替换到同目录的 `playtest.viewport.json`。编辑器通过系统文件通知读取，限定 4 KiB，按当前会话、`revision` 和 `request`（即 `viewport` 编号）匹配。坐标以关卡左上角为原点，单位为像素，`rect` 依次为左、上、宽、高。关卡的标识符和 IID 必须与工程一致。无对应关卡时传 `"view":null`。

```json
{"version":1,"revision":1,"request":2,"view":{"level":"cave","iid":"example-level-iid","rect":[60,20,480,270],"player":[253,151]}}
```

### 试玩失败时定位问题

「试玩失败」会显示程序启动失败的原因和程序路径。若游戏支持回执，还可显示地图校验或出生点错误。点击「定位」跳到对应关卡，闪烁标记实体或像素位置。关闭提示后，修正关卡再按试玩快捷键。只在发起试玩的工程内定位。

游戏可以忽略 `feedback`。需要反馈时，在 `playtest.json` 同目录先写临时文件，再原子重命名为 `playtest-<revision>.result.json`，每次请求写一次，UTF-8 JSON 不超过 64 KiB。成功可返回 `{"version":1,"revision":1,"ok":true}`。下面的错误回执指向关卡内的指定位置。

```json
{"version":1,"revision":1,"ok":false,"message":"Blocked position","messages":{"zh-CN":"该位置有障碍物"},"level":"cave","position":[253,151]}
```

错误回执需要 `message`。可选的 `messages` 提供本地化说明。`level` 指向实际出错的关卡，`entity` 可填写实体的 IID，优先于 `position`。编辑器按会话与请求编号读取回执，忽略旧编号。游戏的难度、角色能力等参数直接写在各自的启动配置中，编辑器原样传给程序。

## 界面语言

默认跟随系统界面语言。没有对应翻译时使用英文。按 F12 打开应用设置，在「常规 → 界面语言」选择跟随系统、English 或简体中文，设置会立即生效并在下次启动时保留。

中文界面的正文优先使用能同时显示汉字和拉丁字母的系统字体，英文界面优先使用系统西文字体。代码和命令优先使用系统等宽字体。缺少合适字体或字形时，编辑器使用备用字体。

## 让 AI 助手编辑关卡（MCP）

在「应用设置（F12）→ 高级选项 → AI 助手（MCP）」勾选「启用 MCP 服务」，点击最右侧的复制图标，将配置粘贴到 AI 客户端。在首页也能复制，所有工程共用同一份配置。复制图标左侧的圆形箭头可重启服务。

托管模式下，客户端通过 `level-creator --mcp-editor` 连接本机编辑器。服务可以在首页启动并列出工具。打开或首次保存工程后，AI 就能读取当前工程的磁盘版本。切换或关闭工程、另存为新路径、重启或关闭服务都会断开已绑定的会话，请提前让 AI 保存修改。客户端重新连接时会使用当前工程。退出编辑器会停止托管服务。

在 Codex 中注册托管模式时，将可执行文件替换为实际绝对路径。

```sh
codex mcp add level-creator -- "/path/to/level-creator" --mcp-editor
```

也可独立启动 MCP，固定使用一个本地 `.ldtk` 工程。独立进程由客户端管理，支持在编辑器关闭时工作。

```sh
codex mcp add level-creator -- "/path/to/level-creator" --mcp "/path/to/My Game/world.ldtk"
```

macOS 应用包中的可执行文件是 `/Applications/Level Creator.app/Contents/MacOS/level-creator`，Windows 使用发布包里的 `level-creator.exe`。其他 MCP 客户端可使用以下托管模式的 stdio 配置。

```json
{
  "mcpServers": {
    "level-creator": {
      "command": "/path/to/level-creator",
      "args": ["--mcp-editor"]
    }
  }
}
```

1. 用 `project_info`、`get_definitions`、`list_worlds`、`list_levels` 了解项目，再用 `get_level` 和 `get_layer` 确认关卡、图层和实体的 IID。
2. `paint_int_grid` 用图层网格坐标写入一个格子，值为 `0` 时清空。`paint_tile`、`erase_tile` 使用同样的网格坐标。`add_entity`、`move_entity` 使用相对于关卡原点的像素坐标，`remove_entity` 按实体 IID 删除。
   `get_layer` 返回 LDtk 原始数据，其中实体的 `px` 相对于图层原点。读取实体在关卡中的位置时，将 `px` 的两个分量分别加上图层的 `__pxTotalOffsetX` 和 `__pxTotalOffsetY`。
   已知实体 IID 时，可直接用 `get_entity` 传入 `entity_iid` 读取该实例及其自定义字段。返回的 `level_iid` 和 `layer_iid` 可用于[编辑实例](#用-mcp-修改自定义字段和实体尺寸)，`entity.px` 加上 `layer_offset_px` 即为关卡内的像素坐标。读取包含当前会话中尚未保存的修改。
   读取局部 IntGrid 可用 `get_int_grid_region`。传入 `level_iid`、`layer_iid`、从 0 开始的网格坐标 `x` 和 `y`，以及以格为单位的 `width` 和 `height`。每次最多读取 4096 格，`values` 从左到右、从上到下排列，包含会话内尚未保存的修改。
   同一 IntGrid 图层可调用 `paint_int_grid_cells`，传入 `level_iid`、`layer_iid` 和 `cells`（每项含 `x`、`y`、`value`）。重复坐标以最后一个值为准，任何无效格子都会使整批失败。`changed_cells` 返回实际改变的格子数。
   手工瓦片图层可调用 `paint_tile_cells` 或 `erase_tile_cells`，同样传入两个 IID 和 `cells`。绘制项含 `x`、`y`、`tile_id`、`src_x`、`src_y` 和可选的 `flips`（默认 `0`）。绘制按输入顺序覆盖，擦除项只需 `x`、`y`，会移除该格的所有叠放瓦片。任何无效项都会使整批失败。
3. 修改先保存在 MCP 会话内存中，调用 `save_project` 才会写入工程和外部关卡文件。保存前如果发现磁盘文件已更改，会保留会话中的修改并返回冲突。用 `reload_project` 读取磁盘版本，有未保存修改时必须显式传入 `discard_changes: true` 才会丢弃。退出会话会丢弃未保存修改。
   如果保存返回 `reload_required: true`，文件已经写入。可用 `project_info` 查询状态，调用 `reload_project` 成功后即可继续读取和编辑关卡。
4. 如果桌面编辑器同时打开了该工程，MCP 保存后可在外部修改提示中选择「从磁盘重新加载」查看结果。有未保存的桌面编辑时，编辑器会先询问是否保存。

MCP 保存使用工程的备份设置，范围为 LDtk 项目文档及其外部关卡。工具列表和参数以客户端查询到的 MCP schema 为准。

### 用 MCP 修改自定义字段和实体尺寸

| 工具 | 必填参数 | 用途 |
| --- | --- | --- |
| `set_entity_fields` | `level_iid`、`layer_iid`、`entity_iid`、`fields` | 修改指定实体的已有字段。 |
| `set_level_fields` | `level_iid`、`fields` | 修改关卡自身的已有字段。 |
| `resize_entity` | `level_iid`、`layer_iid`、`entity_iid`、`width`、`height` | 保持轴心位置，按实体定义限制尺寸，返回生效的像素宽高。 |
| `add_entity` | `level_iid`、`layer_iid`、`def_uid`、`x`、`y` | 可同时传入 `fields` 和一对像素尺寸 `width`、`height`。 |

`fields` 至少包含一个字段，键名须与定义中的 `identifier` 完全一致。省略的字段保持原样，传入 `null` 可恢复默认值。枚举使用区分大小写的选项 ID，Point 使用 `{"cx":3,"cy":4}`，EntityRef 可直接传目标实体的 IID，数组字段传完整数组。可用 `get_definitions` 查看工程的字段类型和枚举选项。

假设工程定义了含有 `GameId` 和 `Direction` 的教学区域，可以向 `set_entity_fields` 传入以下参数，将示例 IID 替换为实际值。

```json
{
  "level_iid": "<level>",
  "layer_iid": "<layer>",
  "entity_iid": "<entity>",
  "fields": { "GameId": "wall_jump", "Direction": "Right" }
}
```

字段名、枚举值或类型有误，或试图改变固定尺寸的轴时，本次调用整体撤回。即使新增实体会因数量限制移走旧实例，失败时也会保留旧实例。可用 `get_entity` 或 `get_level` 核对结果，再调用 `save_project`。

### 管理工程定义、转换类型和批量编辑

[完整参数和调用示例](docs/mcp-editing.md)包括创建枚举和自定义字段、原地转换旧实体、批量放置教学区以及保存前校验。独立模式和桌面托管模式使用同一组工具。

- `convert_entity` 保留实体的 IID、轴心位置、绘制顺序和兼容字段。需要更换实体类型时优先用它。
- `edit_entities` 可跨关卡提交多条实例操作。任一操作失败会撤回整批，保留之前尚未保存的编辑。
- `validate_project` 检查当前会话。向 `save_project` 或 `edit_entities` 传入 `validate: true` 或 `checks`，可以在校验失败时阻止保存或撤回本批修改。

保存时，互不重叠且规则有效的整格自动瓦片保留原顺序。失效的规则仍会清理，叠放瓦片仍按绘制顺序处理。

## Godot 地图导入

配套 Godot 插件在 [`importer/godot/`](importer/godot/README.md)，与 Rust 编辑器在同一仓库独立维护。将其 `addons/ldtk-importer/` 复制到游戏的 `addons/` 并启用插件后，Godot 可把 `.ldtk` 导入为场景和 `TileMapLayer`；实体与碰撞通过游戏自己的导入后脚本适配。

横版演示、地图导入插件和验证工程仅支持 **Godot 4.8 stable**。命令默认调用 PATH 中的 `godot`，也可通过 `GODOT` 指定引擎路径。

```sh
just demo-godot
python3 importer/godot/tests/run.py
```

等待首次导入完成后，点击 Godot 编辑器右上角的 ▶「运行项目」，即可查看横版地图、玩家和怪物。快捷键以按钮提示为准。

安装方法、测试版本、上游来源与限制见 [Godot importer 文档](importer/godot/README.md)。

## 检查

```sh
scripts/cargo test --workspace --locked
scripts/cargo clippy --workspace --all-targets --locked -- -D warnings
scripts/cargo fmt --all -- --check
scripts/cargo build --release --locked
```

原版数据语料检查需要 `.reference/ldtk` 是上述 1.5.3 固定提交的源码检出：

```sh
scripts/cargo test -p ldtk-core --test upstream_corpus -- --ignored --nocapture
```

这项检查比较原版工程的全部 JSON 值和分关卡文档，不等于验证迁移、图像资源搬迁或在原版中的所有编辑行为。

原生窗口运行检查使用真实 GPU 后端，自动绘制、保存自身截图并退出：

```sh
scripts/cargo run --release --example native_smoke -- examples/topdown/Typical_TopDown_example.ldtk
```

## 编辑器 UI 开发约定

新增页面时按文字或控件的用途选择公共入口。字号、字重、留白或交互状态需要调整时，优先修改对应角色或控件，并检查使用它的页面。

| 用途 | 公共入口与用法 |
| --- | --- |
| 标题、正文和标签 | 普通正文沿用 egui 的 `Body`。标题、强调正文和属性标签使用 [TextRole](src/theme.rs)。属性面板用 [form_row](src/editor/source_controls.rs) 排列标签、帮助和控件。传入帮助键即可显示相应提示；传入 `None` 显示普通标签。单行和多行标签均垂直居中。需要对齐复合控件首行时使用 `form_grid_row`。 |
| 对话框和按钮 | 使用 [show_dialog 和 action](src/editor/project_dialogs.rs) 提供标题栏、主次操作和按钮状态。普通页面使用 [source_controls 的按钮](src/editor/source_controls.rs)。 |
| 编辑框和复选框 | 编辑项目字段使用 [ui_fields 的缓冲输入控件](src/editor/ui_fields.rs)。搜索等需要即时响应的输入使用 [form_text_box 或 form_text_area](src/editor/source_controls.rs)，复用字体和内边距。复选框使用 `checkbox`。显示用户定义的名称时使用 `literal_checkbox` 或 `literal_button` 保留原文。 |
| 表单下拉框 | 固定选项使用 [form_choice](src/editor/source_controls.rs)，分别提供保存键和显示名称。分组或带特殊状态的菜单使用 `form_select`。动态长列表使用 `indexed_form_select`，按索引提供当前项和可见行的名称，避免每帧构造全部标签。同一行有其他控件时用 `inline_select` 限宽。三种菜单共用键盘导航和截断提示。 |
| 悬停提示 | 操作与快捷键使用 [chrome 的 source_tooltip / ActionTooltip](src/editor/chrome.rs)，字段帮助使用 [help_tooltip](src/editor/source_controls.rs)。项目名、路径等原文使用 `detail_tooltip`。 |
| 短时通知（Toast） | 保存结果、操作警告等使用 [report_canvas_notice](src/editor/notifications.rs)，图层或视图切换的简短反馈使用同文件的快速通知入口。通知模块负责位置、消失时间和动画。 |

检查新控件时，在中英文下分别查看长标签、提示换行和快捷键，确认鼠标与键盘操作、焦点和禁用状态符合该控件的用途。

## 结构

- `crates/ldtk-core/`：文档、外部分关卡、迁移/保存/备份/导出/导入、自动铺砖、完整编辑与历史。
- `src/`：原生界面、视口、输入、图层渲染和后台纹理解码。
- `examples/topdown/`：原版官方地图样本与相应图集。
- `docs/status/`：功能覆盖、测试证据、限制和进度。

原版与资源的声明见 [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md)。

## 发布与更新

源码和 Rust 发布源为 [PixemGames/level-creator](https://github.com/PixemGames/level-creator)。更新从该仓库的 Releases 获取匹配系统和架构的 Rust 包，下载后验证大小及 SHA-256。安装前处理未保存修改，更新助手负责替换、重启和失败回滚。开发目录中的 `cargo run` 不允许原地替换。

**从 Level Editor 升级**　从 `0.4.0` 起，应用更名为 Level Creator。旧版只识别原仓库或原文件名。首次切换到 Level Creator 时，请从 [Releases](https://github.com/PixemGames/level-creator/releases/latest) 下载 `level-creator-v…` 安装包，完整解压到新目录后启动。今后的版本可在应用内更新。若外部 MCP 客户端仍指向旧程序，请把 `command` 改为新程序路径，其他参数可保留。

**macOS 隔离启动**　通过 Apple 公证后，Finder 仍可能从只读的 `AppTranslocation` 路径启动应用。在此情况下，安装更新时会把可替换的副本放在 `~/Library/Application Support/level-creator/updates/mac-<架构>-<初始版本>/Level Creator.app`。原应用保持不变。更新助手等待新版首帧确认，失败时恢复之前的副本。确认成功后会在应用包旁记录对应副本，避免残留的旧备份阻止下次启动。仍有备份且无法确认当前副本时，继续启动原应用。以后从相同架构和初始版本的隔离入口打开时，会先检查副本的 Developer ID 团队、应用标识、签名和版本，再转发启动并保留工程参数。检查失败时仍可使用原应用。正常安装路径继续原地更新，与隔离启动的副本互相独立。

Windows 更新助手会在确认旧编辑器进程退出后替换安装目录，最多等待 120 秒。若旧版关闭后没有自动重启，再次打开时显示 `Editor did not exit`，请先保存工作并退出编辑器，再从 [Releases](https://github.com/PixemGames/level-creator/releases) 下载含此修复的 Windows 包，完整解压到新目录。旧版会使用自身附带的更新助手，可能需要手动升级这一次。

检查和下载更新均无需登录 GitHub。若自动更新失败，可稍后重试，或在「检查更新」窗口点击「打开发行页面」，手动下载适用于本机的安装包。

发布前可随时运行 `just check`，包括工作区有未提交改动时。它通过 rustup 同步最新的 stable 工具链，在本机依次检查格式、运行 Clippy（警告即失败）、运行工作区测试和 `native_smoke` 示例测试，再编译 Release 版编辑器。GitHub 四平台构建共用这套检查。

先提交要发布的改动并合入最新的 `origin/main`，确认已配置下文的 macOS 公证凭据，再运行 `just pub`。发布命令会自动运行同一套检查，全部通过后才修改版本、创建发布提交并推送标签。默认版本取源码版本和最新稳定 Release 中较高的版本，将补丁号加一。首次以 Level Creator 名义发布时，显式运行 `just pub 0.4.0`，避免自动跳到 `0.4.1`。

标签 `v<版本>` 触发 `Build and release` 工作流。两个 macOS 架构的应用会用 Developer ID 签名、提交 Apple 公证并附上票据。工作流解压最终 ZIP，验证签名和公证后才上传构建产物。四个平台全部通过后，GitHub Releases 发布 `level-creator-v<版本>-<构建目标>.zip` 和自动更新清单 `level-creator-updates.json`。macOS 本地可用 `scripts/package-macos` 生成临时签名的应用，用 `python3 scripts/package-release.py --target aarch64-apple-darwin` 生成对应 ZIP。

在 [仓库的 Actions Secrets 设置](https://github.com/PixemGames/level-creator/settings/secrets/actions) 创建以下五项。

| Secret | 值 |
| --- | --- |
| `MACOS_CERTIFICATE_BASE64` | `Developer ID Application` 证书和私钥导出为 `.p12` 后的 Base64，可在 Mac 用 `base64 -i DeveloperID.p12 \| pbcopy` 复制 |
| `MACOS_CERTIFICATE_PASSWORD` | 导出 `.p12` 时设置的密码 |
| `APPLE_ID` | 所属 Apple Developer 团队的 Apple 账号邮箱 |
| `APPLE_TEAM_ID` | Apple Developer 账号页的 Team ID |
| `APPLE_NOTARY_PASSWORD` | 专为 `notarytool` 创建的 Apple 应用专用密码 |

配置后，可在 Actions 的 `Build and release` 页面选择 `main`，勾选 `notarize_macos` 并运行一次。这个手动任务会构建和上传测试产物，正式 Release 仍由 `just pub` 推送的版本标签触发。

从 v0.1.8 或更早版本升级时，请从 Releases 下载并手动替换一次应用，之后可继续使用应用内更新。MCP 客户端和启动脚本中的旧可执行文件路径也需要改为上文对应平台的新路径。

默认偏好目录为 macOS 的 `~/Library/Application Support/level-creator`、Windows 的 `%APPDATA%\level-creator` 和 Linux 的 `~/.config/level-creator`。首次启动时，如果新目录没有 `settings.json`，会先读取同级 `level-editor` 目录的设置，再兼容更早的 LDtk Rust 配置。下次保存时写入新目录，旧文件保留。已设置 `LDTK_CONFIG_DIR` 的用户继续使用指定目录。

按 `F12` 打开应用设置，点击「日志文件」旁的铅笔图标查看本次启动的日志。可切换到其他启动记录、刷新、按级别筛选或搜索。每次启动的所有分卷合并为一个连续列表。「复制日志」复制整次启动的保留内容，筛选时「复制筛选结果」复制所有匹配项。排查更新失败时，可以搜索 `Update` 区分检查、下载、安装和重启阶段。

每次启动在偏好目录的 `logs/` 下新建日志，文件名包含本地时间和进程号。单个文件达到 5 MiB 时自动分卷。最多保留最近 20 次启动、合计 50 MiB，超限时从最早的记录开始清理。旧版 `LDtk.log` 保留在原处，不参与清理。

编辑器支持带 UTF-8 BOM 的 `settings.json`。如果文件损坏，编辑器会临时使用默认设置并保留原文件。请先备份并修复文件，再重新打开编辑器保存偏好。多个窗口会分别合并各项界面设置和文件选择目录，同一项以最后保存的值为准。

四平台安装包见 [GitHub 最新发布](https://github.com/PixemGames/level-creator/releases/latest)。早期的原生 CI、发布包校验、私有更新源和 ARM macOS 冷/热打开测试见[最终集成记录](docs/status/final-verification.md)。

0.1.1 已修复取帧失败时 GPU 上传缓冲累积导致的 Home 高内存。四平台构建、GUI/GPU 与应用包的历史验证结果见 [0.1.1 包验收](docs/status/release-0.1.1-acceptance.json)及 [Home 内存调查](docs/status/home-memory-investigation.md)。
