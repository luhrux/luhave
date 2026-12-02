# Download Luhave's own FFmpeg build (Windows x64) and unpack it to third_party/ffmpeg/sdk
# (git-ignored; same folder name on every OS so .cargo/config.toml can point FFMPEG_DIR at it):
#   bin/       DLLs (bundled with the app) + ffmpeg.exe/ffprobe.exe (used by tests only)
#   include/   headers (bindgen)
#   lib/       import libraries (linker)
#   licenses/  license texts of everything inside the DLLs (go into the notices we ship)
#
# The archive is made by scripts/build-ffmpeg.sh and published, together with its complete source,
# as a release of this repository. To change it: edit and run that script, publish both files
# under a new version and update the three values below.
#
# Licensing: LGPL-2.1-or-later build, shipped as replaceable DLLs -> compatible with Luhave's
# MIT/Apache license. Never add GPL or nonfree parts: that would make the distributed app GPL.
param([switch]$Force)
$ErrorActionPreference = 'Stop'

$Version = 'n9.1-luhave1'
$Url     = "https://github.com/luhrux/luhave/releases/download/ffmpeg-$Version/ffmpeg-$Version-win64.zip"
$Sha256  = '72cf08c82bcd6131df9d9b672f8fbf1d10c713194a35cedf9712cf8206f18f36'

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
foreach ($d in 'bin', 'include', 'lib', 'licenses') {
    if (-not (Test-Path (Join-Path $extract $d))) { throw "Archive layout unexpected: missing $d/" }
}
# FFmpeg installs the MSVC import libraries next to the DLLs.
Move-Item (Join-Path $extract 'bin\*.lib') (Join-Path $extract 'lib')

if (Test-Path $dest) { Remove-Item -Recurse -Force $dest }
Move-Item $extract $dest
Set-Content -Path $stamp -Value $Version -Encoding ascii
Write-Host "FFmpeg $Version installed to $dest"
