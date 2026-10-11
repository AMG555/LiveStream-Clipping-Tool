<script lang="ts">
  import { createEventDispatcher, tick } from 'svelte';

  export let open = false;
  export let title = 'Are you sure?';
  export let message = '';
  export let confirmLabel = 'Confirm';
  export let cancelLabel = 'Cancel';
  /** When true, the confirm button uses a destructive (red) style */
  export let destructive = false;

  const dispatch = createEventDispatcher<{ confirm: void; cancel: void }>();

  let dialogEl: HTMLDivElement;

  function confirm() {
    open = false;
    dispatch('confirm');
  }

  function cancel() {
    open = false;
    dispatch('cancel');
  }

  // Move focus into the modal when it opens
  $: if (open) {
    tick().then(() => {
      const firstBtn = dialogEl?.querySelector<HTMLButtonElement>('button');
      firstBtn?.focus();
    });
  }

  function handleKeyDown(e: KeyboardEvent) {
    if (!open) return;
    if (e.key === 'Escape') { e.preventDefault(); cancel(); return; }

    // Focus trap: keep Tab/Shift+Tab inside the dialog
    if (e.key === 'Tab' && dialogEl) {
      const focusable = Array.from(
        dialogEl.querySelectorAll<HTMLElement>('button, [href], input, select, textarea, [tabindex]:not([tabindex="-1"])')
      ).filter(el => !el.hasAttribute('disabled'));
      if (focusable.length === 0) { e.preventDefault(); return; }
      const first = focusable[0];
      const last  = focusable[focusable.length - 1];
      if (e.shiftKey && document.activeElement === first) {
        e.preventDefault(); last.focus();
      } else if (!e.shiftKey && document.activeElement === last) {
        e.preventDefault(); first.focus();
      }
      return;
    }

    // Enter only confirms when a button is focused inside the modal
    if (e.key === 'Enter') {
      const tag = (document.activeElement as HTMLElement)?.tagName?.toLowerCase();
      if (tag === 'button' && dialogEl?.contains(document.activeElement)) confirm();
    }
  }
</script>

<svelte:window on:keydown={handleKeyDown} />

{#if open}
  <!-- svelte-ignore a11y_click_events_have_key_events -->
  <!-- svelte-ignore a11y_no_noninteractive_element_interactions -->
  <div
    bind:this={dialogEl}
    class="fixed inset-0 z-[60] bg-black/75 backdrop-blur-sm flex items-center justify-center p-4 animate-fade-in"
    role="dialog"
    aria-modal="true"
    aria-labelledby="confirm-modal-title"
    tabindex="-1"
    on:click|self={cancel}
  >
    <div class="card w-full max-w-sm overflow-hidden shadow-card-hover animate-slide-up">
      <!-- Icon + Title -->
      <div class="px-5 pt-5 pb-4 flex items-start gap-3">
        {#if destructive}
          <div class="w-9 h-9 rounded-full bg-status-error/10 border border-status-error/20 flex items-center justify-center shrink-0">
            <svg class="w-4 h-4 text-status-error" fill="none" viewBox="0 0 24 24" stroke="currentColor">
              <path stroke-linecap="round" stroke-linejoin="round" stroke-width="2"
                d="M12 9v2m0 4h.01m-6.938 4h13.856c1.54 0 2.502-1.667 1.732-3L13.732 4c-.77-1.333-2.694-1.333-3.464 0L3.34 16c-.77 1.333.192 3 1.732 3z"/>
            </svg>
          </div>
        {:else}
          <div class="w-9 h-9 rounded-full bg-accent/10 border border-accent/20 flex items-center justify-center shrink-0">
            <svg class="w-4 h-4 text-accent" fill="none" viewBox="0 0 24 24" stroke="currentColor">
              <path stroke-linecap="round" stroke-linejoin="round" stroke-width="2"
                d="M8.228 9c.549-1.165 2.03-2 3.772-2 2.21 0 4 1.343 4 3 0 1.4-1.278 2.575-3.006 2.907-.542.104-.994.54-.994 1.093m0 3h.01M21 12a9 9 0 11-18 0 9 9 0 0118 0z"/>
            </svg>
          </div>
        {/if}

        <div class="flex-1 min-w-0 pt-1">
          <h2 id="confirm-modal-title" class="text-sm font-semibold text-text-primary leading-tight">
            {title}
          </h2>
          {#if message}
            <p class="text-xs text-text-secondary mt-1.5 leading-relaxed">{message}</p>
          {/if}
        </div>
      </div>

      <!-- Actions -->
      <div class="px-5 pb-5 flex items-center justify-end gap-2">
        <button
          on:click={cancel}
          class="btn-secondary btn-sm"
        >
          {cancelLabel}
        </button>
        <button
          on:click={confirm}
          class="{destructive ? 'btn-danger' : 'btn-primary'} btn-sm"
        >
          {confirmLabel}
        </button>
      </div>
    </div>
  </div>
{/if}
