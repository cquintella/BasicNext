<#
.SYNOPSIS
    Basic Next installer for Windows.

.DESCRIPTION
    Installs the bni.exe (interpreter), bnc.exe (compiler) and bnr.exe (REPL)
    binaries plus the
    runtime files they discover
    (stdlib .bn modules, diagnostics catalog, and native runtime lib) under a prefix:

        <Prefix>\bin\bni.exe
        <Prefix>\bin\bnc.exe
        <Prefix>\bin\bnr.exe                    interactive REPL (a release from
                                                  0.6.10 ships it; 0.6.9 builds it
                                                  from source when cargo exists)
        <Prefix>\lib\bn_rt.lib                    native runtime for `bnc`
        <Prefix>\share\bn\modules\bn\*.bn         standard library modules
        <Prefix>\share\bn\diagnostics\en-US\*.ftl diagnostics catalog (optional;
                                                  an identical catalog is embedded)
        <Prefix>\share\bn\licenses\*.txt           licenses of the packages inside them
        <Prefix>\share\bn\include\bn_abi.h         C header for native libraries

    With the standard libraries (BNMath, BNWeb and the others), which have
    releases of their own:

        <Prefix>\share\bn\modules\bn\             their modules
        <Prefix>\share\bn\lib\                    static archives, for `bnc`
        <Prefix>\lib\windows-x86_64\              shared objects, for `bni` and
                                                  `bnc --dynamic-libraries`

    bni finds modules\bn and the catalog by walking upward from its own location,
    and finds bn_rt.lib next to the binary, in <Prefix>\, or in <Prefix>\lib\
    (override with BN_RT_LIB). Do not point BN_RT_LIB at a source-tree
    target\ directory for a normal install. The prefix's bin directory is
    added to the current user's PATH.

    After a successful install the script also writes, under the invoking
    user's profile (override with BN_STATE_DIR):

        %USERPROFILE%\.basicnext\install.log      append-only log of operations
        %USERPROFILE%\.basicnext\uninstall.ps1    removes the files this run installed
        %USERPROFILE%\.basicnext\install.manifest the prefix and files of this install; a
                                                  later install to the same prefix removes
                                                  them first, so nothing an older release
                                                  shipped stays behind

.PARAMETER Prefix
    Install root. Default: $env:LOCALAPPDATA\Programs\BasicNext (no admin needed).

.PARAMETER NoBuild
    Install already-built target\release binaries instead of rebuilding.

.PARAMETER WithBnstd
    Install the standard libraries without asking. --with-bnstd does the same.

.PARAMETER WithoutBnstd
    Install the language only, without asking. --without-bnstd does the same.

    Without either the script asks, and the default is yes; without a console
    it installs the language only. The package of the libraries is checked
    before it is installed: its SHA-256, its list of files and the version of
    Basic Next it needs. When a check fails, nothing of the libraries is
    installed, the script says why, and the language is installed; with
    -WithBnstd the script then ends with status 1. $env:BNSTD_VERSION selects a
    release (the latest by default) and $env:BNSTD_RELEASE_BASE another place
    for its files, a directory or a URL.

.PARAMETER NoPathUpdate
    Do not add the installed bin directory to the current user's PATH.

    Outside a checkout the script bootstraps itself: it resolves the latest
    release (or $env:BN_VERSION, e.g. v0.6.1), downloads the prebuilt
    Windows x86_64 bni, bnc and bn_rt.lib verified against the release's
    SHA256SUMS, and the tag's source archive for the modules and catalog.

    bnc links native programs with clang: install LLVM and put clang on
    PATH to use bnc. bni does not need it.

.EXAMPLE
    Invoke-WebRequest -UseBasicParsing -Uri https://raw.githubusercontent.com/cquintella/BasicNext/main/scripts/install.ps1 -OutFile install.ps1
    (Get-FileHash install.ps1 -Algorithm SHA256).Hash.ToLowerInvariant()  # compare with README.md
    powershell -ExecutionPolicy Bypass -File .\install.ps1

.EXAMPLE
    powershell -ExecutionPolicy Bypass -File scripts\install.ps1 -Prefix C:\Tools\BasicNext

.EXAMPLE
    powershell -ExecutionPolicy Bypass -File scripts\install.ps1 -Prefix C:\Tools\BasicNext -WithBnstd
#>
param(
    [string]$Prefix = $(if ($env:BN_PREFIX) { $env:BN_PREFIX } elseif ($env:PREFIX) { $env:PREFIX } else { "$env:LOCALAPPDATA\Programs\BasicNext" }),
    [switch]$NoBuild = [bool]($env:BN_NO_BUILD -eq '1' -or $env:NO_BUILD -eq '1'),
    [switch]$NoPathUpdate = [bool]($env:BN_NO_PATH_UPDATE -eq '1'),
    [switch]$WithBnstd,
    [switch]$WithoutBnstd,
    [Parameter(ValueFromRemainingArguments = $true)][string[]]$Options = @()
)
$ErrorActionPreference = 'Stop'
# The spelling of install.sh.
foreach ($option in $Options) {
    switch ($option) {
        '--with-bnstd' { $WithBnstd = $true }
        '--without-bnstd' { $WithoutBnstd = $true }
        default { throw "unknown argument '$option'" }
    }
}
if ($WithBnstd -and $WithoutBnstd) { throw 'choose one of -WithBnstd and -WithoutBnstd' }
$BnstdRepo = 'cquintella/bnstd'
# The record of the libraries' package: its version, the version of Basic Next
# it was built with and its files.
$BnstdRecord = 'share/bn/bnstd.release'
$BnstdTarget = 'windows-x86_64'
# Windows PowerShell 5.1 renders a progress bar per downloaded chunk, which
# makes Invoke-WebRequest very slow on multi-megabyte assets.
$ProgressPreference = 'SilentlyContinue'
# Windows PowerShell 5.1 may default to TLS 1.0/1.1, which GitHub refuses.
[Net.ServicePointManager]::SecurityProtocol =
    [Net.ServicePointManager]::SecurityProtocol -bor [Net.SecurityProtocolType]::Tls12

$BnStateDir = if ($env:BN_STATE_DIR) { $env:BN_STATE_DIR } else { Join-Path $env:USERPROFILE '.basicnext' }
$InstallLog = Join-Path $BnStateDir 'install.log'
$UninstallScript = Join-Path $BnStateDir 'uninstall.ps1'
$InstalledManifest = Join-Path $BnStateDir 'install.manifest'
$script:Manifest = New-Object System.Collections.Generic.List[string]
New-Item -ItemType Directory -Force -Path $BnStateDir | Out-Null
@(
    "===== Basic Next install $(Get-Date -Format 'yyyy-MM-dd HH:mm:ss zzz') ====="
    "user=$env:USERNAME host=$env:COMPUTERNAME"
    "Prefix=$Prefix BnStateDir=$BnStateDir NoBuild=$NoBuild"
) | Add-Content -Path $InstallLog

function Write-Log([string]$Message) {
    Write-Host $Message
    Add-Content -Path $InstallLog -Value $Message
}

function Record-Installed([string]$Path) {
    [void]$script:Manifest.Add($Path)
    Add-Content -Path $InstallLog -Value "    installed: $Path"
}

# The prefix as one comparable form: absolute, without a trailing separator.
function Get-PrefixKey([string]$Path) {
    return [System.IO.Path]::GetFullPath($Path).TrimEnd('\', '/')
}

# The prefix and files of the previous install recorded under BnStateDir:
# from install.manifest ("prefix<TAB>DIR", then one path per line), or, for an
# install made before the manifest existed, from its uninstall.ps1 (the
# "Prefix=" header line and one Remove-Item line per file).
function Get-PreviousInstall {
    if (Test-Path -LiteralPath $InstalledManifest -PathType Leaf) {
        $recorded = @(Get-Content -LiteralPath $InstalledManifest)
        if ($recorded.Count -eq 0 -or -not $recorded[0].StartsWith("prefix`t")) { return $null }
        return @{ Prefix = $recorded[0].Substring(7); Files = @($recorded | Select-Object -Skip 1) }
    }
    if (Test-Path -LiteralPath $UninstallScript -PathType Leaf) {
        $script = @(Get-Content -LiteralPath $UninstallScript)
        $header = $script | Where-Object { $_ -like '# Removes only the files recorded for Prefix=*' } | Select-Object -First 1
        if (-not $header) { return $null }
        $files = foreach ($line in $script) {
            if ($line -match "^if \(Test-Path -LiteralPath '(.*)'\) \{ Remove-Item") { $Matches[1].Replace("''", "'") }
        }
        return @{ Prefix = $header.Substring($header.IndexOf('=') + 1); Files = @($files) }
    }
    return $null
}

# A reinstall removes what the previous install of this prefix wrote, so a
# file a newer release no longer ships (a module) does not stay behind and
# shadow the new one. Only paths below the prefix are touched. The uninstall
# script of an install under another prefix is kept, renamed.
function Remove-PreviousInstall {
    $previous = Get-PreviousInstall
    if ($null -eq $previous -or [string]::IsNullOrEmpty($previous.Prefix)) { return }
    $here = Get-PrefixKey $Prefix
    if (-not [string]::Equals((Get-PrefixKey $previous.Prefix), $here, [StringComparison]::OrdinalIgnoreCase)) {
        if (Test-Path -LiteralPath $UninstallScript -PathType Leaf) {
            $kept = Join-Path $BnStateDir ("uninstall-{0}.ps1" -f (Get-Date -Format 'yyyyMMddHHmmss'))
            Move-Item -LiteralPath $UninstallScript -Destination $kept
            Write-Log "note: the install under $($previous.Prefix) keeps its uninstall script: $kept"
        }
        Remove-Item -LiteralPath $InstalledManifest -Force -ErrorAction SilentlyContinue
        return
    }
    $removed = 0
    foreach ($path in $previous.Files) {
        if ([string]::IsNullOrEmpty($path)) { continue }
        # A recorded path is compared as text: one with a `.` or `..` component
        # could name a file outside the prefix, so it is never removed.
        if ($path -match '(^|[\\/])\.{1,2}([\\/]|$)') { continue }
        # In the form of the prefix: Windows knows a folder by a short name too.
        if (-not (Get-PrefixKey $path).StartsWith("$here\", [StringComparison]::OrdinalIgnoreCase)) { continue }
        if (Test-Path -LiteralPath $path -PathType Leaf) {
            Remove-Item -LiteralPath $path -Force
            Add-Content -Path $InstallLog -Value "    removed (previous install): $path"
            $removed++
        }
    }
    if ($removed -gt 0) { Write-Log "==> Removed $removed files of the previous install under $Prefix" }
}

function Assert-ReleaseAsset(
    [string]$ChecksumsPath,
    [string]$AssetPath,
    [string]$AssetName = ''
) {
    if ([string]::IsNullOrEmpty($AssetName)) {
        $AssetName = Split-Path $AssetPath -Leaf
    }
    $pattern = '\s' + [regex]::Escape($AssetName) + '$'
    $checksumLine = Get-Content $ChecksumsPath | Where-Object { $_ -match $pattern } | Select-Object -First 1
    if (-not $checksumLine) {
        Write-Log "    verify ${AssetName}: SHA-256 FAILED (absent from SHA256SUMS)"
        throw "$AssetName is absent from SHA256SUMS"
    }
    $expected = ($checksumLine -split '\s+')[0].ToLowerInvariant()
    $actual = (Get-FileHash $AssetPath -Algorithm SHA256).Hash.ToLowerInvariant()
    if ($actual -ne $expected) {
        Write-Log "    verify ${AssetName}: SHA-256 FAILED (expected $expected, got $actual)"
        throw "SHA-256 mismatch for $AssetName (expected $expected, got $actual)"
    }
    Write-Log "    verify ${AssetName}: SHA-256 OK ($actual)"
}

function Receive-ReleaseAsset(
    [string]$Base,
    [string]$AssetName,
    [string]$Destination
) {
    if (Test-Path -LiteralPath $Base -PathType Container) {
        Copy-Item (Join-Path $Base $AssetName) $Destination
        return
    }

    $Uri = "$($Base.TrimEnd('/'))/$AssetName"
    Invoke-WebRequest -UseBasicParsing -Uri $Uri -OutFile $Destination
}

# Whether to install the libraries when no option says it.
function Read-BnstdAnswer {
    if ([Console]::IsInputRedirected -or -not [Environment]::UserInteractive) {
        Write-Log 'note: no console to ask on; the standard libraries are not installed (use -WithBnstd)'
        return $false
    }
    while ($true) {
        $answer = Read-Host 'Install the standard libraries (BNMath, BNString, BNWeb, ...)? [Y/n]'
        if ($answer -match '^\s*(y|yes)?\s*$') { return $true }
        if ($answer -match '^\s*(n|no)\s*$') { return $false }
        Write-Host 'Please answer y or n.'
    }
}

# Whether a package built with version $Wanted fits the version $Have: the same
# MAJOR.MINOR, and no older PATCH.
function Test-BnstdFits([string]$Wanted, [string]$Have) {
    $number = '^\d+\.\d+\.\d+$'
    if ($Wanted -notmatch $number -or $Have -notmatch $number) { return $false }
    $need = [version]$Wanted
    $got = [version]$Have
    return $need.Major -eq $got.Major -and $need.Minor -eq $got.Minor -and $got.Build -ge $need.Build
}

# Downloads the package of the libraries into $Directory, checks it for the
# interpreter $Interpreter and returns its files. Throws why when it may not be
# installed.
function Get-BnstdPackage([string]$Directory, [string]$Interpreter) {
    if ($env:PROCESSOR_ARCHITECTURE -notin @('AMD64', 'x86_64')) {
        throw "there is no package for architecture '$env:PROCESSOR_ARCHITECTURE'"
    }
    $asset = "bnstd-$BnstdTarget.tar.gz"
    $base = if ($env:BNSTD_RELEASE_BASE) {
        $env:BNSTD_RELEASE_BASE
    } elseif ($env:BNSTD_VERSION) {
        "https://github.com/$BnstdRepo/releases/download/$($env:BNSTD_VERSION)"
    } else {
        "https://github.com/$BnstdRepo/releases/latest/download"
    }
    $files = Join-Path $Directory 'files'
    New-Item -ItemType Directory -Force -Path $files | Out-Null
    $sums = Join-Path $Directory 'SHA256SUMS'
    $archive = Join-Path $Directory $asset
    foreach ($item in @(@('SHA256SUMS', $sums), @($asset, $archive))) {
        try { Receive-ReleaseAsset $base $item[0] $item[1] } catch { throw "no $($item[0]) at $base" }
    }
    Assert-ReleaseAsset $sums $archive $asset
    # The tar of Windows by its path: another in PATH reads `C:` as a host.
    $tar = Join-Path $env:SystemRoot 'System32\tar.exe'
    if (-not (Test-Path -LiteralPath $tar -PathType Leaf)) { throw "$tar is needed to unpack $asset" }
    # Before it is unpacked: a link could lead the unpacking, or the removal of
    # the temporary folder, to files outside it.
    $names = @(& $tar -tzf $archive)
    $kinds = @(& $tar -tvzf $archive)
    if ($LASTEXITCODE -ne 0 -or $names.Count -ne $kinds.Count) { throw "$asset cannot be unpacked" }
    for ($i = 0; $i -lt $names.Count; $i++) {
        if ($kinds[$i] -cnotmatch '^[-d]' -or $kinds[$i] -cmatch ' link to ') {
            throw "$asset holds an unexpected file: $($names[$i])"
        }
    }
    & $tar -xzf $archive -C $files
    if ($LASTEXITCODE -ne 0) { throw "$asset cannot be unpacked" }
    # Only what the record lists is installed: plain files in the places of the
    # libraries, never a module of the language. A package with any other file is
    # refused.
    $record = Join-Path $files $BnstdRecord
    if (-not (Test-Path -LiteralPath $record -PathType Leaf)) { throw "$asset has no $BnstdRecord" }
    $fields = @(Get-Content -LiteralPath $record | ForEach-Object { , ($_ -split "`t", 2) })
    $listed = @($fields | Where-Object { $_[0] -ceq 'file' } | ForEach-Object { $_[1] })
    $root = (Get-Item -LiteralPath $files).FullName
    $entries = @(Get-ChildItem -LiteralPath $files -Recurse -Force)
    if ($entries | Where-Object { $_.Attributes -band [IO.FileAttributes]::ReparsePoint }) {
        throw "$asset holds a link"
    }
    $found = @($entries | Where-Object { -not $_.PSIsContainer } |
        ForEach-Object { $_.FullName.Substring($root.Length + 1).Replace('\', '/') } |
        Where-Object { $_ -cne $BnstdRecord })
    if (Compare-Object -CaseSensitive $listed $found) { throw "the files of $asset differ from its list" }
    $places = "^(share/bn/modules/bn|share/bn/lib|lib/$BnstdTarget)/[A-Za-z0-9_]+\.(bn|binding|lib|dll)$"
    $places = "$places|^share/bn/licenses/[A-Za-z0-9_-]+\.txt$"
    foreach ($path in $listed) {
        $own = Join-Path $repoRoot ('modules\bn\' + [IO.Path]::GetFileNameWithoutExtension($path))
        if ($path -cnotmatch $places -or (Test-Path -LiteralPath "$own.bn") -or
            (Test-Path -LiteralPath "$own.binding") -or
            (Test-Path -LiteralPath (Join-Path $repoRoot $path))) {
            throw "$asset holds an unexpected file: $path"
        }
    }
    $wanted = [string]($fields | Where-Object { $_[0] -ceq 'core' } | ForEach-Object { $_[1] } | Select-Object -First 1)
    $have = ([string](& $Interpreter --version | Select-Object -First 1) -split ' ')[1]
    if (-not (Test-BnstdFits $wanted $have)) {
        throw "the package was built with Basic Next $wanted and does not fit $have"
    }
    $version = [string]($fields | Where-Object { $_[0] -ceq 'version' } | ForEach-Object { $_[1] } | Select-Object -First 1)
    return @{ Root = $root; Version = $version; Files = $listed + $BnstdRecord }
}

# Installs what Get-BnstdPackage returned.
function Install-BnstdPackage($Package) {
    foreach ($path in $Package.Files) {
        $relative = $path.Replace('/', '\')
        $dest = Join-Path $Prefix $relative
        New-Item -ItemType Directory -Force -Path (Split-Path $dest -Parent) | Out-Null
        Copy-Item -LiteralPath (Join-Path $Package.Root $relative) $dest -Force
        Record-Installed $dest
    }
    Write-Log "    standard libraries $($Package.Version): $($Package.Files.Count) files"
}

$InitialLocation = Get-Location
$BnstdDir = $null
$BnstdRefused = $null
$BootstrapDir = $null
try {
$InstallBnstd = [bool]$WithBnstd
if (-not $WithBnstd -and -not $WithoutBnstd) { $InstallBnstd = Read-BnstdAnswer }
# A checkout is scripts\install.ps1 next to ..\Cargo.toml. Anything else
# (a downloaded copy, or no script path at all) bootstraps from a release.
$repoRoot = $null
if ($PSScriptRoot) {
    $candidate = Split-Path -Parent $PSScriptRoot
    if (Test-Path (Join-Path $candidate 'Cargo.toml')) { $repoRoot = $candidate }
}
if (-not $repoRoot) {
    $Tag = $env:BN_VERSION
    if ([string]::IsNullOrEmpty($Tag)) {
        try {
            $Latest = Invoke-RestMethod -UseBasicParsing `
                -Uri 'https://api.github.com/repos/cquintella/BasicNext/releases/latest'
            $Tag = [string]$Latest.tag_name
        } catch {
            # Fallback if unauthenticated GitHub API rate-limited (HTTP 403)
            try {
                $req = [System.Net.HttpWebRequest]::Create('https://github.com/cquintella/BasicNext/releases/latest')
                $req.AllowAutoRedirect = $false
                $resp = $req.GetResponse()
                $loc = $resp.GetResponseHeader('Location')
                $resp.Close()
                if ($loc -match '/releases/tag/([^/]+)$') {
                    $Tag = $matches[1]
                }
            } catch {}
        }
        if ([string]::IsNullOrEmpty($Tag)) {
            throw 'could not resolve the latest Basic Next release'
        }
    }
    if ($env:PROCESSOR_ARCHITECTURE -notin @('AMD64', 'x86_64')) {
        throw "no verified prebuilt Windows asset for architecture '$env:PROCESSOR_ARCHITECTURE'"
    }

    $BootstrapDir = Join-Path ([System.IO.Path]::GetTempPath()) ("basicnext-install-" + [System.Guid]::NewGuid().ToString('N'))
    New-Item -ItemType Directory -Force -Path $BootstrapDir | Out-Null
    $Base = if ($env:BN_RELEASE_BASE) {
        $env:BN_RELEASE_BASE
    } else {
        "https://github.com/cquintella/BasicNext/releases/download/$Tag"
    }
    $Checksums = Join-Path $BootstrapDir 'SHA256SUMS'
    Receive-ReleaseAsset $Base 'SHA256SUMS' $Checksums

    # Modules and the diagnostics catalog come from GitHub's archive of the
    # tag, as in install.sh; SHA256SUMS covers the executables, not this zip.
    $SourceUri = if ($env:BN_SOURCE_ZIP) {
        $env:BN_SOURCE_ZIP
    } else {
        "https://github.com/cquintella/BasicNext/archive/refs/tags/$Tag.zip"
    }
    $SourceArchive = Join-Path $BootstrapDir 'source.zip'
    Write-Log "==> Basic Next $Tag"
    Write-Log "    downloaded SHA256SUMS for $Tag"
    Write-Log "==> Downloading source archive (modules, catalog)"
    if (Test-Path -LiteralPath $SourceUri -PathType Leaf) {
        Copy-Item -LiteralPath $SourceUri $SourceArchive
    } else {
        Invoke-WebRequest -UseBasicParsing -Uri $SourceUri -OutFile $SourceArchive
    }
    $NamedZip = "BasicNext-$Tag.zip"
    $TagZip = "$Tag.zip"
    if (Get-Content $Checksums | Where-Object { $_ -match ('\s' + [regex]::Escape($NamedZip) + '$') }) {
        Assert-ReleaseAsset $Checksums $SourceArchive $NamedZip
    } elseif (Get-Content $Checksums | Where-Object { $_ -match ('\s' + [regex]::Escape($TagZip) + '$') }) {
        Assert-ReleaseAsset $Checksums $SourceArchive $TagZip
    } else {
        $srcActual = (Get-FileHash $SourceArchive -Algorithm SHA256).Hash.ToLowerInvariant()
        Write-Log "    source archive ($TagZip): SHA-256 $srcActual (GitHub tag archive; not listed in SHA256SUMS)"
    }
    Write-Log "==> Downloading and verifying prebuilt packages for windows-x86_64"

    foreach ($AssetName in @(
            'bni-windows-x86_64.exe',
            'bnc-windows-x86_64.exe',
            'bn_rt-windows-x86_64.lib'
        )) {
        $AssetPath = Join-Path $BootstrapDir $AssetName
        Receive-ReleaseAsset $Base $AssetName $AssetPath
        Assert-ReleaseAsset $Checksums $AssetPath $AssetName
    }

    Expand-Archive -LiteralPath $SourceArchive -DestinationPath $BootstrapDir -Force
    $SourceRoot = Get-ChildItem $BootstrapDir -Directory |
        Where-Object { Test-Path (Join-Path $_.FullName 'Cargo.toml') } |
        Select-Object -First 1
    if (-not $SourceRoot) { throw 'unexpected source payload layout' }
    $repoRoot = $SourceRoot.FullName

    $TargetRelease = Join-Path $repoRoot 'target\release'
    New-Item -ItemType Directory -Force -Path $TargetRelease | Out-Null
    Copy-Item (Join-Path $BootstrapDir 'bni-windows-x86_64.exe') (Join-Path $TargetRelease 'bni.exe')
    Copy-Item (Join-Path $BootstrapDir 'bnc-windows-x86_64.exe') (Join-Path $TargetRelease 'bnc.exe')
    Copy-Item (Join-Path $BootstrapDir 'bn_rt-windows-x86_64.lib') (Join-Path $TargetRelease 'bn_rt.lib')
    # The REPL ships as an asset from 0.6.10; an older tag that has the bnr
    # crate (0.6.9) builds it from the tag's source when cargo exists.
    $BnrAsset = 'bnr-windows-x86_64.exe'
    if (Get-Content $Checksums | Where-Object { $_ -match ('\s' + [regex]::Escape($BnrAsset) + '$') }) {
        $BnrPath = Join-Path $BootstrapDir $BnrAsset
        Receive-ReleaseAsset $Base $BnrAsset $BnrPath
        Assert-ReleaseAsset $Checksums $BnrPath $BnrAsset
        Copy-Item $BnrPath (Join-Path $TargetRelease 'bnr.exe')
    } elseif ((Test-Path (Join-Path $repoRoot 'crates\bnr')) -and (Get-Command cargo -ErrorAction SilentlyContinue)) {
        Write-Log "    no bnr asset in ${Tag}: building the REPL from its source (cargo build --release --locked -p bnr)"
        Push-Location $repoRoot
        try {
            cargo build --release --locked -p bnr
            if ($LASTEXITCODE -ne 0) { Write-Log '    warning: building bnr failed; installing without bnr' }
        } finally {
            Pop-Location
        }
    } else {
        Write-Log "    note: no bnr asset in $Tag and no cargo (or no REPL in this tag); installing without bnr"
    }
    Write-Log "    all downloaded release packages verified against SHA256SUMS"
    $NoBuild = $true
}
Set-Location $repoRoot

if (-not $NoBuild) {
    if (-not (Get-Command cargo -ErrorAction SilentlyContinue)) {
        throw "cargo (Rust 1.97+) is required to build; pass -NoBuild to install prebuilt binaries."
    }
    Write-Log "==> Building release binaries (cargo build --release --workspace --bins)"
    cargo build --release --workspace --bins
    if ($LASTEXITCODE -ne 0) { throw "cargo build failed" }
    Write-Log "==> Building native runtime (cargo build -p bn_rt --release)"
    cargo build -p bn_rt --release
    if ($LASTEXITCODE -ne 0) { throw "cargo build -p bn_rt failed" }
}

$bniBin = Join-Path $repoRoot 'target\release\bni.exe'
$bncBin = Join-Path $repoRoot 'target\release\bnc.exe'
$bnrBin = Join-Path $repoRoot 'target\release\bnr.exe'
$bnRtLib = Join-Path $repoRoot 'target\release\bn_rt.lib'
foreach ($bin in @($bniBin, $bncBin)) {
    if (-not (Test-Path $bin)) { throw "missing binary '$bin' (build first, or drop -NoBuild)" }
}
if (-not (Test-Path $bnRtLib)) {
    if (Get-Command cargo -ErrorAction SilentlyContinue) {
        Write-Log "==> bn_rt.lib missing; building cargo -p bn_rt --release"
        cargo build -p bn_rt --release
        if ($LASTEXITCODE -ne 0) { throw "cargo build -p bn_rt failed" }
    }
}
if (-not (Test-Path $bnRtLib)) {
    throw "missing '$bnRtLib' (needed for bnc). Build with cargo -p bn_rt --release."
}

# The package of the libraries is checked before anything is installed.
$BnstdPackage = $null
if ($InstallBnstd) {
    Write-Log '==> Checking the package of the standard libraries'
    $BnstdDir = Join-Path ([System.IO.Path]::GetTempPath()) ("bnstd-install-" + [System.Guid]::NewGuid().ToString('N'))
    try {
        $BnstdPackage = Get-BnstdPackage $BnstdDir $bniBin
    } catch {
        $BnstdRefused = $_.Exception.Message
        Write-Log "warning: the standard libraries are not installed: $BnstdRefused"
    }
}

$binDir  = Join-Path $Prefix 'bin'
$libDir  = Join-Path $Prefix 'lib'
$modDir  = Join-Path $Prefix 'share\bn\modules\bn'
$diagDir = Join-Path $Prefix 'share\bn\diagnostics'

Write-Log "==> Installing to $Prefix"
Remove-PreviousInstall
foreach ($dir in @($binDir, $libDir, $modDir, $diagDir)) {
    New-Item -ItemType Directory -Force -Path $dir | Out-Null
}
Add-Content -Path $InstallLog -Value "    ensured dirs: $binDir $libDir $modDir $diagDir"

$bniDest = Join-Path $binDir 'bni.exe'
$bncDest = Join-Path $binDir 'bnc.exe'
$rtDest = Join-Path $libDir 'bn_rt.lib'
Copy-Item $bniBin $bniDest -Force; Record-Installed $bniDest
Copy-Item $bncBin $bncDest -Force; Record-Installed $bncDest
$bnrDest = Join-Path $binDir 'bnr.exe'
if (Test-Path $bnrBin) {
    Copy-Item $bnrBin $bnrDest -Force; Record-Installed $bnrDest
}
Copy-Item $bnRtLib $rtDest -Force; Record-Installed $rtDest

$moduleSource = Join-Path $repoRoot 'modules\bn'
if (Test-Path -LiteralPath $moduleSource -PathType Container) {
    Get-ChildItem -LiteralPath $moduleSource -Filter '*.bn' -File | ForEach-Object {
        $dest = Join-Path $modDir $_.Name
        Copy-Item $_.FullName $dest -Force
        Record-Installed $dest
    }
}

$diagSrc = Join-Path $repoRoot 'share\bn\diagnostics'
Get-ChildItem $diagSrc -Recurse -File -ErrorAction SilentlyContinue | ForEach-Object {
    $rel = $_.FullName.Substring($diagSrc.Length).TrimStart('\')
    $dest = Join-Path $diagDir $rel
    New-Item -ItemType Directory -Force -Path (Split-Path $dest -Parent) | Out-Null
    Copy-Item $_.FullName $dest -Force
    Record-Installed $dest
}

# The licenses of the packages whose code the programs contain.
$licenseDir = Join-Path $Prefix 'share\bn\licenses'
Get-ChildItem (Join-Path $repoRoot 'share\bn\licenses') -Filter '*.txt' -File -ErrorAction SilentlyContinue | ForEach-Object {
    New-Item -ItemType Directory -Force -Path $licenseDir | Out-Null
    $dest = Join-Path $licenseDir $_.Name
    Copy-Item $_.FullName $dest -Force
    Record-Installed $dest
}

# The C header that native libraries are built with.
$header = Join-Path $repoRoot 'share\bn\include\bn_abi.h'
if (Test-Path -LiteralPath $header -PathType Leaf) {
    $includeDir = Join-Path $Prefix 'share\bn\include'
    New-Item -ItemType Directory -Force -Path $includeDir | Out-Null
    $dest = Join-Path $includeDir 'bn_abi.h'
    Copy-Item $header $dest -Force
    Record-Installed $dest
}

if ($BnstdPackage) { Install-BnstdPackage $BnstdPackage }

Write-Log "==> Installed:"
Write-Log "    $bniDest, $bncDest"
if (Test-Path $bnrDest) { Write-Log "    $bnrDest" }
Write-Log "    $rtDest"
Write-Log "    $modDir\, $diagDir\"

# A module this install did not write (left by an install whose record is
# lost) is found before the core's own names and can break IMPORT.
$installedNow = New-Object 'System.Collections.Generic.HashSet[string]' ([StringComparer]::OrdinalIgnoreCase)
foreach ($p in $script:Manifest) { [void]$installedNow.Add([System.IO.Path]::GetFullPath($p)) }
Get-ChildItem -LiteralPath $modDir -Filter '*.bn' -File -ErrorAction SilentlyContinue | ForEach-Object {
    if (-not $installedNow.Contains([System.IO.Path]::GetFullPath($_.FullName))) {
        Write-Log "warning: $($_.FullName) was not installed by this run; remove it if an older Basic Next install left it"
    }
}

# Add the bin directory to the user's PATH (idempotent).
if (-not $NoPathUpdate) {
    $userPath = [Environment]::GetEnvironmentVariable('Path', 'User')
    if (($userPath -split ';') -notcontains $binDir) {
        $newPath = if ([string]::IsNullOrEmpty($userPath)) { $binDir } else { "$userPath;$binDir" }
        [Environment]::SetEnvironmentVariable('Path', $newPath, 'User')
        Write-Log "==> Added $binDir to your user PATH (restart the shell to pick it up)."
    }
}

# Verify against the installed copy, from a clean working directory.
Write-Log "==> Verifying"
& (Join-Path $binDir 'bni.exe') --version
& (Join-Path $binDir 'bnc.exe') --version
if (Test-Path $bnrDest) { & $bnrDest --version }
$tmp = Join-Path ([System.IO.Path]::GetTempPath()) ("bn-check-" + [System.Guid]::NewGuid().ToString('N'))
New-Item -ItemType Directory -Force -Path $tmp | Out-Null
$check = Join-Path $tmp 'check.bn'
"FUNCTION Start() AS VOID`nPRINT 3 + 4`nEND FUNCTION" | Set-Content -NoNewline -Path $check
Push-Location $tmp
try {
    $out = (& (Join-Path $binDir 'bni.exe') run check.bn) 2>&1
    if ("$out".Trim() -eq '7') {
        Write-Log "    core execution OK (3 + 4 = 7)"
    } else {
        Write-Warning "core execution check did not return the expected value; output was: $out"
        Add-Content -Path $InstallLog -Value "    warning: core execution check output: $out"
    }
} finally {
    Pop-Location
    Remove-Item -Recurse -Force $tmp
}

# --- uninstall script for this install (user profile) -------------------------
$nl = [Environment]::NewLine
$lines = New-Object System.Collections.Generic.List[string]
[void]$lines.Add("# Generated by Basic Next install.ps1 on $(Get-Date -Format 'yyyy-MM-dd HH:mm:ss zzz')")
[void]$lines.Add("# Removes only the files recorded for Prefix=$Prefix")
[void]$lines.Add("# Matching install log: $InstallLog")
[void]$lines.Add('$ErrorActionPreference = ''Stop''')
[void]$lines.Add("Write-Host '==> Uninstalling Basic Next files under $Prefix'")
for ($i = $script:Manifest.Count - 1; $i -ge 0; $i--) {
    $p = $script:Manifest[$i]
    $q = $p.Replace("'", "''")
    [void]$lines.Add("if (Test-Path -LiteralPath '$q') { Remove-Item -LiteralPath '$q' -Force; Write-Host '    removed $q' }")
}
foreach ($d in @(
        $modDir,
        (Join-Path $Prefix 'share\bn\modules'),
        $diagDir,
        (Join-Path $Prefix 'share\bn\lib'),
        (Join-Path $Prefix 'share\bn\licenses'),
        (Join-Path $Prefix 'share\bn\include'),
        (Join-Path $Prefix 'share\bn'),
        (Join-Path $Prefix "lib\$BnstdTarget")
    )) {
    $qd = $d.Replace("'", "''")
    [void]$lines.Add("if ((Test-Path -LiteralPath '$qd') -and -not (Get-ChildItem -LiteralPath '$qd' -Force -ErrorAction SilentlyContinue | Select-Object -First 1)) {")
    [void]$lines.Add("  Remove-Item -LiteralPath '$qd' -Force -ErrorAction SilentlyContinue")
    [void]$lines.Add("  Write-Host '    removed empty $qd'")
    [void]$lines.Add('}')
}
$qm = $InstalledManifest.Replace("'", "''")
[void]$lines.Add("Remove-Item -LiteralPath '$qm' -Force -ErrorAction SilentlyContinue")
[void]$lines.Add("Write-Host '==> Uninstall finished.'")
[void]$lines.Add("Write-Host 'note: install.log under BN_STATE_DIR was kept; delete it manually if you want.'")
Set-Content -Path $UninstallScript -Value ($lines -join $nl) -Encoding UTF8
Set-Content -LiteralPath $InstalledManifest -Value (@("prefix`t$Prefix") + $script:Manifest) -Encoding UTF8

Write-Log "==> Wrote uninstall script: $UninstallScript"
Write-Log "==> Install log: $InstallLog"
# bnc invokes clang to link native programs (bn_compile_driver::artifact).
if (-not (Get-Command clang -ErrorAction SilentlyContinue)) {
    Write-Log "note: clang is not on PATH. bni works; bnc needs LLVM (clang) on PATH to build executables."
}
Write-Log "==> Done."
Add-Content -Path $InstallLog -Value ("===== end install $(Get-Date -Format 'yyyy-MM-dd HH:mm:ss zzz') =====")
} finally {
    Set-Location $InitialLocation
    if ($BootstrapDir -and (Test-Path $BootstrapDir)) {
        Remove-Item -LiteralPath $BootstrapDir -Recurse -Force
    }
    if ($BnstdDir -and (Test-Path -LiteralPath $BnstdDir)) {
        Remove-Item -LiteralPath $BnstdDir -Recurse -Force
    }
}
if ($WithBnstd -and $BnstdRefused) {
    Write-Host "error: -WithBnstd: $BnstdRefused"
    exit 1
}
