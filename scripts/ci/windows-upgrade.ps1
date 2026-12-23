# Upgrade from v0.2.0 data in %APPDATA% to an install on another drive, then an
# in-place update as the updater runs it (windows-build.yml).
#
#   pwsh scripts/ci/windows-upgrade.ps1 -First <setup.exe> -Update <setup.exe>
#
# -First is installed into Z:\LocalAI\App and migrates the v0.2.0 data; -Update
# then runs as the updater does (/P /UPDATE). The run leaves the runner as it
# found it, so it can be repeated with other installers.
param(
  [Parameter(Mandatory)] [string] $First,
  [Parameter(Mandatory)] [string] $Update
)
$ErrorActionPreference = 'Stop'
[Console]::OutputEncoding = [System.Text.UTF8Encoding]::new($false)
# Settings hold Cyrillic paths and the runner console defaults to cp1252: Python runs with
# -X utf8 (PYTHONUTF8 would be ignored under -I, which keeps the working folder off sys.path).

$legacy = Join-Path $env:APPDATA 'com.jmetruffle.localai'
$defaultDir = Join-Path $env:LOCALAPPDATA 'Local AI'
$zRoot = Join-Path $env:RUNNER_TEMP 'z-drive'
$externalLogs = Join-Path $env:RUNNER_TEMP 'Журналы сервера'
$bonsai = 'Y:\Bonsai стенд'
$newDir = 'Z:\LocalAI\App'
if (Test-Path $legacy) { throw "$legacy exists before the test" }

function Run($file, [string[]]$arguments) {
  $p = Start-Process -FilePath $file -ArgumentList $arguments -Wait -PassThru
  if ($p.ExitCode -ne 0) { throw "$file $arguments exited with $($p.ExitCode)" }
}
function AppExe($dir) { Get-ChildItem $dir -Filter *.exe -ErrorAction SilentlyContinue | Where-Object Name -ne 'uninstall.exe' | Select-Object -First 1 }
function StartAndStop($exe, $waitFor) {
  $app = Start-Process -FilePath $exe -PassThru
  $deadline = (Get-Date).AddSeconds(60)
  while ((Get-Date) -lt $deadline -and -not (Test-Path $waitFor)) { Start-Sleep 1 }
  Start-Sleep 3
  Stop-Process -Id $app.Id -Force
  Wait-Process -Id $app.Id -ErrorAction SilentlyContinue
  # WebView2 helpers outlive a killed host for a moment; nothing else on the runner uses WebView2.
  Get-Process msedgewebview2 -ErrorAction SilentlyContinue | Stop-Process -Force
  Start-Sleep 2
  if (-not (Test-Path $waitFor)) { throw "missing $waitFor" }
}
function Snapshot($dir) {
  if (-not (Test-Path $dir)) { return @() }
  Get-ChildItem $dir -Recurse -File | ForEach-Object { "$($_.FullName.Substring($dir.Length))|$((Get-FileHash $_.FullName).Hash)" } | Sort-Object
}
function Setting($db, $key) {
  python -X utf8 -I -c "import sqlite3,sys; r=sqlite3.connect(sys.argv[1]).execute('select value from settings where key=?',(sys.argv[2],)).fetchone(); print(r[0] if r else '')" $db $key
}
function Sql($db, $statements) {
  # executescript for writes; the last statement's first value is printed for reads.
  python -X utf8 -I -c "import sqlite3,sys; c=sqlite3.connect(sys.argv[1]); s=sys.argv[2]; r=c.execute(s).fetchone() if s.lstrip().upper().startswith(('SELECT','PRAGMA')) else c.executescript(s); c.commit(); print(r[0] if isinstance(r, tuple) and r else '')" $db $statements
  if ($LASTEXITCODE -ne 0) { throw "sql failed: $statements" }
}
function SetSettings($db, [string[]]$pairs) {
  python -X utf8 -I -c "import sqlite3,sys; a=sys.argv[2:]; c=sqlite3.connect(sys.argv[1]); c.executemany('insert or replace into settings(key,value) values(?,?)', zip(a[::2], a[1::2])); c.commit()" $db @pairs
  if ($LASTEXITCODE -ne 0) { throw 'settings not written' }
}

New-Item -ItemType Directory -Force $zRoot, $externalLogs | Out-Null
subst Z: $zRoot
try {
  # 1. What v0.2.0 left in %APPDATA%: its database (settings still in the WAL) and a server log.
  python -X utf8 -I scripts/ci/v020-appdata.py $legacy $bonsai $externalLogs
  if ($LASTEXITCODE -ne 0) { throw 'v0.2.0 data not created' }
  New-Item -ItemType Directory -Force "$legacy\logs" | Out-Null
  Set-Content "$legacy\logs\llama-server.log" 'old server log'
  $legacyBefore = Snapshot $legacy

  # 2. The first version installed on Z: moves the data next to the app on first start.
  $started = Get-Date
  Run $First @('/S', "/D=$newDir")
  StartAndStop (AppExe $newDir).FullName "$newDir\data\webview\EBWebView"

  # 3. Settings and user-chosen folders arrived; the old copy is unchanged.
  $db = "$newDir\data\local-ai.sqlite3"
  if ((Setting $db 'theme') -ne 'dark') { throw 'v0.2.0 settings not migrated' }
  if ((Setting $db 'runtime.install_dir') -ne $bonsai) { throw 'Bonsai folder not kept' }
  if ((Setting $db 'storage.logs_dir') -ne $externalLogs) { throw 'chosen logs folder not kept' }
  if ((Get-Content "$newDir\data\logs\appdata-v0.2.0\llama-server.log") -ne 'old server log') { throw 'old logs not copied' }
  $legacyAfter = Snapshot $legacy | Where-Object { $_ -notlike '\local-ai-data-moved.txt|*' }
  if (Compare-Object $legacyBefore $legacyAfter) { throw 'old AppData data changed' }
  if (-not (Test-Path "$legacy\local-ai-data-moved.txt")) { throw 'old folder not marked as moved' }

  # 4. Nothing else of ours written outside Z:\LocalAI\App after the install.
  $outside = foreach ($root in $env:APPDATA, $env:LOCALAPPDATA, $env:ProgramData) {
    Get-ChildItem $root -Recurse -Force -ErrorAction SilentlyContinue |
      Where-Object { $_.LastWriteTime -gt $started -and $_.FullName -match 'localai|Local AI' } |
      # Documented exceptions (ADR 0002, section 6): Start menu shortcut, the moved-marker in the old folder.
      Where-Object { $_.FullName -notlike '*\Start Menu\*' -and $_.FullName -ne "$legacy\local-ai-data-moved.txt" -and $_.FullName -ne $legacy }
  }
  if ($outside) { $outside.FullName; throw 'app data written outside the install folder' }

  # 5. An update in place, as the updater runs it (/P /UPDATE, no /D: the folder comes
  #    from the registry), keeps Z:\LocalAI\App\data as it is: settings changed after the
  #    migration stay, no second migration, the stale AppData copy is not restored.
  #    The legacy "theme" row is no longer read by the app and must survive untouched.
  SetSettings $db @('theme', 'light', 'ci.update_marker', 'kept')
  $record = (Get-FileHash "$newDir\data\migrated-from-appdata.txt").Hash
  $schemaBefore = Sql $db 'PRAGMA user_version'
  Run $Update @('/P', '/UPDATE')
  if (-not (AppExe $newDir)) { throw 'update did not install into Z:\LocalAI\App' }
  if (AppExe $defaultDir) { throw 'update installed into the default folder' }
  # The WebView2 profile is created after storage start-up and migration: its return proves the app got that far.
  Remove-Item -Recurse -Force "$newDir\data\webview"
  StartAndStop (AppExe $newDir).FullName "$newDir\data\webview\EBWebView"
  if ((Setting $db 'theme') -ne 'light') { throw 'update lost a setting or restored the AppData copy' }
  if ((Setting $db 'ci.update_marker') -ne 'kept') { throw 'update lost data in Z:\LocalAI\App\data' }
  if ((Get-FileHash "$newDir\data\migrated-from-appdata.txt").Hash -ne $record) { throw 'data migrated again after the update' }
  if (Compare-Object $legacyBefore (Snapshot $legacy | Where-Object { $_ -notlike '\local-ai-data-moved.txt|*' })) { throw 'old AppData data changed by the update' }

  # 5b. v0.3.0 data format (migration 0003, chats): the chat tables are in the kept
  #     database (added by the update when -First is v0.2.1). A reply left "streaming"
  #     by a crash becomes "interrupted" on the next start, its saved text intact.
  if ((Sql $db 'PRAGMA user_version') -ne '4') { throw 'chat and metrics migrations not applied by the update' }
  # From v0.2.x (schema 2) the update migrates and keeps a copy of the old database first.
  if ($schemaBefore -eq '2' -and -not (Test-Path "$newDir\data\backups\local-ai.sqlite3.v2.bak")) { throw 'no backup of the v2 database before the chat migration' }
  Sql $db "INSERT INTO conversations(id, title, title_source) VALUES (1, 'Проверка обновления', 'auto');
    INSERT INTO messages(id, conversation_id, role, content, status) VALUES (1, 1, 'user', 'Вопрос', 'complete');
    INSERT INTO messages(id, conversation_id, parent_id, role, content, status) VALUES (2, 1, 1, 'assistant', 'Частичный ответ', 'streaming')" | Out-Null
  Remove-Item -Recurse -Force "$newDir\data\webview"
  StartAndStop (AppExe $newDir).FullName "$newDir\data\webview\EBWebView"
  if ((Sql $db "SELECT status || '|' || content FROM messages WHERE id = 2") -ne 'interrupted|Частичный ответ') { throw 'interrupted reply not recovered after restart' }
  if ((Setting $db 'ci.update_marker') -ne 'kept') { throw 'settings lost after the chat migration' }

  # 5c. v0.4.0 data format (migration 0004): replies stored before it keep their text and
  #     get empty metrics; the 8K profile keeps the f16 KV cache, 16K moves to q8_0.
  if ((Sql $db "SELECT ifnull(ttft_ms, 'none') || '|' || ifnull(reasoning_mode, 'none') FROM messages WHERE id = 2") -ne 'none|none') { throw 'old reply got metrics it never had' }
  if ((Sql $db "SELECT group_concat(id || '=' || cache_type, ',') FROM (SELECT id, cache_type FROM model_profiles ORDER BY sort_order)") -ne 'bonsai-8k=f16,bonsai-16k=q8_0') { throw 'profiles changed unexpectedly by migration 0004' }

  # 6. Deleting the new data on purpose does not bring back the old copy.
  Remove-Item -Recurse -Force "$newDir\data"
  StartAndStop (AppExe $newDir).FullName "$newDir\data\local-ai.sqlite3"
  if ((Setting "$newDir\data\local-ai.sqlite3" 'theme') -eq 'dark') { throw 'stale AppData copy restored' }
  if (-not (Test-Path "$legacy\local-ai.sqlite3")) { throw 'old data deleted automatically' }

  # 7. Uninstall with "delete app data" removes the new data and, as the Tauri NSIS
  #    template does (ADR 0002, section 6, item 5), the old v0.2.0 folder too.
  #    This also leaves a clean runner for the next scenario.
  Run "$newDir\uninstall.exe" @('/S', '/DELETEAPPDATA', "_?=$newDir")
  if (Test-Path "$newDir\data") { throw 'data kept although deletion was requested' }
  if (Test-Path $legacy) { throw 'old AppData folder kept although deletion was requested' }
  Write-Output "upgrade checks passed: $(Split-Path -Leaf $First) (schema $schemaBefore) -> $(Split-Path -Leaf $Update)"
} finally {
  subst Z: /D
}
