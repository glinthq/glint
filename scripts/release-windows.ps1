# Builds Glint for Windows, assembles the app folder, packs it, builds the installer
# and writes the version into the update feed (docs/RELEASING.md has the whole story).
#
#   pwsh scripts/release-windows.ps1
#   $env:GLINT_UPDATE_URL = "https://example.com/glint/latest.json"; pwsh scripts/release-windows.ps1
#
# Leaves in dist\:
#   Glint-<version>-windows-x86_64-setup.exe   what a person downloads the first time
#   Glint-<version>-windows-x86_64.tar.gz      what a running Glint downloads: one folder, Glint\
#   Glint-<version>-windows-x86_64-symbols.tar.gz   Glint.pdb, the executable's debug info:
#                                              kept with the release, never installed. A
#                                              profiler or a crash report reads it to name
#                                              functions and lines
#   latest.json                                the feed (this version's other platforms stay)
#
# The app folder (target\bundle\Glint) is Glint.exe, release.json (its version and
# platform, written by glint-release stamp), CHANGELOG.md (the release notes a running
# Glint shows before it restarts into this version) and the licences.
#
# Needs the MSVC build tools with a Windows SDK (rc.exe for the icon, fxc.exe for
# the shaders) and Inno Setup 6 (iscc.exe on PATH or in its default folder).
#
# Environment:
#   GLINT_UPDATE_URL    the URL latest.json will be served at (otherwise the first line of
#                       ~\.config\glint-release\update-url when it exists)
#   GLINT_RELEASE_KEY   the release key file (default ~\.config\glint-release\release.key)
#   GLINT_NOTES_URL     an https page about this version ("Release Notes")
#   GLINT_DIST          the output folder (default dist)
#   GLINT_RELEASE_UNSIGNED  1: build, stamp, pack and make the installer, but read no key and
#                       write no feed. .github/workflows/release.yml builds this way, and its
#                       job publish signs the archive.
#                       GLINT_UPDATE_PUBLIC_KEY is then the public key to compile in

$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest

Set-Location (Join-Path $PSScriptRoot '..')

# Stops the script when the program that just ran failed (`set -e` in the other
# scripts): PowerShell goes on after a program's non-zero exit code.
function Assert-Succeeded {
    param([string]$What)
    if ($LASTEXITCODE -ne 0) {
        throw "$What failed with exit code $LASTEXITCODE"
    }
}

$config = Join-Path $HOME '.config\glint-release'
$updateUrl = $env:GLINT_UPDATE_URL
$savedUrl = Join-Path $config 'update-url'
if (-not $updateUrl -and (Test-Path $savedUrl)) {
    # Every build must carry the same feed URL: it is kept beside the release key.
    $updateUrl = (Get-Content $savedUrl -TotalCount 1).Trim()
}
if (-not $updateUrl) {
    throw "Set GLINT_UPDATE_URL to the URL latest.json will be served at (or save it in $savedUrl)"
}

$unsigned = $env:GLINT_RELEASE_UNSIGNED -eq '1'
if ($unsigned) {
    $given = if ($env:GLINT_UPDATE_PUBLIC_KEY) { $env:GLINT_UPDATE_PUBLIC_KEY.Trim() } else { '' }
    if ($given -cnotmatch '^[A-Za-z0-9+/]{43}=$') {
        throw 'GLINT_RELEASE_UNSIGNED=1 needs GLINT_UPDATE_PUBLIC_KEY: the public key to compile in (base64 of 32 bytes)'
    }
}
$key = if ($env:GLINT_RELEASE_KEY) { $env:GLINT_RELEASE_KEY } else { Join-Path $config 'release.key' }
$dist = if ($env:GLINT_DIST) { $env:GLINT_DIST } else { 'dist' }
$target = if ($env:CARGO_TARGET_DIR) { $env:CARGO_TARGET_DIR } else { 'target' }
$app = Join-Path $target 'bundle\Glint'

# The folders of whoever builds stay out of the binaries. A panic message names the
# source file it comes from, so a dependency's full path (the user folder, the
# checkout) would be readable in the app; the compiler writes them from neutral
# roots instead. Flags in the environment replace those of .cargo\config.toml, so
# the static C runtime is named here again.
$cargoHome = if ($env:CARGO_HOME) { $env:CARGO_HOME } else { Join-Path $HOME '.cargo' }
$rustupHome = if ($env:RUSTUP_HOME) { $env:RUSTUP_HOME } else { Join-Path $HOME '.rustup' }
$flags = @(
    '-C', 'target-feature=+crt-static',
    "--remap-path-prefix=$cargoHome=C:\cargo",
    "--remap-path-prefix=$rustupHome=C:\rustup",
    "--remap-path-prefix=$((Get-Location).Path)=C:\glint"
)
# A build folder outside the checkout (CARGO_TARGET_DIR) gets a neutral root of its own: the code
# that dependencies generate into it would carry its path otherwise.
if ([IO.Path]::IsPathRooted($target)) {
    $targetFull = [IO.Path]::GetFullPath($target)
    $flags += "--remap-path-prefix=$targetFull=C:\target"
}
$env:CARGO_ENCODED_RUSTFLAGS = $flags -join [char]0x1f

Write-Host '==> glint-release'
cargo build --release --locked -p glint-update --bin glint-release
Assert-Succeeded 'cargo build (glint-release)'
$tool = Join-Path $target 'release\glint-release.exe'

if (-not $unsigned) {
    if (-not (Test-Path $key)) {
        throw "There is no release key at $key. Create it once (and back it up): $tool keygen `"$key`""
    }
    $publicKey = "$(& $tool public-key $key)".Trim()
    Assert-Succeeded 'glint-release public-key'
}
$version = "$(cargo pkgid -p glint-app)".Trim() -replace '.*[#@]', ''
Assert-Succeeded 'cargo pkgid'
$platform = "$(& $tool platform)".Trim()
Assert-Succeeded 'glint-release platform'
$name = "Glint-$version-$platform"

Write-Host "==> Glint $version for $platform"
$env:GLINT_UPDATE_URL = $updateUrl
# Key rotation (docs/RELEASING.md, «Changing the release key»): the build is signed with the current key, which
# installed copies trust, but carries the next key, which this build will trust from now on.
if ($unsigned) {
    # release.yml's prepare job chose the key, the next one while the key changes.
    $embedKey = $given
    Write-Host "==> Unsigned: the public key compiled in is $embedKey"
} else {
    $embedKey = if ($env:GLINT_NEXT_PUBLIC_KEY) { $env:GLINT_NEXT_PUBLIC_KEY.Trim() } else { $publicKey }
    if ($embedKey -cnotmatch '^[A-Za-z0-9+/]{43}=$') { throw 'GLINT_NEXT_PUBLIC_KEY is not a public key (base64 of 32 bytes, as glint-release public-key prints it)' }
    if ($embedKey -ne $publicKey) { Write-Host "==> Key rotation: signed with the current key, the next public key compiled in" }
}
$env:GLINT_UPDATE_PUBLIC_KEY = $embedKey
# With line tables, kept apart: the linker writes them to Glint.pdb, and the executable names the
# file without the build folder's path. The release profile's strip would tell the linker
# /DEBUG:NONE and write no PDB; MSVC keeps debug info out of the .exe anyway.
$env:CARGO_PROFILE_RELEASE_DEBUG = 'line-tables-only'
$env:CARGO_PROFILE_RELEASE_STRIP = 'false'
$env:CARGO_ENCODED_RUSTFLAGS = ($flags + @('-C', 'link-arg=/PDBALTPATH:%_PDB%')) -join [char]0x1f
# glint-task.exe is `Glint task` with a console: a shell waits for it and has its exit code.
cargo build --release --locked -p glint-app --bin Glint --bin glint-task
Assert-Succeeded 'cargo build (Glint)'
Remove-Item Env:\CARGO_PROFILE_RELEASE_DEBUG, Env:\CARGO_PROFILE_RELEASE_STRIP
$symbols = Join-Path $target "bundle\$name-symbols"
if (Test-Path $symbols) { Remove-Item -Recurse -Force $symbols }
New-Item -ItemType Directory -Force $symbols | Out-Null
Copy-Item (Join-Path $target 'release\Glint.pdb') (Join-Path $symbols 'Glint.pdb')

Write-Host "==> $app"
if (Test-Path $app) { Remove-Item -Recurse -Force $app }
New-Item -ItemType Directory -Force $app | Out-Null
Copy-Item (Join-Path $target 'release\Glint.exe') (Join-Path $app 'Glint.exe')
Copy-Item (Join-Path $target 'release\glint-task.exe') (Join-Path $app 'glint-task.exe')
Copy-Item 'CHANGELOG.md' (Join-Path $app 'CHANGELOG.md')
# Glint's licence, what it includes from others and their licences, which ask to go with it.
Copy-Item 'LICENSE', 'NOTICE', 'THIRD-PARTY-LICENSES.md' $app
& $tool stamp $app --version $version --platform $platform
Assert-Succeeded 'glint-release stamp'

New-Item -ItemType Directory -Force $dist | Out-Null
$archive = Join-Path $dist "$name.tar.gz"
Write-Host "==> $archive"
& $tool pack $app $archive
Assert-Succeeded 'glint-release pack'
$symbolsArchive = Join-Path $dist "$name-symbols.tar.gz"
Write-Host "==> $symbolsArchive"
& $tool pack $symbols $symbolsArchive
Assert-Succeeded 'glint-release pack (symbols)'

$setup = "$name-setup"
Write-Host "==> $(Join-Path $dist "$setup.exe")"
$found = Get-Command iscc.exe -ErrorAction SilentlyContinue
$iscc = if ($found) { $found.Source } else { $null }
if (-not $iscc) {
    $iscc = @(
        (Join-Path ${env:ProgramFiles(x86)} 'Inno Setup 6\ISCC.exe'),
        (Join-Path $env:ProgramFiles 'Inno Setup 6\ISCC.exe'),
        (Join-Path $env:LOCALAPPDATA 'Programs\Inno Setup 6\ISCC.exe')
    ) | Where-Object { Test-Path $_ } | Select-Object -First 1
}
if (-not $iscc) {
    throw 'Inno Setup 6 is not installed (winget install JRSoftware.InnoSetup, or https://jrsoftware.org/isdl.php)'
}
$sourceDir = (Resolve-Path $app).Path
$outputDir = (Resolve-Path $dist).Path
& $iscc /Qp "/DAppVersion=$version" "/DSourceDir=$sourceDir" "/DOutputDir=$outputDir" `
    "/DOutputName=$setup" 'packaging\windows\glint.iss'
Assert-Succeeded 'Inno Setup'

if ($unsigned) {
    Write-Host ''
    Write-Host "Unsigned: $archive, $symbolsArchive and $(Join-Path $dist "$setup.exe"). release.yml's publish job signs the archive and writes the feed."
    exit 0
}

$feed = Join-Path $dist 'latest.json'
Write-Host "==> $feed"
$publish = @('publish', '--key', $key, '--version', $version, '--platform', $platform,
    '--archive', $archive, '--manifest', $feed)
if ($env:GLINT_NOTES_URL) {
    $publish += @('--notes-url', $env:GLINT_NOTES_URL)
}
& $tool @publish
Assert-Succeeded 'glint-release publish'
& $tool verify --public-key $publicKey --manifest $feed --dir $dist
Assert-Succeeded 'glint-release verify'

Write-Host ''
Write-Host "To try it here: run $(Join-Path $dist "$setup.exe")"
Write-Host "This is a release by hand: join this feed with the other platforms' (glint-release merge)"
Write-Host "before it goes out. .github/workflows/release.yml builds unsigned instead and signs on GitHub's runner."
