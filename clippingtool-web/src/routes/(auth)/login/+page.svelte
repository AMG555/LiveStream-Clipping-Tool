<script lang="ts">
  /**
   * Login page — Supabase Auth sign-in with Google OAuth and Email/Password.
   *
   * Platform Routing Rules:
   *  - Platform Super Admin (email in PLATFORM_ADMIN_EMAILS) -> automatically redirected to /admin
   *  - Client Organizations / Team Members -> redirected to /dashboard
   *  - Closed registration: Public users without an invitation/admin grant are rejected at API layer.
   */

  import { goto } from '$app/navigation';
  import { auth, isAuthenticated } from '$lib/stores/auth';
  import { signInWithPassword, signInWithGoogle } from '$lib/auth/supabase';

  // Role-aware redirect when authenticated
  $: if ($isAuthenticated) {
    if ($auth.user?.isPlatformAdmin) {
      goto('/admin');
    } else {
      goto('/dashboard');
    }
  }

  let email = '';
  let password = '';
  let isSubmitting = false;
  let isGoogleSubmitting = false;
  let errorMessage = '';

  async function handleGoogleSignIn() {
    errorMessage = '';
    isGoogleSubmitting = true;
    try {
      await signInWithGoogle();
    } catch (err) {
      errorMessage = 'Failed to connect to Google sign-in. Please try again.';
      if (import.meta.env.DEV) {
        const msg = err instanceof Error ? err.message : String(err);
        console.error('[login] Google sign-in error:', msg);
      }
    } finally {
      isGoogleSubmitting = false;
    }
  }

  async function handleSubmit(e: SubmitEvent) {
    e.preventDefault();
    errorMessage = '';
    isSubmitting = true;

    try {
      await signInWithPassword(email, password);
      // Root layout's onAuthStateChange fires -> syncProfile sets auth.user -> $: reactive block redirects
    } catch (err) {
      errorMessage = 'Invalid email or password. Please verify your credentials or invitation.';
      if (import.meta.env.DEV) {
        const msg = err instanceof Error ? err.message : String(err);
        console.error('[login] Sign-in error:', msg);
      }
    } finally {
      isSubmitting = false;
    }
  }
</script>

<svelte:head>
  <title>Sign In — ClippingTool</title>
</svelte:head>

<div class="min-h-screen bg-background flex items-center justify-center p-4">
  <div class="w-full max-w-sm">

    <!-- Brand Header -->
    <div class="text-center mb-8">
      <div class="inline-flex items-center justify-center w-11 h-11 rounded-2xl bg-gradient-accent shadow-glow-accent mb-4">
        <svg class="w-5 h-5 text-white" fill="none" viewBox="0 0 24 24" stroke="currentColor">
          <path stroke-linecap="round" stroke-linejoin="round" stroke-width="2.5"
            d="M14.752 11.168l-3.197-2.132A1 1 0 0010 9.87v4.263a1 1 0 001.555.832l3.197-2.132a1 1 0 000-1.664z"/>
          <path stroke-linecap="round" stroke-linejoin="round" stroke-width="2"
            d="M21 12a9 9 0 11-18 0 9 9 0 0118 0z"/>
        </svg>
      </div>
      <h1 class="text-2xl font-bold text-text-primary tracking-tight">ClippingTool</h1>
      <p class="text-xs text-text-secondary mt-1">Sign in with your authorized platform account</p>
    </div>

    <!-- Sign-in card -->
    <div class="bg-surface-elevated rounded-2xl border border-border/70 p-6 shadow-xl space-y-5">

      {#if errorMessage}
        <div class="px-3.5 py-3 rounded-xl bg-red-500/10 border border-red-500/30 text-red-400 text-xs flex items-center gap-2">
          <svg class="w-4 h-4 flex-shrink-0" fill="none" viewBox="0 0 24 24" stroke="currentColor">
            <path stroke-linecap="round" stroke-linejoin="round" stroke-width="2"
              d="M12 8v4m0 4h.01M21 12a9 9 0 11-18 0 9 9 0 0118 0z"/>
          </svg>
          <span>{errorMessage}</span>
        </div>
      {/if}

      <!-- Google OAuth Sign-in Button -->
      <button
        type="button"
        on:click={handleGoogleSignIn}
        disabled={isGoogleSubmitting || isSubmitting}
        class="w-full py-2.5 px-4 rounded-xl bg-surface hover:bg-surface-hover active:bg-surface border border-border/80 text-text-primary text-sm font-medium transition-all duration-150 flex items-center justify-center gap-3 disabled:opacity-50 disabled:cursor-not-allowed shadow-sm"
      >
        <svg class="w-4 h-4" viewBox="0 0 24 24">
          <path
            fill="#4285F4"
            d="M23.745 12.27c0-.7-.06-1.4-.19-2.07H12v4.51h6.6c-.29 1.52-1.14 2.82-2.4 3.68v3.05h3.88c2.27-2.09 3.66-5.17 3.66-9.17z"
          />
          <path
            fill="#34A853"
            d="M12 24c3.24 0 5.95-1.08 7.93-2.91l-3.88-3.05c-1.08.72-2.45 1.16-4.05 1.16-3.12 0-5.77-2.1-6.72-4.93H1.25v3.15C3.26 21.36 7.34 24 12 24z"
          />
          <path
            fill="#FBBC05"
            d="M5.28 14.27A7.18 7.18 0 0 1 4.9 12c0-.79.14-1.57.38-2.27V6.58H1.25A11.96 11.96 0 0 0 0 12c0 1.92.45 3.74 1.25 5.42l4.03-3.15z"
          />
          <path
            fill="#EA4335"
            d="M12 4.75c1.77 0 3.35.61 4.6 1.8l3.42-3.42C17.95 1.19 15.24 0 12 0 7.34 0 3.26 2.64 1.25 6.58l4.03 3.15c.95-2.83 3.6-4.98 6.72-4.98z"
          />
        </svg>
        <span>Continue with Google</span>
      </button>

      <div class="relative flex items-center justify-center">
        <div class="border-t border-border/60 w-full"></div>
        <span class="bg-surface-elevated px-3 text-[11px] text-text-muted uppercase tracking-wider font-semibold">
          or password
        </span>
      </div>

      <form on:submit={handleSubmit} novalidate class="space-y-4">

        <!-- Email -->
        <div>
          <label for="email" class="block text-xs font-medium text-text-secondary mb-1.5">
            Email address
          </label>
          <input
            id="email"
            type="email"
            autocomplete="email"
            required
            bind:value={email}
            disabled={isSubmitting || isGoogleSubmitting}
            class="w-full px-3 py-2 rounded-lg bg-background border border-border/70
                   text-text-primary text-sm placeholder:text-text-muted
                   focus:outline-none focus:ring-1 focus:ring-accent focus:border-accent
                   disabled:opacity-50 transition-colors"
            placeholder="you@company.com"
          />
        </div>

        <!-- Password -->
        <div>
          <label for="password" class="block text-xs font-medium text-text-secondary mb-1.5">
            Password
          </label>
          <input
            id="password"
            type="password"
            autocomplete="current-password"
            required
            bind:value={password}
            disabled={isSubmitting || isGoogleSubmitting}
            class="w-full px-3 py-2 rounded-lg bg-background border border-border/70
                   text-text-primary text-sm placeholder:text-text-muted
                   focus:outline-none focus:ring-1 focus:ring-accent focus:border-accent
                   disabled:opacity-50 transition-colors"
            placeholder="••••••••"
          />
        </div>

        <!-- Submit -->
        <button
          type="submit"
          disabled={isSubmitting || isGoogleSubmitting || !email || !password}
          class="w-full py-2.5 px-4 rounded-xl bg-accent hover:bg-accent/90 text-white text-sm
                 font-semibold transition-all duration-150 disabled:opacity-50 disabled:cursor-not-allowed
                 focus:outline-none focus:ring-2 focus:ring-accent/40 shadow-glow-accent"
        >
          {#if isSubmitting}
            <span class="flex items-center justify-center gap-2">
              <svg class="animate-spin w-4 h-4" fill="none" viewBox="0 0 24 24">
                <circle class="opacity-25" cx="12" cy="12" r="10" stroke="currentColor" stroke-width="4"/>
                <path class="opacity-75" fill="currentColor" d="M4 12a8 8 0 018-8V0C5.373 0 0 5.373 0 12h4z"/>
              </svg>
              Signing in…
            </span>
          {:else}
            Sign in
          {/if}
        </button>

      </form>

    </div>

    <!-- Closed platform notice -->
    <p class="text-center text-xs text-text-muted mt-5 leading-relaxed">
      Registration is invite-only.<br />
      Accounts are provisioned by your system administrator.
    </p>

  </div>
</div>
