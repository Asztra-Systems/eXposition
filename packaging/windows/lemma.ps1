# Puts the Lemma that eXposition works with beside its programs, as `tools\lemma`.
#
#   .\lemma.ps1 -From FOLDER -Beside target\debug
#
# FOLDER is what packaging\windows\host.ps1 of Lemma has made. It has to be one of those in trusted.json, which are also
# the only ones that the programs start. Every file is compared with its list before and after it is copied. Nothing is
# fetched or built, and nothing of the folder is run.
[CmdletBinding()]
param(
    [Parameter(Mandatory)][string]$From,
    # The folder with exposition-runtime.exe.
    [Parameter(Mandatory)][string]$Beside,
    # Only this one will do: full, which can have a ChatGPT plan pay, or key-only.
    [ValidateSet('', 'full', 'key-only')][string]$Variant = ''
)

$ErrorActionPreference = 'Stop'
$list = Join-Path $PSScriptRoot '..\..\crates\exposition-workspace\src\lemma\trusted.json'
# Written in one piece, Windows PowerShell hands the list on as one thing.
$trusted = Get-Content -LiteralPath $list -Raw | ConvertFrom-Json | ForEach-Object { $_ }

function Get-Sum([string]$File) { (Get-FileHash -LiteralPath $File -Algorithm SHA256).Hash.ToLowerInvariant() }

# What a folder holds, if it is exactly one of the trusted ones.
function Test-Lemma([string]$Folder) {
    $folder = (Resolve-Path -LiteralPath $Folder).ProviderPath.TrimEnd('\')
    $manifest = Join-Path $folder 'manifest.json'
    if (-not (Test-Path -LiteralPath $manifest -PathType Leaf)) { throw "There is no manifest.json in $folder. It takes what host.ps1 of Lemma makes." }
    $sum = Get-Sum $manifest
    $known = $trusted | Where-Object manifest -EQ $sum
    if (-not $known) { throw "This is not a Lemma that this eXposition works with: $folder" }
    $says = Get-Content -LiteralPath $manifest -Raw | ConvertFrom-Json
    foreach ($name in 'variant', 'revision', 'platform', 'protocol') {
        if ($says.$name -ne $known.$name) { throw "The $name in manifest.json is not that in trusted.json." }
    }
    foreach ($name in 'conversations', 'evidence') {
        if ($says.state_formats.$name -ne $known.state_formats.$name) { throw "The form of its $name is not that in trusted.json." }
    }
    $expected = New-Object 'Collections.Generic.HashSet[string]' ([StringComparer]::OrdinalIgnoreCase)
    [void]$expected.Add('manifest.json')
    foreach ($file in $says.files) {
        if ($file.name -match '[\\:]|^/|(^|/)\.{1,2}(/|$)') { throw "A name in manifest.json leads somewhere else: $($file.name)" }
        $item = Get-Item -LiteralPath (Join-Path $folder $file.name) -Force -ErrorAction SilentlyContinue
        if (-not $item -or $item.Length -ne $file.bytes -or (Get-Sum $item.FullName) -ne $file.sha256) { throw "$($file.name) is missing or was changed." }
        [void]$expected.Add($file.name)
    }
    if ((Get-Sum (Join-Path $folder 'lemma.exe')) -ne $known.engine) { throw 'lemma.exe is not that in trusted.json.' }
    foreach ($item in Get-ChildItem -LiteralPath $folder -Recurse -Force) {
        if ($item.Attributes -band [IO.FileAttributes]::ReparsePoint) { throw "$($item.Name) is a link." }
        $name = $item.FullName.Substring($folder.Length + 1).Replace('\', '/')
        if (-not $item.PSIsContainer -and -not $expected.Contains($name)) { throw "$name does not belong there." }
    }
    $known
}

$known = Test-Lemma $From
if ($Variant -and $known.variant -ne $Variant) { throw "This is the $($known.variant) one, and not the $Variant one." }
$from = (Resolve-Path -LiteralPath $From).ProviderPath.TrimEnd('\')
$tools = Join-Path (Resolve-Path -LiteralPath $Beside).ProviderPath 'tools'
$to = Join-Path $tools 'lemma'
$new = "$to.new"
$old = "$to.old"
if ($from -eq $to) { throw 'It is there already.' }
foreach ($own in $to, $new, $old) {
    if ("$from\".StartsWith("$own\", [StringComparison]::OrdinalIgnoreCase)) { throw "$from is a place that this script clears. Copy it somewhere else first. Nothing was changed." }
}
# Windows moves the folder of a program that runs, and would leave that one without its parts. It lets nobody write to
# the program itself, though.
foreach ($own in $to, $new, $old) {
    if (-not (Test-Path -LiteralPath $own)) { continue }
    foreach ($program in Get-ChildItem -LiteralPath $own -Recurse -Filter *.exe -File) {
        try { [IO.File]::Open($program.FullName, 'Open', 'ReadWrite', 'None').Dispose() }
        catch { throw "$($program.Name) is running there. Choose ""Quit eXposition"" first. Nothing was changed." }
    }
}
# What an earlier run has left. Nothing else is called that.
foreach ($left in $new, $old) { if (Test-Path -LiteralPath $left) { Remove-Item -LiteralPath $left -Recurse -Force } }
New-Item -ItemType Directory -Path $tools -Force | Out-Null
Copy-Item -LiteralPath $from -Destination $new -Recurse
try { [void](Test-Lemma $new) } catch { Remove-Item -LiteralPath $new -Recurse -Force; throw }

# The one that was there stays whole until the new one is in its place.
if (Test-Path -LiteralPath $to) {
    if (-not (Test-Path -LiteralPath (Join-Path $to 'manifest.json'))) { throw "$to is there and is no Lemma. Nothing was changed." }
    try { Rename-Item -LiteralPath $to -NewName 'lemma.old' }
    catch { Remove-Item -LiteralPath $new -Recurse -Force; throw "$to cannot be moved. Nothing was changed." }
}
try { Rename-Item -LiteralPath $new -NewName 'lemma' }
catch { if (Test-Path -LiteralPath $old) { Rename-Item -LiteralPath $old -NewName 'lemma' }; throw }
if (Test-Path -LiteralPath $old) { Remove-Item -LiteralPath $old -Recurse -Force }
$size = (Get-ChildItem -LiteralPath $to -Recurse -File -Force | Measure-Object Length -Sum)
[pscustomobject]@{ Path = $to; Variant = $known.variant; Revision = $known.revision; Files = $size.Count; Bytes = $size.Sum; Engine = $known.engine }
