<script lang="ts">
  /**
   * LoadingSpinner — accessible animated SVG spinner.
   *
   * Props:
   * - `size`    — Tailwind size class, e.g. "h-5 w-5" (default: "h-5 w-5")
   * - `label`   — sr-only accessible label (default: "Loading…")
   * - `className` — additional classes
   *
   * Svelte 5: uses `$props()` rune.
   */

  import { cn } from '$lib/utils/cn';

  interface Props {
    size?: string;
    label?: string;
    className?: string;
  }

  let { size = 'h-5 w-5', label = 'Loading…', className = '' }: Props = $props();

  const classes = $derived(cn('animate-spin shrink-0 text-text-secondary', size, className));
</script>

<svg
  class={classes}
  xmlns="http://www.w3.org/2000/svg"
  fill="none"
  viewBox="0 0 24 24"
  aria-label={label}
  role="status"
>
  <circle
    class="opacity-25"
    cx="12"
    cy="12"
    r="10"
    stroke="currentColor"
    stroke-width="4"
  />
  <path
    class="opacity-75"
    fill="currentColor"
    d="M4 12a8 8 0 018-8V0C5.373 0 0 5.373 0 12h4z"
  />
</svg>
<span class="sr-only">{label}</span>
