<#
.SYNOPSIS
  Records the real llama-server chat API of an installed Bonsai for Local AI
  tests (stage 3). Synthetic prompts only; read-only towards the install.

.DESCRIPTION
  Starts its OWN temporary llama-server from the selected Bonsai-demo folder
  on 127.0.0.1 (default port 8091) with a small context, a random API key
  passed in the environment only, and the work/temp/GPU cache folders inside
  -OutDir. Then it sends synthetic requests:

    1. GET  /props                      (model path reduced to the file name)
    2. POST /apply-template + /tokenize (exact prompt size of a short dialog)
    3. POST /v1/chat/completions        streamed, include_usage
    4. the same, closed after a few chunks (cancellation), then GET /slots
    5. a prompt larger than the context (expected HTTP 400)

  Responses are written to -OutDir as text files for test fixtures. The API
  key is never written or printed. Only the process started by this script
  is stopped. Nothing in the Bonsai folder is modified, nothing is installed,
  no environment variable or system setting is changed.

  Before running: stop the model in Local AI (the GPU holds one model).

.EXAMPLE
  powershell -NoProfile -ExecutionPolicy Bypass -File .\probe-llama-api.ps1 `
      -BonsaiRoot "Z:\LocalAI\Bonsai-demo" -OutDir "$env:USERPROFILE\Desktop\llama-probe"
  (-ExecutionPolicy Bypass applies to this one process only. Works in Windows
  PowerShell 5.1 and PowerShell 7; the file is UTF-8 with BOM for 5.1.)
#>
[CmdletBinding()]
param(
    [Parameter(Mandatory = $true)][string]$BonsaiRoot,
    [Parameter(Mandatory = $true)][string]$OutDir,
    [int]$Port = 8091,
    [int]$Context = 2048,
    [int]$StartupTimeoutSec = 300
)

$ErrorActionPreference = "Stop"
Add-Type -AssemblyName System.Net.Http

$exe = Join-Path $BonsaiRoot "bin\cuda\llama-server.exe"
$modelDir = Join-Path $BonsaiRoot "models\bonsai25-gguf\27B"
if (-not (Test-Path -LiteralPath $exe -PathType Leaf)) { throw "Не найден $exe" }
$model = Get-ChildItem -LiteralPath $modelDir -Filter "*.gguf" |
    Where-Object { $_.Name -match '-PTQ1_0(-mtp)?\.gguf$' } |
    Sort-Object Name | Select-Object -First 1
if ($null -eq $model) { throw "В $modelDir нет модели *-PTQ1_0*.gguf" }

if (Get-Process -Name "llama-server" -ErrorAction SilentlyContinue) {
    throw "Уже работает llama-server. Остановите модель в Local AI или штатный скрипт Bonsai и повторите."
}
$listener = Get-NetTCPConnection -LocalPort $Port -State Listen -ErrorAction SilentlyContinue
if ($listener) { throw "Порт $Port занят. Укажите другой: -Port <номер>." }

New-Item -ItemType Directory -Force -Path $OutDir | Out-Null
$OutDir = (Resolve-Path -LiteralPath $OutDir).Path
$work = Join-Path $OutDir "work"
New-Item -ItemType Directory -Force -Path $work | Out-Null

# 32 random bytes as hex; lives only in this process and the child environment.
$bytes = New-Object byte[] 32
[System.Security.Cryptography.RandomNumberGenerator]::Create().GetBytes($bytes)
$key = -join ($bytes | ForEach-Object { $_.ToString("x2") })

function Save([string]$Name, [string]$Text) {
    # Defence in depth: the key must never reach a file.
    if ($Text.Contains($key)) { throw "internal error: key in output $Name" }
    # Chunks carry the model path ("model" field): keep only the file name.
    $Text = $Text.Replace($model.FullName.Replace("\", "\\"), $model.Name).Replace($model.FullName, $model.Name)
    [System.IO.File]::WriteAllText((Join-Path $OutDir $Name), $Text, (New-Object System.Text.UTF8Encoding $false))
    Write-Output "  записано: $Name ($($Text.Length) символов)"
}

$client = New-Object System.Net.Http.HttpClient
$client.Timeout = [TimeSpan]::FromMinutes(10)
$base = "http://127.0.0.1:$Port"

function New-Request([string]$Method, [string]$Path, [string]$Json) {
    $request = New-Object System.Net.Http.HttpRequestMessage ((New-Object System.Net.Http.HttpMethod $Method)), "$base$Path"
    $request.Headers.Authorization = New-Object System.Net.Http.Headers.AuthenticationHeaderValue "Bearer", $key
    if ($Json) {
        $request.Content = New-Object System.Net.Http.StringContent $Json, ([System.Text.Encoding]::UTF8), "application/json"
    }
    return $request
}

function Invoke-Json([string]$Method, [string]$Path, [string]$Json) {
    $response = $client.SendAsync((New-Request $Method $Path $Json)).GetAwaiter().GetResult()
    $body = $response.Content.ReadAsStringAsync().GetAwaiter().GetResult()
    return [pscustomobject]@{ Status = [int]$response.StatusCode; Body = $body }
}

function Invoke-Stream([string]$Json, [int]$StopAfterChunks) {
    $request = New-Request "POST" "/v1/chat/completions" $Json
    $response = $client.SendAsync($request, [System.Net.Http.HttpCompletionOption]::ResponseHeadersRead).GetAwaiter().GetResult()
    $reader = New-Object System.IO.StreamReader ($response.Content.ReadAsStreamAsync().GetAwaiter().GetResult()), ([System.Text.Encoding]::UTF8)
    $lines = New-Object System.Collections.Generic.List[string]
    $chunks = 0
    while ($null -ne ($line = $reader.ReadLine())) {
        $lines.Add($line)
        if ($line.StartsWith("data:")) { $chunks++ }
        if ($StopAfterChunks -gt 0 -and $chunks -ge $StopAfterChunks) { break }
    }
    # Closing the response closes the connection: this is how Local AI cancels.
    $reader.Dispose(); $response.Dispose()
    return [pscustomobject]@{ Status = [int]$response.StatusCode; Text = ($lines -join "`n") }
}

$dialog = @(
    @{ role = "user"; content = "Напиши функцию на TypeScript, которая складывает два числа. Ответь кратко." }
)
$history = @(
    @{ role = "user"; content = "Как называется столица Франции? Одно слово." },
    @{ role = "assistant"; content = "Париж." },
    @{ role = "user"; content = "А Италии?" }
)

Write-Output "Запуск временного llama-server: $($model.Name), порт $Port, контекст $Context"
$psi = New-Object System.Diagnostics.ProcessStartInfo
$psi.FileName = $exe
$psi.WorkingDirectory = $work
$psi.UseShellExecute = $false
$psi.RedirectStandardError = $true
$psi.RedirectStandardOutput = $true
$psi.CreateNoWindow = $true
$quoted = ""
foreach ($arg in @("--model", $model.FullName, "--host", "127.0.0.1", "--port", "$Port",
        "--ctx-size", "$Context", "--gpu-layers", "99", "--parallel", "1", "--flash-attn", "on",
        "--fit", "off", "--cache-ram", "0", "--no-webui", "--offline", "--log-colors", "off")) {
    # Windows PowerShell 5.1 has no ArgumentList: quote each argument
    # (no argument here ends with a backslash or contains a quote).
    if ($arg.Contains('"')) { throw "Unexpected quote in argument: $arg" }
    $quoted += '"' + $arg + '" '
}
$psi.Arguments = $quoted.TrimEnd()
$psi.EnvironmentVariables["LLAMA_API_KEY"] = $key
$psi.EnvironmentVariables["TEMP"] = $work
$psi.EnvironmentVariables["TMP"] = $work
$psi.EnvironmentVariables["CUDA_CACHE_PATH"] = $work
$server = [System.Diagnostics.Process]::Start($psi)
$logTask = $server.StandardError.ReadToEndAsync()
$outTask = $server.StandardOutput.ReadToEndAsync()

try {
    $deadline = (Get-Date).AddSeconds($StartupTimeoutSec)
    $ready = $false
    while ((Get-Date) -lt $deadline -and -not $server.HasExited) {
        try {
            $health = $client.GetAsync("$base/health").GetAwaiter().GetResult()
            if ([int]$health.StatusCode -eq 200) { $ready = $true; break }
        } catch { }
        Start-Sleep -Milliseconds 500
    }
    if (-not $ready) { throw "Сервер не стал готов за $StartupTimeoutSec с (или завершился)." }
    Write-Output "Сервер готов."

    $props = Invoke-Json "GET" "/props" $null
    $propsText = $props.Body.Replace($model.FullName.Replace("\", "\\"), $model.Name)
    Save "props.json" "status=$($props.Status)`n$propsText"

    $template = Invoke-Json "POST" "/apply-template" (@{ messages = $history } | ConvertTo-Json -Depth 5 -Compress)
    Save "apply-template.json" "status=$($template.Status)`n$($template.Body)"
    $prompt = ($template.Body | ConvertFrom-Json).prompt
    $tokens = Invoke-Json "POST" "/tokenize" (@{ content = $prompt; add_special = $true; parse_special = $true } | ConvertTo-Json -Compress)
    $count = (($tokens.Body | ConvertFrom-Json).tokens).Count
    Save "tokenize.txt" "status=$($tokens.Status)`ntoken_count=$count"

    $body = @{ messages = $history; stream = $true; stream_options = @{ include_usage = $true }; max_tokens = 512 } |
        ConvertTo-Json -Depth 5 -Compress
    $history_stream = Invoke-Stream $body 0
    Save "stream-history.sse" "status=$($history_stream.Status)`nexpected_prompt_tokens=$count`n$($history_stream.Text)"

    $body = @{ messages = $dialog; stream = $true; stream_options = @{ include_usage = $true }; max_tokens = 1024 } |
        ConvertTo-Json -Depth 5 -Compress
    $full = Invoke-Stream $body 0
    Save "stream-full.sse" "status=$($full.Status)`n$($full.Text)"

    $cut = Invoke-Stream $body 8
    Start-Sleep -Seconds 2
    $slots = Invoke-Json "GET" "/slots" $null
    Save "stream-cancel.sse" "status=$($cut.Status)`n$($cut.Text)"
    Save "slots-after-cancel.json" "status=$($slots.Status)`n$($slots.Body)"

    $long = ("слово " * ($Context * 2)).Trim()
    $over = Invoke-Json "POST" "/v1/chat/completions" (@{ messages = @(@{ role = "user"; content = $long }); stream = $true } | ConvertTo-Json -Depth 5 -Compress)
    Save "overflow.json" "status=$($over.Status)`n$($over.Body)"
} finally {
    if (-not $server.HasExited) {
        # Only the process this script started.
        $server.Kill()
        $null = $server.WaitForExit(15000)
    }
    $client.Dispose()
    $log = $logTask.GetAwaiter().GetResult() + $outTask.GetAwaiter().GetResult()
    $log = $log.Replace($model.FullName, $model.Name).Replace($BonsaiRoot, "<BonsaiRoot>")
    if ($log.Contains($key)) { $log = $log.Replace($key, "<redacted>") }
    [System.IO.File]::WriteAllText((Join-Path $OutDir "server.log"), $log, (New-Object System.Text.UTF8Encoding $false))
    Write-Output "Временный сервер остановлен: $($server.HasExited). Журнал: server.log"
}
Write-Output "Готово. Пришлите содержимое папки $OutDir (кроме work\)."
