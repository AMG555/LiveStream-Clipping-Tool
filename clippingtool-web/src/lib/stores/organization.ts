/**
 * Organization store.
 *
 * Holds the currently selected organization AND the current user's role in it.
 * Users may belong to multiple organizations. The selected org is persisted to
 * sessionStorage so it survives page refreshes within a session.
 *
 * Plan tier alignment: matches the DB schema exactly.
 *   DB:  starter | professional | enterprise
 *   UI:  starter | professional | enterprise
 */

import { writable, derived } from "svelte/store";
import type { OrgRole } from "./rbac";

/** Plan tiers — must match organizations.plan_tier CHECK constraint in DB. */
export type PlanTier = "starter" | "professional" | "enterprise";

export interface Organization {
  id: string;
  name: string;
  slug: string;
  plan_tier: PlanTier;
  status: "active" | "suspended";
  /** The current user's role in this org — populated from GET /v1/organizations */
  role: OrgRole;
}

const SESSION_KEY = "ct_org_id";

function createOrganizationStore() {
  const { subscribe, set, update } = writable<{
    current: Organization | null;
    list: Organization[];
  }>({
    current: null,
    list: [],
  });

  return {
    subscribe,

    setOrganizations(orgs: Organization[]): void {
      // Restore last-selected org from sessionStorage if it's still in the list
      const savedId =
        typeof sessionStorage !== "undefined"
          ? sessionStorage.getItem(SESSION_KEY)
          : null;

      const restored = savedId ? orgs.find((o) => o.id === savedId) : null;

      update((s) => {
        const currentValid =
          s.current && orgs.some((o) => o.id === s.current?.id)
            ? s.current
            : null;
        const selected = restored ?? currentValid ?? orgs[0] ?? null;

        if (typeof sessionStorage !== "undefined" && selected) {
          sessionStorage.setItem(SESSION_KEY, selected.id);
        }

        return {
          ...s,
          list: orgs,
          current: selected,
        };
      });
    },

    select(org: Organization): void {
      update((s) => ({ ...s, current: org }));
      if (typeof sessionStorage !== "undefined") {
        sessionStorage.setItem(SESSION_KEY, org.id);
      }
    },

    clear(): void {
      set({ current: null, list: [] });
      if (typeof sessionStorage !== "undefined") {
        sessionStorage.removeItem(SESSION_KEY);
      }
    },
  };
}

export const organization = createOrganizationStore();

/** The current organization ID — used in API calls and SSE connections. */
export const currentOrgId = derived(
  organization,
  ($org) => $org.current?.id ?? null,
);

/** The current user's role in the active org. */
export const currentOrgRole = derived(
  organization,
  ($org) => $org.current?.role ?? null,
);

/** Plan tier display labels. */
export const planLabel: Record<PlanTier, string> = {
  starter: "Starter",
  professional: "Professional",
  enterprise: "Enterprise",
};
