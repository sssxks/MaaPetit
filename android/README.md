# MaaPetit Android 实验

## 海岸钓鱼实机单竿

在电脑仓库根目录运行。电脑需要 uv、FFmpeg、ADB 和项目的鱼影及准星模型。已验证小米 Civi 3、Android 15、2400×1080 横屏和默认按键布局。只连接一台已授权调试的手机，或用 `ANDROID_SERIAL` 指定设备。ADB 未加入 PATH 时给命令加 `--adb 路径`。

先在手机上进入海岸，装备鱼竿，面朝水面，俯视让一条可抛到的鱼出现在画面中间。先观察一次，确认鱼影数量和鱼竿就绪状态。

```powershell
uv run --frozen --inexact python -m android.coastal
```

加 `--cast` 会实际消耗游戏体力。运行期间请保持游戏在前台，避免同时操作。可选的 `--result` 把咬钩初期和收线后左侧获得提示的局部画面拼成一张 PNG，已有文件不会被覆盖。

```powershell
uv run --frozen --inexact python -m android.coastal --cast --result "$env:TEMP\coastal-$([guid]::NewGuid()).png"
```

程序最多抛一次。准星未确认时松手也可能抛出，因此仍会等咬钩。等待超时或中断时请检查是否需要手动收竿。`finished` 表示卷线轮消失，`no_reel` 表示咬钩后两秒内没看到卷线轮，`timeout` 表示收线超过 30 秒。渔获以游戏获得提示为准。程序不会沿岸走动、补充体力或连续抛竿。

[ADB 适配](adb_phone.py) 采集视频并发送触控，[单竿流程](coastal.py) 在电脑上复用 MaaPetit 鱼影、准星、咬钩和红线识别。[Rust 收线控制](../src/native/task/src/fishing.rs) 只接收时间、卷线轮可见性、红线和按压状态。此流程依赖电脑，与下方的花田 APK 分开运行。

## 花田 Android 演练版

这个 APK 可以离线排一块 5×5 花田，读取选中的仓库截图，并逐格演练摆花。它直接加载仓库里的 [Rust 共享核心](../src/native/README.md)。安装包只含 arm64-v8a，最低 Android 9。包名为 `org.maapetit.flower.preview`。

界面使用内置 HTML、系统 WebView 和 Java 桥接，JNA 调用 `libpetit_agent.so`。没有网络、录屏、无障碍、Root 或 Shizuku 权限。演练不会连接游戏。示例阵型、模拟库存和进度只存在于当前页面，关闭进程后会丢失。

## 试用

1. 点选粉月季、蓝月季或黄百合，再点格子种下。用同一花色再点一次可移除。点数量旁的加减按钮调节模拟库存。缺花时会列出缺口。
2. 可点「识别截图」选择花卉仓库的横屏原图。保留完整底栏，避开卡片高亮。识别结果列出这一页的花色、生长阶段和数量。点「更新模拟库存」只替换示例中匹配且读清的花色。这一页的数量可能小于整个仓库库存。
3. 库存充足时点「试摆一格」。选「看不清」，确认已收回后会在原格重试。选「红框」并确认收回会跳过障碍。选「绿框松手」后可以模拟库存变化。连续两次选「均未变化」会停止演练。
4. 点「重置」恢复示例。坐标来自模拟的 1920×1080 游戏画面，实际触摸不会发给游戏。

## 构建

已在 Windows 上使用 JDK 21、Gradle 8.8、Android SDK Platform 35、Build Tools 35.0.0、NDK r27d、仓库指定的 Rust 和 uv 构建。Gradle 通过 uv 在构建机上导出仓库中的花卉图鉴与数字模板，手机无需 Python。指定 SDK 根目录和实际的 NDK 版本目录后，在仓库根目录运行以下命令。

```powershell
$env:ANDROID_HOME = "$env:LOCALAPPDATA\Android\Sdk"
$env:ANDROID_NDK_HOME = "$env:ANDROID_HOME\ndk\27.3.13750724"
rustup target add aarch64-linux-android
gradle -p android assembleDebug
```

APK 生成在 `android/build/outputs/apk/debug/MaaPetitFlower-debug.apk`。安装到已授权的测试机可运行以下命令。

```sh
adb install -r android/build/outputs/apk/debug/MaaPetitFlower-debug.apk
```

## 接入其他宿主

- C 或 C++ 可直接用 [头文件](../src/native/ffi/petit_agent.h) 和 `src/native/target/aarch64-linux-android/release/libpetit_agent.so`。
- Kotlin 或 Java 可复用 [FlowerPlan](../src/native/ffi/examples/FlowerPlan.java) 与 Gradle 中的 JNA AAR 依赖。图鉴在 `android/build/generated/flowerAtlas`。
- Android 的 [FlowerActivity](src/main/java/org/maapetit/agent/FlowerActivity.java) 只演示单张图片解码和本地交互。要接入实机，还需要提供实时取帧、手机 HUD 定位、镜头与翻页检测、触点保持与取消、暂停及进度恢复。具体输入后端由各宿主决定。
