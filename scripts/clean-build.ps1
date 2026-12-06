<#
Removes build output and caches for MSE Launcher.

Default is a dry run: it only lists what would be deleted and how much space it frees.
  .\scripts\clean-build.ps1                    # dry run
  .\scripts\clean-build.ps1 -Apply             # delete build output (target, dist, tsbuildinfo)
  .\scripts\clean-build.ps1 -Apply -NodeModules  # also delete node_modules
  .\scripts\clean-build.ps1 -Apply -GlobalCaches # also delete ~/.cargo registry+git caches and the pnpm store
#>
param(
    [switch]$Apply,
    [switch]$NodeModules,
    [switch]$GlobalCaches
)

$root = Split-Path -Parent $PSScriptRoot
$targets = @(
    "target",
    "src-tauri\target",
    "apps\ui\dist",
    "apps\ui\.vite",
    "apps\ui\node_modules\.vite",
    "packages\shared\dist"
) | ForEach-Object { Join-Path $root $_ }

$targets += Get-ChildItem -Path $root -Recurse -Filter "*.tsbuildinfo" -File -ErrorAction SilentlyContinue |
    Where-Object { $_.FullName -notmatch "\\node_modules\\" } | ForEach-Object { $_.FullName }

if ($NodeModules) {
    $targets += Join-Path $root "node_modules"
    $targets += Get-ChildItem -Path $root\apps, $root\packages -Directory -ErrorAction SilentlyContinue |
        ForEach-Object { Join-Path $_.FullName "node_modules" }
}

if ($GlobalCaches) {
    $cargoHome = if ($env:CARGO_HOME) { $env:CARGO_HOME } else { Join-Path $env:USERPROFILE ".cargo" }
    $targets += Join-Path $cargoHome "registry"
    $targets += Join-Path $cargoHome "git"
    $targets += Join-Path $env:LOCALAPPDATA "pnpm\store"
    $targets += Join-Path $env:LOCALAPPDATA "pnpm-store"
}

function Get-Size($p) {
    if (Test-Path -LiteralPath $p -PathType Leaf) { return (Get-Item -LiteralPath $p).Length }
    (Get-ChildItem -LiteralPath $p -Recurse -Force -File -ErrorAction SilentlyContinue | Measure-Object Length -Sum).Sum
}

$total = 0
foreach ($t in ($targets | Select-Object -Unique)) {
    if (-not (Test-Path -LiteralPath $t)) { continue }
    $size = [int64](Get-Size $t)
    $total += $size
    $mb = [math]::Round($size / 1MB, 1)
    if ($Apply) {
        $isDir = Test-Path -LiteralPath $t -PathType Container
        Remove-Item -LiteralPath $t -Recurse -Force -ErrorAction SilentlyContinue
        if ($isDir -and (Test-Path -LiteralPath $t)) { cmd /c "rmdir /s /q `"$t`"" 2>$null }
        if (Test-Path -LiteralPath $t) {
            Write-Warning "failed to delete $t"
        } else {
            Write-Host "deleted  $t ($mb MB)"
        }
    } else {
        Write-Host "would delete  $t ($mb MB)"
    }
}

$totalGb = [math]::Round($total / 1GB, 2)
if ($Apply) { Write-Host "`nFreed about $totalGb GB." }
else { Write-Host "`nDry run: about $totalGb GB would be freed. Re-run with -Apply to delete." }
