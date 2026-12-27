# MaaPetit Android 实验

## 在手机上钓鱼

首页是「海岸钓鱼」。右上角「更多」里可以只识别鱼影、抛一竿或打开花田排阵。包名沿用 `org.maapetit.flower.preview`，签名一致时可以直接覆盖旧版。已验证的手机为小米 Civi 3、Android 15、横屏 2400×1080、默认触控布局，游戏包名为 `com.HoYoverse.Planet`。

1. 走到海岸，面向大海，俯视水面。使用默认触控布局，保持工具栏可见。
2. 切到 MaaPetit，点击「连接 Shizuku」。授权会让调试应用拥有 shell 能力，只在信任此构建时授权。测试使用 Shizuku 13.6。需要撤销时可在 Shizuku 授权应用中关闭。
3. 点击「开始巡逻」。应用切回游戏后会沿同一方向持续钓鱼，没有时间、竿数或补给次数上限。体力耗尽时会自动消耗已装备的快捷食物，请事先确认快捷栏。不会购买食物。
4. 切出游戏即可停止后续操作，必要时回到游戏手动收竿。回到 MaaPetit 查看上次结果。

沿岸移动时，程序会边走边复核鱼影，在岸边靠近目标并转向。遇到可见的弯道会尝试一边推摇杆一边转镜头。抛竿时根据鱼影位置和上一笔拖动的反馈修正准星，等咬钩、收线、读鱼名，再去下一处。没有可靠证据的渔获不记入鱼名列表。等咬钩超时后，如果仍能连续看到放线图标，程序会尝试收回鱼线。确认恢复空闲后，附近仍有鱼影时可以原地补抛一次。无法确认鱼竿状态、连续丢失海岸或受阻无法恢复时会停止。巡逻面向已解锁整圈海岸的岛屿，遇到码头会向陆地方向偏移，受阻时尝试向前绕开，再次受阻就停止。

巡逻、路线测试和单竿任务在按下鱼竿前可以切换工具。连续认出空手、捕虫网、贝类夹、锄头、铲子、浇水桶或油漆滚筒后才会打开工具栏。确认是本轮打开的菜单并连续看见鱼竿图标后，选择鱼竿，等游戏恢复再把镜头压到俯视。若切回游戏时第一次点击没有生效，重新认出收起的工具栏和其他工具后可再试一次。只识别鱼影不会换竿。

右侧工具栏被音量条等遮挡时，只要还能认出左下角相机和键盘，巡逻就会停步等待，遮挡消失后重新观察。若界面持续无法辨认，或已开始换竿却无法完成，6 秒后会停止。不会点击自己未打开的菜单。

体力显示为零时，程序会连续确认两次再点击快捷食物，等待鱼竿就绪。没有恢复就停止。一次补给后，至少要再次检测到咬钩才允许下一次补给。结果中的补给次数按点击请求计，实际消耗请以背包为准。

手机通过 Shizuku 启动调试包中的 [CoastalRun](src/debug/java/org/maapetit/agent/CoastalRun.java)。系统启动测试时会重启 MaaPetit 进程，花田演练中未保存的进度会丢失。截图、模型推理、Rust 决策、触控和鱼名识别都在手机内完成。常规运行只在本地保存上次结果文字。获得提示中同一图鉴鱼名至少出现两帧才算确认，多个鱼名同时满足条件时保留待确认状态。英文名称使用桌面端的 `ENGLISH_FISH_ALIASES` 换算为中文图鉴名。小鱼可能没有卷线轮动画。

巡逻结果分开统计尝试、咬钩和确认渔获。开始瞄准就计一次尝试，检测到咬钩并开始提竿才计一次咬钩。咬钩后跑鱼或没读到鱼名，都不会增加确认数。切出游戏触发正常中断时，回到 MaaPetit 可以看到已经确认的鱼获。强行结束进程可能来不及写入结果。

### 通过 Tailscale 无线调试

手机连接受信任的 Wi-Fi，在开发者选项中打开「无线调试」。电脑和手机需要在同一 Tailnet，且访问策略允许电脑连接手机的配对端口和调试端口。在设备列表中查手机的 Tailscale IPv4 地址。两端使用 sing-box 时，系统显示的 `172.18.0.1` 可能是各自的虚拟网卡地址。

在手机上点「使用配对码配对设备」，保持弹窗开启。电脑执行以下 PowerShell 命令，按 ADB 提示输入配对码。配对成功后用无线调试主页上的端口连接。已配对的电脑可以跳过 `adb pair`。

```powershell
$phone = Read-Host '手机的 Tailscale IPv4 地址'
adb pair "${phone}:$(Read-Host '配对弹窗端口')"
$env:ANDROID_SERIAL = "${phone}:$(Read-Host '无线调试主页端口')"
adb connect $env:ANDROID_SERIAL
adb devices -l
```

状态为 `device` 后即可执行下文命令。若出现 `offline`，先用 `adb disconnect $env:ANDROID_SERIAL` 断开旧连接，再检查手机主页上的当前端口。重新开关无线调试后端口可能会改变。无需把端口映射到公网。测试结束后可关闭无线调试，切回 USB 前用 `Remove-Item Env:ANDROID_SERIAL` 清除当前终端的选择。

### 从电脑启动手机端任务

也可以通过 ADB 直接启动同一测试入口，无需授权 Shizuku。启动前请先把游戏切到前台。第一条命令只观察，后两条分别启动单竿和近岸巡逻，请按需选一条执行。

```powershell
$runner = "org.maapetit.flower.preview/org.maapetit.agent.CoastalRun"
adb shell am instrument -w -e mode probe $runner
adb shell am instrument -w -e mode cast $runner
adb shell am instrument -w -e mode patrol $runner
```

命令行的 `-e mode patrol` 默认用于短测，最多 3 竿、180 秒，不补给。加 `-e route island` 走首页的单向环岛路线，默认持续巡逻并自动补给。命令行做环岛计时测试时可以额外传 `-e seconds 3600`，到期后完成已开始的单竿，不再抛新竿。环岛模式不接受 `casts` 或 `meals`。不指定路线的短测可选参数为 `-e casts 12`、`-e seconds 720`、`-e meals 1`，分别设置尝试次数、时间和快捷食物上限。时间按秒传入，范围为 1 到 720。省略 `meals` 关闭补给。显式传入的参数必须是正整数。建议先在游戏前台跑不带参数的巡逻，确认当前布局匹配。

要单独测试路线，可运行 `adb shell am instrument -w -e mode survey -e seconds 30 $runner`。这会实际切换工具、移动角色和转动镜头，允许零体力，走与环岛钓鱼相同的路线，绕过码头。必须指定 1 到 720 秒，不接受 `casts` 和 `meals`，不会抛竿或补给，不覆盖上次钓鱼报告。

调试巡逻路径时，`-e traceShore yes` 会把分割结果写到测试日志的 `shoreMs` 行。第一项为启动后的毫秒数，第二项依次做 Base64 解码和 zlib 解压即可得到 320×192 单字节标签，0 为陆地，1 为海水，2 为码头。持续移动时每 250 毫秒最多采一次，转向或停步时保留当帧。默认关闭。

单竿或巡逻命令加 `-e evidence yes` 会在核对渔获时保存获得提示的局部拼图。每次保存会覆盖上一张。输出出现 `cache/coastal.png` 后，可以用 `adb exec-out run-as org.maapetit.flower.preview cat cache/coastal.png > result.png` 取回，Windows 使用 PowerShell 7.4 或更高版本以保留二进制数据。旧缓存可能在下次成功写入前保留。用 `-e evidence series` 可以将这一轮前 12 次的提示分别保存到 `cache/coastal-1.png` 至 `cache/coastal-12.png`。只取本轮日志中实际出现的文件。默认不存图。

### 给 Waves 等宿主提供录制数据

首页不会录音或录像。Waves 的 `capture` 在 ADB 下启动限时环岛巡逻，另行录制游戏画面和声音。开始前请关闭会遮挡画面的通知，保留非零媒体音量，保持游戏在前台。实测小米 Civi 3 的媒体音量降到零会得到静音数据。Waves 默认把游戏音轨送往内部录音通道，设备上的其他应用仍可发声。`--monitor` 让游戏也在手机外放。录屏原件包含游戏 UID 和悬浮提示，请检查处理后的导出视频再分享。

只需要任务数据的宿主可以使用以下命令。它会实际巡逻并自动使用快捷食物。为每次运行分配一个新的正整数编号，最长 18 位。环岛时长为 1 到 720 秒，到期会完成当前一竿。

```powershell
$id = [DateTimeOffset]::UtcNow.ToUnixTimeMilliseconds()
adb shell am instrument -w -e mode patrol -e route island -e seconds 60 -e recording $id $runner
adb exec-out run-as org.maapetit.flower.preview cat cache/coastal-recording.json > recording.json
```

- 使用 [PatrolRecording](src/debug/java/org/maapetit/agent/PatrolRecording.java) 写出的 `version = 1` 数据。完成后原子替换上一次文件，最多 60,000 个事件，约 24 MiB。中断时可能保留旧文件，必须检查 `id`。新功能加字段时无需分析 instrumentation 的文本输出。
- `epoch_us` 和 `uptime_ms` 同时锚定任务起点。事件 `ms` 是起点以来的决策、阶段切换或触控完成时间，`frame.ms` 是对应画面交付时间。识别框为 1280×720 居中视口中的左上角和宽高。目标切换、捕获与结算以任务事件为准。
- `intent` 从开始准备抛竿算起，`cancel` 结束未松手的意图。以 `touch` 的 `RELEASE` 为松手时刻，`contact` 给出 `wait_ms`、`first_dip_ms` 和 `hooked`。没有视觉首沉时不要用咬钩时间代填。开启录制不依赖 `-e contacts yes`。
- 收线时白线和黄线持续按住。红线预警时短暂松开，卷线轮短暂被挡时保持原有触控，确认结束后收竿。`reel` 事件的 `red` 和 `wheel` 表示本帧是否检测到红线和卷线轮。只有按下状态实际变化才带触控完成时间 `touch_ms`。统计控线松手只计带 `touch_ms` 的 `REST`，排除冷却期重复指令和收竿的 `RELEASE`。旧版没有 `wheel`，无法还原触控完成时间。
- [GameAudio](src/debug/java/org/maapetit/agent/GameAudio.java) 是调试包的 ADB shell 入口，依赖 Android 12 及以上的音频路由能力。它要求游戏独占 UID，路由失败就退出，不打开麦克风。输出 `audio.json` 与 48 kHz 双声道 s16le 的 `ambient.pcm`。`uptime_ns` 对应第零个采样帧，`knock_frames` 是 [CoastalKnocks](../src/native/audio/src/coastal.rs) 的声音候选，单位为双声道采样帧。计算 `(uptime_ns / 1e6 + frame * 1000 / rate) - uptime_ms` 得到任务内毫秒数。取每竿松手至等待结束之间的首个候选。声音不参与提竿决策。

### 测量首次沉漂

在实机环岛巡逻命令中加 `-e contacts yes`。长测可以加 `-e source launcher` 关闭逐帧场景输出，保留每竿统计。此开关不保存图片，也不改变提竿时机。

- `startUptimeMs` 是本轮开始时的手机单调时钟。`intentMs` 记录靠近结束、决定进入瞄准时距本轮开始的毫秒数，包含在下一次按下之前的停步和复核。单竿从启动算起。复核未通过等原因退出瞄准时另记 `cancelIntentMs`。汇总中的 `intents` 分开统计已松手、中止和未结束，`intent_to_dip` 只计算有视觉首沉的竿，旧日志缺失的意图时间不会用按下时刻代替。
- `releaseMs` 是从任务开始到实际松手的时间，`aimMs` 从按下算到松手。同行记录当时的准星、鱼影和朝向标志。
- 另加 `-e splash yes` 可在松手后 700–950 ms 从已有画面额外检测一次鱼影，记录 `splashMs`、这次推理的 `detectUs` 和单个鱼影的朝向 `heading`（256 向左，512 向右，0 未确定）。超过窗口或看到咬钩提示直接跳过。仅在 `contacts` 下生效，不保存图片。
- 另加 `-e departures yes` 可以记录久等时浮漂附近的鱼影。需要同时启用 `contacts`。从第一次看到鱼线起等 7.5 秒，每竿额外推理不超过 6 次，间隔至少 450 毫秒。只用已定位到浮漂、能看见鱼线且没有咬钩提示的帧。记录 `probeMs`、连续采样编号 `sequence`、推理耗时 `detectUs` 和鱼影坐标，结果只供离线分析，不会据此收竿。
- `patrol` 的 `departures` 统计按 185 像素半径，找出连续三次没看到附近鱼影的第一帧。`would_interrupt_hook` 是之后实际出现咬钩提示的竿数。`would_interrupt_without_observed_dip` 排除在该时刻之前已经出现浮漂下沉的情况。下沉时间是事后回推的，实机还需等确认帧。`remaining_wait_ms` 只统计实际未咬钩的候选竿还等了多久，包含潜在的收竿动作时间，不能视为实测提速。未完成的竿单独计入 `pending`。
- `floatX`、`floatY` 是入水后首次稳定的漂顶位置。与鱼影、准星均使用 1280×720 坐标。`patrol` 的 `splash` 统计只配对松手和入水附近各看到一个鱼影、且成功定位漂顶的竿。两次位置可能受镜头移动、鱼游动和漂顶高度影响。`horizontal` 按漂顶在鱼头前方或后方分组，横向偏差 10 像素以内单列，朝向不明计入 `unknown`。`vertical` 以鱼影中心上下 20 像素为界分组。没有下沉记录的空竿只计入竿数。
- `firstDipMs` 从松手算到浮漂首次持续下沉的首帧。算法跳过入水水花，优先寻找橙色漂顶，暗光下也会找偏粉的漂顶。连续观测稳定后，整竿按确认时的颜色跟踪。它是碰钩的视觉估计，无法直接测量鱼何时注意到鱼饵。值为 `-1` 表示未能定位，`0` 表示没有观察到明确下沉，统计延迟时应分开报告这两类缺测。
- `hooked=true` 时，`waitMs` 从松手算到咬钩提示帧交付。`hooked=false` 表示未进入收线，等待时长不能当成咬钩时间。结合后续 `EVIDENCE` 区分咬钩和实际渔获。
- `sampleUs`、`readerUs` 和 `ocrUs` 分别统计收线后等待和取帧、初始化、文字识别的时间。`rows` 是松手后的采样帧数。实机连续采样时，三帧读出同一鱼名且没有其他候选得票即可结束。未达成时最多取 10 帧，仍按完整拼图规则投票。显式录制拼图和脚本回放保留全部 10 帧。
- `search` 在每次松手和任务结束时报告累计计数。巡逻相邻两次决策之间的耗时归到前一个动作，包含等待画面的时间。最后一次追踪可能延续到按竿后的第一帧，因此这组数据不能再叠加到分段总耗时。
- `walk`、`pan`、`track`、`recover`、`turn`、`eat` 分别对应普通行走、边走边转视角、跟鱼、脱困、原地转向和补给。`hidden` 表示工具按钮不可见，`patrol.landing_hidden_ms` 单独列出其中等待收鱼动画的时间。`observe` 是其他观察。
- `with_shadows` 统计检测到鱼影的帧数。一条鱼可能占多帧。`patrol` 在可用鱼竿、尚未进入靠近阶段的帧上区分检测到鱼影和可达鱼影，另计实际开始靠近、就位、丢失和重按摇杆次数。
- 有鱼影但没有选定目标时，每帧只计最近鱼影的首个原因。`above`、`below` 对应可抛区域上方和下方，`distant` 表示超出距离，`land` 和 `pier` 分别表示陆地和码头，`invalid` 和 `unselected` 表示数据无效和未选择可达目标。
- 靠近失败时，`lost_gear`、`lost_shore`、`lost_shadow`、`lost_range`、`lost_match` 分别记录工具不可用、缺少可用岸线、看不到鱼影、全在范围外和没有匹配上原目标。`lost_while_facing` 是其中已经开始转身朝向鱼影的次数。
- `lost_shadow` 中最后一次定位距角色不到 90 像素的次数记为 `lost_near_player`。丢失后首次重新选中目标，若位置仍符合跟踪条件，就按距最后可见帧的时间计入 `returned_by_200_ms`、`returned_by_350_ms`、`returned_by_600_ms`。这是累计计数，同一次 180 毫秒的重现会同时计入三档。位置接近不能证明是同一条鱼。
- `edge` 和 `tail` 分别统计偏边缘、落在鱼后方时额外纠偏的竿数和时间。`from_px`、`to_px` 累加前后都只有一个可见鱼影的中心距离，分母为 `paired`。缺少相邻快照的竿归到 `unclassified`。
- `release` 按松手时的画面分组。仅有一条鱼影时，准星中心比鱼影中心高或低至少 10 个模型像素就记入 `above` 或 `below`，其余记入 `level`。有准星但没识别到鱼影记入 `obscured`，多条记入 `school`，没有准星记入 `no_ring`。这些分组与落水后的 `splash.vertical` 时间点不同。
- `press_to_wait_end_ms` 从按下抛竿算到咬钩或等待结束，包含空竿，排除仍在等待的竿。与 `press_to_dip_ms` 一起看，避免漏掉无可见浮漂或超时的代价。
- `runMs` 是任务实际耗时，包含已经抛出的最后一竿。每小时折算渔获取有鱼名的 `EVIDENCE` 数除以实际运行小时数。

在仓库根目录汇总一次巡逻，输入为 `am instrument -w` 保存的原始文本。运行中也可以读取。

- `ms` 分别统计按下到首沉、松手到首沉和首沉到咬钩等延迟的样本数、均值、中位数和 P90。单目标按松手时鱼影中心到准星的距离分组，20 像素是分析分界值。
- `blocks` 按十分钟切分。`first_dips`、`unlocated` 和 `no_dip` 按松手时间归组，分别统计确认下沉、未找到漂顶和找到漂顶后没有观测到下沉的竿数。等待尚未结束的竿暂不计入这三项。跨段的动作按实际重叠时长分摊。`between_ms` 是上一竿结算到下一竿按下，`after_miss_ms` 另计空竿等待结束到下一竿按下。启动、结尾和缺失边界的时间保留在 `unattributed_ms`。
- `catches_per_hour` 仅对带 `runMs` 的记录给出折算值。观测满一小时后，`rolling_hour` 给出首小时、最近一小时及所有连续一小时窗口的最低和最高实际渔获。恰好在边界确认的鱼计入刚结束的窗口。
- `evidence` 拆分结算阶段的取帧、初始化、识别和保存耗时。开了现场记录时，`trace` 报告采样开销和累计写入量。缓存轮换后磁盘实际占用会更小。

```powershell
cargo run --locked -p petit-agent --example patrol -- patrol.log
```

### 排查空竿和移动停顿

仅在需要现场时给巡逻或路线测试加 `-e incidents yes`。下面的环岛测试会操作游戏并消耗体力，体力用尽会使用已装备的快捷食物。只测行走可换成 `-e mode survey -e seconds 180`，去掉 `-e route island`。

```powershell
adb shell am instrument -w -e mode patrol -e route island -e seconds 180 -e incidents yes -e timings yes $runner
adb shell run-as org.maapetit.flower.preview ls -lt cache/coastal-trace
adb exec-out run-as org.maapetit.flower.preview cat cache/coastal-trace/event-0.zip > event-0.zip
tar -xOf event-0.zip outcome.txt
tar -xOf event-0.zip aim.txt
```

取回时用 PowerShell 7.4 或更新版本，并把 `event-0.zip` 换成需要的文件。事件跨多次巡逻滚动保留。日志中 `traceSamples` 行的 `started` 对应归档的 `started.txt`，按它区分新旧现场。缓存可能被系统清理。

- 空竿（主动收回或游戏取消）单独轮换 `event-2` 到 `event-5`，第一条和每第 20 条渔获对照只用 0、1 号。6、7 号用于未确认渔获、慢瞄准、松手时鱼影被遮挡或缺少下沉记录的现场。仅因缺少下沉记录而保存的样本每分钟至多一份。最后一段存为 `end.zip`。常规启动和未加参数的命令不留图。
- 同时加 `-e contacts yes` 时，每竿最多保留八张 160×160 原始水面裁片。松手后约 0.7 秒取一张入水画面，1.7 到 2.6 秒取四张，随后在 3.4、6.6、9.6 秒各取一张，出现咬钩提示后不再取样。`water-X-Y-T.png` 的 X、Y 是裁片左上角在 1280×576 游戏帧中的坐标，T 是距松手的毫秒数。
- `hook-X-Y-S-H-B-T.png` 保留本竿得分最高的鱼钩图标候选周围 80×80 的画面。X、Y、S 表示候选左上角和尺寸，H、B 分别是钩形和金色背景的匹配点数。H 至少为 10 且 B 至少为 8 才触发收线，弱匹配只用于排查漏识别，松手后前 700 毫秒的弱匹配会被忽略，以免误存尚未消失的活动图标。没有候选时不写该文件。两套循环缓冲区的水面和鱼钩裁片合计至多占用 1650 KiB 像素数组，裁片也遮盖 UID。
- 每份最多 24 张 320×144 缩略图，遮盖右下角 UID。序号对应 `frames.txt`。带海岸识别的帧有同名 `.mask`，收线事件可能有局部文字拼图 `toast.png`。只测路线时采样分布在整段路上。
- `aim.txt` 独立保留最近一竿最多 64 次瞄准观测。每行含相对启动的毫秒数、动作、鱼影和准星。框在 1280×720 视口内，缩略图位置为 `(32 + x / 5, y / 5)`。拖动终点 `dragTo` 为 2400×1080 的实际触控坐标。`proposals` 是分类前的候选数。判断上一指令是否生效时，先从 `heldMs` 减掉画面交付后经过的 `ageMs`。
- 按住 500 毫秒仍看不到准星，或从按竿指令到松手达到 1250 毫秒，咬钩后立即归档，避免遛鱼挤掉现场。无文字拼图的现场可带 `opening-毫秒.png`，保留按住至少 280 毫秒后准星出现前的最后一帧，从 (448, 80) 处无损截取 384×448。
- `aim-毫秒.frame.png` 是决定松手的 1280×576 游戏帧。触控完成后才复制，不另行截图。空竿和成功对照沿用相同格式。取出后放到下文回放目录，使用 `-e mode replay -e format png -e fishProvider auto -e threads 3` 并核对实际后端。图中右下角的 UID 已遮盖，这个区域的变化也可能影响模型输出。复盘现场请以同一毫秒的 `aim.txt` 或录制事件为准。若归档将超限，则沿用旧格式，无文字拼图时只留中央的 `release-毫秒.png` 裁片。
- 两组预分配的缩略图和标签缓冲合计 11.25 MiB。两组按需分配的瞄准画面最多另占 6.94 MiB，另有文字拼图、索引与编码临时内存。写盘线程忙时跳过归档，统计见 `skipped` 和 `failed`。8 个事件、1 个结束现场、1 个写入中的文件各限 2 MiB，总计最多 20 MiB。另行开启的提示图和重定向的测试日志不在此限。

`-e timings yes` 在瞄准时输出每帧取图至决策的 `aimUs`，以及找鱼 `fishUs`、找准星 `finderUs` 和分类 `labelUs`。开启并行时，鱼影和准星读取同一帧的两份缓冲，耗时有重叠。比较两条路径可在无损回放中分别传 `-e all yes -e parallel yes` 和 `-e all yes -e parallel no`，同时核对框、状态和得分。瞄准时仍使用完整鱼影模型。

### 离线回放

调试入口读取应用私有目录 `files/coastal-frames` 下的文件，不启动游戏。可用 `adb shell run-as org.maapetit.flower.preview mkdir -p files/coastal-frames` 创建目录。只使用自己准备的测试图片。

| 参数 | 输入与输出 |
| --- | --- |
| `-e mode replay` | 1280×576 的 `.jpg` 或 `.frame.png`，每帧输出 HUD 标志位。文件名以 `aim` 开头时也运行鱼影与准星模型，追加 `-e all yes` 对全部帧运行模型。 |
| `-e mode catches` | 其他 `.png`，每个文件对应一竿，由若干张 416×90 的提示区域纵向拼接。兼容旧版 240×90 裁剪。输出鱼名或 `null`。 |

要比较手机与电脑的模型输出，请先统一解码，使用 `.frame.png` 无损帧。两端各自解码 JPEG 可能导致临界分数和分类不同。`replay` 模式下追加 `-e format png -e all yes` 可只测无损帧。输出中 `hudUs`、`detectUs` 为微秒，前者含位图取像素和 HUD 识别，后者含视口转换、模型输入、推理和后处理，不含文件解码、截图和触控。追加 `-e threads 2` 可对比 ONNX Runtime 线程数，默认由运行时选择。`-e profile yes` 会在应用缓存生成 Android 方法采样文件 `coastal.trace`，采样可能改变耗时。

整竿回放使用 `-e mode sequence`，输入目录是应用私有的 `files/coastal-sequence`，文件名为八位相对毫秒数，例如 `00000000.png`、`00001150.png`，每帧 1280×576。保留提竿后的获得提示和足够的尾帧供识别。此模式在虚拟时钟上执行与真机相同的决策流程，把触控写入测试输出，不连接系统截图或输入服务。回放不会修改首页的上次运行结果。

### 电脑端 ADB 单竿对照

在电脑仓库根目录运行。电脑需要 Rust、FFmpeg、ADB、项目的鱼影及准星模型和 ONNX Runtime。已验证小米 Civi 3、Android 15、2400×1080 横屏和默认按键布局。只连接一台已授权调试的手机，或用 `ANDROID_SERIAL` 指定设备。ADB 未加入 PATH 时给命令加 `--adb 路径`。

Windows 默认从 `.build/native-dev/maafw` 加载 `onnxruntime_maa.dll`。已有 MaaFramework 时可设置 `MAAFW_BINARY_PATH`。也可以通过 `--runtime` 或 `ORT_DYLIB_PATH` 指定受信任的动态库文件，命令行参数优先。运行 `cargo test --locked -p petit-onnx --example coastal` 可离线验证视频、触控与单竿行为。

先在手机上进入海岸，装备鱼竿，面朝水面，俯视让一条可抛到的鱼出现在画面中间。先观察一次，确认鱼影数量和鱼竿就绪状态。

```powershell
cargo run --locked --release -p petit-onnx --example coastal --
```

加 `--cast` 会实际消耗游戏体力。运行期间请保持游戏在前台，避免同时操作。可选的 `--result` 把咬钩初期和收线后左侧获得提示的局部画面拼成一张 PNG，已有文件不会被覆盖。

```powershell
cargo run --locked --release -p petit-onnx --example coastal -- --cast --result "$env:TEMP\coastal-$([guid]::NewGuid()).png"
```

程序最多抛一次。准星未确认时松手也可能抛出，因此仍会等咬钩。等待超时或中断时请检查是否需要手动收竿。`finished` 表示卷线轮消失，`no_reel` 表示咬钩后两秒内没看到卷线轮，`timeout` 表示收线超过 45 秒。渔获以游戏获得提示为准。程序不会沿岸走动、补充体力或连续抛竿。

[ADB 适配](../src/native/onnx/examples/coastal/phone.rs) 采集视频并发送触控，[单竿命令](../src/native/onnx/examples/coastal/main.rs) 与桌面任务共用 [ONNX 模型](../src/native/onnx/src/model.rs)，与手机端共用 [Rust 单竿流程](../src/native/task/src/coastal.rs) 和 [移动 HUD 检测](../src/native/hud/src/fishing.rs)。PC 正式任务和手机本地巡逻复用 [Rust 目标状态机](../src/native/task/src/target.rs)，具体差异见[共享核心说明](../src/native/README.md)。

## 格连料理

1. 连接 Shizuku 后，在游戏中打开格连商店的「出售」页，清空待售列表。回到 MaaPetit，打开「更多 → 格连料理」，点「去游戏扫描」。请保持游戏在前台。
2. 扫描后切回 MaaPetit，按性价比或力气储备调整计划，也可以保留增益料理、奇迹盛宴或手动改份数。扫描中断会保留上次完整记录，留意扫描时间。
3. 在格连出售页清空待售列表后，点「在游戏里勾选」。应用会复核账号、料理、份数和价格。**最后由你在游戏中核对并点击出售。** 中途停止后请检查是否有残留勾选。

两端共用 [Rust 背包遍历与误读恢复](../src/native/task/src/dishes/inventory.rs)、[逐份翻页与价格核对](../src/native/task/src/dishes/picker.rs) 和[预览方案](../client/src/utils/dishPlan.ts)。桌面用滚轮翻整页，触屏保留一行，借助临时勾选标记确认新旧页的对应关系。手机目前按 2400×1080 横屏的默认布局适配。

## 花田 Android 演练版

这个 APK 可以离线排一块 5×5 花田，读取选中的仓库截图，并逐格演练摆花。它直接加载仓库里的 [Rust 共享核心](../src/native/README.md)。安装包只含 arm64-v8a，最低 Android 9。包名为 `org.maapetit.flower.preview`。

界面使用内置 HTML、系统 WebView 和 Java 桥接，JNA 调用 `libpetit_agent.so`。花田演练不需要 Shizuku，也不会连接游戏。示例阵型、模拟库存和进度只存在于当前页面，关闭进程后会丢失。海岸钓鱼入口、额外模型和 Shizuku 依赖仅在 debug 构建中启用。

## 试用

1. 点选粉月季、蓝月季或黄百合，再点格子种下。用同一花色再点一次可移除。点数量旁的加减按钮调节模拟库存。缺花时会列出缺口。
2. 可点「识别截图」选择花卉仓库的横屏原图。保留完整底栏，避开卡片高亮。识别结果列出这一页的花色、生长阶段和数量。点「更新模拟库存」只替换示例中匹配且读清的花色。这一页的数量可能小于整个仓库库存。
3. 库存充足时点「试摆一格」。选「看不清」，确认已收回后会在原格重试。选「红框」并确认收回会跳过障碍。选「绿框松手」后可以模拟库存变化。连续两次选「均未变化」会停止演练。
4. 点「重置」恢复示例。坐标来自模拟的 1920×1080 游戏画面，实际触摸不会发给游戏。

## 构建

已在 Windows 上使用 JDK 21、Gradle 8.8、Android SDK Platform 35、Build Tools 35.0.0、NDK r27d、仓库指定的 Rust 和 Node.js 22.23 构建。调试包通过 Node.js 的 `stripTypeScriptTypes` 打包桌面端的料理规划逻辑。Gradle 的 `exportAtlas` 任务在构建机上用 Rust 导出花卉图鉴与数字模板，导出过程无需 Python。指定 SDK 根目录和实际的 NDK 版本目录后，在仓库根目录运行以下命令。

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

- C 或 C++ 可直接用 [头文件](../src/native/ffi/petit_agent.h) 和 `target/aarch64-linux-android/release/libpetit_agent.so`。
- 纯推理宿主使用 `cargo build -p petit-agent --locked --release --target aarch64-linux-android --features infer`，按下方构建说明设置 NDK 链接器。录音桥的 `playback` 特性由本项目 Gradle 构建启用，不是推理依赖。
- 接入自动换竿时，空闲扫描和抛竿前的最后一次复核都用 `maapetit_coastal_gear_hud_v1`，将同一帧的标志交给 `maapetit_run_frame_v2`。返回的 10 个整数中，前 8 个定义手势，末两项分别表示动作目的与靠近过程中丢失鱼影。旧接口仍使用 8 个整数。
- Kotlin 或 Java 可复用 [FlowerPlan](../src/native/ffi/examples/FlowerPlan.java) 与 Gradle 中的 JNA AAR 依赖。图鉴在 `android/build/generated/flowerAtlas`。
- Android 的 [FlowerActivity](src/main/java/org/maapetit/agent/FlowerActivity.java) 只演示单张图片解码和本地交互。要接入实机，还需要提供实时取帧、手机 HUD 定位、镜头与翻页检测、触点保持与取消、暂停及进度恢复。具体输入后端由各宿主决定。

### 连续巡逻和性能分析

普通沿岸移动会保持摇杆按下，在下一帧截图和推理期间继续行走。看到候选鱼影后先松开摇杆，再停步复核。短步脱困、转镜头和瞄准仍使用有界手势。没有收到新的移动指令时，独立计时器会在 900 ms 后取消触摸。离开游戏会中断任务。

Android 10 及以上的实机任务默认用 `-e capture auto`。仅在创建非安全虚拟显示时借用测试 shell 的 CAPTURE_VIDEO_OUTPUT 权限。显示输出直接缩放到 1280×576，ImageReader 只保留最新帧。触摸按下、抬起、取消和抛竿前复核会丢弃已排队的帧。镜像启动不支持时使用 UiAutomation 截图，行走中最多预取一帧，停车后丢弃。可指定 `-e capture ui` 或 `-e capture mirror` 固定路径。镜像模式已经持续取帧，实机巡逻不会再加预取线程。

巡逻和路线测试默认使用 3 个鱼影推理线程。海岸分割默认 `-e shoreProvider auto`，编译版从 Android 11 起、ORT 版从 Android 10 起优先尝试 NNAPI 并允许浮点算子使用 FP16，启动时先试跑一次，无法初始化时退回串行 CPU。强制选择 `cpu`、`nnapi` 或 `nnapi16` 时不做应用层自动降级。`-e parallel yes` 让鱼影和海岸模型处理同一视口，实机自动模式仅在选用 NNAPI 时默认开启。要检查实际算子分配，请以 ORT 跟踪中的 provider 字段为准。

用已有的 1280×576 回放帧测量巡逻。设置 $runner 为上文的 instrumentation 组件名。在 PowerShell 中分开运行普通计时和算子分析。

```powershell
$runner = 'org.maapetit.flower.preview/org.maapetit.agent.CoastalRun'
adb shell am instrument -w -e mode replay -e scan yes -e threads 2 $runner
adb shell am instrument -w -e mode replay -e scan yes -e threads 2 -e operators yes $runner
```

第一轮的 hudUs、shoreUs、detectUs 分别覆盖 HUD、共享视口转换及海岸分割、鱼影检测。第二轮会输出 fishProfile 和 shoreProfile 路径。用 adb exec-out run-as org.maapetit.flower.preview cat 加上对应路径取回 JSON。按 Node 类别下以 _kernel_time 结尾的事件聚合 args.op_name 和 dur，单位为微秒。算子跟踪有额外开销，单独记录。并行模式下模型耗时存在重叠。回放加 `-e scan yes -e masks yes` 可以将分割结果写入应用私有的 `cache/coast-masks.bin`。每个文件名对应 320×192 个行优先字节，顺序与日志一致，0、1、2 分别表示陆地、海水和码头。

实机巡逻加 `-e timings yes` 记录取帧、处理、请求至决策、画面交付至决策、排队时间，以及预取状态和输入位移。巡逻行中的时间以毫秒为单位，`fast` 表示本帧使用搜索模型。收竿后另记一行以微秒为单位的采样、可选存图、OCR 会话初始化和识别耗时。实际抛竿会消耗体力。

### 巡逻帧延迟

**主指标是收帧至决策**，取 `scene.us.delivered_to_decision.p90`。镜像回调拿到图像时开始计时，任务选定下一步动作时结束。截图回退以截图返回为起点。该口径包含拿取已交付的帧、读取像素、排队和实际处理，排除等下一帧的时间。只检查 HUD 的帧单列，避免用它们稀释场景帧延迟。

`patrol`、`survey`、`benchmark` 可改用 `-e timings stages`。每次只在内存里保留最近 16384 次扫描的时间戳、标志和采样统计（约 2.8 MiB），不输出每帧场景。任务结束后原子替换应用缓存中的一个 JSONL 文件，不保存像素。只取日志中出现 `scans=… retained=… cache/coastal-scans.jsonl` 的本次结果。以下只读基准需要游戏在前台，不操作角色。

```powershell
adb shell am instrument -w -e mode benchmark -e capture mirror -e frames 300 -e threads 3 -e fishProvider auto -e shoreProvider auto -e search auto -e timings stages $runner
adb exec-out run-as org.maapetit.flower.preview cat cache/coastal-scans.jsonl > scans.jsonl
cargo run --locked -p petit-agent --example patrol -- scans.jsonl
```

- 时间戳按 `elapsedRealtime` 微秒记录。`all` 包含只检查 HUD 的帧，`scene` 只含运行模型的帧，`discarded` 表示已被覆盖的旧帧数。只读基准排除预热，结果齐备后没有任务决策和动作。
- `after_hud` 单列从只检查 HUD 恢复到运行模型的第一帧。Android 上若该线程在低容量核上恢复，缩放视口时会在原先允许的范围内暂选高容量核，随即恢复原掩码。无法确定核心容量或可用高容量核少于两个时交给系统调度。
- `by_resolution` 按实际使用的全图或低分辨率分组。`us.models` 从视口准备好算到鱼影和海岸结果都可用，覆盖两边的输入转换、提交和后处理，重叠部分只计一次。
- `cadence` 在原始顺序中比较相邻场景帧，不跨过只检查 HUD 的帧或上次动作结束到下次取帧超过 150 毫秒的空档。`decision_hz` 为这些区间的决策频率，`changed_hz` 只计画面中间 288 个采样点有变化的区间。静止画面可能被判为重复，水面动画也会引起变化，不能直接当成游戏帧率。镜像额外记录回调序号和图像自身的纳秒时间戳，后者只用来求相邻图像间隔，不能直接与 `elapsedRealtime` 相减。
- `moving_cadence` 仅统计执行行走或转向后到下一次场景决策的间隔。按动作区分补给等主动停顿，保留行走过程中的长尾。只读基准和没有动作字段的旧数据不提供这一项。
- `delivery_path_us` 按收帧后的时间顺序拆分。`pickup` 是从交付到取走，`read` 是读像素，`queue` 是排队。前三段合计为 `us.delivered_to_begin`，其后各段合计为 `us.process`。看尾部时先选 `slowest_tenth_of_scene.delivered`，再比较这组帧各段的均值或总和。
- 诊断用的 `us.result` 和 `path_us` 仍从取帧请求算起，可能包括等下一帧的时间。预取也可能让交付早于请求。交付时刻无法说明游戏何时渲染画面。`delivered_to_dispatch` 量到调用动作分发前，`dispatch_including_delay` 包括动作后的主动等待。
- `slowest_tenth_of_scene` 按处理、请求、交付三种耗时分别取最慢的一成场景帧。对照同一组帧的 `path_us` 各段均值或总和，不相加各段 P90。`shore_wait` 只计鱼影结束后仍需等待的分割时间。`shore_us` 展示分割各阶段的耗时，与主路径重叠。
- 两个模型分别调用时，`submit` 包含海岸输入转换，串行模式还包含整段分割。两个编译模型都用 NNAPI 且允许并行时，优先调用 `maapetit_coastal_pair_v1`。Rust 先异步提交鱼影，再准备海岸输入、推理及生成掩码，最后等待鱼影并解码。`pair_us` 的四段时间在同一线程上划分 `path_us.fish`，`wait` 只计掩码完成后剩余的等待。算子报告里的 `NNAPI_overlap` 包含并行的海岸工作，不等于设备执行时间。无法异步提交时仍可分别调用。

### Rust INT8 推理

先按 [校准和验证说明](../src/native/infer/README.md) 生成模型。下面从仓库根目录运行，`gradle` 和 NDK 的准备同上。指定鱼影目录需要同时提供 `fish_det.petit` 和 `fish_search.petit`。

```powershell
$models = (Resolve-Path .build/int8).Path
gradle -p android assembleDebug "-PpetitModels=$models/fish"
gradle -p android assembleDebug "-PpetitModels=$models/fish" "-PcoastModel=$models/coastal/coastal_seg.petit"
```

第一行构建命令只切换鱼影，巡逻仍优先让 NNAPI 处理海岸。第二行同时切换到共享的 INT8 海岸模型，巡逻时优先使用 NNAPI。可以单独用 `-PreticleModel=绝对路径/reticle_cls.petit` 指定已校准的准星分类器。未指定时继续用随仓库提供的 ONNX。加上 `"-PrecModel=$models/ocr/rec.petit"` 可切换收竿后的鱼名识别。鱼影、岸线、准星和咬钩判断不调用文字识别。未切换到编译模型的环节仍可用 ONNX Runtime。

- 编译版全图鱼影在巡逻和路线测试中默认使用 `-e fishProvider auto`。Android 11 起会用空画面试跑 NNAPI。旧模型、旧系统或初始化失败时使用 CPU。设备执行失败时用同一帧重试，之后保持 CPU。强制 `nnapi` 时初始化失败会报错。离线回放和基准默认使用 `cpu`，日志中的 `fish=` 和 `search=` 分别表示全图和快速模型的实际后端。
- `-e search auto` 优先全图。连续两次完整检测都超过 30 Hz 帧预算的一半（约 16.67 ms）时，移动搜索才临时改用小图，每 300 ms 重试全图。全图鱼影和岸线可以在加速器上重叠执行，小图在 CPU 上运行，偶发的加速器延迟不必触发切换。复核目标、靠近和瞄准始终用全图。
- 创建编译模型的多线程 CPU 会话时，如果当前允许的高容量核心数多于推理线程数，工作线程会继承高容量核心集合。创建完毕后立即恢复调用线程的原有范围。不会指定固定核号，也不改变游戏线程的调度。
- 复现巡逻配置时用 `-e mode replay -e format png -e scan yes -e threads 3 -e fishProvider auto -e shoreProvider auto -e search auto`。分别用 `full` 和 `fast` 固定检测分辨率。用 `-e operators yes` 另采算子耗时。用 `-e masks yes` 可导出逐帧的 320×192 分割类别。
- 同一张图里，海岸与鱼影的推理可能并发。`scanUs` 从读位图开始到两路结果齐备，`shoreUs` 从 HUD 完成量到分割结束，包括视口变换和提交。`viewUs`、`submitUs` 单列这两段。海岸路径可依次看 `shoreStartUs`（视口完成到开始准备输入）、`shoreInputUs`、`shoreQueueUs`（输入就绪到推理开始）、`shoreInferUs` 和 `shoreMaskUs`。提交与工作线程可能重叠。回放不计真实截屏和触控。
- 用无线调试长测时，让 `am instrument` 在手机端把标准输出重定向到自己的测试日志，结束后再取回。逐帧把日志送回电脑可能在网络不稳时阻塞巡逻。

### 不含 ONNX Runtime 的 Android 构建

同时指定编译好的鱼影、海岸、准星和文字模型后，Gradle 会移除 ORT 依赖及对应 Java 实现。海岸只打包 `coastal_seg.petit`，NNAPI 与 CPU 共用同一份 INT8 权重。先按上面的说明准备各个 `.petit` 文件，再从仓库根目录运行以下命令。

```powershell
$models = (Resolve-Path .build/int8).Path
gradle -p android assembleDebug "-PpetitModels=$models/fish" "-PcoastModel=$models/coastal/coastal_seg.petit" `
    "-PreticleModel=$models/coastal/reticle_cls.petit" "-PrecModel=$models/ocr/rec.petit"
```

海岸分割默认使用 `-e shoreProvider auto`。Android 11 及以上先尝试系统 NNAPI，允许 FP16，排除 NNAPI 的 CPU 设备。启动时用一帧空输入验证驱动。系统版本过低或初始化失败时，改用 Rust CPU 串行扫描。运行中出错会结束这次任务，避免在触控过程中更换模型。显式指定 `-e shoreProvider nnapi16` 可以让错误直接暴露。用 `cpu` 强制测试 CPU 路径。这里的 `nnapi16` 允许浮点算子使用 FP16，卷积仍提交为 INT8。`nnapi` 禁止这种放宽，部分驱动无法编译。

```powershell
$runner = 'org.maapetit.flower.preview/org.maapetit.agent.CoastalRun'
adb shell am instrument -w -e mode replay -e scan yes -e threads 3 -e fishProvider auto -e shoreProvider auto -e masks yes -e operators yes $runner
adb shell run-as org.maapetit.flower.preview sha256sum cache/coast-masks.bin
adb shell run-as org.maapetit.flower.preview cat cache/shore-petit.json
```

成功使用加速器时，profile 记录整个 NNAPI 分区，包含启动探测。对比耗时请另跑一轮，去掉 `masks` 和 `operators`。切换依赖后，增量 APK 可能保留未使用的 ZIP 空间，比较体积时需重新生成 APK。

### 试验性 INT8 模型

默认构建保留原权重。鱼影和海岸模型均接受相同的 FP32 张量。准备互不重叠的校准和验证游戏截图，使用默认布局的横屏完整画面。下面从仓库根目录运行，$cal 和 $val 为两个 PowerShell 路径数组。鱼影验证使用桌面动态库，其他系统用 --dll 指定对应路径。

```powershell
cargo build -p petit-agent
uv run --no-project tools/quantize_fish.py --calibration @cal --validation @val --threads 2
uv run --no-project tools/quantize_coast.py --calibration @cal --validation @val
$pair = "$PWD/.build/riir-android/q8/mixed"
gradle -p android assembleDebug "-PfishModel=$pair/fish_det.onnx" "-PcoastModel=$pair/coastal_seg.onnx"
$env:MAAPETIT_COASTAL_INT8_DIR = $pair
```

最后一行只影响从此终端新启动的桌面 CPU 任务。重启 Agent 以清空已缓存的会话。DirectML 继续使用原权重。关闭试验时清除该环境变量，Android 重新用默认参数构建。切换前应核对鱼影框、金边、海岸方向与码头判定，尤其是置信度接近阈值的目标。

要只试验 INT8 鱼影并保留仓库原始海岸模型，构建时只传 `-PfishModel`。这样也可单独测量原始海岸模型的 NNAPI 推理。

给上面的鱼影量化命令加 `--spatial-gather` 可以试验按空间位置一次读取全部通道的上采样。输出在 `.build/riir-android/q8/spatial`。桌面试验时把 `mixed/coastal_seg.onnx` 复制到该目录，并把环境变量指向该目录。Android 只需把 `-PfishModel` 改为该目录下的 `fish_det.onnx`。

已生成空间上采样版本后，用相同的校准、验证参数再加 `--spatial-gather --skip-empty-boxes`，可以独立测试跳过低分帧的边框回归。输出在 `.build/riir-android/q8/spatial-gated/fish_det.onnx`，基准与原空间上采样版本比较。仅供 CPU 实验。最高分类分数低于 0.10 时保留分数并将坐标置零，不能用于依赖更低分数坐标的任务。脚本逐帧检查分数和其余帧的全部坐标，另用原始 FP16 模型比较最终检测框。用手机回放检查 ORT 跟踪中的 QLinearConv 和 Softmax 调用数，If 事件已包含分支内执行时间。

生成模型时，脚本逐帧核对改写前后的 INT8 输出。另一个检查把原始模型与 INT8 模型的检测框按 IoU 从高到低一对一匹配，阈值为 0.5。`decisions.json` 分别记录双方未匹配的框和匹配后类别不同的框。差异需要结合画面判断，不能直接当作错误率。检测框检查覆盖全部帧，性能采样最多取 12 帧。

### 移动时用小模型搜索

先按上面的步骤生成 `--spatial-gather` 鱼影模型，再沿用同一组校准和验证图片运行以下命令。搜索版本复用量化权重，基准及检测框比较的参考模型是 640×384 空间上采样版。

```powershell
uv run --no-project tools/quantize_fish.py --calibration @cal --validation @val --threads 3 --search
$q8 = "$PWD/.build/riir-android/q8"
gradle -p android assembleDebug "-PfishModel=$q8/spatial/fish_det.onnx" "-PsearchModel=$q8/search/fish_search.onnx"
```

搜索模型只用于触屏巡逻。它从填充后的 640×384 输入中取顶部居中的 512×288 区域，覆盖[可抛竿范围](../src/native/hud/src/targets.rs)并留出边缘。卷积在 320×192 图上运行，三个检测尺度合计 1260 个候选位置。输出恢复到原视口坐标，其余位置补零，沿用同一套筛选规则。该区域没有覆盖整个画面，搜索模型不能代替常规鱼影模型。

巡逻与路线测试默认使用 `-e search auto`，切换条件与编译模型相同。初始扫描、停步复核、瞄准和单竿始终使用原模型。省略 `-PsearchModel` 时全程使用原模型。

回放和只读基准默认 `-e search full`，可改用 `auto` 模拟连续行走或 `fast` 单测搜索模型。回放需要 `-e scan yes`。每帧 `fast` 表示实际是否使用搜索模型，`scanUs` 包含读取像素、HUD、视口转换和两个模型运行到汇合的时间，不含图片解码。自动模式的刷新间隔按实际时间计算，包含帧间解码。比较算子时分别跑 full 和 fast，跟踪文件各记录一个模型。

### ARM64 激活函数查表实验

沿用上一节生成的两个 INT8 模型。安装 Rust 的 `aarch64-linux-android` 目标和包含 sysroot 的 Android NDK。项目从与应用相同版本的 ORT Android AAR 提取 C API 头文件。

```powershell
$q8 = "$PWD/.build/riir-android/q8"
uv run --no-project tools/fuse_fish.py $q8
gradle -p android assembleDebug lintDebug "-PlookupModels=$q8/lookup"
```

`lookupModels` 同时提供完整和搜索模型，不能与 `fishModel`、`searchModel` 混用。普通构建不包含自定义库。恢复上一节的构建参数就能对照。不要单独把查表模型交给未注册 `petit.Lookup` 的运行时。

[转换工具](../tools/fuse_fish.py) 在 ORT 完成 CPU 布局优化后，将 45 组量化激活和 12 组包含浮点转换的激活各自对所有 256 个字节输入求值。保留每组原始的量化舍入和饱和行为。[Rust NEON 内核](src/debug/rust/lookup.rs) 使用四组 64 字节表执行替换。[C 适配层](src/debug/c/lookup.c) 负责 ORT 注册、张量校验和并行分块。优化图依赖 ORT 的内部算子和布局，已验证环境是 ORT 1.22.0、Windows x64 生成和 Android arm64 执行。换版本或模型后应重新生成并核对输出。

使用相同画面分别回放 full 和 fast，固定线程数和海岸后端。开启 `-e operators yes` 后检查 `Lookup` 和 `QLinearConv` 各自的次数和耗时，另跑不含跟踪的耗时对照。先比较同一分辨率的结果，再评估自动切换。

### 真机只读基准

在游戏前台运行。benchmark 不发触摸、不保存截图、不覆盖钓鱼结果。每组预热 5 帧，再记录 1 到 300 帧，默认 40 帧。基准和回放默认使用 CPU 串行推理。`threads` 调整鱼影会话，0 由 ORT 自动选择。`shoreThreads` 调整海岸会话，默认 2 线程。`-e spin no` 可关闭 ORT 工作线程自旋。基准默认使用 UiAutomation 逐帧截图。对比时使用相同 APK 和场景。

```powershell
$runner = 'org.maapetit.flower.preview/org.maapetit.agent.CoastalRun'
adb shell am instrument -w -e mode benchmark -e frames 60 -e captureOnly yes $runner
adb shell am instrument -w -e mode benchmark -e frames 60 -e threads 3 $runner
adb shell am instrument -w -e mode benchmark -e frames 60 -e threads 3 -e overlap yes $runner
adb shell am instrument -w -e mode benchmark -e frames 60 -e threads 3 -e capture mirror -e shoreProvider nnapi16 -e parallel yes $runner
```

每行 bench 后前 12 列单位为微秒，顺序为前台检查、系统截图、缩放、软件位图转换、像素读取、HUD、海岸分割含视口转换、鱼影、相邻结果间隔、请求截图至结果、画面交付至结果、读完像素至开始处理。末列为相邻结果之间的应用进程 CPU 毫秒数，累计后除以对应墙钟时间可估算平均占用核数。吞吐使用总帧数除以相邻结果间隔之和。镜像用 ImageReader 收到画面的时间，普通截图用截图 API 返回时间。两者都晚于游戏渲染，不能据此推算精确的游戏画面年龄。

使用 `-e capture mirror` 时，巡逻直接把不透明的 RGBA 镜像帧复制到 Rust 使用的 BGRA 缓冲区。透明帧仍经过 Bitmap 处理。仅在只读 benchmark 中可以用 `-e pixels bitmap` 对照，或 `-e pixels verify` 在同一帧逐像素比对两条路径。逐像素比对会显著改变耗时，应另跑不比对的基准。比较读图耗时时，合计从获得镜像到读完像素的所有阶段。

overlap 控制应用层双缓冲，基准中最多预取一帧。Perfetto 开启 linux.ftrace 的 sched/sched_switch，atrace_apps 选择 org.maapetit.flower.preview。对照 MaaPetit.capture、MaaPetit.scan、MaaPetit.fish、MaaPetit.segment 和 MaaPetit.dispatch 切片及线程状态，区分运行、就绪等待和睡眠时间。重叠时切片不能直接相加。
