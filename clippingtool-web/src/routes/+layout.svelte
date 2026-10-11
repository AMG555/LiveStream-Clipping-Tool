<script lang="ts">
  /**
   * Root layout — initialises Supabase Auth on every page load.
   *
   * This is the single place where auth is initialised. It:
   *  1. Reads the current Supabase session on mount
   *  2. Subscribes to auth state changes (sign-in, sign-out, token refresh)
   *  3. Fetches the ClippingTool profile (GET /v1/auth/me) once signed in
   *  4. Populates the auth store for all child routes
   *
   * Runs in the browser only (onMount guard). SSR pages never see session data
   * here — use the server-side Supabase client in +page.server.ts if needed.
   */

  import { onMount, onDestroy } from 'svelte';
  import { goto } from '$app/navigation';
  import { page } from '$app/stores';
  import { auth } from '$lib/stores/auth';
  import { consent } from '$lib/stores/consent';
  import { getSupabaseClient, getToken, onAuthStateChange } from '$lib/auth/supabase';
  import { get_ } from '$lib/api/client';
  import ConsentBanner from '$lib/components/ConsentBanner.svelte';
  import '../app.css';

  let unsubscribeAuth: (() => void) | null = null;

  /**
   * Fetch the ClippingTool user profile from the Rust API.
   * Called after a confirmed Supabase session.
   */
  async function syncProfile(): Promise<void> {
    try {
      const me = await get_<{
        id: string;
        auth_user_id: string;
        email: string;
        display_name: string | null;
        avatar_url?: string | null;
        is_platform_admin?: boolean;
      }>('/v1/auth/me');

      const isPlatformAdmin = me.is_platform_admin ?? false;

      auth.setUser({
        id:              me.id,
        authUserId:      me.auth_user_id,
        email:           me.email,
        displayName:     me.display_name,
        avatarUrl:       me.avatar_url ?? null,
        isPlatformAdmin,
      });

      // Redirect platform admins immediately — before any child layout renders.
      // Admin routes live outside (app)/ so we catch them here in the root layout.
      if (isPlatformAdmin && !$page.url.pathname.startsWith('/admin')) {
        goto('/admin');
      }
    } catch (err) {
      // Log only in dev — never log JWTs or stack traces to the browser console.
      if (import.meta.env.DEV) {
        const msg = err instanceof Error ? err.message : String(err);
        // eslint-disable-next-line no-console
        console.error('[auth] Failed to fetch user profile:', msg);
      }
      auth.clearUser();
    }
  }

  onMount(async () => {
    // Hydrate consent preferences from localStorage on every page load.
    consent.hydrate();

    // ── DEV AUTH BYPASS ──────────────────────────────────────────────────────
    // If VITE_DEV_AUTH_BYPASS=true, the auth store is pre-populated with a mock
    // dev user. Skip Supabase init entirely — no network calls, no redirects.
    if (import.meta.env.DEV && import.meta.env.VITE_DEV_AUTH_BYPASS === 'true') {
      return;
    }

    try {
      const supabase = getSupabaseClient();

      // ── 1. Read current session immediately (no async JWKS call required) ──
      const { data: { session: initialSession } } = await supabase.auth.getSession();

      if (initialSession) {
        await syncProfile();
      } else {
        auth.clearUser();
        const path = $page.url.pathname;
        const isAuthPage = path.startsWith('/login') || path.startsWith('/register');
        if (!isAuthPage) goto('/login');
      }

      // ── 2. Subscribe to auth state changes ───────────────────────────────
      // Handles: SIGNED_IN, SIGNED_OUT, TOKEN_REFRESHED, USER_UPDATED, etc.
      unsubscribeAuth = onAuthStateChange(async (event, session) => {
        if (event === 'SIGNED_OUT' || !session) {
          auth.clearUser();
          goto('/login');
          return;
        }

        if (event === 'SIGNED_IN' || event === 'TOKEN_REFRESHED' || event === 'USER_UPDATED') {
          await syncProfile();
        }
      });
    } catch (err) {
      if (import.meta.env.DEV) {
        const msg = err instanceof Error ? err.message : String(err);
        // eslint-disable-next-line no-console
        console.error('[auth] Failed to initialise Supabase Auth:', msg);
      }
      auth.clearUser();
    }
  });

  onDestroy(() => {
    // Clean up the auth state subscription to prevent memory leaks.
    unsubscribeAuth?.();
  });
</script>

<!-- DPDP Act §6 — consent banner shown until user makes a choice -->
<ConsentBanner />

<slot />
