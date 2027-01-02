# Makes the portable folder of eXposition for Windows x64: its three programs with the licenses of everything in them, and
# Lemma. Ordinary builds with Cargo use none of this.
[CmdletBinding()]
param(
    # The Lemma that goes along, which is what packaging\windows\host.ps1 of Lemma has made. See lemma.ps1.
    [Parameter(Mandatory)][string]$Lemma,
    # Where Cargo builds, and where the folder goes. Both can be anywhere.
    [string]$TargetDir = 'target',
    [string]$OutDir = 'target\portable',
    # Pack the folder too, if every check passed.
    [switch]$Zip
)

$ErrorActionPreference = 'Stop'

# The archive says so until it is decided how NewCM10-Regular, a font in exposition-typst.exe under the GPL with
# exceptions, may be passed on. THIRD-PARTY-NOTICES.md has more about it.
$review = '-private-review'

# Texts that lie deeper in a crate than its own license, about what else is in it.
$deeper = @(
    @('floem', 'src/keyboard_layout/vscode/LICENSE.txt'),
    @('hayro-cmap', 'assets/LICENSE.txt'),
    @('hayro-font', 'assets/LICENSE_FOXIT'),
    @('hayro-interpret', 'assets/CGATS_LICENSE.txt'),
    @('hayro-jpeg2000', 'assets/LICENSE.txt'),
    @('krilla', 'icc/LICENSE'),
    @('regex-syntax', 'src/unicode_tables/LICENSE-UNICODE'),
    @('tracing-core', 'src/spin/LICENSE'),
    @('typst-assets', 'NOTICE'),
    @('xvc-core', 'assets/fonts/LICENSE-eXposition-Sans.txt'),
    @('xvc-core', 'assets/icons/LICENSE-Lucide.txt')
)

# Crates that come without a text of their license, and where it is instead: in the folder `licenses` beside this file.
# Where there is a choice of licenses, it is the Apache License. A crate that is not here stops the build.
$apache = 'LICENSE-Apache-2.0.txt'
$without = @{
    'accesskit' = "$apache, LICENSE-accesskit-Chromium.txt"
    'alloc-stdlib' = 'LICENSE-alloc-stdlib.txt'
    'clipboard-win' = $null # BSL-1.0 asks for no notice with a program.
    'glidesort' = $apache
    'gpu-alloc' = $apache; 'gpu-alloc-types' = $apache; 'gpu-descriptor' = $apache; 'gpu-descriptor-types' = $apache
    'hexf-parse' = $null # CC0-1.0 asks for nothing.
    'krilla' = "$apache, NOTICE-krilla.txt"; 'krilla-svg' = "$apache, NOTICE-krilla.txt"
    'profiling' = $apache
    'roman-numerals-rs' = $null # Neither 0BSD nor CC0-1.0 asks for anything.
    'spirv' = $apache
    'taffy' = 'LICENSE-taffy.txt'
    'wasmi' = $apache; 'wasmi_collections' = $apache; 'wasmi_core' = $apache; 'wasmi_ir' = $apache
    'wasmparser' = $apache
}
'typst', 'typst-eval', 'typst-html', 'typst-kit', 'typst-layout', 'typst-library', 'typst-pdf', 'typst-realize',
'typst-svg', 'typst-syntax', 'typst-timing', 'typst-utils' | ForEach-Object { $without[$_] = "$apache, NOTICE-typst.txt" }

$target = 'x86_64-pc-windows-msvc'
foreach ($name in 'RUSTFLAGS', 'CARGO_ENCODED_RUSTFLAGS', 'CARGO_TARGET_X86_64_PC_WINDOWS_MSVC_RUSTFLAGS') {
    if ([Environment]::GetEnvironmentVariable($name)) {
        throw "Clear $name first. Cargo would leave out the flags that these programs need, or add others."
    }
}

function Invoke-Cargo {
    # Cargo reports its progress as errors, which Windows PowerShell would stop at when they are written to a file.
    $ErrorActionPreference = 'Continue'
    cargo @args
    if ($LASTEXITCODE) { throw "cargo $($args[0]) failed ($LASTEXITCODE)." }
}

function Invoke-Git {
    $ErrorActionPreference = 'Continue'
    git @args
    if ($LASTEXITCODE) { throw "git $($args[0]) failed ($LASTEXITCODE)." }
}

function Write-Text([string]$File, [string[]]$Lines) {
    [IO.File]::WriteAllText($File, ($Lines -join "`r`n") + "`r`n")
}

$encoding = [Console]::OutputEncoding
[Console]::OutputEncoding = [Text.Encoding]::UTF8
$failed = $null
Push-Location -LiteralPath (Join-Path $PSScriptRoot '..\..')
try {
    $root = (Get-Location).ProviderPath
    $built = [IO.Path]::GetFullPath([IO.Path]::Combine($root, $TargetDir))
    $out = [IO.Path]::GetFullPath([IO.Path]::Combine($root, $OutDir))
    # The desktop and the runtime are built together, and the program for Typst by itself, as the README says. In one go they
    # could get features from each other.
    $programs = [ordered]@{ 'exposition-app' = 'exposition.exe'; 'exposition-lemma' = 'exposition-runtime.exe'; 'exposition-typst' = 'exposition-typst.exe' }

    $lemmas = (Resolve-Path -LiteralPath $Lemma).ProviderPath
    $commit = Invoke-Git rev-parse HEAD
    $isChanged = [bool](Invoke-Git status --porcelain)
    if ($Zip -and $isChanged) { throw 'No archive is made of changes that are not committed.' }
    $meta = Invoke-Cargo metadata --format-version 1 --locked --filter-platform $target
    # Features can differ only in case, which PowerShell does not take. Nothing here needs them.
    $meta = $meta -join '' -replace '"features":\{[^}]*\}', '"features":{}' | ConvertFrom-Json
    $version = ($meta.packages | Where-Object name -EQ 'exposition-app').version

    # What is linked into which program.
    $holds = @{}
    foreach ($package in $programs.Keys) {
        # With the fence for tests, or served to a driver, it would start for nobody.
        $features = Invoke-Cargo tree --locked --package $package --target $target --edges normal --prefix none --format '{p} {f}'
        if ($features -match '^(xvc-base|exposition-workspace) .*\bdisposable\b' -or $features -match '^floem_mcp ') {
            throw "$($programs[$package]) would be built for tests, with the feature `"disposable`" or `"automation`"."
        }
        Invoke-Cargo tree --locked --package $package --target $target --edges 'normal,no-proc-macro' --prefix none --no-dedupe --format '{p}' |
            ForEach-Object { ($_ -split ' ')[0..1] -join ' ' } | Sort-Object -Unique |
            ForEach-Object { $holds[$_] = @($holds[$_]) + $programs[$package] | Where-Object { $_ } }
    }
    $crates = $meta.packages | Where-Object { $_.source -and $holds.ContainsKey("$($_.name) v$($_.version)") } | Sort-Object name, version

    # Rust notes the place of every source for its messages. The folders of whoever runs this stay out of them. The last
    # that fits is taken, so the more exact ones come later. The flags of .cargo\config.toml stay: Cargo joins the two.
    $places = @(, @($HOME, '~'))
    if ($env:RUSTUP_HOME) { $places += , @($env:RUSTUP_HOME, '~\.rustup') }
    if ($env:CARGO_HOME) { $places += , @($env:CARGO_HOME, '~\.cargo') }
    $places += , @($root, 'exposition')
    $places += , @($built, 'exposition\target')
    $flags = foreach ($place in $places) {
        $folder = [IO.Path]::GetFullPath($place[0]).TrimEnd('\')
        if ($folder.Contains("'")) { throw "The name of this folder has a ' in it, which cannot be handed on to Cargo: $folder" }
        "'--remap-path-prefix=$folder=$($place[1])'"
    }
    $build = 'build', '--release', '--locked', '--target', $target, '--target-dir', $built, '--config', "target.$target.rustflags=[$($flags -join ', ')]"
    Invoke-Cargo @build
    Invoke-Cargo @build --package exposition-typst
    if ((Invoke-Git rev-parse HEAD) -ne $commit -or [bool](Invoke-Git status --porcelain) -ne $isChanged) {
        throw 'The source was changed while it was built. Nobody could say which one is in the programs.'
    }

    # A new folder each time. It is called failed until everything is right.
    $made = Join-Path $out ("eXposition-$version-" + (Get-Date -Format 'yyyyMMdd-HHmmss'))
    $failed = "$made-FAILED"
    $portable = Join-Path $failed 'eXposition'
    $licenses = Join-Path $portable 'licenses'
    New-Item -ItemType Directory -Path $licenses | Out-Null

    # The licenses of the crates, each text once.
    $fixed = Get-ChildItem -LiteralPath (Join-Path $PSScriptRoot 'licenses') -File
    $texts = [ordered]@{}
    $unknown = @()
    $list = foreach ($crate in $crates) {
        $name = "$($crate.name) $($crate.version)"
        $folder = Split-Path $crate.manifest_path
        $files = @(Get-ChildItem -LiteralPath $folder -File | Where-Object Name -Match '^(LICEN[CS]E|COPYING|COPYRIGHT|NOTICE|UNLICENSE)')
        $isBare = -not $files
        $files += $deeper | Where-Object { $_[0] -eq $crate.name } | ForEach-Object {
            $file = Join-Path $folder $_[1]
            if (-not (Test-Path -LiteralPath $file)) { throw "$name has no $($_[1]) any more. See where its license went, then change the list in build.ps1." }
            Get-Item -LiteralPath $file
        }
        foreach ($file in $files) {
            $text = ([IO.File]::ReadAllText($file.FullName) -replace '\r?\n', "`r`n").Trim()
            if (-not $texts.Contains($text)) { $texts[$text] = @() }
            if ($texts[$text] -notcontains $name) { $texts[$text] += $name }
        }
        "$name, $($crate.license), $($crate.repository)"
        "    In $($holds["$($crate.name) v$($crate.version)"] -join ', ')"
        if ($isBare) {
            if (-not $without.ContainsKey($crate.name)) { $unknown += "$name ($($crate.license))" }
            elseif ($without[$crate.name]) {
                "    It comes without a text of its license. That is in $($without[$crate.name])."
                $lost = $without[$crate.name] -split ', ' | Where-Object { $fixed.Name -notcontains $_ }
                if ($lost) { throw "packaging\windows\licenses has no $lost, which $name needs." }
            }
            else { '    It comes without a text of its license, which asks for none beside a program.' }
        }
    }
    if ($unknown) { throw "These crates come without a text of their license. Find it, then add them to the list in build.ps1: $($unknown -join '; ')" }
    $gone = $deeper | Where-Object { $crates.name -notcontains $_[0] } | ForEach-Object { $_[0] }
    if ($gone) { throw "Not in the programs any more, so take it out of the list in build.ps1: $($gone -join ', ')" }
    # Each fixed text is that of one version, which its first line names.
    foreach ($file in $fixed) {
        if ((Get-Content -LiteralPath $file.FullName -TotalCount 1) -notmatch '^From (\S+) (\S+), ' -or -not $holds.ContainsKey("$($Matches[1]) v$($Matches[2])")) {
            throw "$($file.Name) is not about a crate and version in the programs. Compare it with what is there now, then change its first line."
        }
    }
    $line = '-' * 80
    Write-Text (Join-Path $licenses 'Rust-crates.txt') @(
        'The three programs of eXposition are built with these Rust crates and the standard library of Rust (MIT OR'
        'Apache-2.0, https://github.com/rust-lang/rust, see Rust-library.html). The source of each is in its repository and'
        'at https://crates.io/crates/NAME/VERSION. That is also where to get the source of those under the Mozilla Public'
        'License, which are unchanged. The texts of their licenses follow.'
        ''
        $list
        foreach ($text in $texts.Keys) { ''; $line; $texts[$text] -join ', '; $line; ''; $text }
    )

    # Everything else that goes in. Nothing is taken because it happens to be there.
    $core = Split-Path ($crates | Where-Object name -EQ 'xvc-core').manifest_path
    $sysroot = rustc --print sysroot
    $files = [ordered]@{
        'README.txt' = Join-Path $PSScriptRoot 'README.txt'
        'THIRD-PARTY-NOTICES.md' = 'THIRD-PARTY-NOTICES.md'
        'licenses\LICENSE-eXposition-Sans.txt' = Join-Path $core 'assets\fonts\LICENSE-eXposition-Sans.txt'
        'licenses\LICENSE-Lucide.txt' = 'crates\exposition-app\assets\icons\LICENSE-Lucide.txt'
        'licenses\LICENSE-Material-Icon-Theme.txt' = 'crates\exposition-app\assets\files\LICENSE-Material-Icon-Theme.txt'
        'licenses\LICENSE-vscode-lean4.txt' = 'crates\exposition-workspace\src\lean\LICENSE-vscode-lean4.txt'
        'licenses\NOTICE-vscode-lean4-changes.md' = 'crates\exposition-workspace\src\lean\ABBREVIATIONS.md'
        'licenses\Rust-library.html' = Join-Path $sysroot 'share\doc\rust\COPYRIGHT-library.html'
    }
    foreach ($file in $fixed) { $files["licenses\$($file.Name)"] = $file.FullName }
    foreach ($program in $programs.Values) { $files[$program] = Join-Path $built "$target\release\$program" }
    foreach ($name in $files.Keys) {
        if (-not (Test-Path -LiteralPath $files[$name] -PathType Leaf)) { throw "This has to go in and is not there: $($files[$name])" }
        Copy-Item -LiteralPath $files[$name] -Destination (Join-Path $portable $name)
    }

    foreach ($program in $programs.Values) {
        $bytes = [Text.Encoding]::GetEncoding(28591).GetString([IO.File]::ReadAllBytes((Join-Path $portable $program)))
        if ($bytes -match 'VCRUNTIME140|api-ms-win-crt') { throw "$program needs the C runtime of Visual Studio. The flags of .cargo\config.toml did not reach it." }
        if ($bytes.Contains('EXPOSITION_TEST_ROOT')) { throw "$program was built for tests." }
    }
    $bytes = $null

    # Lemma comes as it is, with its own notices and the list of its files.
    $engine = & (Join-Path $PSScriptRoot 'lemma.ps1') -From $lemmas -Beside $portable

    $compiler = rustc -vV
    $names = Get-ChildItem -LiteralPath $portable -Recurse -File | ForEach-Object { $_.FullName.Substring($portable.Length + 1) } | Sort-Object
    Write-Text (Join-Path $portable 'MANIFEST.txt') @(
        "eXposition $version for Windows x64, a private test build, not signed"
        "Source: $commit$(if ($isChanged) { ', with changes that are not committed' })"
        "Built:  $(cargo --version), $($compiler[0]), $target"
        "Lemma:  $($engine.Revision), $($engine.Variant), in tools/lemma, built by itself"
        ''
        'SHA-256, bytes, version of the program, file'
        foreach ($name in $names) {
            $item = Get-Item -LiteralPath (Join-Path $portable $name)
            '{0} {1,10} {2,-7} {3}' -f (Get-FileHash -LiteralPath $item.FullName).Hash.ToLowerInvariant(), $item.Length,
                $(if ($programs.Values -contains $name) { $version } else { '-' }), $name.Replace('\', '/')
        }
    )
    # What is in the folder of Lemma was compared with its own list.
    $expected = @($files.Keys) + 'licenses\Rust-crates.txt' | Sort-Object
    if (Compare-Object $expected @($names | Where-Object { $_ -notlike 'tools\lemma\*' })) { throw 'The folder does not hold exactly what is listed in build.ps1.' }

    # The first address is in an example of Typst's own help. Those of the authors of styles for citations are in the
    # styles, so in exposition-typst.exe as well. Their names are in the folder `licenses`.
    $styles = Join-Path (Split-Path ($crates | Where-Object name -EQ 'hayagriva').manifest_path) 'archive'
    $findings = & (Join-Path $PSScriptRoot 'scan.ps1') -Path $portable -Folder $root, $built, $sysroot -Known 'hello@typst.app' -KnownIn $styles
    # Python names those who wrote it and the computer that it was built on, and that is not this one. Everything else may
    # not be in the folder of Lemma either.
    $isOfOthers = { $_.File -match '^(\(name\) )?tools\\lemma\\' -and $_.Kind -in 'mail address', 'mail address of an author', 'folder of a user' }
    "$(@($findings | Where-Object $isOfOthers).Count) addresses and folders of others in tools\lemma are not shown." | Write-Host
    $findings = $findings | Where-Object { -not (& $isOfOthers) }
    $findings | Format-Table -AutoSize | Out-String -Width 200 | Write-Host
    if ($findings | Where-Object Result -EQ 'FAILS') { throw 'The folder names something of this computer. See above.' }

    Rename-Item -LiteralPath $failed -NewName (Split-Path -Leaf $made)
    $failed = $null
    $portable = Join-Path $made 'eXposition'

    if ($Zip) {
        Add-Type -AssemblyName System.IO.Compression, System.IO.Compression.FileSystem
        $archive = Join-Path $made "eXposition-$version$review-windows-x64.zip"
        $pack = [IO.Compression.ZipFile]::Open($archive, 'Create')
        try {
            foreach ($name in @($names) + 'MANIFEST.txt') {
                # With slashes, which Windows PowerShell would not write by itself.
                [void][IO.Compression.ZipFileExtensions]::CreateEntryFromFile($pack, (Join-Path $portable $name), "eXposition/$($name.Replace('\', '/'))", 'Optimal')
            }
        }
        finally { $pack.Dispose() }
        Get-Item -LiteralPath $archive | ForEach-Object {
            [pscustomobject]@{ Path = $_.FullName; Bytes = $_.Length; SHA256 = (Get-FileHash -LiteralPath $_.FullName).Hash }
        } | Format-List
    }
    Get-Content -LiteralPath (Join-Path $portable 'MANIFEST.txt')
    "`r`n$portable"
}
catch {
    if ($failed -and (Test-Path -LiteralPath $failed)) { Write-Warning "What there is of it is in $failed. Do not pass it on." }
    throw
}
finally {
    Pop-Location
    [Console]::OutputEncoding = $encoding
}
