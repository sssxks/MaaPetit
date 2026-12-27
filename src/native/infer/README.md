# petit-infer

桌面和 Android 可以加载同一份 `.petit` 模型。构建机启用 `compiler` 解析 ONNX，收集真实输入的激活范围并生成执行计划。运行端直接加载计划，按 CPU 能力选择内核。每个 `Session` 独占缓冲区，重复使用同一份内存。Android 的镜像取帧、触控和任务参数仍由各自的适配层负责。

卷积使用逐输出通道的有符号 8 位权重、无符号 8 位激活和 32 位累加。深度卷积、残差、池化与激活尽量保持 8 位。模型的输入和输出仍是 float32，部分几何变换、概率、坐标解码也保留浮点计算。运行时不链接校准用的浮点卷积。

## 从已发布的数据集构建

在仓库根目录执行。以原始文件名把授权的 ZIP 放在同一目录，无需解压。仅编译时不需要 ONNX Runtime。加上 `--verify` 后会同时跑原 ONNX 和生成的模型，按标注计算检测或分割结果。构建和校验完成后才替换相应的模型和同名 JSON 报告。

```powershell
$sets = '.build/datasets'
uv run python tools/check_int8.py $sets --models fish_det fish_search --out .build/int8
uv run --with onnxruntime==1.22.0 python tools/check_int8.py $sets --verify --out .build/int8
```

| 输入 ZIP | 生成模型 | 校准样本 | 校验范围 |
| --- | --- | ---: | --- |
| `fish_det_v7.zip` | `fish/fish_det`、`fish/fish_search` | 96 | 普通鱼影、金色鱼影，按类别匹配，IoU 至少 0.5 |
| `pier_seg_v9.zip` | `coastal/coastal_seg` | 64 | 陆地、海水、码头 |
| `inland_seg_v6.zip` | `inland/inland_seg`、`inland_seg_v6`、`inland_seg_v4` | 64 | 普通验证集和转角验证集分别统计。v4 将土壤归入背景 |

按文件内容去除训练集重复样本和验证集副本，再按路径哈希稳定抽样。报告包含发布包、ONNX 和生成模型的 SHA-256。这里能排除**校准**与验证之间的重复，不能证明原网络训练时没有见过其他版本的验证样本。鱼影的阈值与 NMS 在 HUD、岸线和可达性过滤之前计算，分割按模型分辨率上的 argmax 统计。任务命令需要另做回放。

移动搜索先从 640×384 输入取居中的 512×288 区域，再缩放至 320×192，输出框映射回完整视口。搜索报告同时给出完整 ONNX、同样裁剪的浮点网络和 INT8 的结果。前两者之差反映视野与采样变化，后两者之差才反映量化。移动中定期刷新完整视图，停车复核和瞄准一直使用完整模型。

## 接入

桌面在启动 Python Agent 前设置环境变量。路径布局与 `resource/model` 一致。只在选用 CPU 推理且找到同名模型时启用。缺少某一模型时继续使用原后端。显式选用 DirectML 和 OpenCV 的任务保留原选择。切换模型后重新启动 Agent。

```powershell
$env:MAAPETIT_ORT_DML = '0'
$env:MAAPETIT_INFER_DIR = (Resolve-Path .build/int8).Path
uv run python -c "from maapetit.agent.coastal_ai import FishDetectorAI; print(FishDetectorAI().backend)"
Remove-Item Env:MAAPETIT_INFER_DIR,Env:MAAPETIT_ORT_DML
```

打印 `petit` 表示已加载编译模型。可在 [Android 构建说明](../../../android/README.md#rust-int8-推理) 中查看移动端的选择和回放方法。

## 单模型调试

```powershell
cargo build --release --locked -p petit-infer --features compiler --bins
$bin = 'target/release'
& "$bin/petitc" inspect resource/model/coastal/reticle_cls.onnx
& "$bin/petitc" quantize resource/model/coastal/reticle_cls.onnx crops.f32 reticle_cls.petit
cargo run --release --locked -p petit-infer --example profile -- reticle_cls.petit one-crop.f32 1 100
```

- `quantize` 读取与 ONNX 输入一致、无文件头、连续的小端 float32 张量，传入 `-` 则从标准输入读取。准星示例使用候选点周围的 192×144 区域，经边界复制、区域缩放得到 96×96 RGB，按 NCHW 排布并除以 255。完整游戏图不能直接替代这些裁剪。
- `quantize-search` 从完整鱼影模型生成移动搜索计划。校准输入仍按完整模型准备。已有兼容的预量化图可用 `build` 导入。
- `petit-run` 从标准输入逐帧读取，向标准输出写原始结果，统计发往标准错误。设置 `PETIT_THREADS` 控制线程数。第二个参数可指定首帧中间张量的输出目录，注意数据量和画面隐私。
- `profile` 只读单帧。先独立测预热后的分位数与 Rust 堆分配，再采集算子分布。比较时固定输入、线程、CPU、游戏负载和屏幕状态。终端回放的耗时不包含真实游戏供帧，端到端延迟应在实机上测。
- 加 `--rgb` 可传入一帧交错的 RGB 字节（全图鱼影为 640×384×3，含上下填充）。只有量化参数和输入布局允许跳过前两步的模型才接受此选项。加 `--layers` 逐层输出序号、算子、INT8 乘加次数、逻辑张量字节、打包滤波器字节和平均纳秒。统计只计实际执行的层，输入复制不计时。
- `gmac_s` 用卷积和量化全连接的有效乘加数除以未跟踪的整网中位耗时。每次乘加计一次，不含 SIMD 补齐、浮点算子或后处理的运算数。`logical_bytes` 假定每个输入读一次、输出写一次、滤波器读一次，重用存储的 reshape 不计。缓存复用、临时工作区和重复读取都会使实际总线流量不同。用同核同负载实测吞吐对照，避免将 CPU 峰值用于异构后端。

## 用渔获提示校准文字识别

从本机现场 ZIP 单独取出 `toast.png`，按每竿一个文件重命名。将不同场次留作验证，不要把同一竿的相邻行分到两组。工具读取宽 416 或旧版 240 像素、每行高 90 像素、最多 18 行的 PNG。它与 Android 共用裁剪、输入转换、字典和多帧投票。输出中的 `name` 是整张拼图的结果。`confirmed_row` 记录第一次有两票一致的行号，`settled` 记录首次取得三票且没有异议的行号与鱼名。未满足条件的字段为 `null`。18 行拼图的前 8 行来自收线时的循环缓冲区，从第 9 行起按松手后的采样顺序排列。

先构建上面的 `petitc`，再执行以下命令。示例使用 PowerShell 7.4 及以上的二进制重定向，鱼名表由 Android 构建生成。

```powershell
$bin = 'target/release'
$work = '.build/ocr'
cargo build --release --locked -p petit-agent --features infer --example catches
& "$bin/examples/catches" export "$work/train" > "$work/train.lines"
& "$bin/petitc" quantize-rec resource/model/ocr/rec.onnx "$work/train.lines" "$work/rec.petit"
& "$bin/examples/catches" read "$work/test" "$work/rec.petit" resource/model/ocr/keys.txt
```

每行以小端 u32 写入缩放后的宽度 W，紧跟 3 × 48 × W 个小端 float32 数，按 BGR 分平面，范围为 [-1, 1]。只在收线后的渔获确认阶段读取鱼名。移动端回放一致不保证桌面长文本、数字和拜访码正确，切换桌面 OCR 前需单独验证。

## Android NNAPI 和 C++ 调用

海岸模型只需一份 `coastal_seg.petit`。CPU 使用原有的 INT8 执行计划。Android 11 及以上可以用相同文件创建 NNAPI 会话。加载时将分块卷积核重排为 OHWI，恢复原始 int32 偏置，按输出通道设置对称权重比例。深度卷积沿用原有的逐通道布局。残差和反量化边界使用模型内的绝对比例，卷积之间按等效整数乘数换算。运行时无需 ONNX 解析器。

重新校准生成的 `fish_det.petit` 附带各层量化比例。旧的 v2 文件仍能在 CPU 上运行。新版用同一份卷积权重建立两个后端。NNAPI 接收交错 RGB 字节，卷积使用 INT8，允许放宽精度时首层 SiLU 可以使用浮点运算。三个尺度的分类和框分布分别输出，再由 Rust 解码。设备执行失败时，`run_or_cpu` 直接从同一批 RGB 字节重试。原始输出保留所有坐标。`maapetit_fish_detect_v1` 只在模型保持各个位置独立时省略低分框的分布投影。

两条路径共用权重，驱动对舍入、缩放插值和浮点边界的处理可能不同。对比时应同时检查类别掩码和标注 IoU。NNAPI 排除 CPU 设备，具体硬件由系统驱动选择。`petitc nnapi` 仍可从原浮点模型生成独立的 `.nn` 供对照实验，Android 构建不打包该文件。构建及回放参数见 [Android 说明](../../../android/README.md)。

C++ 客户端可直接链接开启 `infer` 特性的 `libpetit_agent.so`。参考 [C 头文件](../ffi/petit_agent.h) 和 [C++20 示例](../ffi/examples/image_session.cpp)。可以继续使用原有的裁剪、色彩变换、坐标映射和解码。模型按会话独占，输入和输出都由库持有，下一次会话调用前必须消费完输出。多路并行时每一路使用独立会话。

| 示例参数 | 模型文件 | 输入 | float32 输出 |
| --- | --- | --- | --- |
| fish | fish_det.petit | float32 1×3×384×640 | 1×6×5040 |
| fish-rgb | fish_det.petit | uint8 1×384×640×3 | 1×6×5040 |
| fish-nnapi | fish_det.petit | uint8 1×384×640×3 | 1×6×5040 |
| coast | coastal_seg.petit | float32 1×3×192×320 | 1×3×192×320 |
| nnapi | coastal_seg.petit | float32 1×3×192×320 | 1×3×192×320 |

下面的命令在已经构建好 Android 原生库后运行。示例从文件读取连续帧。集成时可直接填充 `maapetit_model_input_v1` 的平面浮点缓冲区，或 `maapetit_model_rgb_v1` 的交错字节缓冲区。调用 `maapetit_model_accelerated_v1` 可检查是否仍使用设备。

```powershell
$lib = 'target/aarch64-linux-android/release'
$clang = "$env:ANDROID_NDK_HOME/toolchains/llvm/prebuilt/windows-x86_64/bin/clang.exe"
& $clang --target=aarch64-linux-android28 -std=c++20 -O2 -fno-exceptions src/native/ffi/examples/image_session.cpp "$lib/libpetit_agent.so" -o "$lib/image_session"
```

在手机上将示例、动态库、模型和输入帧放在同一可执行目录，运行 `LD_LIBRARY_PATH=. ./image_session nnapi coastal_seg.petit coast.f32 logits.f32`。使用同一份预处理数据对比原始输出。已有的第三方 INT8 QDQ 图未必能直接导入，优先用原浮点权重和目标场景样本校准。

### 区分硬件执行与调用开销

将 `nnapi` 示例交叉编译后推送到手机。输入仍为平面小端 float32，鱼影输入转换在计时外，CPU 解码在总耗时内。使用设备报告的确切名称替换 `DRIVER`。

```sh
PETIT_DEVICE=DRIVER PETIT_TIMING=1 ./nnapi coastal_seg.petit coast.f32 100 coast.out
PETIT_DEVICE=DRIVER PETIT_TIMING=1 PETIT_DETECTOR=1 PETIT_THREADS=3 ./nnapi fish_det.petit fish.f32 100 fish.out
```

`--strict` 关闭浮点精度放宽。省略 `PETIT_DEVICE` 和 `PETIT_TIMING` 可测试系统自动选设备。硬件时长包含在驱动时长内，驱动时长包含在同步计算时间内。部分驱动不提供这些计数。比较总延迟时关闭计数，再单独采样定位开销。
