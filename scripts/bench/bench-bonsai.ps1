<#
.SYNOPSIS
  Замеры Bonsai для этапа 4 Local AI: скорость, память, режимы рассуждений,
  качество кода и perplexity. Установку Bonsai не меняет.

.DESCRIPTION
  Скрипт сам запускает llama-server.exe из указанной установки на
  127.0.0.1:<Port> (по умолчанию 8090) с теми же аргументами, что у профилей
  Local AI, меняя только исследуемый параметр, и всегда останавливает
  свой процесс в конце (в том числе по Ctrl+C). Чужие процессы не трогает.

  Перед запуском остановите модель в Local AI: если работает любой
  llama-server, скрипт завершится без изменений.

  Наборы (-Suite):
    probe   — что реально поддерживает сборка: режимы рассуждений, бюджет,
              прогресс обработки запроса, остановка по заполнению контекста;
    perf    — скорость и память: холодный и прогретые запросы, кеш запроса,
              генерация на глубине контекста, совпадение ответов с MTP;
    quality — задачи по программированию (tasks.json); ответы проверяются
              потом в облачном контейнере (evaluate.mjs), не на этом ПК;
    ppl     — llama-perplexity на corpus.txt для типов KV-кеша.

  Конфигурации (-Config): основной набор B8, B16, M16, Q16, Q32 запускается
  по умолчанию. Расширенный (M16n2, M16p0, MQ32, CR16, F32, Q48q4, Q64q4)
  — только если указан явно; F32, Q48q4 и Q64q4 ещё и только с -AllowRisky.

  Ограничения: время на конфигурацию, на загрузку и на запрос; остановка
  конфигурации при нехватке RAM, VRAM или росте shared GPU memory.

  Результаты: results\<время>\bench.json рядом со скриптом и журналы сервера.
  Путь к модели в отчёте заменён именем файла; ключ API не сохраняется.

.EXAMPLE
  powershell -NoProfile -ExecutionPolicy Bypass -File .\bench-bonsai.ps1 -InstallDir "Z:\LocalAI\Bonsai-demo" -DryRun
.EXAMPLE
  powershell -NoProfile -ExecutionPolicy Bypass -File .\bench-bonsai.ps1 -InstallDir "Z:\LocalAI\Bonsai-demo"
.EXAMPLE
  powershell -NoProfile -ExecutionPolicy Bypass -File .\bench-bonsai.ps1 -InstallDir "Z:\LocalAI\Bonsai-demo" -Suite quality
.EXAMPLE
  powershell -NoProfile -ExecutionPolicy Bypass -File .\bench-bonsai.ps1 -InstallDir "Z:\LocalAI\Bonsai-demo" -Suite perf -Config M16n2,M16p0
#>
[CmdletBinding()]
param(
    [Parameter(Mandatory = $true)][string]$InstallDir,
    [string[]]$Suite = @("probe", "perf", "ppl"),
    [string[]]$Config,
    [string[]]$QualityRuns = @("B16:xhigh", "B16:medium", "B16:none", "M16:xhigh", "Q16:xhigh", "Q32:xhigh"),
    [string[]]$PplKv = @("f16", "q8_0"),
    [switch]$AllowRisky,
    [int]$Port = 8090,
    [string]$OutDir,
    [ValidateSet("xhigh", "medium", "none")][string]$PerfEffort = "medium",
    [ValidateRange(1, 10)][int]$Repeats = 3,
    [double]$MinFreeRamGiB = 1.5,
    [int]$MinAvailableRamMiB = 512,
    [int]$MinFreeVramMiB = 200,
    [int]$MaxSharedGrowthMiB = 2048,
    [int]$ConfigMinutes = 15,
    [int]$LoadTimeoutSec = 300,
    [int]$RequestTimeoutSec = 300,
    [int]$QualityTimeoutSec = 420,
    [int]$PplTimeoutMin = 20,
    [switch]$DryRun
)

$ErrorActionPreference = "Stop"

# "powershell -File" passes "-Config B16,M8" as one string, not an array, so
# list parameters are split on commas here and validated afterwards.
function Split-List($Values, $Allowed, $Name) {
    $list = @($Values | ForEach-Object { "$_" -split "," } | ForEach-Object { $_.Trim() } | Where-Object { $_ })
    if ($Allowed) { foreach ($v in $list) { if ($Allowed -notcontains $v) { throw "-${Name}: недопустимое значение '$v' (можно: $($Allowed -join ', '))" } } }
    return , $list
}
$Suite = Split-List $Suite @("probe", "perf", "quality", "ppl") "Suite"
$PplKv = Split-List $PplKv @("f16", "q8_0", "q4_0") "PplKv"
$QualityRuns = Split-List $QualityRuns $null "QualityRuns"
if ($Config) { $Config = Split-List $Config $null "Config" }
$ScriptDir = Split-Path -Parent $MyInvocation.MyCommand.Path
$Utf8 = New-Object System.Text.UTF8Encoding($false)

# ---------------------------------------------------------------- catalogue

# KV bytes per token for this model (Bonsai-demo README / KV-CACHE.md):
# f16 64 KiB, q4_0 ~18 KiB; q8_0 follows from its 34/64 block size.
$KvKiBPerToken = @{ "f16" = 64.0; "q8_0" = 34.0; "q4_0" = 18.0 }

function New-BenchConfig($Id, $Ctx, $Kv, $NMax, $PMin, $Set, $Risky, $CacheRam, $Note, $NoMmap = $false) {
    [pscustomobject]@{
        Id = $Id; Ctx = $Ctx; Kv = $Kv; MtpNMax = $NMax; MtpPMin = $PMin
        Set = $Set; Risky = $Risky; CacheRam = $CacheRam; Note = $Note; NoMmap = $NoMmap
    }
}

$Catalogue = @(
    (New-BenchConfig "B8"    8192  "f16"  0 $null "core"     $false 0    "профиль Local AI 8K"),
    (New-BenchConfig "B16"   16384 "f16"  0 $null "core"     $false 0    "профиль Local AI 16K"),
    (New-BenchConfig "M8"    8192  "f16"  3 "0.1" "core"     $false 0    "MTP на 8K"),
    (New-BenchConfig "M16"   16384 "f16"  3 "0.1" "core"     $false 0    "MTP как штатный скрипт Bonsai"),
    (New-BenchConfig "MQ16"  16384 "q8_0" 3 "0.1" "core"     $false 0    "MTP + KV q8_0 на 16K"),
    (New-BenchConfig "Q16"   16384 "q8_0" 0 $null "core"     $false 0    "KV q8_0 на 16K"),
    (New-BenchConfig "Q32"   32768 "q8_0" 0 $null "core"     $false 0    "кандидат 32K"),
    (New-BenchConfig "M16n2" 16384 "f16"  2 "0"   "extended" $false 0    "MTP: умолчание сборки для CUDA"),
    (New-BenchConfig "M16p0" 16384 "f16"  3 "0"   "extended" $false 0    "MTP: пресет RTX 4090"),
    (New-BenchConfig "MQ32"  32768 "q8_0" 3 "0.1" "extended" $false 0    "32K q8_0 + MTP"),
    (New-BenchConfig "CR16"  16384 "f16"  0 $null "extended" $false 1024 "кеш запросов в RAM 1 ГиБ"),
    (New-BenchConfig "N16"   16384 "f16"  0 $null "extended" $false 0    "без mmap: веса не держатся в RAM" $true),
    (New-BenchConfig "F32"   32768 "f16"  0 $null "extended" $true  0    "ожидается нехватка VRAM"),
    (New-BenchConfig "Q48q4" 49152 "q4_0" 0 $null "extended" $true  0    "только для отчёта"),
    (New-BenchConfig "Q64q4" 65536 "q4_0" 0 $null "extended" $true  0    "только для отчёта")
)

# Historical owner measurement: 7173 MiB used in total at 8K f16 (KV 512 MiB).
# A planning estimate only; the run measures the real value.
function Get-EstimatedVramMiB($Cfg) {
    $kv = $Cfg.Ctx * $KvKiBPerToken[$Cfg.Kv] / 1024.0
    $mtp = 0
    # Measured 2026-12-19: M16 used ~600 MiB more than B16 after load.
    if ($Cfg.MtpNMax -gt 0) { $mtp = 600 }
    return [int](7173 - 512 + $kv + $mtp)
}

# ---------------------------------------------------------------- helpers

function Write-Step($Text) { Write-Host ("[{0:HH:mm:ss}] {1}" -f (Get-Date), $Text) }

function Quote-Arg([string]$Arg) {
    # CommandLineToArgvW rules: quote when needed, double backslashes before quotes.
    if ($Arg.Length -gt 0 -and $Arg -notmatch '[\s"]') { return $Arg }
    $sb = New-Object System.Text.StringBuilder
    [void]$sb.Append('"')
    $slashes = 0
    foreach ($ch in $Arg.ToCharArray()) {
        if ($ch -eq '\') { $slashes++; continue }
        if ($ch -eq '"') { [void]$sb.Append('\' * (2 * $slashes + 1)); [void]$sb.Append('"') }
        else { [void]$sb.Append('\' * $slashes); [void]$sb.Append($ch) }
        $slashes = 0
    }
    [void]$sb.Append('\' * (2 * $slashes))
    [void]$sb.Append('"')
    return $sb.ToString()
}

function New-ApiKey {
    $bytes = New-Object byte[] 32
    $rng = [System.Security.Cryptography.RandomNumberGenerator]::Create()
    $rng.GetBytes($bytes)
    $rng.Dispose()
    return (($bytes | ForEach-Object { $_.ToString("x2") }) -join "")
}

function Get-Sha256([string]$Text) {
    $sha = [System.Security.Cryptography.SHA256]::Create()
    $hash = $sha.ComputeHash($Utf8.GetBytes($Text))
    $sha.Dispose()
    return (($hash | ForEach-Object { $_.ToString("x2") }) -join "")
}

function Test-PortFree([int]$P) {
    $listener = New-Object System.Net.Sockets.TcpListener([System.Net.IPAddress]::Loopback, $P)
    try { $listener.Start(); return $true } catch { return $false } finally { try { $listener.Stop() } catch { } }
}

function Get-Median($Values) {
    $v = @($Values | Where-Object { $null -ne $_ } | ForEach-Object { [double]$_ } | Sort-Object)
    if ($v.Count -eq 0) { return $null }
    if ($v.Count % 2 -eq 1) { return $v[[int][math]::Floor($v.Count / 2)] }
    return ($v[$v.Count / 2 - 1] + $v[$v.Count / 2]) / 2
}

function Invoke-Capture([string]$Exe, [string]$ArgLine, [int]$TimeoutSec) {
    $out = [System.IO.Path]::GetTempFileName()
    $err = [System.IO.Path]::GetTempFileName()
    try {
        $p = Start-Process -FilePath $Exe -ArgumentList $ArgLine -NoNewWindow -PassThru `
            -RedirectStandardOutput $out -RedirectStandardError $err
        if (-not $p.WaitForExit($TimeoutSec * 1000)) { $p.Kill(); $p.WaitForExit(5000) | Out-Null; throw "timeout: $Exe" }
        return ([System.IO.File]::ReadAllText($out) + [System.IO.File]::ReadAllText($err))
    } finally {
        Remove-Item $out, $err -ErrorAction SilentlyContinue
    }
}

# ------------------------------------------------------------ system facts

function Get-Cim($Class, $Filter) {
    try {
        if ($Filter) { return Get-CimInstance -ClassName $Class -Filter $Filter -ErrorAction Stop }
        return Get-CimInstance -ClassName $Class -ErrorAction Stop
    } catch { return $null }
}

function Get-MemoryState {
    $os = Get-Cim "Win32_OperatingSystem"
    $mem = Get-Cim "Win32_PerfFormattedData_PerfOS_Memory"
    $pf = @(Get-Cim "Win32_PageFileUsage")
    $state = [ordered]@{}
    if ($os) {
        $state.ramTotalMiB = [int]($os.TotalVisibleMemorySize / 1024)
        $state.ramFreeMiB = [int]($os.FreePhysicalMemory / 1024)
    }
    if ($mem) {
        $state.commitMiB = [int]($mem.CommittedBytes / 1MB)
        $state.commitLimitMiB = [int]($mem.CommitLimit / 1MB)
    }
    if ($pf.Count -gt 0 -and $pf[0]) {
        $state.pagefileAllocatedMiB = ($pf | Measure-Object AllocatedBaseSize -Sum).Sum
        $state.pagefileUsedMiB = ($pf | Measure-Object CurrentUsage -Sum).Sum
    }
    return $state
}

function Get-NvidiaSmi {
    $cmd = Get-Command "nvidia-smi.exe" -ErrorAction SilentlyContinue
    if ($cmd) { return $cmd.Source }
    $fallback = Join-Path $env:SystemRoot "System32\nvidia-smi.exe"
    if (Test-Path -LiteralPath $fallback) { return $fallback }
    return $null
}

function Get-GpuState($Smi) {
    if (-not $Smi) { return $null }
    try {
        $line = (Invoke-Capture $Smi "--query-gpu=memory.used,memory.total,utilization.gpu,temperature.gpu --format=csv,noheader,nounits" 15).Trim()
        $f = $line.Split(",") | ForEach-Object { $_.Trim() }
        return [ordered]@{ vramUsedMiB = [int]$f[0]; vramTotalMiB = [int]$f[1]; utilPct = [int]$f[2]; tempC = [int]$f[3] }
    } catch { return $null }
}

# Shared GPU memory through WMI performance classes: their names are English
# on every Windows language, unlike Get-Counter paths.
function Get-SharedGpuMiB([int]$ProcessId) {
    if ($ProcessId -gt 0) {
        $rows = @(Get-Cim "Win32_PerfFormattedData_GPUPerformanceCounters_GPUProcessMemory" "Name LIKE 'pid_$($ProcessId)_%'")
    } else {
        $rows = @(Get-Cim "Win32_PerfFormattedData_GPUPerformanceCounters_GPUAdapterMemory")
    }
    if ($rows.Count -eq 0 -or -not $rows[0]) { return $null }
    return [int](($rows | Measure-Object SharedUsage -Sum).Sum / 1MB)
}

function Get-ProcessMemory([int]$ProcessId) {
    try { $p = Get-Process -Id $ProcessId -ErrorAction Stop } catch { return $null }
    $state = [ordered]@{ workingSetMiB = [int]($p.WorkingSet64 / 1MB); privateBytesMiB = [int]($p.PrivateMemorySize64 / 1MB) }
    $perf = Get-Cim "Win32_PerfFormattedData_PerfProc_Process" "IDProcess = $ProcessId"
    if ($perf) { $state.privateWorkingSetMiB = [int]($perf.WorkingSetPrivate / 1MB) }
    return $state
}

function Get-SystemFacts($Smi, $Exe) {
    $facts = [ordered]@{ collectedAt = (Get-Date).ToString("o") }
    $os = Get-Cim "Win32_OperatingSystem"
    if ($os) { $facts.os = "$($os.Caption) $($os.Version) build $($os.BuildNumber)" }
    $cpu = @(Get-Cim "Win32_Processor")
    if ($cpu.Count -gt 0 -and $cpu[0]) {
        $facts.cpu = [ordered]@{ name = $cpu[0].Name.Trim(); cores = $cpu[0].NumberOfCores; threads = $cpu[0].NumberOfLogicalProcessors; maxMHz = $cpu[0].MaxClockSpeed }
    }
    $dimms = @(Get-Cim "Win32_PhysicalMemory")
    if ($dimms.Count -gt 0 -and $dimms[0]) {
        $facts.ramModules = @($dimms | ForEach-Object { [ordered]@{ gib = [math]::Round($_.Capacity / 1GB, 1); mhz = $_.ConfiguredClockSpeed } })
    }
    $facts.memory = Get-MemoryState
    if ($Smi) {
        try {
            $line = (Invoke-Capture $Smi "--query-gpu=name,driver_version,memory.total,memory.used,pcie.link.gen.max,pcie.link.width.max,power.limit --format=csv,noheader,nounits" 15).Trim()
            $f = $line.Split(",") | ForEach-Object { $_.Trim() }
            $facts.gpu = [ordered]@{ name = $f[0]; driver = $f[1]; vramTotalMiB = [int]$f[2]; vramUsedIdleMiB = [int]$f[3]; pcieGen = $f[4]; pcieWidth = $f[5]; powerLimitW = $f[6] }
        } catch { $facts.gpu = "nvidia-smi error: $($_.Exception.Message)" }
    } else { $facts.gpu = "nvidia-smi not found" }
    $facts.sharedGpuMiB = Get-SharedGpuMiB 0
    try {
        $drive = Get-Item -LiteralPath ([System.IO.Path]::GetPathRoot($InstallDir))
        $info = New-Object System.IO.DriveInfo($drive.FullName)
        $facts.installDrive = [ordered]@{ name = $info.Name; freeGiB = [math]::Round($info.AvailableFreeSpace / 1GB, 1); format = $info.DriveFormat }
    } catch { }
    try { $facts.powerPlan = ((& powercfg.exe /getactivescheme) -join " ").Trim() } catch { }
    # Names only: explains low free RAM without recording anything else.
    $facts.topProcesses = @(Get-Process | Sort-Object PrivateMemorySize64 -Descending | Select-Object -First 8 |
        ForEach-Object { [ordered]@{ name = $_.ProcessName; privateMiB = [int]($_.PrivateMemorySize64 / 1MB) } })
    try {
        $version = Invoke-Capture $Exe "--version" 30
        $facts.serverVersion = (($version -split "`n") | Where-Object { $_ -match "^version:" } | Select-Object -First 1).Trim()
    } catch { $facts.serverVersion = "error: $($_.Exception.Message)" }
    return $facts
}

# --------------------------------------------------------------- install

function Find-Install {
    $exe = Join-Path $InstallDir "bin\cuda\llama-server.exe"
    if (-not (Test-Path -LiteralPath $exe)) { throw "Не найден $exe" }
    $modelDir = Join-Path $InstallDir "models\bonsai25-gguf\27B"
    $model = $null
    foreach ($pattern in @("*-PTQ1_0-mtp.gguf", "*-PTQ1_0.gguf", "*-PQ2_0-mtp.gguf", "*-PQ2_0.gguf")) {
        $model = Get-ChildItem -LiteralPath $modelDir -Filter $pattern -File -ErrorAction SilentlyContinue | Select-Object -First 1
        if ($model) { break }
    }
    if (-not $model) { throw "Не найдена модель в $modelDir" }
    $mmproj = Get-ChildItem -LiteralPath $modelDir -Filter "*mmproj*.gguf" -File | Sort-Object { $_.Name -notlike "*Q8_0*" } | Select-Object -First 1
    if (-not $mmproj) { throw "Не найден проектор в $modelDir" }
    $ppl = Join-Path $InstallDir "bin\cuda\llama-perplexity.exe"
    return [pscustomobject]@{ Exe = $exe; Model = $model.FullName; ModelName = $model.Name; Mmproj = $mmproj.FullName; Perplexity = $ppl }
}

function Get-ServerArgs($Install, $Cfg) {
    $a = @(
        "--model", $Install.Model, "--mmproj", $Install.Mmproj, "--no-mmproj-offload",
        "--host", "127.0.0.1", "--port", "$Port", "--ctx-size", "$($Cfg.Ctx)",
        "--gpu-layers", "99", "--parallel", "1", "--flash-attn", "on",
        "--cache-type-k", $Cfg.Kv, "--cache-type-v", $Cfg.Kv, "--fit", "off",
        "--cache-ram", "$($Cfg.CacheRam)",
        "--temp", "1.0", "--top-p", "0.95", "--top-k", "20", "--min-p", "0",
        "--cors-origins", "localhost", "--no-cors-credentials", "--no-webui", "--offline",
        "--metrics", "--log-colors", "off"
    )
    if ($Cfg.MtpNMax -gt 0) {
        $a += @("--spec-type", "draft-mtp", "--spec-draft-n-max", "$($Cfg.MtpNMax)", "--spec-draft-p-min", $Cfg.MtpPMin)
    }
    # b12368 has no --no-mmap; --load-mode none reads the weights without mapping the file.
    if ($Cfg.NoMmap) { $a += @("--load-mode", "none") }
    return , $a
}

# ------------------------------------------------------------------- HTTP

$script:ApiKey = $null

function New-Request([string]$Method, [string]$Path, [int]$TimeoutSec) {
    $req = [System.Net.HttpWebRequest]::Create("http://127.0.0.1:$Port$Path")
    $req.Method = $Method
    $req.Proxy = $null
    $req.Timeout = $TimeoutSec * 1000
    $req.ReadWriteTimeout = $TimeoutSec * 1000
    if ($script:ApiKey) { $req.Headers.Add("Authorization", "Bearer $($script:ApiKey)") }
    return $req
}

function Read-ErrorBody($Exception) {
    if ($Exception -isnot [System.Net.WebException] -and $Exception.InnerException -is [System.Net.WebException]) { $Exception = $Exception.InnerException }
    $status = 0; $body = $Exception.Message
    $response = $Exception.Response
    if ($response) {
        $status = [int]$response.StatusCode
        try { $body = (New-Object System.IO.StreamReader($response.GetResponseStream(), $Utf8)).ReadToEnd() } catch { }
        $response.Close()
    }
    return [pscustomobject]@{ Status = $status; Body = $body }
}

function Invoke-Json([string]$Method, [string]$Path, $Body, [int]$TimeoutSec = 60) {
    $req = New-Request $Method $Path $TimeoutSec
    try {
        if ($null -ne $Body) {
            $bytes = $Utf8.GetBytes(($Body | ConvertTo-Json -Depth 8 -Compress))
            $req.ContentType = "application/json"
            $req.ContentLength = $bytes.Length
            $stream = $req.GetRequestStream(); $stream.Write($bytes, 0, $bytes.Length); $stream.Close()
        }
        $resp = $req.GetResponse()
        $text = (New-Object System.IO.StreamReader($resp.GetResponseStream(), $Utf8)).ReadToEnd()
        $status = [int]$resp.StatusCode
        $resp.Close()
        $json = $null
        try { $json = $text | ConvertFrom-Json } catch { }
        return [pscustomobject]@{ Status = $status; Body = $text; Json = $json }
    } catch [System.Net.WebException] {
        $e = Read-ErrorBody $_.Exception
        return [pscustomobject]@{ Status = $e.Status; Body = $e.Body; Json = $null }
    }
}

function Get-TokenCount([string]$Text) {
    $r = Invoke-Json "POST" "/tokenize" @{ content = $Text }
    if ($r.Status -ne 200 -or -not $r.Json) { return $null }
    return @($r.Json.tokens).Count
}

# Streams one chat completion and measures it on this side: time to the first
# delta of any kind (TTFT), to the first answer delta, and in total. Checks the
# time limit and resources between chunks and aborts the request (closing the
# connection stops the server-side generation) when one is exceeded.
function Invoke-Chat($Body, [int]$TimeoutSec, $Guard) {
    $Body.stream = $true
    $Body.stream_options = @{ include_usage = $true }
    $result = [ordered]@{ ok = $false; ttftMs = $null; answerMs = $null; totalMs = $null; finishReason = $null
        usage = $null; timings = $null; error = $null; finalKeys = $null }
    $content = New-Object System.Text.StringBuilder
    $reasoning = New-Object System.Text.StringBuilder
    $req = New-Request "POST" "/v1/chat/completions" ([math]::Min($TimeoutSec, 120))
    $watch = [System.Diagnostics.Stopwatch]::StartNew()
    $lastCheck = -2000
    try {
        $bytes = $Utf8.GetBytes(($Body | ConvertTo-Json -Depth 8 -Compress))
        $req.ContentType = "application/json"
        $req.ContentLength = $bytes.Length
        $stream = $req.GetRequestStream(); $stream.Write($bytes, 0, $bytes.Length); $stream.Close()
        $resp = $req.GetResponse()
        $reader = New-Object System.IO.StreamReader($resp.GetResponseStream(), $Utf8)
        try {
            while ($true) {
                $line = $reader.ReadLine()
                if ($null -eq $line) { break }
                $elapsed = $watch.ElapsedMilliseconds
                if ($elapsed -gt $TimeoutSec * 1000) { $result.error = "timeout"; break }
                if ($Guard -and $elapsed - $lastCheck -ge 2000) {
                    $lastCheck = $elapsed
                    $reason = & $Guard
                    if ($reason) { $result.error = "aborted: $reason"; break }
                }
                if (-not $line.StartsWith("data:")) { continue }
                $data = $line.Substring(5).Trim()
                if ($data -eq "[DONE]") { $result.ok = ($null -eq $result.error); break }
                try { $chunk = $data | ConvertFrom-Json } catch { continue }
                if ($chunk.error) { $result.error = "server: $($chunk.error.message)"; break }
                if ($chunk.timings) { $result.timings = $chunk.timings }
                if ($chunk.usage) { $result.usage = $chunk.usage; $result.finalKeys = @($chunk.PSObject.Properties.Name) }
                foreach ($choice in @($chunk.choices)) {
                    if (-not $choice) { continue }
                    $delta = $choice.delta
                    if ($delta) {
                        if ($delta.reasoning_content) {
                            if ($null -eq $result.ttftMs) { $result.ttftMs = $elapsed }
                            [void]$reasoning.Append($delta.reasoning_content)
                        }
                        if ($delta.content) {
                            if ($null -eq $result.ttftMs) { $result.ttftMs = $elapsed }
                            if ($null -eq $result.answerMs) { $result.answerMs = $elapsed }
                            [void]$content.Append($delta.content)
                        }
                    }
                    if ($choice.finish_reason) { $result.finishReason = $choice.finish_reason }
                }
            }
        } finally {
            $reader.Close(); $resp.Close()
        }
    } catch [System.Net.WebException] {
        $e = Read-ErrorBody $_.Exception
        $result.error = "http $($e.Status): $($e.Body)"
    } catch {
        $result.error = $_.Exception.Message
    } finally {
        if (-not $result.ok) { try { $req.Abort() } catch { } }
    }
    # A dropped connection usually means the monitor killed the server or it
    # crashed; report that instead of a bare network error.
    if (-not $result.ok -and $Guard -and $result.error -notlike "aborted:*") {
        $reason = & $Guard
        if ($reason) { $result.error = "aborted: $reason (запрос: $($result.error))" }
    }
    $result.totalMs = $watch.ElapsedMilliseconds
    $result.content = $content.ToString()
    $result.reasoning = $reasoning.ToString()
    return $result
}

function Get-RunSummary($R) {
    $s = [ordered]@{ ok = $R.ok; error = $R.error; ttftMs = $R.ttftMs; answerMs = $R.answerMs; totalMs = $R.totalMs; finishReason = $R.finishReason }
    if ($R.usage) { $s.promptTokens = $R.usage.prompt_tokens; $s.completionTokens = $R.usage.completion_tokens }
    if ($R.timings) {
        $t = $R.timings
        $s.cacheN = $t.cache_n; $s.promptN = $t.prompt_n; $s.promptMs = $t.prompt_ms; $s.promptTps = $t.prompt_per_second
        $s.predictedN = $t.predicted_n; $s.decodeTps = $t.predicted_per_second
        if ($null -ne $t.draft_n) { $s.draftN = $t.draft_n; $s.draftAccepted = $t.draft_n_accepted }
    }
    $s.reasoningChars = $R.reasoning.Length
    $s.contentChars = $R.content.Length
    return $s
}

# ------------------------------------------------------------- the server

$script:Server = $null

function Stop-OwnServer {
    Stop-Monitor
    $p = $script:Server
    if ($p -and -not $p.HasExited) {
        try { $p.Kill(); $p.WaitForExit(15000) | Out-Null } catch { }
    }
    $script:Server = $null
}

function Assert-NoOtherServer {
    $others = @(Get-Process -Name "llama-server" -ErrorAction SilentlyContinue | Where-Object { -not $script:Server -or $_.Id -ne $script:Server.Id })
    if ($others.Count -gt 0) {
        throw "Работает другой llama-server (PID $($others[0].Id)). Остановите модель в Local AI и запустите скрипт снова. Скрипт чужие процессы не останавливает."
    }
}

function Start-OwnServer($Install, $Cfg, $Dir, $Smi) {
    Assert-NoOtherServer
    if (-not (Test-PortFree $Port)) { throw "Порт $Port занят" }
    $script:ApiKey = New-ApiKey
    $argLine = ((Get-ServerArgs $Install $Cfg) | ForEach-Object { Quote-Arg $_ }) -join " "
    $saved = @{}
    # Process-scope only: drop LLAMA_ARG_* overrides, pass the key by environment.
    foreach ($item in @(Get-ChildItem Env: | Where-Object { $_.Name -like "LLAMA_ARG_*" })) {
        $saved[$item.Name] = $item.Value
        Remove-Item -LiteralPath "Env:$($item.Name)"
    }
    $env:LLAMA_API_KEY = $script:ApiKey
    try {
        $script:Server = Start-Process -FilePath $Install.Exe -ArgumentList $argLine -NoNewWindow -PassThru `
            -WorkingDirectory $Dir -RedirectStandardOutput (Join-Path $Dir "server-$($Cfg.Id).out.log") `
            -RedirectStandardError (Join-Path $Dir "server-$($Cfg.Id).log")
        # Windows PowerShell keeps ExitCode empty unless the handle was read early.
        $null = $script:Server.Handle
    } finally {
        Remove-Item Env:LLAMA_API_KEY -ErrorAction SilentlyContinue
        foreach ($k in $saved.Keys) { Set-Item -LiteralPath "Env:$k" -Value $saved[$k] }
    }
}

# Plain strings only: Get-Content lines carry PSDrive/PSProvider notes, and
# Windows PowerShell 5.1 ConvertTo-Json walks into them and never finishes.
function Get-FileTail([string]$Path, [int]$Count) {
    try {
        $fs = [System.IO.File]::Open($Path, [System.IO.FileMode]::Open, [System.IO.FileAccess]::Read, [System.IO.FileShare]::ReadWrite)
        try { $lines = (New-Object System.IO.StreamReader($fs)).ReadToEnd() -split "`r?`n" } finally { $fs.Dispose() }
        $lines = @($lines | Where-Object { $_ -ne "" })
        return [string[]]@($lines | Select-Object -Last $Count)
    } catch { return @() }
}

# Resource monitor. A background runspace samples RAM, VRAM and shared GPU
# memory once a second, also while the server is busy with a long prompt and
# sends nothing. When a limit is crossed it records the reason and kills the
# server through the process handle this script started, never by PID lookup.
$MonitorScript = {
    param($Sync, $Server, $Smi, $MinRamMiB, $MinAvailMiB, $MinVramMiB, $MaxSharedGrowthMiB)
    while (-not $Sync.Stop) {
        $row = [ordered]@{ t = (Get-Date).ToString("HH:mm:ss.fff"); ramFreeMiB = $null; mappedMiB = $null; vramUsedMiB = $null; vramTotalMiB = $null; utilPct = $null; tempC = $null; sharedMiB = $null }
        try { $row.ramFreeMiB = [int]((Get-CimInstance -ClassName Win32_OperatingSystem -ErrorAction Stop).FreePhysicalMemory / 1024) } catch { }
        # Shareable part of the server's working set: with mmap it is the clean,
        # file-backed model pages, which Windows can drop under pressure because
        # the weights already live in VRAM.
        try {
            $Server.Refresh()
            $perf = Get-CimInstance -ClassName Win32_PerfFormattedData_PerfProc_Process -Filter "IDProcess = $($Server.Id)" -ErrorAction Stop
            if ($perf) { $row.mappedMiB = [int][math]::Max(0, ($Server.WorkingSet64 - [int64]$perf.WorkingSetPrivate) / 1MB) }
        } catch { }
        if ($Smi) {
            try {
                $f = ("" + (& $Smi --query-gpu=memory.used,memory.total,utilization.gpu,temperature.gpu --format=csv,noheader,nounits)).Split(",")
                if ($f.Count -ge 4) { $row.vramUsedMiB = [int]$f[0].Trim(); $row.vramTotalMiB = [int]$f[1].Trim(); $row.utilPct = [int]$f[2].Trim(); $row.tempC = [int]$f[3].Trim() }
            } catch { }
        }
        try {
            $rows = @(Get-CimInstance -ClassName Win32_PerfFormattedData_GPUPerformanceCounters_GPUProcessMemory -Filter "Name LIKE 'pid_$($Server.Id)_%'" -ErrorAction Stop)
            if ($rows.Count -gt 0 -and $rows[0]) { $row.sharedMiB = [int](($rows | Measure-Object SharedUsage -Sum).Sum / 1MB) }
        } catch { }
        [void]$Sync.Samples.Add($row)
        $reason = $null
        $reclaimable = 0
        if ($null -ne $row.mappedMiB) { $reclaimable = $row.mappedMiB }
        if ($null -ne $row.ramFreeMiB -and $row.ramFreeMiB -lt $MinAvailMiB) { $reason = "мало RAM ($($row.ramFreeMiB) MiB свободно)" }
        elseif ($null -ne $row.ramFreeMiB -and $row.ramFreeMiB + $reclaimable -lt $MinRamMiB) { $reason = "мало RAM ($($row.ramFreeMiB) MiB свободно + $reclaimable MiB отображённой модели)" }
        elseif ($null -ne $row.vramTotalMiB -and $row.vramTotalMiB - $row.vramUsedMiB -lt $MinVramMiB) { $reason = "мало VRAM (свободно $($row.vramTotalMiB - $row.vramUsedMiB) MiB)" }
        elseif ($null -ne $row.sharedMiB -and $null -ne $Sync.SharedBase -and $row.sharedMiB - $Sync.SharedBase -gt $MaxSharedGrowthMiB) { $reason = "рост shared GPU memory на $($row.sharedMiB - $Sync.SharedBase) MiB" }
        if ($reason -and -not $Sync.Reason) {
            $Sync.Reason = $reason
            try { if (-not $Server.HasExited) { $Server.Kill() } } catch { }
        }
        Start-Sleep -Milliseconds 1000
    }
}

$script:Monitor = $null

function Start-Monitor($Smi, $Process) {
    $sync = [hashtable]::Synchronized(@{ Stop = $false; Reason = $null; SharedBase = $null; Samples = [System.Collections.ArrayList]::Synchronized((New-Object System.Collections.ArrayList)) })
    $ps = [powershell]::Create()
    [void]$ps.AddScript($MonitorScript).AddArgument($sync).AddArgument($Process).AddArgument($Smi).AddArgument([int]($MinFreeRamGiB * 1024)).AddArgument($MinAvailableRamMiB).AddArgument($MinFreeVramMiB).AddArgument($MaxSharedGrowthMiB)
    $script:Monitor = [pscustomobject]@{ Sync = $sync; Ps = $ps; Handle = $ps.BeginInvoke() }
}

function Stop-Monitor {
    $m = $script:Monitor
    if (-not $m) { return }
    $m.Sync.Stop = $true
    try { [void]$m.Handle.AsyncWaitHandle.WaitOne(10000); $m.Ps.Dispose() } catch { }
    $script:Monitor = $null
}

function Save-MonitorSamples($Sync, $Csv) {
    $lines = @("time,ramFreeMiB,serverMappedMiB,vramUsedMiB,vramTotalMiB,gpuUtilPct,tempC,sharedGpuMiB")
    foreach ($r in @($Sync.Samples)) { $lines += (@($r.t, $r.ramFreeMiB, $r.mappedMiB, $r.vramUsedMiB, $r.vramTotalMiB, $r.utilPct, $r.tempC, $r.sharedMiB) -join ",") }
    [System.IO.File]::WriteAllLines($Csv, $lines)
}

function Get-MonitorSummary($Sync) {
    $rows = @($Sync.Samples)
    if ($rows.Count -eq 0) { return $null }
    $max = { param($name) $v = @($rows | Where-Object { $null -ne $_[$name] } | ForEach-Object { $_[$name] }); if ($v.Count) { [int]($v | Measure-Object -Maximum).Maximum } else { $null } }
    $min = { param($name) $v = @($rows | Where-Object { $null -ne $_[$name] } | ForEach-Object { $_[$name] }); if ($v.Count) { [int]($v | Measure-Object -Minimum).Minimum } else { $null } }
    return [ordered]@{
        vramPeakMiB = & $max "vramUsedMiB"; vramTotalMiB = & $max "vramTotalMiB"
        gpuUtilMaxPct = & $max "utilPct"; tempMaxC = & $max "tempC"
        ramFreeMinMiB = & $min "ramFreeMiB"; serverMappedMaxMiB = & $max "mappedMiB"; sharedGpuMaxMiB = & $max "sharedMiB"
        samples = $rows.Count
    }
}

# ---------------------------------------------------------------- prompts

function Get-CorpusFile($Corpus, [string]$Path) {
    $marker = "===== FILE: $Path`n"
    $start = $Corpus.IndexOf($marker)
    if ($start -lt 0) { throw "В corpus.txt нет $Path" }
    $start += $marker.Length
    $end = $Corpus.IndexOf("===== FILE: ", $start)
    if ($end -lt 0) { $end = $Corpus.Length }
    return $Corpus.Substring($start, $end - $start)
}

function Get-PerfPrompts($Corpus) {
    $p1 = "Explain in a few sentences what this TypeScript function does and name one edge case it handles incorrectly:`n`n" +
        "export function chunk<T>(items: T[], size: number): T[][] {`n  const out: T[][] = [];`n  for (let i = 0; i < items.length; i += size) {`n" +
        "    out.push(items.slice(i, i + size));`n  }`n  return out;`n}"
    $p2 = "Review this React hook. List concrete bugs or race conditions, then propose a refactored version of the most important part.`n`n" + '```ts' + "`n" +
        (Get-CorpusFile $Corpus "src/features/chat/useConversation.ts") + "`n" + '```'
    $p3 = "Review these Rust modules from one application. Point out correctness, error-handling and concurrency problems with file and function names.`n`n" +
        '```rust' + "`n" + (Get-CorpusFile $Corpus "src-tauri/src/chat/sse.rs") + "`n" +
        (Get-CorpusFile $Corpus "src-tauri/src/runtime/ports.rs") + "`n" +
        (Get-CorpusFile $Corpus "src-tauri/src/runtime/preflight.rs") + "`n" + '```'
    return [ordered]@{ P1 = $p1; P2 = $p2; P3 = $p3 }
}

# Text from the corpus whose chat prompt is close to, and not above, Target tokens.
function Get-FillText($Corpus, [int]$Target) {
    $head = "Summarise each file below in one sentence, in order.`n`n"
    $chars = [math]::Min($Corpus.Length, [int]($Target * 3.0))
    for ($i = 0; $i -lt 6; $i++) {
        $text = $head + $Corpus.Substring(0, $chars)
        $n = Get-TokenCount $text
        if ($null -eq $n) { return $null }
        if ($n -le $Target -and $n -ge $Target - 300) { return $text }
        $chars = [math]::Min($Corpus.Length, [int]($chars * ($Target - 150) / $n))
    }
    return $head + $Corpus.Substring(0, $chars)
}

$DetPrompts = @(
    "Write a TypeScript function isPalindrome(s: string): boolean that ignores case and non-letters. Code only.",
    "Write a Python function that returns the n-th Fibonacci number iteratively. Code only.",
    "Write a Rust function that reverses the words of a &str and returns a String. Code only."
)

# ------------------------------------------------------------------ suites

function Invoke-Probe($Cfg, $Guard) {
    Write-Step "probe: возможности сборки"
    $probe = [ordered]@{ config = $Cfg.Id }
    $props = Invoke-Json "GET" "/props" $null
    if ($props.Json) {
        $probe.nCtx = $props.Json.default_generation_settings.n_ctx
        if ($null -eq $probe.nCtx) { $probe.nCtx = $props.Json.n_ctx }
        $probe.buildInfo = $props.Json.build_info
        $template = [string]$props.Json.chat_template
        $probe.templateSha256 = Get-Sha256 $template
        $probe.templateEfforts = @(@("xhigh", "medium", "low") | Where-Object { $template.Contains("'$_'") })
    }
    $messages = @(@{ role = "user"; content = "Write a function that checks whether a number is prime." })
    $templates = @()
    foreach ($effort in @("(default)", "xhigh", "medium", "low", "none", "high")) {
        $body = @{ messages = $messages }
        if ($effort -ne "(default)") { $body.reasoning_effort = $effort }
        $r = Invoke-Json "POST" "/apply-template" $body
        $row = [ordered]@{ effort = $effort; status = $r.Status }
        if ($r.Json -and $r.Json.prompt) {
            $prompt = [string]$r.Json.prompt
            $row.tokens = Get-TokenCount $prompt
            $row.hasXhighLine = $prompt.Contains("Reasoning effort is set to xhigh")
            $row.hasLowLine = $prompt.Contains("Reasoning effort is set to low")
            $row.emptyThink = $prompt.TrimEnd().EndsWith("<think>`n`n</think>")
        } else { $row.error = $r.Body.Substring(0, [math]::Min(300, $r.Body.Length)) }
        $templates += $row
    }
    $probe.applyTemplate = $templates

    $question = "Implement binary search over a sorted array in TypeScript and explain its complexity in one sentence."
    $modes = @()
    foreach ($effort in @("(default)", "xhigh", "medium", "low", "none")) {
        $body = @{ messages = @(@{ role = "user"; content = $question }); max_tokens = 6144; seed = 7; cache_prompt = $false }
        if ($effort -ne "(default)") { $body.reasoning_effort = $effort }
        $r = Invoke-Chat $body $RequestTimeoutSec $Guard
        $row = Get-RunSummary $r
        $row.effort = $effort
        $row.reasoningTokens = if ($r.reasoning) { Get-TokenCount $r.reasoning } else { 0 }
        $modes += $row
        Write-Step ("  режим {0}: рассуждение {1} ток., всего {2} мс" -f $effort, $row.reasoningTokens, $row.totalMs)
    }
    $probe.modes = $modes

    $budget = Invoke-Chat @{ messages = @(@{ role = "user"; content = $question }); reasoning_effort = "xhigh"; reasoning_budget_tokens = 64; max_tokens = 2048; seed = 7 } $RequestTimeoutSec $Guard
    $probe.budget = Get-RunSummary $budget
    $probe.budget.requested = 64
    $probe.budget.reasoningTokens = if ($budget.reasoning) { Get-TokenCount $budget.reasoning } else { 0 }
    $probe.budget.finalChunkKeys = $budget.finalKeys
    if ($budget.timings) { $probe.budget.timingKeys = @($budget.timings.PSObject.Properties.Name) }

    # return_progress + timings_per_token are not probed: on b12368 that
    # request crashed the server with a CUDA error (owner run 2026-12-19).

    # Context full during generation: prompt close to n_ctx, no max_tokens.
    if ($probe.nCtx) {
        $fill = Get-FillText $script:Corpus ([int]$probe.nCtx - 160)
        if ($fill) {
            $overflow = Invoke-Chat @{ messages = @(@{ role = "user"; content = $fill }); reasoning_effort = "none"; cache_prompt = $false } $RequestTimeoutSec $Guard
            $probe.contextFull = Get-RunSummary $overflow
            $probe.contextFull.nCtx = $probe.nCtx
        }
    }
    return $probe
}

function Invoke-Perf($Cfg, $Guard, $Deadline) {
    $prompts = Get-PerfPrompts $script:Corpus
    $runs = @()
    foreach ($name in $prompts.Keys) {
        $kinds = @("cold") + @(1..$Repeats | ForEach-Object { "warm" }) + @("cache")
        foreach ($kind in $kinds) {
            if ((Get-Date) -gt $Deadline) { $runs += [ordered]@{ prompt = $name; kind = $kind; error = "skipped: time limit" }; continue }
            $body = @{ messages = @(@{ role = "user"; content = $prompts[$name] }); reasoning_effort = $PerfEffort; max_tokens = 384; seed = 1234; cache_prompt = ($kind -eq "cache") }
            $r = Invoke-Chat $body $RequestTimeoutSec $Guard
            $row = Get-RunSummary $r
            $row.prompt = $name; $row.kind = $kind
            $runs += $row
            Write-Step ("  {0} {1}: TTFT {2} мс, генерация {3:N1} ток/с, запрос {4:N0} ток/с {5}" -f $name, $kind, $row.ttftMs, $row.decodeTps, $row.promptTps, $row.error)
            if ($r.error -like "aborted:*") { return [ordered]@{ runs = $runs; aborted = $r.error } }
        }
    }
    # Decode at depth: prompt filled to ~90 % of the context.
    $target = [int]($Cfg.Ctx * 0.9) - 256
    $fill = Get-FillText $script:Corpus $target
    foreach ($kind in @("cold", "warm")) {
        if (-not $fill -or (Get-Date) -gt $Deadline) { break }
        $r = Invoke-Chat @{ messages = @(@{ role = "user"; content = $fill }); reasoning_effort = "none"; max_tokens = 256; seed = 1234; cache_prompt = $false } $RequestTimeoutSec $Guard
        $row = Get-RunSummary $r
        $row.prompt = "P4"; $row.kind = $kind
        $runs += $row
        Write-Step ("  P4 {0} ({1} ток.): TTFT {2} мс, генерация {3:N1} ток/с {4}" -f $kind, $row.promptTokens, $row.ttftMs, $row.decodeTps, $row.error)
        if ($r.error -like "aborted:*") { return [ordered]@{ runs = $runs; aborted = $r.error } }
    }
    $det = @()
    foreach ($i in 0..($DetPrompts.Count - 1)) {
        if ((Get-Date) -gt $Deadline) { break }
        $r = Invoke-Chat @{ messages = @(@{ role = "user"; content = $DetPrompts[$i] }); reasoning_effort = "none"; max_tokens = 256; temperature = 0; top_k = 1; seed = 1; cache_prompt = $false } $RequestTimeoutSec $Guard
        $row = Get-RunSummary $r
        $row.index = $i; $row.sha256 = Get-Sha256 $r.content
        $det += $row
    }
    return [ordered]@{ runs = $runs; deterministic = $det }
}

function Invoke-Quality($Cfg, [string[]]$Modes, $Guard) {
    $tasks = (Get-Content -LiteralPath (Join-Path $ScriptDir "tasks.json") -Raw -Encoding UTF8 | ConvertFrom-Json)
    $answers = @()
    foreach ($mode in $Modes) {
        $index = 0
        foreach ($task in $tasks.tasks) {
            $index++
            $seed = 1000 + $index
            $maxTokens = [math]::Min(8192, $Cfg.Ctx - 1024)
            $body = @{ messages = @(@{ role = "user"; content = "$($tasks.rules)`n`n$($task.prompt)" }); max_tokens = $maxTokens; seed = $seed; cache_prompt = $false }
            if ($mode -ne "default") { $body.reasoning_effort = $mode }
            $r = Invoke-Chat $body $QualityTimeoutSec $Guard
            $row = Get-RunSummary $r
            $row.config = $Cfg.Id; $row.mode = $mode; $row.task = $task.id; $row.seed = $seed
            $row.content = $r.content
            $row.reasoningTokens = if ($r.reasoning) { Get-TokenCount $r.reasoning } else { 0 }
            $answers += $row
            Write-Step ("  {0} {1}: {2} с, рассуждение {3} ток. {4}" -f $mode, $task.id, [int]($row.totalMs / 1000), $row.reasoningTokens, $row.error)
            if ($r.error -like "aborted:*") { return , $answers }
        }
    }
    return , $answers
}

function Invoke-Perplexity($Install, [string]$Kv, $Dir) {
    $row = [ordered]@{ kv = $Kv }
    if (-not (Test-Path -LiteralPath $Install.Perplexity)) { $row.error = "llama-perplexity.exe не найден"; return $row }
    Assert-NoOtherServer
    $corpusPath = Join-Path $ScriptDir "corpus.txt"
    $pplArgs = @("-m", $Install.Model, "-f", $corpusPath, "-c", "2048", "--chunks", "40", "-ngl", "99", "-fa", "on", "-ctk", $Kv, "-ctv", $Kv)
    $log = Join-Path $Dir "ppl-$Kv.log"
    $p = Start-Process -FilePath $Install.Perplexity -ArgumentList (($pplArgs | ForEach-Object { Quote-Arg $_ }) -join " ") -NoNewWindow -PassThru `
        -RedirectStandardOutput "$log.out" -RedirectStandardError $log
    $null = $p.Handle
    $watch = [System.Diagnostics.Stopwatch]::StartNew()
    Start-Monitor (Get-NvidiaSmi) $p
    $sync = $script:Monitor.Sync
    try {
        while (-not $p.HasExited) {
            Start-Sleep -Seconds 2
            if ($watch.Elapsed.TotalMinutes -gt $PplTimeoutMin) { $row.error = "timeout"; break }
        }
    } finally {
        Stop-Monitor
        if (-not $p.HasExited) { $p.Kill(); $p.WaitForExit(15000) | Out-Null }
    }
    if ($sync.Reason) { $row.error = "aborted: $($sync.Reason)" }
    $row.monitor = Get-MonitorSummary $sync
    $row.seconds = [int]$watch.Elapsed.TotalSeconds
    $text = ""
    foreach ($f in @($log, "$log.out")) { if (Test-Path -LiteralPath $f) { $text += [System.IO.File]::ReadAllText($f) } }
    $m = [regex]::Match($text, "Final estimate: PPL = ([0-9.]+) \+/- ([0-9.]+)")
    if ($m.Success) { $row.ppl = [double]$m.Groups[1].Value; $row.stderr = [double]$m.Groups[2].Value }
    elseif (-not $row.error) { $row.error = "PPL не найден в выводе (см. $log)" }
    return $row
}

# -------------------------------------------------------------------- main

function Main {
    $install = Find-Install
    $smi = Get-NvidiaSmi
    $corpusPath = Join-Path $ScriptDir "corpus.txt"
    if (-not (Test-Path -LiteralPath $corpusPath)) { throw "Нет corpus.txt рядом со скриптом" }
    $script:Corpus = [System.IO.File]::ReadAllText($corpusPath, $Utf8).Replace("`r`n", "`n")

    # Which configurations run, in catalogue order.
    $wanted = @()
    if ($Config) { $wanted = $Config } else { $wanted = @($Catalogue | Where-Object { $_.Set -eq "core" } | ForEach-Object { $_.Id }) }
    $qualityModes = @{}
    if ($Suite -contains "quality") {
        foreach ($item in $QualityRuns) {
            $parts = $item.Split(":")
            if ($parts.Count -ne 2 -or @("xhigh", "medium", "low", "none", "default") -notcontains $parts[1]) { throw "Неверный элемент -QualityRuns: $item" }
            if (-not $qualityModes.ContainsKey($parts[0])) { $qualityModes[$parts[0]] = @() }
            $qualityModes[$parts[0]] += $parts[1]
            if ($wanted -notcontains $parts[0]) { $wanted += $parts[0] }
        }
    }
    $needServer = ($Suite -contains "perf") -or ($Suite -contains "probe") -or ($Suite -contains "quality")
    $plan = @()
    foreach ($cfg in $Catalogue) {
        if ($wanted -notcontains $cfg.Id) { continue }
        $skip = $null
        if ($cfg.Risky -and -not $AllowRisky) { $skip = "рискованная конфигурация: нужен -AllowRisky" }
        if ($cfg.MtpNMax -gt 0 -and $install.ModelName -notlike "*-mtp.gguf") { $skip = "у модели нет MTP-головы" }
        $plan += [pscustomobject]@{ Cfg = $cfg; Skip = $skip; EstimateMiB = (Get-EstimatedVramMiB $cfg) }
    }
    foreach ($id in $wanted) { if (-not ($Catalogue | Where-Object { $_.Id -eq $id })) { throw "Неизвестная конфигурация: $id" } }
    $probeCfg = $null
    if ($Suite -contains "probe") {
        $probeCfg = ($plan | Where-Object { -not $_.Skip -and $_.Cfg.Id -eq "B16" } | Select-Object -First 1)
        if (-not $probeCfg) { $probeCfg = ($plan | Where-Object { -not $_.Skip } | Select-Object -First 1) }
    }

    Write-Step "Сборка: $($install.Exe)"
    Write-Step "Модель: $($install.ModelName)"
    foreach ($item in $plan) {
        $what = @()
        if ($Suite -contains "perf") { $what += "perf" }
        if ($probeCfg -and $probeCfg.Cfg.Id -eq $item.Cfg.Id) { $what += "probe" }
        if ($qualityModes.ContainsKey($item.Cfg.Id)) { $what += "quality(" + ($qualityModes[$item.Cfg.Id] -join ",") + ")" }
        $status = if ($item.Skip) { "ПРОПУСК: $($item.Skip)" } elseif ($what.Count -eq 0) { "не нужна выбранным наборам" } else { $what -join " + " }
        Write-Host ("  {0,-6} ctx {1,6}  KV {2,-5} MTP {3,-7} оценка VRAM ~{4} MiB  {5}  [{6}]" -f $item.Cfg.Id, $item.Cfg.Ctx, $item.Cfg.Kv,
            $(if ($item.Cfg.MtpNMax -gt 0) { "$($item.Cfg.MtpNMax)/$($item.Cfg.MtpPMin)" } else { "off" }), $item.EstimateMiB, $item.Cfg.Note, $status)
    }
    if ($Suite -contains "ppl") { Write-Host "  perplexity: KV $($PplKv -join ', ') (corpus.txt, -c 2048, 40 блоков)" }
    if ($needServer -and -not $smi) { throw "nvidia-smi не найден: без него нельзя следить за VRAM" }

    if (-not $OutDir) { $OutDir = Join-Path $ScriptDir ("results\" + (Get-Date -Format "yyyyMMdd-HHmmss")) }
    if ($DryRun) {
        $facts = Get-SystemFacts $smi $install.Exe
        Write-Host ($facts | ConvertTo-Json -Depth 6)
        Write-Step "Сухой прогон: сервер не запускался."
        return
    }
    Assert-NoOtherServer
    New-Item -ItemType Directory -Force -Path $OutDir | Out-Null
    $help = Invoke-Capture $install.Exe "--help" 60
    $missing = @()
    foreach ($item in $plan) { foreach ($a in (Get-ServerArgs $install $item.Cfg)) { if ($a.StartsWith("--") -and -not $help.Contains($a) -and $missing -notcontains $a) { $missing += $a } } }
    if ($missing.Count -gt 0) { throw "Сборка не знает флаги: $($missing -join ', ')" }

    $report = [ordered]@{
        schema = 1; script = "bench-bonsai.ps1"; startedAt = (Get-Date).ToString("o"); model = $install.ModelName
        settings = [ordered]@{ suite = $Suite; perfEffort = $PerfEffort; repeats = $Repeats; minFreeRamGiB = $MinFreeRamGiB; minAvailableRamMiB = $MinAvailableRamMiB; minFreeVramMiB = $MinFreeVramMiB; maxSharedGrowthMiB = $MaxSharedGrowthMiB; configMinutes = $ConfigMinutes }
        system = (Get-SystemFacts $smi $install.Exe)
        configs = @(); quality = @(); perplexity = @(); probe = $null
    }
    $save = { [System.IO.File]::WriteAllText((Join-Path $OutDir "bench.json"), ($report | ConvertTo-Json -Depth 12), $Utf8) }
    $resourceAborts = 0
    try {
        if ($needServer) {
            foreach ($item in $plan) {
                $cfg = $item.Cfg
                $entry = [ordered]@{ id = $cfg.Id; ctx = $cfg.Ctx; kv = $cfg.Kv; mtpNMax = $cfg.MtpNMax; mtpPMin = $cfg.MtpPMin; cacheRam = $cfg.CacheRam; noMmap = $cfg.NoMmap; note = $cfg.Note; estimateMiB = $item.EstimateMiB }
                $doPerf = $Suite -contains "perf"
                $doProbe = $probeCfg -and $probeCfg.Cfg.Id -eq $cfg.Id
                $doQuality = $qualityModes.ContainsKey($cfg.Id)
                if ($item.Skip) { $entry.status = "skipped: $($item.Skip)"; $report.configs += $entry; continue }
                if (-not ($doPerf -or $doProbe -or $doQuality)) { continue }
                if ($resourceAborts -ge 2) { $entry.status = "skipped: два прерывания из-за ресурсов подряд"; $report.configs += $entry; continue }
                Write-Step "=== $($cfg.Id): $($cfg.Note)"
                $entry.before = [ordered]@{ memory = (Get-MemoryState); gpu = (Get-GpuState $smi); sharedGpuMiB = (Get-SharedGpuMiB 0) }
                if ($entry.before.memory.ramFreeMiB -and $entry.before.memory.ramFreeMiB -lt $MinFreeRamGiB * 1024) {
                    $entry.status = "skipped: мало свободной RAM до запуска ($($entry.before.memory.ramFreeMiB) MiB)"
                    $report.configs += $entry; $resourceAborts++; & $save; continue
                }
                $csv = Join-Path $OutDir "monitor-$($cfg.Id).csv"
                $sync = $null
                $loadWatch = [System.Diagnostics.Stopwatch]::StartNew()
                try {
                    Start-OwnServer $install $cfg $OutDir $smi
                    $serverPid = $script:Server.Id
                    Start-Monitor $smi $script:Server
                    $sync = $script:Monitor.Sync
                    $guard = {
                        if ($sync.Reason) { return $sync.Reason }
                        if ($script:Server.HasExited) { return "сервер завершился (код $($script:Server.ExitCode))" }
                        return $null
                    }
                    $ready = $false
                    while ($loadWatch.Elapsed.TotalSeconds -lt $LoadTimeoutSec) {
                        Start-Sleep -Milliseconds 500
                        $reason = & $guard
                        if ($reason) { throw "load: $reason" }
                        $h = Invoke-Json "GET" "/health" $null 5
                        if ($h.Status -eq 200) { $ready = $true; break }
                    }
                    if (-not $ready) { throw "load: не готов за $LoadTimeoutSec с" }
                    $entry.loadSeconds = [math]::Round($loadWatch.Elapsed.TotalSeconds, 1)
                    Start-Sleep -Seconds 2
                    $sync.SharedBase = Get-SharedGpuMiB $serverPid
                    $entry.loaded = [ordered]@{ memory = (Get-MemoryState); gpu = (Get-GpuState $smi); sharedGpuServerMiB = $sync.SharedBase; server = (Get-ProcessMemory $serverPid) }
                    Write-Step ("загружено за {0} с; VRAM {1}/{2} MiB; свободно RAM {3} MiB" -f $entry.loadSeconds, $entry.loaded.gpu.vramUsedMiB, $entry.loaded.gpu.vramTotalMiB, $entry.loaded.memory.ramFreeMiB)
                    $deadline = (Get-Date).AddMinutes($ConfigMinutes)
                    # Speed first: the probe ends with a prompt that fills the whole
                    # context, which crashed B16 twice on the owner's PC.
                    if ($doPerf) {
                        $perf = Invoke-Perf $cfg $guard $deadline
                        $entry.perf = $perf.runs; $entry.deterministic = $perf.deterministic
                        if ($perf.aborted) { throw $perf.aborted }
                    }
                    if ($doProbe) { $report.probe = Invoke-Probe $cfg $guard; & $save }
                    if ($doQuality) {
                        $answers = Invoke-Quality $cfg $qualityModes[$cfg.Id] $guard
                        $report.quality += $answers
                        $last = $answers | Select-Object -Last 1
                        if ($last -and $last.error -like "aborted:*") { throw $last.error }
                    }
                    $entry.after = [ordered]@{ memory = (Get-MemoryState); sharedGpuServerMiB = (Get-SharedGpuMiB $serverPid); server = (Get-ProcessMemory $serverPid) }
                    $entry.status = "ok"
                    $resourceAborts = 0
                } catch {
                    $entry.status = "failed: $($_.Exception.Message)"
                    if ($_.Exception.Message -match "RAM|VRAM|shared") { $resourceAborts++ }
                    Write-Step "!!! $($cfg.Id): $($entry.status)"
                    $logFile = Join-Path $OutDir "server-$($cfg.Id).log"
                    if (Test-Path -LiteralPath $logFile) { $entry.serverLogTail = @(Get-FileTail $logFile 15) }
                } finally {
                    # Stop the monitor before reading its samples: enumerating
                    # the list while the runspace appends to it throws.
                    Stop-OwnServer
                    if ($sync) {
                        try { $entry.monitor = Get-MonitorSummary $sync; Save-MonitorSamples $sync $csv }
                        catch { $entry.monitorError = $_.Exception.Message }
                    }
                    $report.configs += $entry
                    & $save
                }
                # Let the driver release the memory before the next start.
                for ($i = 0; $i -lt 20; $i++) {
                    $g = Get-GpuState $smi
                    if (-not $g -or -not $entry.before.gpu -or $g.vramUsedMiB -le $entry.before.gpu.vramUsedMiB + 200) { break }
                    Start-Sleep -Seconds 1
                }
            }
        }
        if ($Suite -contains "ppl") {
            foreach ($kv in $PplKv) {
                Write-Step "perplexity: KV $kv"
                $row = Invoke-Perplexity $install $kv $OutDir
                $report.perplexity += $row
                Write-Step ("  PPL {0} ± {1} за {2} с {3}" -f $row.ppl, $row.stderr, $row.seconds, $row.error)
                & $save
            }
        }
    } finally {
        Stop-OwnServer
        $report.finishedAt = (Get-Date).ToString("o")
        & $save
    }

    Write-Host ""
    Write-Host "Итог (медианы прогретых запросов; холодный отдельно):"
    foreach ($c in $report.configs) {
        Write-Host ("{0,-6} {1}  загрузка {2} с  пик VRAM {3} MiB" -f $c.id, $c.status, $c.loadSeconds, $c.monitor.vramPeakMiB)
        if ($c.perf) {
            foreach ($p in @("P1", "P2", "P3", "P4")) {
                $cold = $c.perf | Where-Object { $_.prompt -eq $p -and $_.kind -eq "cold" } | Select-Object -First 1
                $warm = @($c.perf | Where-Object { $_.prompt -eq $p -and $_.kind -eq "warm" -and $_.ok })
                if (-not $cold) { continue }
                Write-Host ("    {0}: холодный TTFT {1} мс; прогретый TTFT {2} мс, генерация {3:N1} ток/с, запрос {4:N0} ток/с" -f $p, $cold.ttftMs,
                    (Get-Median ($warm | ForEach-Object { $_.ttftMs })), (Get-Median ($warm | ForEach-Object { $_.decodeTps })), (Get-Median ($warm | ForEach-Object { $_.promptTps })))
            }
        }
    }
    Write-Host ""
    Write-Step "Готово: $(Join-Path $OutDir 'bench.json')"
}

if ($MyInvocation.InvocationName -ne ".") {
    try { Main } finally { Stop-OwnServer }
}
