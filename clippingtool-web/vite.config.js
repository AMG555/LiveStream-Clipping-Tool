import { sveltekit } from "@sveltejs/kit/vite";
import { defineConfig } from "vite";

export default defineConfig({
  plugins: [sveltekit()],

  resolve: {
    preserveSymlinks: true,
  },

  build: {
    // Raise the advisory limit — Clerk's SDK is legitimately large and
    // cannot be further split without dynamic imports across the whole auth flow.
    chunkSizeWarningLimit: 1600,

    rollupOptions: {
      maxParallelFileOps: 2,
      output: {
        manualChunks(id) {
          // Clerk SDK into its own chunk — it's ~1 MB and only loaded when
          // the auth layout mounts. Keeps the main app chunk lean.
          if (id.includes("node_modules/@clerk")) {
            return "vendor-clerk";
          }
          // Svelte runtime + SvelteKit internals
          if (
            id.includes("node_modules/svelte") ||
            id.includes("node_modules/@sveltejs")
          ) {
            return "vendor-svelte";
          }
          // All other node_modules into a shared vendor chunk
          if (id.includes("node_modules")) {
            return "vendor";
          }
        },
      },
    },
  },

  server: {
    // Suppress the HMR overlay for non-critical warnings (a11y autofocus, etc.)
    // Keep it enabled for actual errors.
    hmr: {
      overlay: true,
    },
  },
});
