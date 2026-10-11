/**
 * Supabase Auth client singleton — initialises the Supabase JS client once per
 * browser session and exposes helpers consumed by the auth store and API client.
 *
 * Replaces the legacy Clerk JS singleton (`$lib/auth/clerk.ts`).
 *
 * Key differences from Clerk:
 *  - Session is managed by `@supabase/ssr` (cookie-based) for SSR safety.
 *  - The access token is a Supabase RS256 JWT with `aud = "authenticated"`.
 *  - Token refresh is handled automatically by the Supabase client.
 *  - Sign-in / sign-up uses our custom form pages (no external component SDK).
 *
 * RULES:
 *  - NEVER import this in +page.server.ts / hooks.server.ts — those use the
 *    server-side Supabase client from `$lib/auth/supabase-server.ts`.
 *  - NEVER store the access token in a Svelte store. Always call `getToken()`
 *    immediately before making an API request.
 *  - NEVER call `supabase.from(...)` directly in components — go through the
 *    Rust API instead.
 */

import { createBrowserClient } from "@supabase/ssr";
import {
  PUBLIC_SUPABASE_URL,
  PUBLIC_SUPABASE_ANON_KEY,
} from "$env/static/public";
import type {
  SupabaseClient,
  Session,
  AuthChangeEvent,
} from "@supabase/supabase-js";

// Module-level singleton — created once per browser page load.
let _client: SupabaseClient | null = null;

/**
 * Returns the browser-side Supabase client singleton.
 * Safe to call multiple times — always returns the same instance.
 */
export function getSupabaseClient(): SupabaseClient {
  if (_client) return _client;

  _client = createBrowserClient(PUBLIC_SUPABASE_URL, PUBLIC_SUPABASE_ANON_KEY);
  return _client;
}

/**
 * Get the current Supabase Auth access token (RS256 JWT).
 * Returns null if the user is not signed in.
 *
 * Supabase auto-refreshes expired tokens — call this immediately before each
 * API request. Never cache the returned value.
 */
export async function getToken(): Promise<string | null> {
  if (import.meta.env.DEV && import.meta.env.VITE_DEV_AUTH_BYPASS === "true") {
    return "dev-bypass-token";
  }
  const supabase = getSupabaseClient();
  const { data } = await supabase.auth.getSession();
  return data.session?.access_token ?? null;
}

/**
 * Get the current Supabase Auth session.
 * Returns null if the user is not signed in.
 */
export async function getSession(): Promise<Session | null> {
  if (import.meta.env.DEV && import.meta.env.VITE_DEV_AUTH_BYPASS === "true") {
    return null;
  }
  const supabase = getSupabaseClient();
  const { data } = await supabase.auth.getSession();
  return data.session;
}

/**
 * Sign in with email and password.
 * Returns the session on success, throws on error.
 */
export async function signInWithPassword(
  email: string,
  password: string,
): Promise<Session> {
  const supabase = getSupabaseClient();
  const { data, error } = await supabase.auth.signInWithPassword({
    email,
    password,
  });
  if (error) throw error;
  if (!data.session) throw new Error("No session returned from sign-in");
  return data.session;
}

/**
 * Sign in with Google OAuth.
 * Supabase handles redirect to Google and back to origin.
 */
export async function signInWithGoogle(redirectTo?: string): Promise<void> {
  const supabase = getSupabaseClient();
  const { error } = await supabase.auth.signInWithOAuth({
    provider: "google",
    options: {
      redirectTo:
        redirectTo ??
        (typeof window !== "undefined"
          ? `${window.location.origin}/login`
          : undefined),
    },
  });
  if (error) throw error;
}

/**
 * Sign up with email and password.
 * Supabase sends a verification email — user must confirm before signing in.
 * Returns the session (may be null until email is confirmed, depending on config).
 */
export async function signUp(
  email: string,
  password: string,
  displayName?: string,
): Promise<{ session: Session | null; needsEmailConfirmation: boolean }> {
  const supabase = getSupabaseClient();
  const { data, error } = await supabase.auth.signUp({
    email,
    password,
    options: {
      data: { display_name: displayName ?? null },
    },
  });
  if (error) throw error;
  return {
    session: data.session,
    // If session is null but user exists, email confirmation is required.
    needsEmailConfirmation: !!data.user && !data.session,
  };
}

/**
 * Sign out the current user and clear the local session.
 */
export async function signOut(): Promise<void> {
  const supabase = getSupabaseClient();
  const { error } = await supabase.auth.signOut();
  if (error) throw error;
}

/**
 * Subscribe to auth state changes (SIGNED_IN, SIGNED_OUT, TOKEN_REFRESHED, etc.).
 * Returns an unsubscribe function — call it in onDestroy to prevent memory leaks.
 *
 * Example:
 *   const unsub = onAuthStateChange((event, session) => { ... });
 *   onDestroy(unsub);
 */
export function onAuthStateChange(
  callback: (event: AuthChangeEvent, session: Session | null) => void,
): () => void {
  const supabase = getSupabaseClient();
  const { data } = supabase.auth.onAuthStateChange(callback);
  return () => data.subscription.unsubscribe();
}
