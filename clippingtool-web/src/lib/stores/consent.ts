/**
 * Consent store — manages the user's consent preferences in the browser.
 *
 * ## Architecture
 *
 * There are two layers of consent state:
 *
 * 1. **Cookie consent banner** — controls whether non-essential trackers/cookies
 *    may fire in the browser. Stored in localStorage for immediate effect before
 *    any API calls are made. This is the "cookie law" / DPDP Act §6 browser layer.
 *
 * 2. **Server-side consent records** — per-purpose consent stored in the database
 *    (POST /v1/consent/:org_id). These are the authoritative DPDP Act records.
 *    Synced from the API after authentication.
 *
 * ## DPDP Act §6 requirements satisfied
 *
 * - §6(1): Consent is specific per-purpose, not blanket
 * - §6(4): Withdrawal is a single action (toggle)
 * - §6(7): Records maintained server-side via consent_records table
 */

import { writable, derived, get } from "svelte/store";

// ── Types ─────────────────────────────────────────────────────────────────────

export type ConsentPurpose =
  | "platform_service" // always required — not a real toggle
  | "service_notifications"
  | "marketing_communications"
  | "analytics_improvement"
  | "third_party_integrations";

export interface ConsentPreferences {
  /** Has the user made a banner choice (dismissed or saved)? */
  bannerDismissed: boolean;
  /** Timestamp of the last user action on the consent banner (ISO-8601) */
  lastUpdated: string | null;
  /** Per-purpose consent state. True = granted, false = declined. */
  purposes: Record<ConsentPurpose, boolean>;
}

const DEFAULT_PREFERENCES: ConsentPreferences = {
  bannerDismissed: false,
  lastUpdated: null,
  purposes: {
    platform_service: true, // always true — required for service
    service_notifications: false, // opt-in default
    marketing_communications: false,
    analytics_improvement: false,
    third_party_integrations: false,
  },
};

const STORAGE_KEY = "ct_consent_v1";

// ── Store creation ────────────────────────────────────────────────────────────

function loadFromStorage(): ConsentPreferences {
  if (typeof localStorage === "undefined") return DEFAULT_PREFERENCES;

  try {
    const raw = localStorage.getItem(STORAGE_KEY);
    if (!raw) return DEFAULT_PREFERENCES;

    const parsed = JSON.parse(raw) as Partial<ConsentPreferences>;

    // Merge with defaults so new purposes added in future releases default to false
    return {
      ...DEFAULT_PREFERENCES,
      ...parsed,
      purposes: {
        ...DEFAULT_PREFERENCES.purposes,
        ...(parsed.purposes ?? {}),
        // platform_service is always true regardless of stored value
        platform_service: true,
      },
    };
  } catch {
    return DEFAULT_PREFERENCES;
  }
}

function persistToStorage(prefs: ConsentPreferences): void {
  if (typeof localStorage === "undefined") return;
  try {
    localStorage.setItem(STORAGE_KEY, JSON.stringify(prefs));
  } catch {
    // localStorage may be unavailable in some privacy modes — silently ignore
  }
}

function createConsentStore() {
  const { subscribe, set, update } =
    writable<ConsentPreferences>(loadFromStorage());

  return {
    subscribe,

    /** Call on mount to load persisted state from localStorage. */
    hydrate() {
      set(loadFromStorage());
    },

    /**
     * Grant consent for a specific purpose.
     * Idempotent — calling twice has no effect.
     */
    grant(purpose: ConsentPurpose): void {
      if (purpose === "platform_service") return; // always granted; not a toggle

      update((prefs) => {
        const next: ConsentPreferences = {
          ...prefs,
          lastUpdated: new Date().toISOString(),
          purposes: { ...prefs.purposes, [purpose]: true },
        };
        persistToStorage(next);
        return next;
      });
    },

    /**
     * Withdraw consent for a specific purpose.
     * Per DPDP §6(4): must be as easy as granting.
     */
    withdraw(purpose: ConsentPurpose): void {
      if (purpose === "platform_service") return; // cannot withdraw required service

      update((prefs) => {
        const next: ConsentPreferences = {
          ...prefs,
          lastUpdated: new Date().toISOString(),
          purposes: { ...prefs.purposes, [purpose]: false },
        };
        persistToStorage(next);
        return next;
      });
    },

    /**
     * Save a full set of purpose choices at once (from the banner "Save" button).
     * Marks the banner as dismissed.
     */
    saveAll(purposes: Partial<Record<ConsentPurpose, boolean>>): void {
      update((prefs) => {
        const next: ConsentPreferences = {
          bannerDismissed: true,
          lastUpdated: new Date().toISOString(),
          purposes: {
            ...prefs.purposes,
            ...purposes,
            platform_service: true, // always required
          },
        };
        persistToStorage(next);
        return next;
      });
    },

    /** Dismiss the banner without changing consent choices (decline-all path). */
    dismissBanner(): void {
      update((prefs) => {
        const next: ConsentPreferences = {
          ...prefs,
          bannerDismissed: true,
          lastUpdated: new Date().toISOString(),
        };
        persistToStorage(next);
        return next;
      });
    },

    /** Reset all consent (called on sign-out so the next user sees the banner). */
    reset(): void {
      const fresh = { ...DEFAULT_PREFERENCES };
      persistToStorage(fresh);
      set(fresh);
    },
  };
}

export const consent = createConsentStore();

// ── Derived helpers ───────────────────────────────────────────────────────────

/** True if the consent banner should be shown. */
export const showConsentBanner = derived(consent, ($c) => !$c.bannerDismissed);

/** True if analytics consent has been granted. */
export const analyticsConsented = derived(
  consent,
  ($c) => $c.purposes.analytics_improvement,
);

/** True if marketing communications consent has been granted. */
export const marketingConsented = derived(
  consent,
  ($c) => $c.purposes.marketing_communications,
);
