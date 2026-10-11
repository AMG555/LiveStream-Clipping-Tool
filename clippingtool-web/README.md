# clippingtool-web

SvelteKit frontend for ClippingTool. Hosted on Cloudflare Pages.

Communicates only with the Rust API — never directly with PostgreSQL, Redis,
MediaMTX, or FFmpeg.

---

## Prerequisites

| Tool    | Version |
| ------- | ------- |
| Node.js | 20+     |
| npm     | 10+     |

---

## Local development

```bash
git clone https://github.com/yourorg/clippingtool-web
cd clippingtool-web
npm install
cp .env.example .env
# Edit .env — set PUBLIC_API_URL to http://localhost:8080

npm run dev
# Frontend at http://localhost:5173
```

Start the full stack first (from `clippingtool-infra`):

```bash
make dev
```

---

## Commands

| Command          | Description                                            |
| ---------------- | ------------------------------------------------------ |
| `npm run dev`    | Start dev server with HMR                              |
| `npm run build`  | Production build (outputs to `.svelte-kit/cloudflare`) |
| `npm run check`  | TypeScript + Svelte type checking                      |
| `npm run lint`   | ESLint + Prettier check                                |
| `npm run format` | Auto-format with Prettier                              |

---

## Project structure

```
src/
├── app.html              — HTML template
├── app.css               — Global Tailwind CSS
├── lib/
│   ├── api/              — Typed API client (client.ts + per-domain modules)
│   ├── realtime/         — SSE and WebSocket connection managers
│   ├── stores/           — Svelte stores (auth, organization, notifications)
│   └── components/       — Reusable UI components
│       ├── ui/           — Generic: Button, Input, Modal, Badge, etc.
│       ├── player/       — HLS video player
│       ├── editor/       — Clip editor timeline
│       └── layout/       — Navigation, sidebar, header
└── routes/
    ├── (auth)/           — Unauthenticated routes (no layout chrome)
    │   ├── login/
    │   └── register/
    └── (app)/            — Authenticated routes (with nav layout)
        ├── dashboard/
        ├── channels/
        ├── clips/
        ├── assets/
        ├── destinations/
        ├── publishing/
        └── settings/
```

---

## API client convention

All API calls must go through `src/lib/api/client.ts`:

```typescript
// Good
import { clipsApi } from "$api/clips";
const clips = await clipsApi.list(orgId);

// Never do this
const clips = await fetch("/v1/organizations/...");
```

The client handles:

- Auth token injection
- Standard error envelope parsing
- Typed `ApiError` throwing

---

## Cloudflare Pages deployment

```bash
# Build
npm run build

# Deploy with Wrangler
npx wrangler pages deploy .svelte-kit/cloudflare --project-name clippingtool-web
```

Or connect the repo to Cloudflare Pages for automatic deployments on push.

---

## See also

- [Architecture — Frontend](../clippingtool-docs/architecture/ARCHITECTURE.md#6-frontend)
- [INTERFACES.md](INTERFACES.md)
- [OpenAPI spec](../clippingtool-docs/api/openapi.yaml)
