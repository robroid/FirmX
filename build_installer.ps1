param(
    [ValidateSet('auto', 'patch', 'minor', 'major', 'none')]
    [string]$Bump = 'auto',
    [switch]$NoOpen
)

$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $MyInvocation.MyCommand.Path
Set-Location $root

# 1. Read version from Cargo.toml; keep v1.0.0 on the very first installer build,
#    then automatically increment patch version on every subsequent rebuild.
$cargoPath = Join-Path $root 'Cargo.toml'
$markerPath = Join-Path $root '.last_built_version'
$cargoText = Get-Content -Path $cargoPath -Raw
if ($cargoText -notmatch '(?m)^version\s*=\s*"(\d+)\.(\d+)\.(\d+)"') {
    throw "Could not find semantic version in Cargo.toml"
}
$maj = [int]$Matches[1]
$min = [int]$Matches[2]
$pat = [int]$Matches[3]
$curVer = "$maj.$min.$pat"

$effectiveBump = $Bump
if ($Bump -eq 'auto') {
    if (Test-Path $markerPath) {
        $lastVer = (Get-Content -Path $markerPath -Raw).Trim()
        if ($lastVer -eq $curVer) {
            $effectiveBump = 'patch'
        } else {
            $effectiveBump = 'none'
        }
    } else {
        $effectiveBump = 'none'
    }
}

switch ($effectiveBump) {
    'patch' { $pat += 1 }
    'minor' { $min += 1; $pat = 0 }
    'major' { $maj += 1; $min = 0; $pat = 0 }
    'none'  { }
}
$newVer = "$maj.$min.$pat"
if ($effectiveBump -ne 'none') {
    $cargoText = [regex]::Replace($cargoText, '(?m)^version\s*=\s*"\d+\.\d+\.\d+"', "version = `"$newVer`"")
    Set-Content -Path $cargoPath -Value $cargoText -NoNewline
    Write-Host "[1/4] Version bumped to v$newVer" -ForegroundColor Cyan
} else {
    Write-Host "[1/4] Building initial version v$newVer" -ForegroundColor Cyan
}

# 2. Stop running FirmX binary so linker can overwrite release exe
Get-Process -Name 'FirmX','ajazz-4k-driver' -ErrorAction SilentlyContinue | Stop-Process -Force -ErrorAction SilentlyContinue
Start-Sleep -Milliseconds 300

# 3. Build optimized release binary
Write-Host "[2/4] Building FirmX.exe v$newVer (release)..." -ForegroundColor Cyan
cargo build --release --workspace
if ($LASTEXITCODE -ne 0) {
    throw "cargo build --release --workspace failed with exit code $LASTEXITCODE"
}

# 4. Find Inno Setup 6 and compile Windows Setup installer
$iscc = @(
    "$env:LOCALAPPDATA\Programs\Inno Setup 6\ISCC.exe",
    'C:\Program Files (x86)\Inno Setup 6\ISCC.exe',
    'C:\Program Files\Inno Setup 6\ISCC.exe'
) | Where-Object { Test-Path $_ } | Select-Object -First 1

if (-not $iscc) {
    Write-Host "[3/4] Inno Setup 6 not found. Installing via winget..." -ForegroundColor Yellow
    winget install --id JRSoftware.InnoSetup -e --source winget --accept-package-agreements --accept-source-agreements
    $iscc = @(
        "$env:LOCALAPPDATA\Programs\Inno Setup 6\ISCC.exe",
        'C:\Program Files (x86)\Inno Setup 6\ISCC.exe',
        'C:\Program Files\Inno Setup 6\ISCC.exe'
    ) | Where-Object { Test-Path $_ } | Select-Object -First 1
}

if (-not $iscc) {
    throw "Inno Setup 6 (ISCC.exe) is required. Install it from https://jrsoftware.org/isinfo.php and rerun."
}

New-Item -ItemType Directory -Path (Join-Path $root 'dist') -Force | Out-Null
Write-Host "[3/4] Compiling FirmX-Setup-v$newVer.exe..." -ForegroundColor Cyan
& $iscc "/DMyAppVersion=$newVer" (Join-Path $root 'firmx_setup.iss')
if ($LASTEXITCODE -ne 0) {
    throw "Inno Setup failed with exit code $LASTEXITCODE"
}

Set-Content -Path $markerPath -Value $newVer -NoNewline
$outFile = Join-Path $root "dist\FirmX-Setup-v$newVer.exe"
Write-Host "[4/4] Done! Created: $outFile" -ForegroundColor Green

if (-not $NoOpen -and (Test-Path $outFile)) {
    Start-Process explorer.exe -ArgumentList "/select,`"$outFile`""
}
