import adapterCloudflare from "@sveltejs/adapter-cloudflare";
import adapterNode from "@sveltejs/adapter-node";
import { vitePreprocess } from "@sveltejs/vite-plugin-svelte";

/**
 * Choose adapter based on build target:
 *
 *   ADAPTER=node npm run build   → Docker container (adapter-node)
 *   npm run build                → Cloudflare Pages (adapter-cloudflare, default)
 *
 * In CI:
 *   Cloudflare Pages build: uses adapter-cloudflare (no env var needed)
 *   Docker build:           sets ADAPTER=node
 */
const isNode = process.env.ADAPTER === "node";

/** @type {import('@sveltejs/kit').Config} */
const config = {
  preprocess: vitePreprocess(),

  kit: {
    adapter: isNode ? adapterNode() : adapterCloudflare(),

    alias: {
      $api: "src/lib/api",
      $stores: "src/lib/stores",
      $components: "src/lib/components",
    },
  },
};

export default config;
