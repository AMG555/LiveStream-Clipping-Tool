/**
 * @deprecated This module has been superseded by `$lib/auth/supabase.ts`.
 *
 * Clerk has been replaced by Supabase Auth as of ADR-016.
 * All imports from this file should be updated to import from:
 *   `$lib/auth/supabase`
 *
 * This file is kept as a tombstone to surface clear error messages if
 * any stale import is accidentally re-introduced.
 *
 * Safe to delete once all migration tasks are confirmed complete.
 */

// Re-export from supabase.ts so any stale import at least compiles.
// The implementation is identical — this shim prevents hard build breaks.
export { getToken, signOut } from "$lib/auth/supabase";

// Stub for legacy getClerk() call sites — returns null.
// Remove after confirming no call sites remain.
export async function getClerk(): Promise<null> {
  if (import.meta.env.DEV) {
    // eslint-disable-next-line no-console
    console.warn(
      "[clerk.ts] DEPRECATED: import from $lib/auth/supabase instead",
    );
  }
  return null;
}
