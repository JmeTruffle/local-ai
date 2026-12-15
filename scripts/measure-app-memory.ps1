<#
.SYNOPSIS
  Read-only idle resource measurement of Local AI together with all its child
  processes (WebView2 msedgewebview2.exe and others).

.DESCRIPTION
  Finds the running Local AI process, walks its descendant process tree and
  reports per-process and total:
    - Working Set (MiB)            — includes pages shared with other processes;
    - Private Working Set (MiB)    — Win32_PerfFormattedData_PerfProc_Process.WorkingSetPrivate;
    - Private Bytes (MiB)          — committed private memory (PrivateMemorySize64).
  Then samples CPU time of the whole tree over -Seconds and reports the average
  share of total CPU (all logical processors).
  Nothing is changed, started or stopped. Output goes to stdout only.

.EXAMPLE
  powershell -NoProfile -ExecutionPolicy Bypass -File .\measure-app-memory.ps1
  (-ExecutionPolicy Bypass applies to this one process only.)
#>
[CmdletBinding()]
param(
    [string[]]$ProcessNames = @("Local AI", "local-ai"),
    [int]$Seconds = 60
)

$ErrorActionPreference = "Stop"

$all = Get-CimInstance Win32_Process | Select-Object ProcessId, ParentProcessId, Name
$roots = @(Get-Process -Name $ProcessNames -ErrorAction SilentlyContinue)
if ($roots.Count -eq 0) {
    Write-Output "Local AI is not running (looked for: $($ProcessNames -join ', '))."
    exit 1
}

# Breadth-first walk of descendants. Windows reuses PIDs, so a child must have
# been created after its parent to count as a descendant.
$tree = [System.Collections.Generic.List[int]]::new()
$queue = [System.Collections.Generic.Queue[int]]::new()
foreach ($r in $roots) { $tree.Add($r.Id); $queue.Enqueue($r.Id) }
while ($queue.Count -gt 0) {
    $parentId = $queue.Dequeue()
    $parent = Get-Process -Id $parentId -ErrorAction SilentlyContinue
    foreach ($child in $all | Where-Object { $_.ParentProcessId -eq $parentId }) {
        $proc = Get-Process -Id $child.ProcessId -ErrorAction SilentlyContinue
        if ($null -eq $proc -or $tree.Contains($child.ProcessId)) { continue }
        if ($parent -and $proc.StartTime -lt $parent.StartTime) { continue }
        $tree.Add($child.ProcessId)
        $queue.Enqueue($child.ProcessId)
    }
}

$perf = @{}
foreach ($p in Get-CimInstance Win32_PerfFormattedData_PerfProc_Process) { $perf[[int]$p.IDProcess] = $p }

function MiB([double]$bytes) { [math]::Round($bytes / 1MB, 1) }

$rows = foreach ($id in $tree) {
    $p = Get-Process -Id $id -ErrorAction SilentlyContinue
    if ($null -eq $p) { continue }
    [pscustomobject]@{
        Pid                 = $id
        Name                = $p.ProcessName
        WorkingSetMiB       = MiB $p.WorkingSet64
        PrivateWorkingSetMiB = if ($perf.ContainsKey($id)) { MiB $perf[$id].WorkingSetPrivate } else { $null }
        PrivateBytesMiB     = MiB $p.PrivateMemorySize64
    }
}

Write-Output "=== Processes in the Local AI tree ($(Get-Date -Format s)) ==="
$rows | Sort-Object Name, Pid | Format-Table -AutoSize | Out-String -Width 200
$sum = { param($prop) ($rows | Measure-Object -Property $prop -Sum).Sum }
Write-Output ("Total: processes={0}; WorkingSet={1} MiB; PrivateWorkingSet={2} MiB; PrivateBytes={3} MiB" -f `
    $rows.Count, (& $sum WorkingSetMiB), (& $sum PrivateWorkingSetMiB), (& $sum PrivateBytesMiB))
Write-Output "Note: WorkingSet includes shared pages; compare PrivateWorkingSet with the 200 MiB budget."

Write-Output ""
Write-Output "=== CPU over $Seconds s (keep the app idle) ==="
function TreeCpuSeconds {
    $total = 0.0
    foreach ($id in $tree) {
        $p = Get-Process -Id $id -ErrorAction SilentlyContinue
        if ($p) { $total += $p.TotalProcessorTime.TotalSeconds }
    }
    $total
}
$before = TreeCpuSeconds
Start-Sleep -Seconds $Seconds
$after = TreeCpuSeconds
$cores = [Environment]::ProcessorCount
$share = ($after - $before) / ($Seconds * $cores) * 100
Write-Output ("Average CPU of the tree: {0:N2}% of total ({1} logical processors)" -f $share, $cores)
