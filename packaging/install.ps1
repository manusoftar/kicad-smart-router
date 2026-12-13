# Installs the KiCad Smart Router plugin for the current Windows user. Run install.cmd.
$ErrorActionPreference = 'Stop'

$documents = $env:KICAD_DOCUMENTS_HOME
if (-not $documents) { $documents = [Environment]::GetFolderPath('MyDocuments') }
$plugins = Join-Path (Join-Path (Join-Path $documents 'KiCad') '10.0') 'plugins'
$target = Join-Path $plugins 'kicad_smart_router'
$source = Join-Path $PSScriptRoot 'kicad_smart_router'

if (-not (Test-Path (Join-Path $source 'plugin.json'))) {
    throw "Plugin files not found next to this script. Extract the whole .zip first, then run it."
}
if (Test-Path $target) {
    # Ours if it still has any of our files: an earlier install that failed halfway leaves a
    # folder without plugin.json, and that must not block the next one.
    $ours = 'plugin.json', 'run.py', 'pcb_optimizer', 'kicad_adapter' |
        Where-Object { Test-Path (Join-Path $target $_) }
    $items = @(Get-ChildItem -Force $target)
    if (-not $ours -and $items.Count -gt 0) {
        $names = ($items | Select-Object -First 8 | ForEach-Object { $_.Name }) -join ', '
        throw "$target exists and does not look like this plugin (it contains: $names). Not touching it. Delete or rename that folder yourself and run this again."
    }
    # A plugin window that is still open (or stuck in the background) holds its own files. Only
    # processes started from this plugin's folder are closed, never KiCad itself.
    $leftovers = @(Get-CimInstance Win32_Process -ErrorAction SilentlyContinue |
        Where-Object { $_.CommandLine -and $_.CommandLine.Contains($target) -and $_.ProcessId -ne $PID })
    foreach ($p in $leftovers) {
        Write-Host "Closing a running copy of the old plugin (process $($p.ProcessId), $($p.Name))..."
        Stop-Process -Id $p.ProcessId -Force -ErrorAction SilentlyContinue
    }
    if ($leftovers.Count -gt 0) { Start-Sleep -Seconds 2 }
    $removed = $false
    for ($try = 1; $try -le 5 -and -not $removed; $try++) {
        try { Remove-Item -Recurse -Force $target -ErrorAction Stop; $removed = $true }
        catch { Start-Sleep -Seconds 2 }
    }
    if (-not $removed) {
        # Last resort: move the old folder out of the plugins folder (KiCad would load a copy that
        # stays there as a second plugin). It can be deleted later.
        $old = Join-Path $env:TEMP ('kicad_smart_router.old-' + (Get-Date -Format 'yyyyMMddHHmmss'))
        try {
            Move-Item -Path $target -Destination $old -ErrorAction Stop
            $removed = $true
            Write-Host "The old version was still in use, so it was moved to $old. Delete it when you can."
        }
        catch { }
    }
    if (-not $removed) {
        throw "Cannot replace the old version: something is still using it. Close KiCad completely (check Task Manager for kicad.exe, pythonw.exe and python.exe), wait for OneDrive to finish syncing, and run this again. If it keeps failing, restart Windows and run it first thing."
    }
}
New-Item -ItemType Directory -Force $plugins | Out-Null
Copy-Item -Recurse $source $target
# Files from a downloaded .zip are marked as coming from the internet, which can block the engine.
if (Get-Command Unblock-File -ErrorAction SilentlyContinue) {
    try { Get-ChildItem -Recurse -File $target | Unblock-File } catch { }
}

Write-Host ""
Write-Host "Installed in: $target"
Write-Host ""
Write-Host "Next, in KiCad 10:"
Write-Host "  1. Preferences > Preferences > Plugins: tick 'Enable KiCad API'."
Write-Host "     The Python interpreter path there should already point to KiCad's own Python."
Write-Host "  2. Close KiCad completely, open it again and open your board in the PCB editor."
Write-Host "     The first time, KiCad downloads what the plugin needs (internet required)."
Write-Host "     If the button is not in the top toolbar after a minute, restart KiCad once more."
