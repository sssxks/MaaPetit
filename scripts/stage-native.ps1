#Requires -Version 7.2
# Prepare a persistent Tauri dev home or assemble a fresh Windows x64 release.
param([switch]$Dev)

$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot

function Copy-MaaFramework([string]$OutputDir) {
    # Extract the DLLs directly from the same pinned distribution as the desktop release.
    $pattern = 'url = "(https://files\.pythonhosted\.org/[^"]+/maafw-([\d.]+)-py3-none-win_amd64\.whl)", hash = "sha256:([a-f0-9]{64})"'
    $pin = @(Select-String -LiteralPath "$root/uv.lock" -Pattern $pattern)
    if ($pin.Count -ne 1) { throw 'Expected one MaaFramework Windows x64 wheel in uv.lock' }
    $url, $version, $digest = $pin[0].Matches[0].Groups[1..3].Value
    $cache = New-Item -ItemType Directory -Force -Path "$root/.build/downloads"
    $wheel = Join-Path $cache.FullName (Split-Path -Leaf $url)
    if (!(Test-Path -LiteralPath $wheel) -or (Get-FileHash -LiteralPath $wheel).Hash -ne $digest) {
        Invoke-WebRequest -Uri $url -OutFile $wheel
        if ((Get-FileHash -LiteralPath $wheel).Hash -ne $digest) { throw "SHA-256 mismatch for $wheel" }
    }

    $libraries = New-Item -ItemType Directory -Force -Path "$OutputDir/maafw"
    # MaaFramework scans this directory at startup. Leave out the demo plugin.
    New-Item -ItemType Directory -Force -Path "$OutputDir/maafw/plugins" | Out-Null
    $files = [ordered]@{}
    $archive = [IO.Compression.ZipFile]::OpenRead($wheel)
    try {
        foreach ($entry in $archive.Entries) {
            if ($entry.FullName -notmatch '^maa/bin/[\w.-]+\.dll$') { continue }
            $path = Join-Path $libraries.FullName $entry.Name
            [IO.Compression.ZipFileExtensions]::ExtractToFile($entry, $path, $true)
            $files[$entry.Name] = [ordered]@{ size = $entry.Length; sha256 = (Get-FileHash -LiteralPath $path).Hash.ToLowerInvariant() }
        }
        $license = $archive.GetEntry("maafw-$version.dist-info/licenses/LICENSE.md")
        [IO.Compression.ZipFileExtensions]::ExtractToFile($license, "$OutputDir/licenses/MaaFramework-LGPL-3.0.md", $true)
    } finally {
        $archive.Dispose()
    }
    foreach ($dll in 'MaaFramework.dll', 'MaaAgentClient.dll', 'MaaAgentServer.dll', 'MaaWin32ControlUnit.dll') {
        if (!$files.Contains($dll)) { throw "Missing $dll in $wheel" }
    }
    [ordered]@{ schema_version = 1; maafw_version = $version; files = $files } |
        ConvertTo-Json -Depth 4 | Set-Content -LiteralPath "$OutputDir/maafw/integrity.json"
}

if ($Dev) {
    if (!$IsWindows) { throw 'dev:native requires Windows x64' }
    Set-Location "$root/client"
    cargo build --locked --manifest-path src-tauri/Cargo.toml -p maapetit-agent
    if ($LASTEXITCODE) { exit $LASTEXITCODE }
    $stage = (New-Item -ItemType Directory -Force -Path "$root/.build/native-dev").FullName
    $target = cargo metadata --no-deps --format-version 1 --manifest-path src-tauri/Cargo.toml |
        ConvertFrom-Json | Select-Object -ExpandProperty target_directory
    if ($LASTEXITCODE) { exit $LASTEXITCODE }
    Copy-Item -LiteralPath "$target/debug/maapetit-agent.exe" -Destination $stage
    New-Item -ItemType Directory -Force -Path "$stage/licenses" | Out-Null
    if (!(Test-Path -LiteralPath "$stage/resource")) {
        New-Item -ItemType Junction -Path "$stage/resource" -Target "$root/resource" | Out-Null
    }
} else {
    $release = Join-Path $root 'target/release'
    $stage = (New-Item -ItemType Directory -Path "$root/.build/native/$(Get-Date -Format yyyyMMdd-HHmmss-fff)").FullName
    Copy-Item -LiteralPath "$release/mxu.exe" -Destination "$stage/MaaPetit.exe"
    Copy-Item -LiteralPath "$release/maapetitd.exe", "$release/maapetit-agent.exe" -Destination $stage
    Copy-Item -LiteralPath "$root/LICENSE", "$root/THIRD_PARTY_NOTICES.md", "$root/licenses", "$root/resource" -Destination $stage -Recurse
}
Copy-MaaFramework $stage

$interface = Get-Content -LiteralPath "$root/interface.json" -Raw | ConvertFrom-Json -AsHashtable
$interface.agent = [ordered]@{ child_exec = './maapetit-agent.exe'; child_args = @() }
$interface.agent_OS = @('win')
$interface.controller = @($interface.controller | Where-Object name -EQ 'petit_windows')
$interface.resource[0].controller = @('petit_windows')
$interface.auto_update_ui = $false
$interface.auto_update_maafw = $false
# The desktop updater checks these feeds independently of the PI update flags.
# Official releases ship a different agent and would overwrite this local build.
$interface.Remove('mirrorchyan_rid')
$interface.Remove('github')

# Verify the staged DLLs and use the actual registrations of this build.
$previous = $env:MAAFW_BINARY_PATH
try {
    $env:MAAFW_BINARY_PATH = "$stage/maafw"
    $actions = @(& "$stage/maapetit-agent.exe" --list-actions)
    if ($LASTEXITCODE -ne 0) { throw "Rust Agent registration failed ($LASTEXITCODE)" }
} finally {
    $env:MAAFW_BINARY_PATH = $previous
}
$nodes = @{}
foreach ($pipeline in Get-ChildItem -LiteralPath "$stage/resource/pipeline" -Filter '*.json') {
    $nodes += Get-Content -LiteralPath $pipeline.FullName -Raw | ConvertFrom-Json -AsHashtable
}
New-Item -ItemType Directory -Force -Path "$stage/options", "$stage/tasks" | Out-Null
# Follow option references from enabled tasks and settings, including nested switch cases.
function Select-NativeOptions($Group, [string[]]$Names) {
    $selected = [ordered]@{}
    $pending = [Collections.Generic.Queue[string]]::new()
    foreach ($name in $Names) { if ($name) { $pending.Enqueue($name) } }
    while ($pending.Count) {
        $name = $pending.Dequeue()
        if ($selected.Contains($name)) { continue }
        $item = $Group.option[$name]
        if (!$item) { throw "Missing option definition: $name" }
        $selected[$name] = $item
        foreach ($case in $item.cases) {
            foreach ($child in $case.option) { $pending.Enqueue($child) }
        }
    }
    $Group.option = $selected
}

$imports = @('options/GameKeys.json', 'options/Runtime.json')
Copy-Item -LiteralPath "$root/options/GameKeys.json" -Destination "$stage/options/GameKeys.json"
$runtime = Get-Content -LiteralPath "$root/options/Runtime.json" -Raw | ConvertFrom-Json -AsHashtable
$runtime.global_option = @('TaskKeepAwake', 'TaskUidMask', 'NetworkReconnect')
foreach ($section in $runtime.setting) {
    $section.option = @($section.option | Where-Object { $_ -in $runtime.global_option })
}
$runtime.setting = @($runtime.setting | Where-Object { $_.option.Count })
Select-NativeOptions $runtime $runtime.global_option
$runtime | ConvertTo-Json -Depth 64 | Set-Content -LiteralPath "$stage/options/Runtime.json"

if ('maapetit.exploration' -cin $actions) {
    $features = Get-Content -LiteralPath "$root/client/src-tauri/crates/maapetit-agent/assists.json" -Raw | ConvertFrom-Json
    $assist = Get-Content -LiteralPath "$root/tasks/Exploration.json" -Raw | ConvertFrom-Json -AsHashtable
    $assist.setting = @($assist.setting | Where-Object name -EQ 'pickup_assist')
    $assist.global_option = @($assist.setting | ForEach-Object { $_.option })
    Select-NativeOptions $assist ($features + $assist.global_option)
    $assist | ConvertTo-Json -Depth 64 | Set-Content -LiteralPath "$stage/tasks/Exploration.json"
    $imports += 'tasks/Exploration.json'
}

# The current desktop tasks each dispatch a single action. Leave multi-node tasks
# out until their complete graph can be checked.
foreach ($file in $interface.import -like 'tasks/*') {
    $group = Get-Content -LiteralPath "$root/$file" -Raw | ConvertFrom-Json -AsHashtable
    if (!$group.task) { continue }
    if ($file -eq 'tasks/Fishing.json') {
        # Keep the same saved option keys while describing the desktop adapter's routes.
        $group.option.BazaarFishing_AvoidCompetition.description = '在当前钓点连续确认其他玩家的鱼漂或鱼线时，停止定点钓鱼。'
        $sprint = $group.option.CoastalFishing_SprintMode
        $sprint.description = '可选择全程步行，或在沿岸长距离移动时冲刺。接近鱼影或绕障时会放慢。'
        foreach ($case in $sprint.cases) {
            $case.label = if ($case.name -eq 'always') { '长距离移动时冲刺' } else { '步行' }
        }
        $group.option.InlandLakeFishing_EnableSprint.description = '沿岸长距离移动时冲刺，接近鱼影或绕障时放慢。'
        $group.option.InlandLakeFishing_LineModel.label = '水域识别模型'
        $group.option.InlandLakeFishing_LineModel.description = '识别当前画面的水面和岸边。默认使用 v7，也可选择 v6 或 v4。'
        $group.option.InlandLakeFishing_NoCatchStop.description = '连续未钓到鱼时停止，默认 5 分钟。钓到鱼后重新计时，填 0 关闭。'
        $group.option.CoastalFishing_NoCatchStop.description = '连续未钓到鱼时停止，默认 5 分钟。启用自动复位后会先尝试一次复位，钓到鱼后才会再次复位。填 0 关闭超时。'
        # The pier shuttle uses the coastal action too, but requires its own route.
        $group.task = @($group.task | Where-Object entry -NE 'MaaPetit_PierBypassTest')
        foreach ($task in $group.task) {
            if ($task.entry -eq 'MaaPetit_BazaarBridgeFishing') { $task.label = '星空街市桥边定点钓鱼' }
            $task.option = @($task.option | Where-Object {
                $_ -match '_(MaxCatches|CustomStop|NoCatchStop|AutoRecover|NoCatchNotify|IntervalNotify|AutoRadiantScreenshot|AutoClaimFootprints|TargetQuality|AutoEat|RecordHarvest|SprintMode|EnableSprint|LineModel|AvoidCompetition|KnockSound|FastBite)$'
            })
            $task.description = switch ($task.entry) {
                'MaaPetit_CoastalFishing' { '请在海岸边装备鱼竿。沿岸巡逻，发现可达鱼影后自动抛竿、收线。' }
                'MaaPetit_InlandLakeFishing' { '请在内陆湖边装备鱼竿。沿当前岸线寻找鱼影，不会切换到其他池塘。' }
                'MaaPetit_BazaarBridgeFishing' { '请在街市桥边装备鱼竿，面向水面。只钓当前位置可达的鱼，不会沿桥移动。' }
                'MaaPetit_CoastalPatrolTest' { '装备鱼竿后沿岸巡逻 12 分钟，不抛竿、不进食。' }
                default { $task.description }
            }
        }
    }
    $group.task = @($group.task | Where-Object {
        $node = $nodes[$_.entry]
        (!$_.controller -or 'petit_windows' -in $_.controller) -and
            $node.recognition -eq 'DirectHit' -and $node.action -eq 'Custom' -and
            !$node.next -and !$node.on_error -and $node.custom_action -cin $actions
    })
    if (!$group.task) { continue }
    foreach ($task in $group.task) { $task.controller = @('petit_windows') }
    if ($group.option) {
        Select-NativeOptions $group @($group.task | ForEach-Object { $_.option })
    }
    $imports += $file
    $group | ConvertTo-Json -Depth 64 | Set-Content -LiteralPath "$stage/$file"
    Write-Host "Native tasks: $($group.task.name -join ', ')"
}
if (!($imports -like 'tasks/*' | Where-Object { $_ -ne 'tasks/Exploration.json' })) { throw 'No native tasks found' }
$interface.import = $imports
$interface | ConvertTo-Json -Depth 32 | Set-Content -LiteralPath "$stage/interface.json"
if ($Dev) {
    $env:MAAPETIT_DEV_HOME = $stage
    $env:VITE_MAAPETIT_NATIVE = '1'
    Write-Host "Native dev home: $stage"
    pnpm exec tauri dev
    exit $LASTEXITCODE
}

$unexpected = Get-ChildItem -LiteralPath $stage -Recurse -Force -File |
    Where-Object Name -Match '\.(py[wcdo]?|whl)$|^python[\d.]*\.(exe|dll)$'
if ($unexpected) { throw "Unexpected Python files in native desktop: $unexpected" }
Write-Host "Native desktop: $stage/MaaPetit.exe"
