<script lang="ts">
  /**
   * Card — surface container for grouping related content.
   *
   * Svelte 5 snippet API:
   * - `header`  — optional header section (rendered with a bottom border)
   * - `children` — card body content (default slot)
   * - `footer`  — optional footer section (rendered with a top border)
   *
   * Usage:
   * ```svelte
   * <Card>
   *   {#snippet header()}My Header{/snippet}
   *   Body content here
   *   {#snippet footer()}My Footer{/snippet}
   * </Card>
   * ```
   */

  import { cn } from '$lib/utils/cn';
  import type { Snippet } from 'svelte';

  interface Props {
    className?: string;
    children?: Snippet;
    header?: Snippet;
    footer?: Snippet;
  }

  let { className = '', children, header, footer }: Props = $props();

  const classes = $derived(
    cn('bg-surface border border-border rounded-lg overflow-hidden', className)
  );
</script>

<div class={classes}>
  {#if header}
    <div class="px-4 py-3 border-b border-border">
      {@render header()}
    </div>
  {/if}

  <div class="p-4">
    {#if children}
      {@render children()}
    {/if}
  </div>

  {#if footer}
    <div class="px-4 py-3 border-t border-border">
      {@render footer()}
    </div>
  {/if}
</div>
