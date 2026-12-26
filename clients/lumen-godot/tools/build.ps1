# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
<#
.SYNOPSIS
Builds the Windows app into build/windows/. The counterpart of build.sh.
.DESCRIPTION
Needs Rust, Node.js 22, and Godot 4.7.2 as `godot` or in $env:GODOT with its export templates.
.PARAMETER Prepare
Builds only what the editor needs: card data, debug extension, import.
.EXAMPLE
powershell -ExecutionPolicy Bypass -File tools\build.ps1
#>
param([switch] $Prepare)
$ErrorActionPreference = "Stop"
Set-Location (Split-Path $PSScriptRoot -Parent)
$godot = if ($env:GODOT) { $env:GODOT } else { "godot" }

function Step([string] $name) { Write-Host "`n== $name" }

function Run([string] $program, [string[]] $arguments) {
    # A program without a console, like Godot, is waited for only when its output is read.
    # Windows PowerShell must not take a line on the error stream for an error.
    $ErrorActionPreference = "Continue"
    & $program @arguments 2>&1 | ForEach-Object { Write-Host "$_" }
    if ($LASTEXITCODE -ne 0) { throw "$program ended with code $LASTEXITCODE" }
}

Step "Card data"
Run node @("../lumen/tools/data.mjs")
Run node @("tools/sync.mjs")

Step "Extension"
# The editor loads the debug library, exported apps the release library.
Run cargo @("build", "--locked", "--manifest-path", "rust/Cargo.toml")

Step "Import"
# The first pass on a fresh checkout finds the classes, the second one can use them.
if (-not (Test-Path .godot)) {
    try { Run $godot @("--headless", "--path", ".", "--import") } catch { Write-Host "Importing again." }
}
Run $godot @("--headless", "--path", ".", "--import")
if ($Prepare) { return }

Step "Export for Windows"
Run cargo @("build", "--locked", "--release", "--manifest-path", "rust/Cargo.toml")
$out = "build/windows/Lumen.exe"
if (Test-Path build/windows) { Remove-Item -Recurse -Force build/windows }
# Godot reuses baked shaders from here, also after a setting changed that they depend on.
if (Test-Path .godot/exported) { Remove-Item -Recurse -Force .godot/exported }
New-Item -ItemType Directory -Force build/windows | Out-Null
# Godot only bakes the shaders into the app when it has a screen. Without them the app works too, but
# its first start takes longer.
$export = "--path", ".", "--export-release", "Windows", $out
# With a screen Godot also writes project.godot anew, without its comments.
$kept = [IO.File]::ReadAllBytes("$PWD/project.godot")
try {
    if ($env:CI) {
        # Its graphics are virtual, and nobody would close a window that hangs.
        $shown = Start-Process $godot -ArgumentList (@("--audio-driver", "Dummy") + $export) -PassThru `
            -RedirectStandardOutput build/export.log -RedirectStandardError build/export-errors.log
        $null = $shown.Handle
        if (-not $shown.WaitForExit(1500 * 1000)) { $shown.Kill($true); $shown.WaitForExit() }
        Get-Content build/export.log, build/export-errors.log | Write-Host
        if ($shown.ExitCode -ne 0 -or -not (Test-Path $out)) {
            Write-Host "Without a screen: the shaders stay unbaked."
            Run $godot (@("--headless") + $export)
        }
    }
    else { Run $godot (@("--audio-driver", "Dummy") + $export) }
}
finally { [IO.File]::WriteAllBytes("$PWD/project.godot", $kept) }
# Godot may end with success although the export failed.
if (-not (Test-Path $out)) { throw "Godot wrote no app." }
$baked = @(Get-ChildItem .godot/exported/*/shader_baker -Recurse -Filter *.cache -ErrorAction SilentlyContinue).Count
Write-Host "`nBuilt $out with $baked files of baked shaders"
