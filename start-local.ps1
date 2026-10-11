# ClippingTool Local Startup Script
# Starts local environment (Postgres, Redis, API, MediaMTX, Workers) and frontend
#
# After adding new sqlx::query! macros in the Rust API, the .sqlx/ offline
# cache must be regenerated before Docker can build:
#   cd clippingtool-infra && make sqlx-prepare
# (Requires: cargo install sqlx-cli --no-default-features --features postgres)

Write-Host "🚀 Starting ClippingTool Local Environment" -ForegroundColor Green
Write-Host ""

$rootPath = $PSScriptRoot

# Step 1: Start Docker services
Write-Host "1️⃣  Starting backend services via Docker Compose..." -ForegroundColor Cyan
Set-Location "$rootPath\clippingtool-infra"

# Stop any leftover standalone postgres container to free port 5432
docker rm -f ct-sqlx-temp 2>$null

# Build and start services
docker compose up -d --build

Write-Host "⏳ Waiting for API to become healthy (migrations run automatically)..." -ForegroundColor Yellow
Write-Host "   Note: if you added new sqlx::query! macros, run 'make sqlx-prepare' first." -ForegroundColor DarkGray

$retries = 30
$apiReady = $false

while ($retries -gt 0 -and -not $apiReady) {
    try {
        $health = Invoke-RestMethod -Uri "http://localhost:8080/health" -Method Get -TimeoutSec 2 -ErrorAction Stop
        if ($health.status -eq "ok" -or $health -ne $null) {
            $apiReady = $true
            break
        }
    } catch {
        Start-Sleep -Seconds 2
        $retries--
        Write-Host "." -NoNewline
    }
}

Write-Host ""

if (-not $apiReady) {
    Write-Host "❌ API not ready yet. Checking logs: docker compose logs api" -ForegroundColor Red
} else {
    Write-Host "✅ API is online and healthy!" -ForegroundColor Green
    # Register/keep local MediaMTX node active
    docker exec ct-postgres psql -U clippingtool -d clippingtool -c "INSERT INTO media_nodes (name, hostname, region, state, capacity_streams, provider, api_base_url, rtmp_port, hls_port, srt_port, last_heartbeat_at) VALUES ('mediamtx-local-01', 'localhost', 'local', 'active', 50, 'mediamtx', 'http://mediamtx:9997', 1935, 8888, 8890, NOW()) ON CONFLICT (name) DO UPDATE SET state = 'active', last_heartbeat_at = NOW();" 2>$null | Out-Null
}

# Step 2: Bootstrap test organization and stream
Write-Host ""
Write-Host "2️⃣  Bootstrapping test channel and stream key..." -ForegroundColor Cyan

try {
    $response = Invoke-RestMethod -Uri "http://localhost:8080/v1/dev/bootstrap-local-test" -Method Post -ContentType "application/json"
    
    Write-Host ""
    Write-Host "✅ Bootstrap successful!" -ForegroundColor Green
    Write-Host ""
    Write-Host "━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━" -ForegroundColor White
    Write-Host "🎥 OBS STREAMING CREDENTIALS" -ForegroundColor Yellow
    Write-Host "━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━" -ForegroundColor White
    Write-Host ""
    Write-Host "  Server:     $($response.rtmp_url)" -ForegroundColor Cyan
    Write-Host "  Stream Key: $($response.rtmp_key)" -ForegroundColor Green
    Write-Host ""
    Write-Host "  HLS Playback (VLC / Browser):" -ForegroundColor White
    Write-Host "  $($response.hls_url)" -ForegroundColor Cyan
    Write-Host ""
    Write-Host "  SRT Ingest URL:" -ForegroundColor White
    Write-Host "  $($response.srt_url)" -ForegroundColor Cyan
    Write-Host ""
    Write-Host "━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━" -ForegroundColor White
    Write-Host ""
    Write-Host "Organization: $($response.organization_name) (ID: $($response.organization_id))" -ForegroundColor Gray
    Write-Host "Stream Name:  $($response.stream_name) (ID: $($response.stream_id))" -ForegroundColor Gray
    Write-Host ""
    
    $credentials = @"
# OBS Streaming Credentials
Server: $($response.rtmp_url)
Stream Key: $($response.rtmp_key)

# Playback URLs
HLS: $($response.hls_url)
SRT: $($response.srt_url)

# Database IDs
Organization ID: $($response.organization_id)
Stream ID: $($response.stream_id)
"@
    
    $credentials | Out-File -FilePath "$rootPath\stream-credentials.txt" -Encoding UTF8
    Write-Host "💾 Credentials saved to: stream-credentials.txt" -ForegroundColor Green
    
} catch {
    Write-Host "⚠️  Bootstrap failed: $($_.Exception.Message)" -ForegroundColor Yellow
    Write-Host "   Check if API is running: docker compose logs api" -ForegroundColor Gray
}

# Step 3: Start frontend
Write-Host ""
Write-Host "3️⃣  Starting Web Dashboard..." -ForegroundColor Cyan
Set-Location "$rootPath\clippingtool-web"

if (-not (Test-Path "node_modules")) {
    Write-Host "Installing npm dependencies..." -ForegroundColor Yellow
    npm install
}

Write-Host ""
Write-Host "━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━" -ForegroundColor White
Write-Host "✅ ALL SERVICES READY" -ForegroundColor Green
Write-Host "━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━" -ForegroundColor White
Write-Host ""
Write-Host "🌐 Frontend: http://localhost:5173" -ForegroundColor Cyan
Write-Host "🔧 API:      http://localhost:8080" -ForegroundColor Cyan
Write-Host "📺 MediaMTX: http://localhost:8888" -ForegroundColor Cyan
Write-Host ""
Write-Host "Starting frontend dev server..." -ForegroundColor Yellow
Write-Host ""

npm run dev
