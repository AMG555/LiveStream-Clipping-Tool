<script lang="ts">
  /**
   * App-shell error boundary — catches errors within authenticated app pages.
   *
   * Rendered inside the (app) route group, so the sidebar and chrome are
   * still visible. This prevents the entire app from going blank on a single
   * page failure (e.g. a dashboard widget that fails to load).
   *
   * ## Security: generic user-facing messages
   * Internal error details, stack traces, and DB error messages are never shown.
   * All sensitive details are logged server-side via `tracing`.
   */

  import { page } from '$app/stores';
  import { notifications } from '$lib/stores/notifications';

  const STATUS_MESSAGES: Record<number, string> = {
    400: 'The request was invalid.',
    401: 'Your session has expired. Please sign in again.',
    403: 'You do not have permission to perform this action.',
    404: 'The resource you requested could not be found.',
    409: 'A conflict occurred — another editor may have changed this at the same time.',
    422: 'The submitted data was invalid. Please check your inputs.',
    429: 'Too many requests. Please wait a moment and try again.',
    500: 'Something went wrong on our end.',
    503: 'The service is temporarily unavailable.',
  };

  $: status = $page.status ?? 500;
  $: friendlyMessage = STATUS_MESSAGES[status] ?? 'An unexpected error occurred.';
  $: isAuth = status === 401;
</script>

<div class="flex-1 flex items-center justify-center px-6 py-16">
  <div class="text-center max-w-sm">

    <!-- Icon -->
    <div class="mx-auto w-14 h-14 rounded-full bg-red-900/20 border border-red-700/50 flex items-center justify-center mb-5">
      <svg class="h-7 w-7 text-red-400" fill="none" viewBox="0 0 24 24" stroke="currentColor" aria-hidden="true">
        <path stroke-linecap="round" stroke-linejoin="round" stroke-width="1.5"
          d="M12 9v4m0 4h.01M10.29 3.86L1.82 18a2 2 0 001.71 3h16.94a2 2 0 001.71-3L13.71 3.86a2 2 0 00-3.42 0z" />
      </svg>
    </div>

    <!-- Heading -->
    <h2 class="text-xl font-semibold text-text-primary mb-2">
      {isAuth ? 'Session expired' : 'Something went wrong'}
    </h2>

    <!-- Generic message only — no stack trace -->
    <p class="text-sm text-text-secondary mb-6">
      {friendlyMessage}
    </p>

    <!-- Recovery actions -->
    <div class="flex flex-col gap-2">
      {#if isAuth}
        <a
          href="/login"
          class="
            inline-flex items-center justify-center w-full px-4 py-2.5
            bg-accent text-white text-sm font-medium rounded
            hover:bg-accent-hover transition-colors
            focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-accent
          "
        >
          Sign in again
        </a>
      {:else}
        <button
          on:click={() => location.reload()}
          class="
            inline-flex items-center justify-center w-full px-4 py-2.5
            bg-accent text-white text-sm font-medium rounded
            hover:bg-accent-hover transition-colors
            focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-accent
          "
        >
          Reload page
        </button>
        <a
          href="/dashboard"
          class="
            inline-flex items-center justify-center w-full px-4 py-2.5
            border border-border text-text-secondary text-sm rounded
            hover:text-text-primary hover:bg-surface-hover transition-colors
            focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-accent
          "
        >
          Go to Dashboard
        </a>
      {/if}
    </div>

    <p class="mt-6 text-xs text-text-secondary">
      If the problem persists, contact
      <a href="mailto:support@clippingtool.com" class="underline hover:text-text-primary">
        support
      </a>.
    </p>

  </div>
</div>
