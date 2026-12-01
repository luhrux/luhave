# Download the pinned LGPL *shared* FFmpeg build used to compile and bundle Luhave (Windows x64).
# Development only. The result goes to third_party/ffmpeg/sdk (git-ignored; same folder name on
# every OS so .cargo/config.toml can point FFMPEG_DIR at it portably):
#   bin/      DLLs (bundled with the app) + ffmpeg.exe/ffprobe.exe (used by tests only)
#   include/  headers (bindgen)
#   lib/      import libraries (linker)
#
# Licensing: LGPL-3.0-or-later build (configured with --enable-version3), shipped as replaceable
# DLLs → compatible with Luhave's MIT/Apache license. Never switch to a "gpl" build: that would
# make the distributed app GPL.
#
# Pinning: BtbN rebuilds daily (each rebuild has a new checksum) and deletes old autobuild
# releases after a while. When this URL disappears, update ALL THREE values below to a newer
# 9.1-series build and re-run the tests. TODO(release): mirror the pinned archive ourselves.
param([switch]$Force)
$ErrorActionPreference = 'Stop'

$Version = 'n9.1-7-gb19b76de55'
$Url     = 'https://github.com/BtbN/FFmpeg-Builds/releases/download/autobuild-2026-11-30-12-45/ffmpeg-n9.1-7-gb19b76de55-win64-lgpl-shared-9.1.zip'
$Sha256  = '6a8af335105d39a89a4314b03d913e5e2d37a54301ba3c88e9d4a02b04fdced7'

$root    = Split-Path -Parent $PSScriptRoot
$base    = Join-Path $root 'third_party\ffmpeg'
$dest    = Join-Path $base 'sdk'
$stamp   = Join-Path $dest 'VERSION'
$dlDir   = Join-Path $base '_download'
$archive = Join-Path $dlDir ([IO.Path]::GetFileName($Url))

if (-not $Force -and (Test-Path $stamp) -and ((Get-Content $stamp -Raw).Trim() -eq $Version)) {
    Write-Host "FFmpeg $Version already present in $dest"
    exit 0
}

New-Item -ItemType Directory -Force $dlDir | Out-Null
if (-not (Test-Path $archive) -or (Get-FileHash $archive -Algorithm SHA256).Hash -ne $Sha256.ToUpper()) {
    Write-Host "Downloading $Url"
    $ProgressPreference = 'SilentlyContinue'   # progress bar makes Invoke-WebRequest very slow on PS 5.1
    Invoke-WebRequest -Uri $Url -OutFile $archive -UseBasicParsing
}
$hash = (Get-FileHash $archive -Algorithm SHA256).Hash
if ($hash -ne $Sha256.ToUpper()) {
    Remove-Item $archive -Force
    throw "Checksum mismatch for $archive (got $hash, expected $Sha256). Refusing to use it."
}

$extract = Join-Path $dlDir 'extract'
if (Test-Path $extract) { Remove-Item -Recurse -Force $extract }
Expand-Archive -Path $archive -DestinationPath $extract
$top = Get-ChildItem $extract -Directory | Select-Object -First 1
foreach ($d in 'bin', 'include', 'lib') {
    if (-not (Test-Path (Join-Path $top.FullName $d))) { throw "Archive layout unexpected: missing $d/" }
}

if (Test-Path $dest) { Remove-Item -Recurse -Force $dest }
Move-Item $top.FullName $dest
Remove-Item -Recurse -Force $extract
Set-Content -Path $stamp -Value $Version -Encoding ascii
Write-Host "FFmpeg $Version installed to $dest"
