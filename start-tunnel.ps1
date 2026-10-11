# =============================================================================
# start-tunnel.ps1
# Starts TWO Cloudflare quick tunnels, extracts their public URLs, then:
#   1. Updates clippingtool-web/.env.local with the new tunnel URLs
#   2. Rebuilds the SvelteKit app (bakes the URLs in at build time)
#   3. Deploys the build to Cloudflare Pages
#
# Tunnel 1 → http://localhost:8080  (API)
# Tunnel 2 → http://localhost:8888  (MediaMTX HLS — required for LivePlayer)
#
# Uses named tunnel credentials (no cert.pem required).
# Run this every time you start the Docker stack for local testing.
# =============================================================================

$cloudflared   = "$env:USERPROFILE\cloudflared.exe"
$logFileApi    = "$env:TEMP\ct-tunnel-api.log"
$logFileMedia  = "$env:TEMP\ct-tunnel-media.log"
$projectName   = "clippingtool-web"
$webDir        = "$PSScriptRoot\clippingtool-web"
$envLocalFile  = "$webDir\.env.local"

# ── Tunnel 1: API (port 8080) ─────────────────────────────────────────────────
Write-Host ""
Write-Host "Starting Cloudflare tunnel 1 -> http://localhost:8080 (API) ..." -ForegroundColor Cyan

if (Test-Path $logFileApi) { Remove-Item $logFileApi -Force -ErrorAction SilentlyContinue }

$procApi = Start-Process -NoNewWindow -FilePath $cloudflared `
    -ArgumentList "--url","http://localhost:8080" `
    -RedirectStandardError $logFileApi `
    -PassThru

Write-Host "Waiting for API tunnel URL" -NoNewline -ForegroundColor Yellow

$apiUrl = $null; $waited = 0
while (-not $apiUrl -and $waited -lt 45) {
    Start-Sleep -Seconds 1; $waited++
    Write-Host "." -NoNewline -ForegroundColor Yellow
    if (Test-Path $logFileApi) {
        $m = Select-String -Path $logFileApi -Pattern "https://[a-z0-9\-]+\.trycloudflare\.com" -EA SilentlyContinue
        if ($m) { $apiUrl = $m.Matches[0].Value }
    }
}
Write-Host ""

if (-not $apiUrl) {
    Write-Host "ERROR: Could not detect API tunnel URL after 45s. Check $logFileApi" -ForegroundColor Red
    Get-Content $logFileApi -Tail 10 | Write-Host
    exit 1
}
Write-Host "API Tunnel URL: $apiUrl" -ForegroundColor Green

# ── Tunnel 2: MediaMTX HLS (port 8888) ───────────────────────────────────────
Write-Host ""
Write-Host "Starting Cloudflare tunnel 2 -> http://localhost:8888 (MediaMTX HLS) ..." -ForegroundColor Cyan

if (Test-Path $logFileMedia) { Remove-Item $logFileMedia -Force -ErrorAction SilentlyContinue }

$procMedia = Start-Process -NoNewWindow -FilePath $cloudflared `
    -ArgumentList "--url","http://localhost:8888" `
    -RedirectStandardError $logFileMedia `
    -PassThru

Write-Host "Waiting for MediaMTX tunnel URL" -NoNewline -ForegroundColor Yellow

$mediaUrl = $null; $waited = 0
while (-not $mediaUrl -and $waited -lt 45) {
    Start-Sleep -Seconds 1; $waited++
    Write-Host "." -NoNewline -ForegroundColor Yellow
    if (Test-Path $logFileMedia) {
        $m = Select-String -Path $logFileMedia -Pattern "https://[a-z0-9\-]+\.trycloudflare\.com" -EA SilentlyContinue
        if ($m) { $mediaUrl = $m.Matches[0].Value }
    }
}
Write-Host ""

if (-not $mediaUrl) {
    Write-Host "ERROR: Could not detect MediaMTX tunnel URL after 45s. Check $logFileMedia" -ForegroundColor Red
    Get-Content $logFileMedia -Tail 10 | Write-Host
    $procApi.Kill()
    exit 1
}
Write-Host "MediaMTX Tunnel URL: $mediaUrl" -ForegroundColor Green

# ── Step 1: patch .env.local ─────────────────────────────────────────────────
Write-Host ""
Write-Host "Updating .env.local ..." -ForegroundColor Cyan
$envContent = Get-Content $envLocalFile -Raw

# Update API URL
$envContent = $envContent -replace '(?m)^PUBLIC_API_URL=.*$', "PUBLIC_API_URL=$apiUrl"

# Update HLS base URL (MediaMTX HLS playback)
if ($envContent -match '(?m)^PUBLIC_HLS_BASE_URL=') {
    $envContent = $envContent -replace '(?m)^PUBLIC_HLS_BASE_URL=.*$', "PUBLIC_HLS_BASE_URL=$mediaUrl"
} else {
    $envContent = $envContent.TrimEnd() + "`nPUBLIC_HLS_BASE_URL=$mediaUrl`n"
}

# WHEP (WebRTC sub-second latency) runs on port 8889 — not separately tunnelled.
# Clear it so LivePlayer falls back to HLS-only via the tunnel above.
if ($envContent -match '(?m)^PUBLIC_WHEP_BASE_URL=') {
    $envContent = $envContent -replace '(?m)^PUBLIC_WHEP_BASE_URL=.*$', 'PUBLIC_WHEP_BASE_URL='
}

Set-Content $envLocalFile $envContent -NoNewline
Write-Host "  PUBLIC_API_URL=$apiUrl" -ForegroundColor DarkGray
Write-Host "  PUBLIC_HLS_BASE_URL=$mediaUrl" -ForegroundColor DarkGray
Write-Host "  PUBLIC_WHEP_BASE_URL= (disabled — HLS fallback active)" -ForegroundColor DarkGray

# ── Step 2: build ─────────────────────────────────────────────────────────────
Write-Host ""
Write-Host "Building SvelteKit app ..." -ForegroundColor Cyan
Push-Location $webDir
npm run build 2>&1 | Select-Object -Last 4
if ($LASTEXITCODE -ne 0) {
    Write-Host "ERROR: Build failed." -ForegroundColor Red
    Pop-Location; exit 1
}
Pop-Location

# ── Step 3: deploy to Cloudflare Pages ───────────────────────────────────────
Write-Host "Deploying to Cloudflare Pages '$projectName' ..." -ForegroundColor Cyan
Push-Location $webDir
npx wrangler pages deploy .svelte-kit/cloudflare --project-name $projectName 2>&1 |
    Where-Object { $_ -notmatch "WARNING|update available|wrangler@" }
Pop-Location

Write-Host ""
Write-Host "Done!" -ForegroundColor Green
Write-Host "  Frontend  : https://$projectName.pages.dev" -ForegroundColor Green
Write-Host "  API       : $apiUrl" -ForegroundColor Green
Write-Host "  MediaMTX  : $mediaUrl" -ForegroundColor Green
Write-Host ""
Write-Host "Keep this window open. Ctrl+C to stop both tunnels." -ForegroundColor DarkGray

# Wait for either tunnel to exit; kill both on Ctrl+C
try {
    try { [Console]::TreatControlCAsInput = $false } catch {}
    Wait-Process -Id $procApi.Id, $procMedia.Id
} finally {
    if (-not $procApi.HasExited)   { $procApi.Kill() }
    if (-not $procMedia.HasExited) { $procMedia.Kill() }
}
