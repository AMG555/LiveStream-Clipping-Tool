<script lang="ts">
  /**
   * ErrorState — user-friendly error display with optional retry action.
   *
   * Never exposes internal error details (stack traces, SQL errors) to users.
   * Use `message` for a safe, human-readable description.
   *
   * Props:
   * - `title`   — short heading (default: "Something went wrong")
   * - `message` — longer description safe to show users (default: generic)
   * - `onRetry` — optional callback; if provided, a Retry button is shown
   *
   * Svelte 5: uses `$props()` rune.
   */

  import Button from './Button.svelte';

  interface Props {
    title?: string;
    message?: string;
    onRetry?: () => void;
  }

  let {
    title = 'Something went wrong',
    message = 'An unexpected error occurred. Please try again, or contact support if the problem persists.',
    onRetry,
  }: Props = $props();
</script>

<div class="flex flex-col items-center justify-center gap-4 py-12 px-4 text-center">
  <!-- Error icon (SVG, no external dependency) -->
  <div class="rounded-full bg-red-500/10 p-3">
    <svg
      class="h-6 w-6 text-red-400"
      xmlns="http://www.w3.org/2000/svg"
      fill="none"
      viewBox="0 0 24 24"
      stroke="currentColor"
      stroke-width="2"
      aria-hidden="true"
    >
      <path
        stroke-linecap="round"
        stroke-linejoin="round"
        d="M12 9v3m0 3h.01M10.29 3.86L1.82 18a2 2 0 001.71 3h16.94a2 2 0 001.71-3L13.71 3.86a2 2 0 00-3.42 0z"
      />
    </svg>
  </div>

  <div class="space-y-1">
    <h2 class="text-base font-semibold text-text-primary">{title}</h2>
    <p class="text-sm text-text-secondary max-w-sm">{message}</p>
  </div>

  {#if onRetry}
    <Button variant="secondary" onclick={onRetry}>
      Try again
    </Button>
  {/if}
</div>
