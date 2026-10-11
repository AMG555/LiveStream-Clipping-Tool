<script lang="ts">
  /**
   * ToastContainer — renders a stack of toast notifications.
   *
   * Mount once in the app-shell layout. Toasts are driven by the
   * notifications store (stores/notifications.ts). Each toast auto-dismisses
   * based on the `duration` set when pushed (0 = persistent until dismissed).
   *
   * Accessibility:
   * - Non-error toasts use role="status" aria-live="polite"
   * - Error toasts use role="alert" aria-live="assertive" (screen-reader priority)
   *
   * Svelte 5: uses store subscription with `$notifications` reactive expression.
   * No `on:click` directives — uses `onclick` prop syntax.
   */

  import { notifications } from '$lib/stores/notifications';
  import type { NotificationSeverity } from '$lib/stores/notifications';

  const severityStyles: Record<NotificationSeverity, string> = {
    success: 'border-green-700 bg-green-950 text-green-300',
    error:   'border-red-700   bg-red-950   text-red-300',
    warning: 'border-yellow-700 bg-yellow-950 text-yellow-300',
    info:    'border-border     bg-surface    text-text-primary',
  };

  const severityIcon: Record<NotificationSeverity, string> = {
    success: '✓',
    error:   '✕',
    warning: '⚠',
    info:    'ℹ',
  };

  function dismiss(id: string) {
    notifications.dismiss(id);
  }
</script>

<!--
  Fixed overlay stack — bottom-right corner.
  `pointer-events-none` on the container so it never blocks underlying content;
  `pointer-events-auto` re-enabled on each individual toast.
-->
<div
  class="fixed bottom-4 right-4 z-50 flex flex-col gap-2 w-80 pointer-events-none"
  aria-label="Notifications"
>
  {#each $notifications as toast (toast.id)}
    <div
      role={toast.severity === 'error' ? 'alert' : 'status'}
      aria-live={toast.severity === 'error' ? 'assertive' : 'polite'}
      class="
        pointer-events-auto
        flex items-start gap-3
        px-4 py-3 rounded-lg border shadow-lg
        text-sm
        {severityStyles[toast.severity] ?? severityStyles.info}
      "
    >
      <!-- Severity icon -->
      <span class="shrink-0 text-base leading-none mt-0.5" aria-hidden="true">
        {severityIcon[toast.severity] ?? severityIcon.info}
      </span>

      <!-- Message text -->
      <p class="flex-1 leading-snug break-words">{toast.message}</p>

      <!-- Manual dismiss button (always visible — required for persistent error toasts) -->
      <button
        onclick={() => dismiss(toast.id)}
        class="
          shrink-0 ml-1 opacity-60 hover:opacity-100 transition-opacity
          rounded focus-visible:outline-none focus-visible:ring-2
          focus-visible:ring-offset-1 focus-visible:ring-accent
        "
        aria-label="Dismiss notification"
      >
        <svg
          class="h-4 w-4"
          fill="none"
          viewBox="0 0 24 24"
          stroke="currentColor"
          aria-hidden="true"
        >
          <path
            stroke-linecap="round"
            stroke-linejoin="round"
            stroke-width="2"
            d="M6 18L18 6M6 6l12 12"
          />
        </svg>
      </button>
    </div>
  {/each}
</div>
