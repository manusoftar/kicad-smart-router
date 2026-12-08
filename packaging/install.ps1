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
    if (-not (Test-Path (Join-Path $target 'plugin.json'))) {
        throw "$target exists and is not a plugin. Not touching it."
    }
    try { Remove-Item -Recurse -Force $target }
    catch { throw "Cannot replace the old version. Close KiCad completely and try again. ($_)" }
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
