/**
 * RBAC store — role-based access control for the current user in the current org.
 *
 * The role is loaded from the API when the active organization is selected.
 * All UI permission checks derive from this single store.
 *
 * Role hierarchy (most privileged first):
 *   owner > administrator > editor > publisher
 *
 * Permission matrix:
 * ┌────────────────────────────┬───────┬───────────────┬────────┬───────────┐
 * │ Action                     │ Owner │ Administrator │ Editor │ Publisher │
 * ├────────────────────────────┼───────┼───────────────┼────────┼───────────┤
 * │ stream.read                │  ✓    │  ✓            │  ✓     │  ✓        │
 * │ stream.create              │  ✓    │  ✓            │        │           │
 * │ stream.delete              │  ✓    │  ✓            │        │           │
 * │ stream.rotate_key          │  ✓    │  ✓            │        │           │
 * │ asset.read                 │  ✓    │  ✓            │  ✓     │  ✓        │
 * │ asset.upload               │  ✓    │  ✓            │  ✓     │           │
 * │ asset.delete               │  ✓    │  ✓            │        │           │
 * │ clip.read                  │  ✓    │  ✓            │  ✓     │  ✓        │
 * │ clip.create                │  ✓    │  ✓            │  ✓     │           │
 * │ clip.edit                  │  ✓    │  ✓            │  ✓     │           │
 * │ clip.delete                │  ✓    │  ✓            │        │           │
 * │ destination.read           │  ✓    │  ✓            │  ✓     │  ✓        │
 * │ destination.manage         │  ✓    │  ✓            │        │           │
 * │ publish.read               │  ✓    │  ✓            │  ✓     │  ✓        │
 * │ publish.create             │  ✓    │  ✓            │        │  ✓        │
 * │ org.manage                 │  ✓    │  ✓            │        │           │
 * │ members.manage             │  ✓    │               │        │           │
 * │ members.invite             │  ✓    │  ✓            │        │           │
 * └────────────────────────────┴───────┴───────────────┴────────┴───────────┘
 *
 * NOTE: This is a UI convenience layer. The Rust API enforces the same
 * rules server-side on every request. UI guards prevent bad UX but the
 * backend is the authoritative enforcement point.
 */

import { writable, derived } from "svelte/store";

// ── Types ─────────────────────────────────────────────────────────────────────

/** Role values — must match memberships.role CHECK constraint in DB. */
export type OrgRole = "owner" | "administrator" | "editor" | "publisher";

export type Permission =
  | "stream.read"
  | "stream.create"
  | "stream.delete"
  | "stream.rotate_key"
  | "asset.read"
  | "asset.upload"
  | "asset.delete"
  | "clip.read"
  | "clip.create"
  | "clip.edit"
  | "clip.delete"
  | "destination.read"
  | "destination.manage"
  | "publish.read"
  | "publish.create"
  | "org.manage"
  | "members.manage"
  | "members.invite";

// ── Permission matrix ─────────────────────────────────────────────────────────

const ROLE_PERMISSIONS: Record<OrgRole, Set<Permission>> = {
  owner: new Set([
    "stream.read",
    "stream.create",
    "stream.delete",
    "stream.rotate_key",
    "asset.read",
    "asset.upload",
    "asset.delete",
    "clip.read",
    "clip.create",
    "clip.edit",
    "clip.delete",
    "destination.read",
    "destination.manage",
    "publish.read",
    "publish.create",
    "org.manage",
    "members.manage",
    "members.invite",
  ]),
  administrator: new Set([
    "stream.read",
    "stream.create",
    "stream.delete",
    "stream.rotate_key",
    "asset.read",
    "asset.upload",
    "asset.delete",
    "clip.read",
    "clip.create",
    "clip.edit",
    "clip.delete",
    "destination.read",
    "destination.manage",
    "publish.read",
    "publish.create",
    "org.manage",
    "members.invite",
  ]),
  editor: new Set([
    "stream.read",
    "asset.read",
    "asset.upload",
    "clip.read",
    "clip.create",
    "clip.edit",
    "destination.read",
    "publish.read",
  ]),
  publisher: new Set([
    "stream.read",
    "asset.read",
    "clip.read",
    "destination.read",
    "publish.read",
    "publish.create",
  ]),
};

// ── Store ─────────────────────────────────────────────────────────────────────

interface RbacState {
  /** Role in the currently active organization. Null = not loaded yet. */
  role: OrgRole | null;
  /** True while loading the role from the API. */
  loading: boolean;
}

function createRbacStore() {
  const { subscribe, set, update } = writable<RbacState>({
    role: null,
    loading: false,
  });

  return {
    subscribe,

    setRole(role: OrgRole) {
      set({ role, loading: false });
    },

    setLoading(loading: boolean) {
      update((s) => ({ ...s, loading }));
    },

    clear() {
      set({ role: null, loading: false });
    },

    /** Check a single permission for the current role. */
    can(state: RbacState, permission: Permission): boolean {
      if (!state.role) return false;
      return ROLE_PERMISSIONS[state.role]?.has(permission) ?? false;
    },
  };
}

export const rbac = createRbacStore();

/** Derived: returns true when the role is loaded AND has the given permission. */
export function canDo(permission: Permission) {
  return derived(rbac, ($rbac) => {
    if (!$rbac.role) return false;
    return ROLE_PERMISSIONS[$rbac.role]?.has(permission) ?? false;
  });
}

/** Derived: current role as a display string. */
export const currentRole = derived(rbac, ($rbac) => $rbac.role);

/** Derived: true if the user is an owner or administrator. */
export const isAdminOrAbove = derived(
  rbac,
  ($rbac) => $rbac.role === "owner" || $rbac.role === "administrator",
);

/** Derived: true if the user is the owner. */
export const isOwner = derived(rbac, ($rbac) => $rbac.role === "owner");

/** Role display labels. */
export const roleLabel: Record<OrgRole, string> = {
  owner: "Owner",
  administrator: "Administrator",
  editor: "Editor",
  publisher: "Publisher",
};

/** Role badge styles (maps to CSS tag classes). */
export const roleBadgeClass: Record<OrgRole, string> = {
  owner: "tag tag-purple",
  administrator: "tag tag-amber",
  editor: "tag tag-neutral",
  publisher: "tag tag-green",
};
