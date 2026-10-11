<script lang="ts">
  /**
   * Badge — status indicator chip.
   *
   * Variants map to the platform's status colour palette:
   * - `live`        — green
   * - `offline`     — neutral
   * - `error`       — red
   * - `processing`  — amber
   * - `default`     — neutral surface
   *
   * Svelte 5: uses `$props()` rune.
   */

  import { cn } from '$lib/utils/cn';
  import type { Snippet } from 'svelte';

  type BadgeVariant = 'live' | 'offline' | 'error' | 'processing' | 'default';

  interface Props {
    variant?: BadgeVariant;
    className?: string;
    children?: Snippet;
  }

  let { variant = 'default', className = '', children }: Props = $props();

  const base = 'inline-flex items-center text-xs px-2 py-0.5 rounded-full font-medium';

  const variants: Record<BadgeVariant, string> = {
    live:       'bg-green-500/10 text-green-400',
    offline:    'bg-surface-hover text-text-secondary',
    error:      'bg-red-500/10 text-red-400',
    processing: 'bg-amber-500/10 text-amber-400',
    default:    'bg-surface-hover text-text-secondary',
  };

  const classes = $derived(cn(base, variants[variant], className));
</script>

<span class={classes}>
  {#if children}
    {@render children()}
  {/if}
</span>
