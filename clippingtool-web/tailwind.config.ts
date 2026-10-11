/** @type {import('tailwindcss').Config} */
export default {
  content: ["./src/**/*.{html,js,svelte,ts}"],
  theme: {
    extend: {
      colors: {
        // ── Brand accent: broadcast red ─────────────────────────────────────
        accent: {
          DEFAULT: "#e8000d",
          hover: "#cc0009",
          muted: "rgba(232, 0, 13, 0.12)",
          glow: "rgba(232, 0, 13, 0.25)",
        },
        // ── Backgrounds: warm-neutral near-blacks ───────────────────────────
        background: { DEFAULT: "#0a0a0a" },
        surface: {
          DEFAULT: "#111111",
          hover: "#1a1a1a",
          secondary: "#141414",
          elevated: "#1c1c1c",
        },
        // ── Borders: neutral dark (no blue tint) ────────────────────────────
        border: {
          DEFAULT: "#1f1f1f",
          strong: "#2e2e2e",
          subtle: "#181818",
        },
        // ── Text: crisp white scale ──────────────────────────────────────────
        text: {
          primary: "#f5f5f5",
          secondary: "#a3a3a3",
          muted: "#666666",
          inverse: "#0a0a0a",
        },
        // ── Status colours (unchanged — semantic) ───────────────────────────
        status: {
          live: "#00f59b",
          liveGlow: "rgba(0, 245, 155, 0.25)",
          offline: "#525252",
          error: "#ff3b57",
          errorGlow: "rgba(255, 59, 87, 0.25)",
          processing: "#f59e0b",
          processingGlow: "rgba(245, 158, 11, 0.2)",
        },
        // ── Platform brand colours ───────────────────────────────────────────
        platform: {
          youtube: "#ff0000",
          facebook: "#1877f2",
          twitch: "#9146ff",
          kick: "#53fc18",
          rtmp: "#e8000d",
        },
      },

      fontFamily: {
        sans: [
          '"Plus Jakarta Sans"',
          "Inter",
          "-apple-system",
          "BlinkMacSystemFont",
          '"Segoe UI"',
          "system-ui",
          "sans-serif",
        ],
        mono: ['"JetBrains Mono"', "Consolas", "monospace"],
      },

      fontSize: {
        "2xs": ["0.625rem", { lineHeight: "0.875rem" }],
      },

      borderRadius: {
        sm: "0.25rem",
        DEFAULT: "0.375rem",
        md: "0.5rem",
        lg: "0.625rem",
        xl: "0.75rem",
        "2xl": "1rem",
      },

      boxShadow: {
        "glow-accent": "0 0 24px -4px rgba(232, 0, 13, 0.40)",
        "glow-green": "0 0 20px -4px rgba(0, 245, 155, 0.35)",
        card: "0 2px 8px rgba(0, 0, 0, 0.6)",
        "card-hover": "0 6px 24px rgba(0, 0, 0, 0.75)",
        "inner-top": "inset 0 1px 0 rgba(255, 255, 255, 0.04)",
      },

      backgroundImage: {
        "gradient-surface": "linear-gradient(135deg, #141414 0%, #111111 100%)",
        // Solid red — no multi-stop gradient, cleaner broadcast look
        "gradient-accent": "linear-gradient(135deg, #e8000d 0%, #b8000a 100%)",
        noise:
          "url(\"data:image/svg+xml,%3Csvg viewBox='0 0 200 200' xmlns='http://www.w3.org/2000/svg'%3E%3Cfilter id='noise'%3E%3CfeTurbulence type='fractalNoise' baseFrequency='0.9' numOctaves='4' stitchTiles='stitch'/%3E%3C/filter%3E%3Crect width='100%25' height='100%25' filter='url(%23noise)' opacity='0.03'/%3E%3C/svg%3E\")",
      },

      animation: {
        "pulse-slow": "pulse 3s cubic-bezier(0.4, 0, 0.6, 1) infinite",
        "fade-in": "fadeIn 0.2s ease-out",
        "slide-up": "slideUp 0.2s ease-out",
      },

      keyframes: {
        fadeIn: { from: { opacity: "0" }, to: { opacity: "1" } },
        slideUp: {
          from: { opacity: "0", transform: "translateY(4px)" },
          to: { opacity: "1", transform: "translateY(0)" },
        },
      },
    },
  },
  plugins: [],
};
