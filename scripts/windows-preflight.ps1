<#
.SYNOPSIS
  Read-only preflight diagnostics for Local AI (stage 0).

.DESCRIPTION
  Prints toolchain, hardware and Bonsai runtime facts needed before stage 1.
  The script does not install, update or delete anything, does not change
  environment variables or system settings, does not start or stop processes
  except short `--version`/`--help` calls, and sends only GET requests to
  127.0.0.1. Output goes to stdout only.

.EXAMPLE
  powershell -NoProfile -ExecutionPolicy Bypass -File .\windows-preflight.ps1 > preflight.txt
  (-ExecutionPolicy Bypass applies to this one process only.)
#>
[CmdletBinding()]
param(
    [string]$BonsaiRoot = "Z:\LocalAI\Bonsai-demo",
    [int]$Port = 8080
)

$ErrorActionPreference = "Continue"

function Write-Section([string]$Title) {
    Write-Output ""
    Write-Output "=== $Title ==="
}

function Invoke-Probe([string]$Label, [scriptblock]$Probe) {
    Write-Output "--- $Label"
    try {
        $result = & $Probe 2>&1 | Out-String -Width 200
        if ([string]::IsNullOrWhiteSpace($result)) { Write-Output "(no output)" } else { Write-Output $result.TrimEnd() }
    } catch {
        Write-Output "ERROR: $($_.Exception.Message)"
    }
}

function Invoke-Tool([string]$Name, [string[]]$ToolArgs) {
    Invoke-Probe "$Name $($ToolArgs -join ' ')" {
        $cmd = Get-Command $Name -ErrorAction SilentlyContinue
        if (-not $cmd) { "not found in PATH" } else { & $cmd.Source @ToolArgs }
    }
}

Write-Section "OS"
Invoke-Probe "Windows" { Get-CimInstance Win32_OperatingSystem | Select-Object Caption, Version, BuildNumber, OSArchitecture }
Invoke-Probe "PowerShell" { $PSVersionTable.PSVersion.ToString() }

Write-Section "Rust"
Invoke-Tool "rustup" @("--version")
Invoke-Tool "rustup" @("show")
Invoke-Tool "rustc" @("--version")
Invoke-Tool "cargo" @("--version")

Write-Section "MSVC Build Tools / Windows SDK"
$vswhere = Join-Path ${env:ProgramFiles(x86)} "Microsoft Visual Studio\Installer\vswhere.exe"
if (Test-Path $vswhere) {
    Invoke-Probe "VS instances" { & $vswhere -all -products * -format json | ConvertFrom-Json | Select-Object displayName, installationVersion, installationPath }
    Invoke-Probe "VC.Tools.x86.x64 present at" { & $vswhere -all -products * -requires Microsoft.VisualStudio.Component.VC.Tools.x86.x64 -property installationPath }
} else {
    Write-Output "vswhere.exe not found: Visual Studio / Build Tools not installed"
}
Invoke-Probe "Windows 10/11 SDK include dirs" {
    $kits = Join-Path ${env:ProgramFiles(x86)} "Windows Kits\10\Include"
    if (Test-Path $kits) { Get-ChildItem $kits -Directory | Select-Object -ExpandProperty Name } else { "not found" }
}

Write-Section "WebView2 Runtime"
$webView2Key = "{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}"
foreach ($root in @("HKLM:\SOFTWARE\WOW6432Node\Microsoft\EdgeUpdate\Clients", "HKCU:\Software\Microsoft\EdgeUpdate\Clients")) {
    Invoke-Probe "$root" {
        $item = Get-ItemProperty -Path (Join-Path $root $webView2Key) -Name pv -ErrorAction SilentlyContinue
        if ($item) { $item.pv } else { "not registered here" }
    }
}

Write-Section "Node.js / package managers / other tools"
Invoke-Tool "node" @("--version")
Invoke-Tool "npm" @("--version")
Invoke-Tool "pnpm" @("--version")
Invoke-Tool "yarn" @("--version")
Invoke-Tool "bun" @("--version")
Invoke-Tool "corepack" @("--version")
Invoke-Tool "git" @("--version")
Invoke-Tool "python" @("--version")
Invoke-Tool "uv" @("--version")
Invoke-Probe "opencode" { $c = Get-Command opencode -ErrorAction SilentlyContinue; if ($c) { $c.Source } else { "not found in PATH" } }

Write-Section "Disks"
Invoke-Probe "File system drives (GB)" {
    Get-PSDrive -PSProvider FileSystem | Select-Object Name,
        @{ n = "UsedGB"; e = { [math]::Round($_.Used / 1GB, 1) } },
        @{ n = "FreeGB"; e = { [math]::Round($_.Free / 1GB, 1) } }
}
Invoke-Probe "Physical disks" { Get-PhysicalDisk | Select-Object FriendlyName, MediaType, BusType, @{ n = "SizeGB"; e = { [math]::Round($_.Size / 1GB) } } }

Write-Section "CPU / RAM / pagefile"
Invoke-Probe "CPU" { Get-CimInstance Win32_Processor | Select-Object Name, NumberOfCores, NumberOfLogicalProcessors }
Invoke-Probe "RAM" {
    $os = Get-CimInstance Win32_OperatingSystem
    "Total MiB: {0}; Free MiB: {1}" -f [math]::Round($os.TotalVisibleMemorySize / 1KB), [math]::Round($os.FreePhysicalMemory / 1KB)
}
Invoke-Probe "Pagefile (MiB)" { Get-CimInstance Win32_PageFileUsage | Select-Object Name, AllocatedBaseSize, CurrentUsage, PeakUsage }

Write-Section "GPU"
Invoke-Tool "nvidia-smi" @("--query-gpu=name,driver_version,memory.total,memory.used,temperature.gpu,utilization.gpu", "--format=csv")
Invoke-Probe "nvml.dll in System32" { Test-Path (Join-Path $env:WINDIR "System32\nvml.dll") }

Write-Section "Bonsai runtime state (read-only)"
Invoke-Probe "Listeners on port $Port" {
    $listeners = Get-NetTCPConnection -LocalPort $Port -State Listen -ErrorAction SilentlyContinue
    if (-not $listeners) { "nothing listens on $Port" } else {
        foreach ($l in $listeners) {
            $p = Get-Process -Id $l.OwningProcess -ErrorAction SilentlyContinue
            $cmdLine = (Get-CimInstance Win32_Process -Filter "ProcessId=$($l.OwningProcess)").CommandLine
            [pscustomobject]@{
                Address = $l.LocalAddress; Pid = $l.OwningProcess; Name = $p.ProcessName
                Path = $p.Path; StartTime = $p.StartTime
                WorkingSetMiB = if ($p) { [math]::Round($p.WorkingSet64 / 1MB) } else { $null }
                CommandLine = $cmdLine
            } | Format-List
        }
    }
}
foreach ($path in @("/health", "/v1/models", "/props", "/slots", "/metrics")) {
    Invoke-Probe "GET http://127.0.0.1:$Port$path" {
        $out = & curl.exe -s -m 3 -w "`nHTTP %{http_code}" "http://127.0.0.1:$Port$path"
        $text = ($out | Out-String)
        if ($text.Length -gt 3000) { $text.Substring(0, 3000) + "... (truncated)" } else { $text }
    }
}

Write-Section "Bonsai installation (read-only)"
$serverExe = Join-Path $BonsaiRoot "bin\cuda\llama-server.exe"
Invoke-Probe "Release marker" { Get-Content (Join-Path $BonsaiRoot "bin\cuda\.llama_release") -ErrorAction Stop }
Invoke-Probe "Model files" { Get-ChildItem (Join-Path $BonsaiRoot "models") -Recurse -Filter *.gguf | Select-Object FullName, @{ n = "MiB"; e = { [math]::Round($_.Length / 1MB) } } }
Invoke-Probe "llama-server --version" { & $serverExe --version }
Invoke-Probe "llama-server --help" { & $serverExe --help }
