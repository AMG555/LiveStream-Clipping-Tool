# ClippingTool — Local Development Quick Start

> **Full guide:** [`clippingtool-infra/LOCAL-TESTING.md`](clippingtool-infra/LOCAL-TESTING.md)

## One-command start (Docker)

```powershell
cd clippingtool-infra
cp .env.example .env          # fill in secrets (all have safe dev defaults)
docker compose up -d --build  # builds + starts API, DB, Redis, MediaMTX, agent, worker
```

## One-command start (PowerShell helper)

```powershell
.\start-local.ps1
```

Bootstraps test org + stream and shows your OBS credentials.

## Verify everything is healthy

```powershell
cd clippingtool-infra
docker compose ps
# Then:
curl http://localhost:8080/health
```

## Full testing checklist

See [`clippingtool-infra/LOCAL-TESTING.md`](clippingtool-infra/LOCAL-TESTING.md) for:
- Phase-by-phase manual test script (stream → record → clip → heartbeat monitor)
- Automated QA suite (`make qa-test`)
- Live stress test (`make qa-live`)
- Pre-production sign-off checklist
