<script lang="ts">
  /**
   * Root landing page.
   *
   * Redirects authenticated users to /dashboard.
   * Unauthenticated users see the public landing page.
   */
  import { onMount } from 'svelte';
  import { goto } from '$app/navigation';
  import { isAuthenticated, isAuthLoading } from '$lib/stores/auth';

  onMount(() => {
    const unsub = isAuthLoading.subscribe((loading) => {
      if (!loading && $isAuthenticated) {
        goto('/dashboard');
        unsub();
      }
    });
    return unsub;
  });
</script>

<svelte:head>
  <title>ClippingTool — Live Streaming & Clipping Platform</title>
</svelte:head>

<div class="min-h-screen flex items-center justify-center bg-background">
  <div class="text-center space-y-6 p-8 max-w-lg">

    <h1 class="text-5xl font-bold text-text-primary tracking-tight">ClippingTool</h1>
    <p class="text-xl text-text-secondary">
      Live streaming, instant clipping, and multi-platform publishing.
    </p>

    <div class="flex gap-4 justify-center pt-4">
      <a href="/login"    class="btn-primary text-base px-6 py-3">Sign in</a>
      <a href="/register" class="btn-secondary text-base px-6 py-3">Create account</a>
    </div>

  </div>
</div>
