# MaaPetit 共享核心

[根工作区](../../Cargo.toml) 同时包含[桌面宿主](../../client/src-tauri/README.md)、共享核心和各平台绑定。以下命令从仓库根目录执行，按包名选择构建范围，产物写入 `target/`。

Windows 原生桌面 Agent 和 Android 都在本机运行 Rust。共享代码不启动游戏，也不要求 Python、MaaFramework、Android SDK 或桌面窗口。调用方负责取帧、执行输入、等待画面稳定、保存进度和响应用户停止操作。

| 目录 | 职责 | 入口 |
| --- | --- | --- |
| `flower` | 预留、续摆、库存去重、网格投影、落位状态机、图标及数字识别 | [单格流程](flower/src/placement.rs)、[识别器](flower/src/cards.rs) |
| `task` | 任务参数、目标复核、钓鱼与摆花状态机 | [钓鱼目标](task/src/target.rs)、 [整阵](task/src/flower.rs)、[单格](task/src/placement.rs) |
| `game` | 把界面观测转换为任务输入，处理平台相关的视角、坐标和动作映射 | [PC](game/src/pc.rs)、[触屏](game/src/touch.rs) |
| `audio` | 碰钩声检测、采样时钟与 Windows 音频采集 | [碰钩事件](audio/src/contact.rs)、[音频流](audio/src/wasapi/stream.rs) |
| `hud` | 画面识别、布局与手势标定 | [海岸](hud/src/shore.rs)、 [建造界面](hud/src/flower.rs)、[卡片定位](hud/src/inventory.rs) |
| `infer` | 离线校准、INT8 推理和算子分析 | [生成和验证模型](infer/README.md)、[运行会话](infer/src/session.rs) |
| `onnx` | 电脑端鱼影、准星和水面模型 | [模型会话](onnx/src/model.rs)、[ADB 单竿](onnx/examples/coastal/main.rs) |
| `python` | PyO3 扩展 `maapetit._native`，连接 NumPy 和同步输入回调 | [桌面任务](../maapetit/agent/action/flower_placement.py) |
| `ffi` | 调用方持有内存的 C ABI、触屏坐标映射和 JVM 示例 | [C 头文件](ffi/petit_agent.h)、[Java](ffi/examples/FlowerPlan.java)、[Android 样例](../../android/README.md) |

任务层不依赖 HUD。摆花共用 1280×720 建造视图、`Grid::fit`、`Frame` 和 `Placement`。[Windows 入口](../../client/src-tauri/crates/maapetit-agent/src/actions/flower/)执行菜单、翻页、快捷键和进度写入。Python 入口仍可用作对照。

## 海岸钓鱼

Windows 原生桌面和手机环岛巡逻都驱动 [Run](task/src/coastal_run.rs)，内部组合 [Patrol](task/src/patrol.rs)、[Target](task/src/target.rs) 和 [Cast](task/src/coastal.rs)。可以从以下几个入口沿单竿流程往下读。

| 入口 | 调用关系 |
| --- | --- |
| [原生桌面](../../client/src-tauri/crates/maapetit-agent/src/actions/angling/mod.rs) | `pnpm dev:native` 和 `scripts/build.ps1 -Action Native` 都经 [stage-native.ps1](../../scripts/stage-native.ps1) 从实际注册的动作筛选任务和选项。海岸和内陆调用 `Run::continuous`，桥边定点调用 `Run::stationary`。 |
| [Android](../../android/src/debug/java/org/maapetit/agent/CoastalRun.java) | 手机本地采集和输入。JNA 经 [C ABI](ffi/src/run.rs) 驱动 [触屏适配](game/src/touch.rs)。环岛模式 `Run::island` 不限制时长、竿数和食物。命令行可以给测试加时间限制。 |
| [Python 桌面](../maapetit/agent/action/coastal_fishing.py) | 保留巡逻和恢复流程，通过 PyO3 使用共享的目标状态、瞄准反馈、等待咬钩与收线决策。 |
| [ADB 单竿对照](onnx/examples/coastal/main.rs) | 电脑取帧和推理，验证触屏单竿。完整巡逻的指标取自手机本地入口。 |

| 阶段 | 共享规则 | 平台处理 |
| --- | --- | --- |
| 搜索 | 复核连续观测的目标，记录靠近、失去目标和抛竿结果 | [桌面](../../client/src-tauri/crates/maapetit-agent/src/actions/angling/walk.rs) 用键鼠转向和移动。[手机](game/src/touch/approach.rs) 用摇杆跟踪，行走时可预取下一帧。 |
| 瞄准 | 跟踪目标与准星的相对位置。宿主只在拿到动作后执行输入 | [桌面](../../client/src-tauri/crates/maapetit-agent/src/actions/angling/aim.rs) 校准鼠标增益、复查准星并可撤回到岸上。[手机](game/src/touch/aim.rs) 按拖动反馈和朝向估计提前量。 |
| 等待 | [BiteWait](task/src/fishing.rs) 优先响应咬钩。松手后 1.8 秒内忽略空闲提示，此后连续三帧空闲判定已收竿。提前收竿前再次确认鱼线 | 原生桌面在海岸复查[漂旁鱼影](../../client/src-tauri/crates/maapetit-agent/src/actions/angling/float.rs)，内陆可选[碰钩声](../../client/src-tauri/crates/maapetit-agent/src/actions/angling/knock.rs)。手机通过鱼竿和工具图标判断状态，[首次下沉](hud/src/bobber.rs)只用于分析。 |
| 控线与结算 | [Reel](task/src/fishing.rs) 接收红线、卷线状态和上次输入时间。结束信号要复核，卷线轮消失不能确认渔获 | 两端各自识别 HUD 和渔获提示，向 `Run::landed` 提交核实的鱼名。未识别的竿单独统计。 |

### 巡逻与平台边界

两端先用 [TargetLock](task/src/patrol.rs) 做连续观测。多个目标交换排名时优先复核上次选中的鱼。确认目标后，共用 [Target](task/src/target.rs) 决定本次抛竿的结果、是否需要重新搜索和补抛。每个目标至多原地补抛一次。没有鱼名证据的结果保持待确认。桌面端订阅中间记录以更新自适应瞄准，手机端只需要最终结果。

| 边界 | 代码和职责 |
| --- | --- |
| 任务规则 | `petit-task` 接受可达目标、海岸方向、距离、码头、鱼竿状态和渔获证据，给出语义动作。这里不依赖游戏界面、ONNX、系统 API 和外部语言绑定。 |
| PC 游戏适配 | [PC 目标观测](game/src/pc.rs)、[转向和步速](game/src/pc/steering.rs)、[多视角复核](game/src/pc/verification.rs) 处理参考视口、相机运动和控制器标定。 |
| 触屏游戏适配 | [触屏适配](game/src/touch.rs) 组装 `Scan` 并将动作转换成手势。它使用 [海岸分割](hud/src/shore.rs)、[可达目标](hud/src/targets.rs)、[触屏导航](hud/src/navigation.rs) 和 [瞄准](hud/src/aim.rs)。 |
| Python 宿主 | [PcCoastSearch](../maapetit/agent/action/coastal_patrol/startup.py) 处理启动、寻岸和码头恢复。[PcCastSession](../maapetit/agent/action/coastal_patrol/session.py) 通过 PyO3 驱动单个目标，负责输入、采样、学习和统计。[PcPatrolUi](../maapetit/agent/action/coastal_patrol/ui.py) 处理游戏弹窗和体力检查。[调试显示](../maapetit/agent/action/coastal_patrol/display.py) 把巡逻事件转为桌面浮层和录像标注。 |
| 手机宿主 | [C ABI](ffi/src/run.rs) 管理句柄和数据转换。[NativeRun](../../android/src/debug/java/org/maapetit/agent/NativeRun.java) 负责 JNA 缓冲区、输入派发和结果展示。Android 提供截图、时钟、前台校验、位图操作、模型执行与触控。 |

Windows 原生入口和 Python 入口仍有功能差异，例如码头绕障、断线恢复和可选通知。核对迁移时，对照打包目录里的 `interface.json` 和 `tasks/Fishing.json`，再沿注册动作检查实际调用。单个模块的单测或回放无法覆盖宿主的等待、输入和采集时序。

修改规则后，使用 [三竿现场记录](task/tests/patrol_trace.rs) 回归动作序列，使用 [PC 单竿回归](../../tests/test_coastal_cast_session.py) 和 [触屏对照测试](onnx/examples/coastal/tests.rs) 检查宿主接线。现场记录是观测和动作的回放，验证模型推理还需在手机上做[画面回放](../../android/README.md)。

[手机 HUD](hud/src/fishing.rs) 读取 1280×576 紧密排列的 BGRA。鱼影和准星模型使用中间的 1024×576 画面，[缩放](hud/src/viewport.rs) 到桌面模型的 1280×720 视口。游戏触点仍在 2400×1080 物理坐标中。卷线轮消失和咬钩后没有卷线轮均不直接代表捕获成功。

## 开发

从仓库根目录执行。Windows 更新扩展前先退出正在加载它的 Agent 进程。

```sh
uv sync --frozen
uv run --frozen pytest tests/test_flower_placement.py -q
uv run --frozen cargo test -p 'petit-*' -p maapetit-native --locked
cargo clippy -p 'petit-*' -p maapetit-native --all-targets --locked -- -D warnings
```

单独构建 C 库只需要 Rust。下列命令生成当前主机的动态库。

```sh
cargo build --locked --release -p petit-agent
```

## C ABI v1

各入口均为同步调用，无全局会话。JSON 使用 UTF-8，最长 1 MiB，不含结尾 NUL。输出缓冲区太小时函数返回所需字节数，调用方可重新分配后重试。返回 0 代表传输失败，返回对象的 `error` 字段代表任务失败。图像接口使用不同的返回值，详见头文件。不可根据调用次数重复执行输入。

### 整阵与库存

`maapetit_flower_plan_v1` 接受与桌面 CustomAction 一致的 `params`。行、列、卡片、格子编号都从 0 开始。格子编号按行优先计算。每边最多 15 格。

```json
{
  "names": ["白百合", "青百合"],
  "params": {
    "rows": 1, "cols": 3, "cells": ["白百合", null, "青百合"],
    "obstacles": [], "track": true, "resume": true, "reserve": {"青百合": 2}
  },
  "saved": {
    "layout": {"rows": 1, "cols": 3, "cells": ["白百合", null, "青百合"], "obstacles": []},
    "confirmed": [0], "pending": null
  },
  "inventory": [["青百合", true, 3]],
  "page": [["白百合", 7], ["青百合", 3]]
}
```

这里剩下第 2 号格，种 1 株、留 2 株，需要 3 株青百合。返回的 `card` 为 1。省略库存和当前页可先取 `targets` 与 `required`。整阵库存核对通过后才可用 `page` 选卡，未命中时 `card` 为 null。

`maapetit_flower_stock_v1` 直接接收上述 `inventory` 数组。每条为花名、是否花苞、数量。重复读到相同花色和生长阶段只计一次，读数冲突会报错。存在未读清阶段的花色不会出现在可用总数中。缺少某张卡片不代表已经扫描完整个仓库。

### 落位与恢复

`maapetit_flower_step_v1` 从同一株花的起始数量和有序事件返回下一步。每次传入该格的完整观测记录。例子中的结果为 `{"result":"placed"}`。

```json
{"before":3,"events":["released",{"tile":"changed","stack":2}]}
```

| 返回的 action | 宿主应提交的事件 |
| --- | --- |
| `drag` | 绿框且已松手为 `released`。红框或看不清时先收回，分别提交 `blocked` 或 `unreadable`。已取消为 `cancelled`。 |
| `check_recall` | 核对原卡、花苞状态和数量后提交 `recalled`。无法确认则停止。 |
| `observe` | `tile` 为 `changed`、`unchanged` 或 `covered`。同一花卡的 `stack` 为正整数、`null` 或 `"missing"`。0 等同于未读清。 |

只有确认卡片消失且放前仅有一株，才可以据此推断已耗尽。高亮、翻页和遮挡可能隐藏卡片，宿主应先排除这些干扰。松手后最多观察两次，不会重新拖动。红框收回可得到 `skipped`，看不清并确认收回最多重试两次。遇到 `cancelled`、`no_preview`、`unconfirmed` 或错误应停止。

跟踪进度时在实际拖动前持久化 `pending`。确认收回才清除它，确认落位则同时写入 `confirmed`。保存失败、相机移动或执行中断时不要自动重放触摸。恢复时传入同一布局和 `saved`，指定 `track`、`resume`。尚有待核对格会阻止恢复。只有用户核对并清场后才能选择 `restart`。

### 图像与触屏

- `maapetit_flower_scan_v1` 读取 1280×720 的 BGR、RGBA 或 BGRA 画面。应先去黑边并归一化，保留原始内容宽高比。令 `r = (宽 / 高) / (16 / 9)`，传入 `sx = min(1, 1/r)`、`sy = min(1, r)`。只扫描当前页完整、未高亮的卡片。
- 已有自己的定位器时，`maapetit_flower_read_v1` 可直接读一批 80×80 卡片。图标索引除以 2 取花名，偶数为花苞。-1 表示花色未知。Android 构建时，`exportAtlas` 调用 [Rust 导出工具](flower/examples/export_atlas.rs)，与桌面端共用[两份 NPZ 的读取和校验逻辑](flower/src/npz.rs)。
- `maapetit_flower_preview_v1` 识别预览轮廓，调用方应优先排查红框。`maapetit_flower_changed_v1` 比较落点周围两帧。行步长按字节计算，可包含填充。
- `maapetit_flower_touch_v1` 接受屏幕像素中的内容矩形 `view`（左、上、宽、高）。`fullscreen` 表示采用原生全屏界面顶部限制。动作中的点和网格向量使用 1280×720 坐标。

```json
{"view":[120,20,1920,1080],"fullscreen":false,"action":{"op":"layout","rows":1,"cols":3,"center":[640,360],"right":[50,0],"down":[0,50]}}
```

`layout` 返回角格编号和各格的标准中心、标准指针位置、物理触点及遮挡标记。可加入 `measured` 数组，例如 `[[0,[594,358]],[2,[690,360]]]`，传回实测角格。目标格为 null 时不要拖放。落位仍须检查预览。

```json
{"view":[120,20,1920,1080],"fullscreen":false,"action":{"op":"pickup","center":[30,680],"size":[80,80],"recall":[640,680]}}
```

`pickup` 返回屏幕像素里的 `press`、`lift`、`hold`、`recall`。触点生命周期和取消动作属于宿主。未确认绿框时应保持按下并移回经验证的收回点，避免直接在目标处抬起。
