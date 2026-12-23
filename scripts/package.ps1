# Builds the release EXE, the portable ZIP and (if Inno Setup is installed) ForgeDock-Setup.exe.
# Usage: powershell -ExecutionPolicy Bypass -File scripts\package.ps1 [-RequireInstaller]
# Build output is read from CARGO_TARGET_DIR when it is set (otherwise .\target),
# so the packages always hold the EXE that was just built.
# The same script runs locally and in .github/workflows/release.yml. On GitHub Actions
# (GITHUB_ACTIONS=true) a missing Inno Setup is an error rather than a warning, and the
# version and the paths of the release files are written to GITHUB_OUTPUT
# (`version`, and `assets`: one path per line).
param([switch]$RequireInstaller)
$ErrorActionPreference = "Stop"
$ci = $env:GITHUB_ACTIONS -eq "true"
if ($ci) { $RequireInstaller = $true }
$root = Split-Path -Parent $PSScriptRoot
Set-Location $root
$env:PATH = "$env:USERPROFILE\.cargo\bin;$env:PATH"
$target = if ($env:CARGO_TARGET_DIR) { $env:CARGO_TARGET_DIR } else { Join-Path $root "target" }
$exe = Join-Path $target "release\ForgeDock.exe"

# Folders of the PC that builds (with its account name) stay out of the EXE. This variable
# replaces the flags in .cargo\config.toml, so the static C runtime is named here too.
$env:CARGO_ENCODED_RUSTFLAGS = @(
    "-Ctarget-feature=+crt-static",
    "--remap-path-prefix=$env:USERPROFILE=home",
    "--remap-path-prefix=$root=forgedock",
    "--remap-path-prefix=$target=target"
) -join [char]0x1f

# --locked: the published files match Cargo.lock at the tag (Rustyard's Build match).
cargo build --release --locked
if ($LASTEXITCODE -ne 0) { throw "cargo build failed" }

$version = (Select-String -Path Cargo.toml -Pattern '^version = "(.+)"' | Select-Object -First 1).Matches[0].Groups[1].Value
$dist = Join-Path $root "dist"
New-Item -ItemType Directory -Force $dist | Out-Null

# The build script renders the icon into OUT_DIR; copy the newest one for the installer.
$ico = Get-ChildItem (Join-Path $target "release\build") -Recurse -Filter forgedock.ico | Sort-Object LastWriteTime -Descending | Select-Object -First 1
Copy-Item $ico.FullName (Join-Path $target "forgedock.ico") -Force

$stage = Join-Path $dist "portable"
Remove-Item -Recurse -Force $stage -ErrorAction SilentlyContinue
New-Item -ItemType Directory -Force $stage | Out-Null
Copy-Item $exe $stage
Copy-Item LICENSE (Join-Path $stage "LICENSE.txt")
# Marks the folder as a portable copy: ForgeDock then updates itself in place.
Set-Content -Encoding ascii -Path (Join-Path $stage "portable.txt") -Value @(
    "This folder holds a portable copy of ForgeDock.",
    "ForgeDock updates it in place: the new files replace these, and your settings",
    "(in %LOCALAPPDATA%\ForgeDock) are kept."
)
$zip = Join-Path $dist "ForgeDock-$version-portable-x64.zip"
Remove-Item $zip -ErrorAction SilentlyContinue
Compress-Archive -Path (Join-Path $stage "*") -DestinationPath $zip
Copy-Item $exe (Join-Path $dist "ForgeDock.exe") -Force

$setup = Join-Path $dist "ForgeDock-Setup.exe"
# A Setup.exe left from an earlier run is not part of this build.
Remove-Item $setup -ErrorAction SilentlyContinue
$iscc = @("$env:LOCALAPPDATA\Programs\Inno Setup 6\ISCC.exe", "${env:ProgramFiles(x86)}\Inno Setup 6\ISCC.exe", "$env:ProgramFiles\Inno Setup 6\ISCC.exe") |
    Where-Object { Test-Path $_ } | Select-Object -First 1
if ($iscc) {
    & $iscc "/DAppVersion=$version" "/DTargetDir=$target" installer\ForgeDock.iss
    if ($LASTEXITCODE -ne 0) { throw "ISCC failed" }
    if (-not (Test-Path $setup)) { throw "ISCC did not produce $setup" }
} elseif ($RequireInstaller) {
    throw "Inno Setup 6 not found (choco install innosetup, or winget install JRSoftware.InnoSetup)"
} else {
    Write-Warning "Inno Setup 6 not found: skipping ForgeDock-Setup.exe (winget install JRSoftware.InnoSetup)"
}

$plainExe = Join-Path $dist "ForgeDock.exe"
$assets = @($setup, $zip, $plainExe) | Where-Object { Test-Path $_ }
if ($ci -and $assets.Count -ne 3) { throw "Expected 3 release files, found: $($assets -join ', ')" }
if ($env:GITHUB_OUTPUT) {
    # Forward slashes: the paths go into YAML inputs and gh arguments.
    $lines = @("version=$version", "assets<<EOF") + ($assets | ForEach-Object { $_ -replace '\\', '/' }) + "EOF"
    # UTF-8 without a BOM (Windows PowerShell's -Encoding utf8 would add one).
    [IO.File]::AppendAllText($env:GITHUB_OUTPUT, ($lines -join "`n") + "`n", (New-Object Text.UTF8Encoding $false))
}
$size = (Get-Item $exe).Length / 1MB
Write-Host ("ForgeDock.exe {0:N2} MB" -f $size)
Get-ChildItem $dist -File | Format-Table Name, @{n="MB";e={"{0:N2}" -f ($_.Length/1MB)}}
