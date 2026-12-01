# Luhave developer toolchain setup (Windows). Development only; end users never run this.
# Run from an elevated PowerShell:  powershell -ExecutionPolicy Bypass -File scripts\setup-dev.ps1
$ErrorActionPreference = 'Stop'

function Install-Pkg($id, $extra) {
    Write-Host "==> $id"
    $wgArgs = @('install', '--id', $id, '-e', '--accept-package-agreements', '--accept-source-agreements')
    if ($extra) { $wgArgs += $extra }
    & winget @wgArgs
    if ($LASTEXITCODE -ne 0 -and $LASTEXITCODE -ne -1978335189) { # -1978335189 = already installed
        Write-Warning "$id exited with $LASTEXITCODE"
    }
}

Install-Pkg 'Microsoft.VisualStudio.2022.BuildTools' @('--override', '--quiet --wait --norestart --add Microsoft.VisualStudio.Workload.VCTools --includeRecommended')
Install-Pkg 'Rustlang.Rustup' $null
Install-Pkg 'LLVM.LLVM' $null
Install-Pkg 'OpenJS.NodeJS.LTS' $null
Install-Pkg 'Git.Git' $null

$rustup = Join-Path $env:USERPROFILE '.cargo\bin\rustup.exe'
if (Test-Path $rustup) {
    & $rustup default stable-x86_64-pc-windows-msvc
    & $rustup component add clippy rustfmt
}

Write-Host ""
Write-Host "Done. Open a NEW terminal, then verify:"
Write-Host "  cargo --version; node --version; clang --version; git --version"
