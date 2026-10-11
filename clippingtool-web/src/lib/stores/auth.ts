/**
 * Auth Svelte store — Supabase Auth backed.
 *
 * Holds the current authentication state derived from the Supabase session.
 * Supabase manages the actual JWT, session cookie, and token refresh lifecycle.
 *
 * This store is the single source of truth for:
 *  - Whether the user is signed in
 *  - The user's ClippingTool profile (internal UUID, email, display name)
 *
 * Populated by calling `initAuthStore()` once from the root layout's `onMount`.
 * It subscribes to Supabase's `onAuthStateChange` and stays in sync automatically.
 *
 * RULE: Never read the JWT from this store. Always call `getToken()`
 *       from '$lib/auth/supabase' immediately before making an API request.
 */

import { writable, derived } from "svelte/store";

export interface AuthUser {
  /** ClippingTool internal UUID (from /v1/auth/me) */
  id: string;
  /** Supabase Auth user UUID — the `sub` claim in the JWT */
  authUserId: string;
  email: string;
  displayName: string | null;
  avatarUrl: string | null;
  /** True if email is in PLATFORM_ADMIN_EMAILS */
  isPlatformAdmin: boolean;
}

export interface AuthState {
  user: AuthUser | null;
  /** True while Supabase is loading the session on page mount */
  isLoading: boolean;
  /** True once Supabase has finished loading (regardless of sign-in state) */
  isReady: boolean;
}

// ── DEV AUTH BYPASS ───────────────────────────────────────────────────────────
// When VITE_DEV_AUTH_BYPASS=true, skip Supabase entirely and inject a mock user.
// This lets you navigate the full app without a real Supabase account.
// NEVER reaches production (import.meta.env.PROD is always false in this branch).
const DEV_BYPASS =
  import.meta.env.DEV && import.meta.env.VITE_DEV_AUTH_BYPASS === "true";

const DEV_USER: AuthUser = {
  id: "dev-user-00000000-0000-0000-0000-000000000000",
  authUserId: "00000000-0000-0000-0000-000000000001",
  email: "dev@clippingtool.local",
  displayName: "Dev User",
  avatarUrl: null,
  isPlatformAdmin: true,
};

const initialState: AuthState = DEV_BYPASS
  ? { user: DEV_USER, isLoading: false, isReady: true } // bypass: already logged in
  : { user: null, isLoading: true, isReady: false }; // normal: wait for Supabase

function createAuthStore() {
  const { subscribe, set, update } = writable<AuthState>(initialState);

  return {
    subscribe,

    /** Called by root layout once Supabase session is confirmed and /v1/auth/me succeeds. */
    setUser(user: AuthUser) {
      set({ user, isLoading: false, isReady: true });
    },

    /** Called after sign-out or when Supabase reports no active session. */
    clearUser() {
      set({ user: null, isLoading: false, isReady: true });
    },

    /** Called while Supabase is still initialising. */
    setLoading(loading: boolean) {
      update((s) => ({ ...s, isLoading: loading }));
    },
  };
}

export const auth = createAuthStore();

/** True when the user is fully signed in with a loaded ClippingTool profile. */
export const isAuthenticated = derived(
  auth,
  ($auth) => !$auth.isLoading && $auth.user !== null,
);

/** True while Supabase is still initialising on first page load. */
export const isAuthLoading = derived(auth, ($auth) => $auth.isLoading);
