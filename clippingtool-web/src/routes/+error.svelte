<script lang="ts">
  /**
   * Global error boundary — catches unhandled SvelteKit errors at the root level.
   *
   * Shown when:
   * - A `+page.ts` / `+layout.ts` `load()` throws and is not caught in a nested +error.svelte
   * - A page is not found (404)
   * - An unexpected runtime error occurs during routing
   *
   * ## Security: generic user-facing messages
   * The `message` from SvelteKit's error event is shown only when it is one of the
   * well-known safe values. Stack traces and internal error details are NEVER shown.
   */

  import { page } from '$app/stores';

  // Map HTTP status codes to user-friendly messages
  const STATUS_MESSAGES: Record<number, string> = {
    400: 'The request was invalid. Please check your input and try again.',
    401: 'You need to be signed in to access this page.',
    403: 'You do not have permission to view this page.',
    404: 'The page you are looking for does not exist.',
    429: 'Too many requests. Please slow down and try again in a moment.',
    500: 'Something went wrong on our end. We have been notified.',
    503: 'The service is temporarily unavailable. Please try again shortly.',
  };

  $: status = $page.status ?? 500;
  $: friendlyMessage = STATUS_MESSAGES[status] ?? 'An unexpected error occurred.';
  $: isNotFound = status === 404;
</script>

<svelte:head>
  <title>{isNotFound ? 'Page Not Found' : 'Error'} — ClippingTool</title>
</svelte:head>

<div class="min-h-screen bg-background flex items-center justify-center px-4">
  <div class="text-center max-w-md">

    <!-- Status code badge -->
    <p class="text-6xl font-bold text-accent mb-4" aria-label="HTTP status {status}">
      {status}
    </p>

    <!-- Error heading -->
    <h1 class="text-2xl font-semibold text-text-primary mb-2">
      {isNotFound ? 'Page not found' : 'Something went wrong'}
    </h1>

    <!-- Generic user-friendly message — no stack trace, no internal details -->
    <p class="text-text-secondary mb-8">
      {friendlyMessage}
    </p>

    <!-- Navigation options -->
    <div class="flex flex-col sm:flex-row gap-3 justify-center">
      <a
        href="/"
        class="
          inline-flex items-center justify-center px-5 py-2.5
          bg-accent text-white text-sm font-medium rounded
          hover:bg-accent-hover transition-colors
          focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-accent focus-visible:ring-offset-2
        "
      >
        Go to Home
      </a>
      <button
        on:click={() => history.back()}
        class="
          inline-flex items-center justify-center px-5 py-2.5
          border border-border text-text-secondary text-sm font-medium rounded
          hover:text-text-primary hover:bg-surface-hover transition-colors
          focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-accent focus-visible:ring-offset-2
        "
      >
        Go back
      </button>
    </div>

    <!-- Support link -->
    <p class="mt-8 text-xs text-text-secondary">
      Persistent issues?
      <a href="mailto:support@clippingtool.com" class="underline hover:text-text-primary">
        Contact support
      </a>
    </p>

  </div>
</div>
