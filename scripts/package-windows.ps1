# Build the Windows release packages into dist\:
#   Luhave_<version>_x64-setup.exe   per-user installer (no admin rights needed)
#   Luhave_<version>_x64-portable.zip  unpack and run; keeps all data in its own folder
# Needs the development setup (DEVELOPMENT.md). Tauri downloads the NSIS installer tool on first use.
$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
Set-Location $root

function Invoke-Checked([string]$What, [scriptblock]$Command) {
    Write-Host "==> $What"
    # Native tools write progress to stderr; only the exit code decides.
    $ErrorActionPreference = 'Continue'
    & $Command
    if ($LASTEXITCODE -ne 0) { throw "$What failed (exit code $LASTEXITCODE)" }
}

if (-not $env:LUHAVE_UPDATE_KEY -and (Select-String -Quiet -SimpleMatch 'LUHAVE_UPDATE_KEY = ""' .cargo/config.toml)) {
    throw 'There is no key for updates yet: node scripts/make-update-key.mjs (see DEVELOPMENT.md)'
}
Invoke-Checked 'FFmpeg SDK' { powershell -NoProfile -ExecutionPolicy Bypass -File scripts\fetch-ffmpeg.ps1 }
Invoke-Checked 'Third-party notices' { node scripts\third-party-notices.mjs }
# The compiler writes source paths into the program. Keep the name of the Windows account out of them.
$cargoHome = if ($env:CARGO_HOME) { $env:CARGO_HOME } else { Join-Path $env:USERPROFILE '.cargo' }
$env:CARGO_ENCODED_RUSTFLAGS = "--remap-path-prefix=$cargoHome=cargo", "--remap-path-prefix=$root=luhave" -join [char]0x1f
Invoke-Checked 'App and installer' { & .\ui\node_modules\.bin\tauri.cmd build --config packaging\release.conf.json }

$release = Join-Path $root 'target\release'
$exe = [Text.Encoding]::GetEncoding(28591).GetString([IO.File]::ReadAllBytes((Join-Path $release 'luhave.exe')))
if ($exe.IndexOf($env:USERPROFILE, [StringComparison]::OrdinalIgnoreCase) -ge 0) {
    throw 'luhave.exe contains the path of your user folder'
}
$setup = Get-ChildItem (Join-Path $release 'bundle\nsis') -Filter 'Luhave_*_x64-setup.exe' |
    Sort-Object LastWriteTime | Select-Object -Last 1
if (-not $setup) { throw 'the installer was not created' }
$version = $setup.Name -replace '^Luhave_(.+)_x64-setup\.exe$', '$1'

$dist = Join-Path $root 'dist'
New-Item -ItemType Directory -Force $dist | Out-Null
Copy-Item $setup.FullName $dist -Force

Write-Host '==> Portable zip'
$stage = Join-Path $release 'portable\Luhave'
if (Test-Path $stage) { Remove-Item -LiteralPath $stage -Recurse -Force }
New-Item -ItemType Directory -Force $stage | Out-Null
Copy-Item (Join-Path $release 'luhave.exe') $stage
# Same files as the installer: the resource list in the Tauri config is the single source.
foreach ($conf in 'app\tauri.windows.conf.json', 'packaging\release.conf.json') {
    $res = (Get-Content $conf -Raw | ConvertFrom-Json).bundle.resources
    foreach ($r in $res.PSObject.Properties) {
        $to = Join-Path $stage $r.Value
        New-Item -ItemType Directory -Force (Split-Path $to) | Out-Null
        Copy-Item (Join-Path (Join-Path $root 'app') $r.Name) $to
    }
}
Set-Content (Join-Path $stage 'portable') 'Luhave keeps its settings, clips and library in the "data" folder next to this file. Delete this file to use the normal Windows folders instead.' -Encoding ascii
$zip = Join-Path $dist "Luhave_${version}_x64-portable.zip"
if (Test-Path $zip) { Remove-Item -LiteralPath $zip -Force }
Compress-Archive -Path $stage -DestinationPath $zip

Get-ChildItem $dist -Filter "Luhave_${version}_*" | ForEach-Object {
    '{0}  {1:N1} MB  SHA-256 {2}' -f $_.Name, ($_.Length / 1MB), (Get-FileHash $_.FullName -Algorithm SHA256).Hash
}
