<script lang="ts">
  /**
   * Register page — Closed / Invite-Only registration.
   *
   * As per platform security policy:
   * Public self-registration is closed.
   * Organizations and accounts are provisioned exclusively by Platform Administrators.
   * Invited users receive account access and sign in via /login.
   */

  import { goto } from '$app/navigation';
  import { auth, isAuthenticated } from '$lib/stores/auth';

  // Redirect if already authenticated
  $: if ($isAuthenticated) {
    if ($auth.user?.isPlatformAdmin) {
      goto('/admin');
    } else {
      goto('/dashboard');
    }
  }
</script>

<svelte:head>
  <title>Registration Closed — ClippingTool</title>
</svelte:head>

<div class="min-h-screen bg-background flex items-center justify-center p-4">
  <div class="w-full max-w-md">

    <!-- Brand -->
    <div class="text-center mb-8">
      <div class="inline-flex items-center justify-center w-12 h-12 rounded-2xl bg-gradient-accent shadow-glow-accent mb-4">
        <svg class="w-6 h-6 text-white" fill="none" viewBox="0 0 24 24" stroke="currentColor">
          <path stroke-linecap="round" stroke-linejoin="round" stroke-width="2.5"
            d="M14.752 11.168l-3.197-2.132A1 1 0 0010 9.87v4.263a1 1 0 001.555.832l3.197-2.132a1 1 0 000-1.664z"/>
          <path stroke-linecap="round" stroke-linejoin="round" stroke-width="2"
            d="M21 12a9 9 0 11-18 0 9 9 0 0118 0z"/>
        </svg>
      </div>
      <h1 class="text-2xl font-bold text-text-primary tracking-tight">ClippingTool</h1>
      <p class="text-sm text-text-secondary mt-1">Enterprise Video Ingest & Clipping Platform</p>
    </div>

    <!-- Closed Registration Notice Card -->
    <div class="bg-surface-elevated rounded-2xl border border-border/80 p-8 shadow-xl text-center relative overflow-hidden">
      <!-- Glow accent top border -->
      <div class="absolute top-0 left-0 right-0 h-1 bg-gradient-to-r from-accent/40 via-accent to-accent/40"></div>

      <div class="w-12 h-12 rounded-full bg-accent/10 border border-accent/20 mx-auto flex items-center justify-center text-accent mb-5">
        <svg class="w-6 h-6" fill="none" viewBox="0 0 24 24" stroke="currentColor">
          <path stroke-linecap="round" stroke-linejoin="round" stroke-width="2"
            d="M12 15v2m-6 4h12a2 2 0 002-2v-6a2 2 0 00-2-2H6a2 2 0 00-2 2v6a2 2 0 002 2zm10-10V7a4 4 0 00-8 0v4h8z"/>
        </svg>
      </div>

      <h2 class="text-xl font-semibold text-text-primary mb-2">Access by Invitation Only</h2>
      <p class="text-sm text-text-secondary leading-relaxed mb-6">
        ClippingTool is a private broadcast platform. Client organizations and stream channels are provisioned directly by the Platform Super Administrator.
      </p>

      <div class="bg-surface rounded-xl p-4 border border-border/50 text-left text-xs text-text-muted mb-6 space-y-2">
        <div class="flex items-start gap-2">
          <span class="text-accent font-bold">•</span>
          <span><strong>New Client?</strong> Contact the system administrator to provision your organization and stream quota.</span>
        </div>
        <div class="flex items-start gap-2">
          <span class="text-accent font-bold">•</span>
          <span><strong>Invited Team Member?</strong> Your account has already been registered. Sign in below using your invited email.</span>
        </div>
      </div>

      <a
        href="/login"
        class="inline-flex items-center justify-center w-full py-3 px-5 rounded-xl bg-accent hover:bg-accent/90 text-white text-sm font-semibold transition-all duration-150 shadow-glow-accent hover:shadow-glow-accent-lg"
      >
        Proceed to Sign In
      </a>
    </div>

    <p class="text-center text-xs text-text-muted mt-6">
      Protected by enterprise-grade token authorization and role-based access control.
    </p>

  </div>
</div>
