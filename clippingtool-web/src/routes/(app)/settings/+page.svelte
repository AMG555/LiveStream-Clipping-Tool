<script lang="ts">
  /**
   * Settings page — enterprise grade.
   * Security: users may NOT change their own email, role, or org membership here.
   * Only display_name is user-editable (allowlist enforced server-side too).
   */
  import { auth } from '$lib/stores/auth';
  import { patch } from '$lib/api/client';
  import { signOut } from '$lib/auth/supabase';
  import { notifications } from '$lib/stores/notifications';

  // ── Profile edit ──────────────────────────────────────────────────────────
  let editingName    = false;
  let newDisplayName = '';
  let savingName     = false;

  function startEditName() {
    newDisplayName = $auth.user?.displayName ?? '';
    editingName    = true;
  }

  function cancelEditName() {
    editingName    = false;
    newDisplayName = '';
  }

  async function saveDisplayName() {
    const trimmed = newDisplayName.trim().slice(0, 120);
    if (!trimmed) return;

    savingName = true;
    try {
      await patch('/v1/users/me', { display_name: trimmed });
      notifications.success('Display name updated.');
      editingName = false;
    } catch {
      notifications.error('Failed to update display name. Please try again.');
    } finally {
      savingName = false;
    }
  }

  async function handleSignOut() {
    await signOut();
  }

  // ── Danger zone ───────────────────────────────────────────────────────────
  let deleteConfirmText = '';
  let deletingAccount   = false;
  $: deleteConfirmed = deleteConfirmText === 'delete my account';

  // User initials for avatar
  $: initials = (() => {
    const name = $auth.user?.displayName ?? $auth.user?.email ?? '';
    return name.trim().split(/\s+/).map((w: string) => w[0]).slice(0, 2).join('').toUpperCase() || '?';
  })();
</script>

<svelte:head><title>Settings — ClippingTool</title></svelte:head>

<div class="h-full overflow-auto animate-fade-in">
  <div class="px-8 pt-8 pb-16 max-w-2xl mx-auto">

    <!-- ── Page header ────────────────────────────────────────────────────── -->
    <div class="mb-8 animate-slide-up">
      <h1 class="page-title">Settings</h1>
      <p class="page-subtitle">Manage your account preferences and security.</p>
    </div>

    <!-- ── Profile ────────────────────────────────────────────────────────── -->
    <section class="mb-5 animate-slide-up" style="animation-delay:0.05s">
      <p class="section-label">Profile</p>
      <div class="card divide-y divide-border/60">

        <!-- Avatar + identity overview -->
        <div class="px-5 py-5 flex items-center gap-4">
          <!-- Avatar -->
          <div class="w-12 h-12 rounded-full bg-gradient-accent flex items-center justify-center
                      shrink-0 shadow-glow-accent/30 shadow-md">
            <span class="text-[14px] font-bold text-white tracking-wide">{initials}</span>
          </div>
          <div class="flex-1 min-w-0">
            <p class="text-[14px] font-semibold text-text-primary leading-snug">
              {$auth.user?.displayName || $auth.user?.email || 'Unknown user'}
            </p>
            <p class="text-[12px] text-text-muted mt-0.5">{$auth.user?.email ?? '—'}</p>
          </div>
          <span class="tag tag-neutral shrink-0 hidden sm:inline-flex">
            <svg class="h-3 w-3" fill="none" viewBox="0 0 24 24" stroke="currentColor" aria-hidden="true">
              <path stroke-linecap="round" stroke-linejoin="round" stroke-width="2"
                d="M9 12l2 2 4-4m5.618-4.016A11.955 11.955 0 0112 2.944a11.955 11.955 0 01-8.618 3.04A12.02 12.02 0 003 9c0 5.591 3.824 10.29 9 11.622 5.176-1.332 9-6.03 9-11.622 0-1.042-.133-2.052-.382-3.016z"/>
            </svg>
            Supabase managed
          </span>
        </div>

        <!-- Email — read-only -->
        <div class="px-5 py-4 flex items-center justify-between gap-4">
          <div class="min-w-0">
            <p class="text-[11px] text-text-muted mb-0.5">Email address</p>
            <p class="text-[13px] font-medium text-text-primary">{$auth.user?.email ?? '—'}</p>
          </div>
          <span class="text-[11px] text-text-muted bg-surface-elevated px-2 py-1 rounded shrink-0">
            Read-only
          </span>
        </div>

        <!-- Display name — editable -->
        <div class="px-5 py-4">
          <div class="flex items-start justify-between gap-4">
            <div class="flex-1 min-w-0">
              <p class="text-[11px] text-text-muted mb-1">Display name</p>
              {#if editingName}
                <div class="flex items-center gap-2">
                  <input
                    type="text"
                    bind:value={newDisplayName}
                    maxlength="120"
                    placeholder="Your display name"
                    class="input flex-1"
                    on:keydown={(e) => {
                      if (e.key === 'Enter')  saveDisplayName();
                      if (e.key === 'Escape') cancelEditName();
                    }}
                    aria-label="Display name"
                  />
                  <button
                    on:click={saveDisplayName}
                    disabled={savingName || !newDisplayName.trim()}
                    class="btn-primary btn-sm shrink-0"
                  >
                    {savingName ? 'Saving…' : 'Save'}
                  </button>
                  <button
                    on:click={cancelEditName}
                    class="btn-ghost btn-sm shrink-0"
                  >
                    Cancel
                  </button>
                </div>
                <p class="text-[11px] text-text-muted mt-1">
                  Press <kbd>Enter</kbd> to save · <kbd>Esc</kbd> to cancel
                </p>
              {:else}
                <p class="text-[13px] font-medium">
                  {#if $auth.user?.displayName}
                    <span class="text-text-primary">{$auth.user.displayName}</span>
                  {:else}
                    <span class="text-text-muted italic">Not set</span>
                  {/if}
                </p>
              {/if}
            </div>
            {#if !editingName}
              <button
                on:click={startEditName}
                class="btn-secondary btn-sm shrink-0"
                aria-label="Edit display name"
              >
                <svg class="h-3.5 w-3.5" fill="none" viewBox="0 0 24 24" stroke="currentColor" aria-hidden="true">
                  <path stroke-linecap="round" stroke-linejoin="round" stroke-width="2"
                    d="M11 5H6a2 2 0 00-2 2v11a2 2 0 002 2h11a2 2 0 002-2v-5m-1.414-9.414a2 2 0 112.828 2.828L11.828 15H9v-2.828l8.586-8.586z"/>
                </svg>
                Edit
              </button>
            {/if}
          </div>
        </div>

      </div>
    </section>

    <!-- ── Authentication ─────────────────────────────────────────────────── -->
    <section class="mb-5 animate-slide-up" style="animation-delay:0.1s">
      <p class="section-label">Authentication</p>
      <div class="card divide-y divide-border/60">

        <div class="px-5 py-4 flex items-center justify-between gap-4">
          <div class="flex items-center gap-3">
            <div class="w-8 h-8 rounded-lg bg-surface-elevated border border-border
                        flex items-center justify-center shrink-0">
              <svg class="h-4 w-4 text-text-secondary" fill="none" viewBox="0 0 24 24" stroke="currentColor" aria-hidden="true">
                <path stroke-linecap="round" stroke-linejoin="round" stroke-width="2"
                  d="M12 15v2m-6 4h12a2 2 0 002-2v-6a2 2 0 00-2-2H6a2 2 0 00-2 2v6a2 2 0 002 2zm10-10V7a4 4 0 00-8 0v4h8z"/>
              </svg>
            </div>
            <div>
              <p class="text-[13px] font-medium text-text-primary">Password &amp; MFA</p>
              <p class="text-[11px] text-text-muted mt-0.5">
                Managed via Supabase Auth. Includes MFA, social logins, session management.
              </p>
            </div>
          </div>
          <span class="tag tag-neutral shrink-0">External</span>
        </div>

        <div class="px-5 py-4 flex items-center justify-between gap-4">
          <div class="flex items-center gap-3">
            <div class="w-8 h-8 rounded-lg bg-surface-elevated border border-border
                        flex items-center justify-center shrink-0">
              <svg class="h-4 w-4 text-text-secondary" fill="none" viewBox="0 0 24 24" stroke="currentColor" aria-hidden="true">
                <path stroke-linecap="round" stroke-linejoin="round" stroke-width="2"
                  d="M9.75 17L9 20l-1 1h8l-1-1-.75-3M3 13h18M5 17H4a2 2 0 01-2-2V5a2 2 0 012-2h16a2 2 0 012 2v10a2 2 0 01-2 2h-1"/>
              </svg>
            </div>
            <div>
              <p class="text-[13px] font-medium text-text-primary">Active sessions</p>
              <p class="text-[11px] text-text-muted mt-0.5">
                View and revoke active sessions via your Supabase account security settings.
              </p>
            </div>
          </div>
        </div>

      </div>
    </section>

    <!-- ── Organization ───────────────────────────────────────────────────── -->
    <section class="mb-5 animate-slide-up" style="animation-delay:0.15s">
      <p class="section-label">Organization</p>
      <div class="card px-5 py-4">
        <div class="flex items-start gap-3">
          <div class="w-8 h-8 rounded-lg bg-surface-elevated border border-border
                      flex items-center justify-center shrink-0 mt-0.5">
            <svg class="h-4 w-4 text-text-secondary" fill="none" viewBox="0 0 24 24" stroke="currentColor" aria-hidden="true">
              <path stroke-linecap="round" stroke-linejoin="round" stroke-width="2"
                d="M19 21V5a2 2 0 00-2-2H7a2 2 0 00-2 2v16m14 0h2m-2 0h-5m-9 0H3m2 0h5M9 7h1m-1 4h1m4-4h1m-1 4h1m-5 10v-5a1 1 0 011-1h2a1 1 0 011 1v5m-4 0h4"/>
            </svg>
          </div>
          <div>
            <p class="text-[13px] font-medium text-text-primary">Organization management</p>
            <p class="text-[12px] text-text-secondary mt-0.5 leading-relaxed">
              Members, billing, and plan management is available to Owners and Administrators.
              Full organization settings coming in the next release.
            </p>
          </div>
        </div>
      </div>
    </section>

    <!-- ── Privacy & Data Rights ──────────────────────────────────────────── -->
    <section class="mb-5 animate-slide-up" style="animation-delay:0.2s">
      <p class="section-label">Privacy &amp; Data Rights</p>
      <div class="card divide-y divide-border/60">

        <a
          href="/data-rights"
          class="px-5 py-4 flex items-center justify-between gap-4
                 hover:bg-surface-hover transition-colors group"
          aria-label="Manage your data rights under the DPDP Act"
        >
          <div class="flex items-center gap-3">
            <div class="w-8 h-8 rounded-lg bg-surface-elevated border border-border
                        flex items-center justify-center shrink-0">
              <svg class="h-4 w-4 text-text-secondary" fill="none" viewBox="0 0 24 24" stroke="currentColor" aria-hidden="true">
                <path stroke-linecap="round" stroke-linejoin="round" stroke-width="2"
                  d="M9 12h6m-6 4h6m2 5H7a2 2 0 01-2-2V5a2 2 0 012-2h5.586a1 1 0 01.707.293l5.414 5.414a1 1 0 01.293.707V19a2 2 0 01-2 2z"/>
              </svg>
            </div>
            <div>
              <p class="text-[13px] font-medium text-text-primary">Data Rights (DPDP Act)</p>
              <p class="text-[11px] text-text-muted mt-0.5">
                Request data access, correction, or erasure.
              </p>
            </div>
          </div>
          <svg class="h-4 w-4 text-text-muted group-hover:text-text-secondary transition-colors shrink-0"
               fill="none" viewBox="0 0 24 24" stroke="currentColor" aria-hidden="true">
            <path stroke-linecap="round" stroke-linejoin="round" stroke-width="2" d="M9 5l7 7-7 7"/>
          </svg>
        </a>

        <a
          href="/privacy"
          class="px-5 py-4 flex items-center justify-between gap-4
                 hover:bg-surface-hover transition-colors group"
          aria-label="View Privacy Policy"
        >
          <div class="flex items-center gap-3">
            <div class="w-8 h-8 rounded-lg bg-surface-elevated border border-border
                        flex items-center justify-center shrink-0">
              <svg class="h-4 w-4 text-text-secondary" fill="none" viewBox="0 0 24 24" stroke="currentColor" aria-hidden="true">
                <path stroke-linecap="round" stroke-linejoin="round" stroke-width="2"
                  d="M9 12l2 2 4-4m5.618-4.016A11.955 11.955 0 0112 2.944a11.955 11.955 0 01-8.618 3.04A12.02 12.02 0 003 9c0 5.591 3.824 10.29 9 11.622 5.176-1.332 9-6.03 9-11.622 0-1.042-.133-2.052-.382-3.016z"/>
              </svg>
            </div>
            <p class="text-[13px] font-medium text-text-primary">Privacy Policy</p>
          </div>
          <svg class="h-4 w-4 text-text-muted group-hover:text-text-secondary transition-colors shrink-0"
               fill="none" viewBox="0 0 24 24" stroke="currentColor" aria-hidden="true">
            <path stroke-linecap="round" stroke-linejoin="round" stroke-width="2" d="M9 5l7 7-7 7"/>
          </svg>
        </a>

      </div>
    </section>

    <!-- ── Danger Zone ────────────────────────────────────────────────────── -->
    <section class="animate-slide-up" style="animation-delay:0.25s">
      <p class="text-[11px] font-semibold text-status-error/60 uppercase tracking-[0.08em] mb-3">
        Danger Zone
      </p>
      <div class="bg-surface border border-status-error/20 rounded-xl divide-y divide-status-error/10
                  shadow-[0_0_0_1px_rgba(239,68,68,0.05)]">

        <!-- Sign out -->
        <div class="px-5 py-4 flex items-center justify-between gap-4">
          <div class="flex items-center gap-3">
            <div class="w-8 h-8 rounded-lg bg-status-error/5 border border-status-error/20
                        flex items-center justify-center shrink-0">
              <svg class="h-4 w-4 text-status-error/70" fill="none" viewBox="0 0 24 24" stroke="currentColor" aria-hidden="true">
                <path stroke-linecap="round" stroke-linejoin="round" stroke-width="2"
                  d="M17 16l4-4m0 0l-4-4m4 4H7m6 4v1a3 3 0 01-3 3H6a3 3 0 01-3-3V7a3 3 0 013-3h4a3 3 0 013 3v1"/>
              </svg>
            </div>
            <div>
              <p class="text-[13px] font-medium text-text-primary">Sign out</p>
              <p class="text-[11px] text-text-muted mt-0.5">End your current session on this browser.</p>
            </div>
          </div>
          <button
            on:click={handleSignOut}
            class="btn-danger btn-sm shrink-0"
          >
            Sign out
          </button>
        </div>

        <!-- Delete account -->
        <div class="px-5 py-5">
          <div class="flex items-start gap-3 mb-4">
            <div class="w-8 h-8 rounded-lg bg-status-error/5 border border-status-error/20
                        flex items-center justify-center shrink-0 mt-0.5">
              <svg class="h-4 w-4 text-status-error/70" fill="none" viewBox="0 0 24 24" stroke="currentColor" aria-hidden="true">
                <path stroke-linecap="round" stroke-linejoin="round" stroke-width="2"
                  d="M19 7l-.867 12.142A2 2 0 0116.138 21H7.862a2 2 0 01-1.995-1.858L5 7m5 4v6m4-6v6m1-10V4a1 1 0 00-1-1h-4a1 1 0 00-1 1v3M4 7h16"/>
              </svg>
            </div>
            <div>
              <p class="text-[13px] font-semibold text-status-error">Delete account</p>
              <p class="text-[12px] text-text-secondary mt-0.5 leading-relaxed">
                Permanently delete your account and all associated data.
                This action <strong class="text-text-primary">cannot be undone</strong>.
              </p>
            </div>
          </div>

          <div class="space-y-2.5">
            <p class="text-[12px] text-text-muted">
              Type <code class="font-mono text-[11px] bg-background px-1.5 py-0.5 rounded border border-border text-text-secondary">delete my account</code> to confirm:
            </p>
            <div class="flex gap-2">
              <input
                type="text"
                bind:value={deleteConfirmText}
                placeholder="delete my account"
                autocomplete="off"
                class="input border-status-error/30 focus:border-status-error/60 focus:ring-status-error/20 flex-1"
                aria-label="Confirm account deletion by typing 'delete my account'"
              />
              <button
                disabled={!deleteConfirmed || deletingAccount}
                class="btn-danger shrink-0"
              >
                {deletingAccount ? 'Deleting…' : 'Delete'}
              </button>
            </div>
            <p class="text-[11px] text-text-muted">
              To exercise your right to erasure under the DPDP Act, visit
              <a href="/data-rights" class="text-accent hover:underline">Data Rights</a>.
            </p>
          </div>

        </div>

      </div>
    </section>

  </div>
</div>
