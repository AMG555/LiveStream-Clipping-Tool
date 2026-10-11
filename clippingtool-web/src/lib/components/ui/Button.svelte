<script lang="ts">
  /**
   * Button — reusable action button with variant support.
   *
   * Variants:
   * - `primary` (default) — accent background, used for primary actions
   * - `secondary` — ghost/outlined style, used for secondary actions
   * - `danger` — red-bordered, used for destructive actions
   * - `ghost` — no background, text-only
   *
   * All variants apply consistent focus-visible rings, disabled states,
   * and transition-colors to ensure accessibility and visual consistency.
   *
   * Svelte 5: uses `$props()` rune. Event callbacks passed as props.
   */

  import { cn } from '$lib/utils/cn';
  import type { Snippet } from 'svelte';

  type Variant = 'primary' | 'secondary' | 'danger' | 'ghost';
  type ButtonType = 'button' | 'submit' | 'reset';

  interface Props {
    variant?: Variant;
    type?: ButtonType;
    disabled?: boolean;
    loading?: boolean;
    className?: string;
    onclick?: (e: MouseEvent) => void;
    children?: Snippet;
  }

  let {
    variant = 'primary',
    type = 'button',
    disabled = false,
    loading = false,
    className = '',
    onclick,
    children,
  }: Props = $props();

  const base =
    'inline-flex items-center justify-center gap-2 px-4 py-2 rounded text-sm font-medium ' +
    'transition-colors duration-150 ' +
    'focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-offset-2 focus-visible:ring-offset-background ' +
    'disabled:opacity-50 disabled:cursor-not-allowed';

  const variants: Record<Variant, string> = {
    primary:
      'bg-accent text-white hover:bg-accent-hover focus-visible:ring-accent',
    secondary:
      'bg-surface border border-border text-text-primary hover:bg-surface-hover focus-visible:ring-accent',
    danger:
      'bg-transparent border border-red-700 text-red-400 hover:bg-red-900/20 focus-visible:ring-red-500',
    ghost:
      'bg-transparent text-text-secondary hover:text-text-primary hover:bg-surface-hover focus-visible:ring-accent',
  };

  const classes = $derived(cn(base, variants[variant], className));
  const isDisabled = $derived(disabled || loading);
</script>

<button
  {type}
  disabled={isDisabled}
  class={classes}
  {onclick}
>
  {#if loading}
    <!-- Inline loading spinner — avoids importing LoadingSpinner to prevent circular dep -->
    <svg
      class="animate-spin h-4 w-4 shrink-0"
      xmlns="http://www.w3.org/2000/svg"
      fill="none"
      viewBox="0 0 24 24"
      aria-hidden="true"
    >
      <circle class="opacity-25" cx="12" cy="12" r="10" stroke="currentColor" stroke-width="4" />
      <path
        class="opacity-75"
        fill="currentColor"
        d="M4 12a8 8 0 018-8V0C5.373 0 0 5.373 0 12h4z"
      />
    </svg>
    <span class="sr-only">Loading…</span>
  {/if}
  {#if children}
    {@render children()}
  {/if}
</button>
