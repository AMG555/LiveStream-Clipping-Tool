<script lang="ts">
  /**
   * Auth group layout — wraps /login and /register.
   * Simple centred layout with no app chrome (no sidebar, no nav).
   */
  import { isAuthenticated, isAuthLoading } from '$lib/stores/auth';
  import { goto } from '$app/navigation';
  import { onMount } from 'svelte';

  onMount(() => {
    // If already signed in when landing on an auth page, go to app
    if (!$isAuthLoading && $isAuthenticated) {
      goto('/dashboard');
    }
  });
</script>

<slot />
