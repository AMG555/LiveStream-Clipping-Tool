<script lang="ts">
  import { goto } from '$app/navigation';
  import { auth, isAuthenticated, isAuthLoading } from '$lib/stores/auth';
  import { organization, currentOrgId } from '$lib/stores/organization';
  import { rbac, canDo, roleLabel, roleBadgeClass } from '$lib/stores/rbac';
  import type { OrgRole } from '$lib/stores/rbac';
  import { signOut } from '$lib/auth/supabase';
  import { get_ } from '$lib/api/client';
  import { page } from '$app/stores';
  import ToastContainer from '$lib/components/ui/ToastContainer.svelte';
  import { writable } from 'svelte/store';

  // ── Live channel count (shown in sidebar badge) ───────────────────────────
  const liveCount = writable(0);

  async function refreshLiveCount(orgId: string) {
    try {
      const resp = await get_<{ data: Array<{ status: string }> }>(
        `/v1/streams?organization_id=${encodeURIComponent(orgId)}&limit=100&offset=0`
      );
      liveCount.set(resp.data.filter((s) => s.status === 'live').length);
    } catch { /* non-fatal — badge stays at 0 */ }
  }

  // ── Auth redirect ──────────────────────────────────────────────────────────
  $: if (
    !$isAuthLoading &&
    !$isAuthenticated &&
    !(import.meta.env.DEV && import.meta.env.VITE_DEV_AUTH_BYPASS === 'true')
  ) {
    goto('/login');
  }

  // ── Platform admin redirect ────────────────────────────────────────────────
  // Admins share the same Supabase auth flow but should land on /admin, not
  // the user dashboard. Redirect as soon as their profile resolves.
  $: if (
    !$isAuthLoading &&
    $isAuthenticated &&
    $auth.user?.isPlatformAdmin &&
    !$page.url.pathname.startsWith('/admin')
  ) {
    goto('/admin');
  }

  // ── Load organizations + seed role store ─────────────────────────────────
  // Uses a reactive statement so it fires as soon as auth resolves, regardless
  // of whether onMount runs before or after syncProfile() completes.
  let orgsFetched = false;

  async function fetchOrganizations() {
    rbac.setLoading(true);
    try {
      const resp = await get_<{ data: Array<{
        id: string; name: string; slug: string; plan_tier: string;
        status: string; role: OrgRole;
      }> }>('/v1/organizations');

      const orgs = resp.data.map((o) => ({
        id:        o.id,
        name:      o.name,
        slug:      o.slug,
        plan_tier: o.plan_tier as 'starter' | 'professional' | 'enterprise',
        status:    (o.status ?? 'active') as 'active' | 'suspended',
        role:      o.role,
      }));

      organization.setOrganizations(orgs);

      const activeOrg = orgs.find((o) => o.id === $organization.current?.id) ?? orgs[0];
      if (activeOrg?.role) rbac.setRole(activeOrg.role);
      const orgId = (activeOrg ?? orgs[0])?.id;
      if (orgId) refreshLiveCount(orgId);
    } catch {
      // Dev bypass fallback
      if (import.meta.env.DEV && import.meta.env.VITE_DEV_AUTH_BYPASS === 'true') {
        rbac.setRole('owner');
        organization.setOrganizations([{
          id:        '00000000-0000-0000-0000-000000000001',
          name:      'Dev Organization',
          slug:      'dev-org',
          plan_tier: 'professional',
          status:    'active',
          role:      'owner',
        }]);
        liveCount.set(0);
      }
    } finally {
      rbac.setLoading(false);
    }
  }

  // Trigger fetch as soon as the user is authenticated (handles both fast and
  // slow auth resolution — onMount timing is irrelevant).
  $: if ($isAuthenticated && !orgsFetched) {
    orgsFetched = true;
    fetchOrganizations();
  }

  // ── Re-seed role + live count when active org changes ────────────────────
  $: if ($organization.current?.role) {
    rbac.setRole($organization.current.role);
  }
  $: if ($currentOrgId) refreshLiveCount($currentOrgId);

  // ── Permission shortcuts ───────────────────────────────────────────────────
  const canCreateStream    = canDo('stream.create');
  const canManageDestinations = canDo('destination.manage');
  const canPublish         = canDo('publish.create');
  const canManageOrg       = canDo('org.manage');

  // ── Navigation items ───────────────────────────────────────────────────────
  // All roles see all nav items — read access is universal.
  // Actions within each page are gated by canDo() at the component level.
  const nav = [
    {
      href: '/dashboard',
      label: 'Dashboard',
      svg: `<path stroke-linecap="round" stroke-linejoin="round" stroke-width="1.5" d="M3 12l2-2m0 0l7-7 7 7M5 10v10a1 1 0 001 1h3m10-11l2 2m-2-2v10a1 1 0 01-1 1h-3m-6 0a1 1 0 001-1v-4a1 1 0 011-1h2a1 1 0 011 1v4a1 1 0 001 1m-6 0h6"/>`,
    },
    {
      href: '/channels',
      label: 'Channels',
      svg: `<path stroke-linecap="round" stroke-linejoin="round" stroke-width="1.5" d="M15 10l4.553-2.069A1 1 0 0121 8.82v6.36a1 1 0 01-1.447.894L15 14M3 8a2 2 0 012-2h8a2 2 0 012 2v8a2 2 0 01-2 2H5a2 2 0 01-2-2V8z"/>`,
    },
    {
      href: '/recordings',
      label: 'Recordings',
      svg: `<path stroke-linecap="round" stroke-linejoin="round" stroke-width="1.5" d="M4 6h16M4 10h16M4 14h16M4 18h16"/>`,
    },
    {
      href: '/clips',
      label: 'Clips',
      svg: `<path stroke-linecap="round" stroke-linejoin="round" stroke-width="1.5" d="M14.121 14.121L19 19m-7-7l7-7m-7 7l-2.879 2.879M12 12L9.121 9.121m0 5.758a3 3 0 10-4.243 4.243 3 3 0 004.243-4.243zm0-5.758a3 3 0 10-4.243-4.243 3 3 0 004.243 4.243z"/>`,
    },
    {
      href: '/assets',
      label: 'Assets',
      svg: `<path stroke-linecap="round" stroke-linejoin="round" stroke-width="1.5" d="M7 21h10a2 2 0 002-2V9.414a1 1 0 00-.293-.707l-5.414-5.414A1 1 0 0012.586 3H7a2 2 0 00-2 2v14a2 2 0 002 2z"/>`,
    },
    {
      href: '/destinations',
      label: 'Destinations',
      svg: `<path stroke-linecap="round" stroke-linejoin="round" stroke-width="1.5" d="M7 11l5-5m0 0l5 5m-5-5v12"/>`,
    },
    {
      href: '/publishing',
      label: 'Publishing',
      svg: `<path stroke-linecap="round" stroke-linejoin="round" stroke-width="1.5" d="M11 5.882V19.24a1.76 1.76 0 01-3.417.592l-2.147-6.15M18 13a3 3 0 100-6M5.436 13.683A4.001 4.001 0 017 6h1.832c4.1 0 7.625-1.234 9.168-3v14c-1.543-1.766-5.067-3-9.168-3H7a3.988 3.988 0 01-1.564-.317z"/>`,
    },
  ];

  async function handleSignOut() {
    organization.clear();
    rbac.clear();
    await signOut();
  }

  $: initials = $auth.user
    ? ($auth.user.displayName ?? $auth.user.email)
        .split(/[\s@]/)
        .slice(0, 2)
        .map((s: string) => s[0]?.toUpperCase() ?? '')
        .join('')
    : 'CT';
</script>

{#if $isAuthLoading}
  <div class="min-h-screen bg-background flex items-center justify-center">
    <div class="flex flex-col items-center gap-3">
      <div class="w-8 h-8 rounded-xl bg-accent animate-pulse shadow-glow-accent"></div>
      <span class="text-[12px] text-text-muted">Loading…</span>
    </div>
  </div>

{:else if $auth.user?.isPlatformAdmin && !$page.url.pathname.startsWith('/admin')}
  <!-- Platform admin: show spinner while redirect fires — never render user dashboard -->
  <div class="min-h-screen bg-background flex items-center justify-center">
    <div class="flex flex-col items-center gap-3">
      <div class="w-8 h-8 rounded-xl bg-accent animate-pulse shadow-glow-accent"></div>
      <span class="text-[12px] text-text-muted">Redirecting to admin…</span>
    </div>
  </div>

{:else if $isAuthenticated || (import.meta.env.DEV && import.meta.env.VITE_DEV_AUTH_BYPASS === 'true')}
  <div class="min-h-screen bg-background flex">

    <!-- ── Sidebar ─────────────────────────────────────────────────────────── -->
    <aside
      class="w-[248px] shrink-0 flex flex-col border-r border-border bg-background select-none"
    >
      <!-- Logo -->
      <div class="px-5 pt-5 pb-4">
        <a href="/dashboard" class="flex items-center gap-2.5 group">
          <div
            class="w-7 h-7 rounded-lg bg-gradient-accent flex items-center justify-center
                   shadow-lg shadow-glow-accent group-hover:brightness-110 transition-all duration-200 shrink-0"
          >
            <svg class="w-4 h-4 text-white" fill="none" viewBox="0 0 24 24" stroke="currentColor">
              <path stroke-linecap="round" stroke-linejoin="round" stroke-width="2.5"
                d="M14.752 11.168l-3.197-2.132A1 1 0 0010 9.87v4.263a1 1 0 001.555.832l3.197-2.132a1 1 0 000-1.664z"/>
              <path stroke-linecap="round" stroke-linejoin="round" stroke-width="2"
                d="M21 12a9 9 0 11-18 0 9 9 0 0118 0z"/>
            </svg>
          </div>
          <div class="flex flex-col">
            <span class="text-sm font-bold text-text-primary tracking-tight leading-none">ClippingTool</span>
            <span class="text-[9px] font-mono text-accent font-semibold tracking-wider uppercase mt-1 flex items-center gap-1">
              <span class="w-1.5 h-1.5 rounded-full bg-accent"></span>
              PRO STUDIO
            </span>
          </div>
        </a>
      </div>

      <!-- Org context + role pill -->
      {#if $organization.current}
        <div class="mx-3.5 mb-3 px-2.5 py-2 rounded-lg bg-surface border border-border shadow-sm">
          <div class="flex items-center justify-between">
            <p class="text-[11px] font-bold text-text-primary truncate leading-tight">
              {$organization.current.name}
            </p>
            {#if $rbac.role}
              <span class="{roleBadgeClass[$rbac.role]} text-[9px] font-mono">
                {roleLabel[$rbac.role]}
              </span>
            {/if}
          </div>
        </div>
      {/if}

      <!-- Divider -->
      <div class="mx-4 border-t border-border mb-3"></div>

      <!-- Nav -->
      <nav class="flex-1 px-3 space-y-1" aria-label="Main navigation">
        {#each nav as item}
          {@const active = $page.url.pathname.startsWith(item.href)}
          <a
            href={item.href}
            class="group relative flex items-center gap-2.5 px-3 py-2.5 rounded-lg text-sm font-semibold
                   transition-all duration-150
                   {active
                     ? 'bg-accent/10 text-text-primary border border-accent/25 shadow-sm'
                     : 'text-text-muted hover:text-text-primary hover:bg-surface-hover'}"
          >
            {#if active}
              <span class="absolute left-0 top-1.5 bottom-1.5 w-[3px] bg-accent rounded-r"></span>
            {/if}
            <svg
              class="w-4 h-4 shrink-0 transition-colors {active ? 'text-accent' : 'text-text-muted group-hover:text-text-secondary'}"
              fill="none" viewBox="0 0 24 24" stroke="currentColor"
            >
              {@html item.svg}
            </svg>
            <span>{item.label}</span>

            {#if item.href === '/channels' && $liveCount > 0}
              <span class="ml-auto flex items-center gap-1 bg-status-live/15 border border-status-live/30 text-status-live text-[10px] px-1.5 py-0 font-mono font-bold rounded-full">
                <span class="w-1.5 h-1.5 rounded-full bg-status-live animate-pulse"></span>
                {$liveCount}
              </span>
            {/if}
          </a>
        {/each}
      </nav>

      <!-- Bottom section -->
      <div class="px-3 pb-4 mt-2 space-y-0.5">
        <div class="mx-1 border-t border-border mb-2"></div>

        <!-- Settings -->
        <a
          href="/settings"
          class="group flex items-center gap-2.5 px-3 py-2.5 rounded-lg text-sm font-semibold
                 transition-all duration-150
                 {$page.url.pathname.startsWith('/settings')
                   ? 'bg-accent/10 text-text-primary border border-accent/25'
                   : 'text-text-muted hover:text-text-primary hover:bg-surface-hover'}"
        >
          <svg class="w-4 h-4 shrink-0 text-white/40 group-hover:text-white/70 transition-colors"
            fill="none" viewBox="0 0 24 24" stroke="currentColor">
            <path stroke-linecap="round" stroke-linejoin="round" stroke-width="1.5"
              d="M10.325 4.317c.426-1.756 2.924-1.756 3.35 0a1.724 1.724 0 002.573 1.066c1.543-.94 3.31.826 2.37 2.37a1.724 1.724 0 001.065 2.572c1.756.426 1.756 2.924 0 3.35a1.724 1.724 0 00-1.066 2.573c.94 1.543-.826 3.31-2.37 2.37a1.724 1.724 0 00-2.572 1.065c-.426 1.756-2.924 1.756-3.35 0a1.724 1.724 0 00-2.573-1.066c-1.543.94-3.31-.826-2.37-2.37a1.724 1.724 0 00-1.065-2.572c-1.756-.426-1.756-2.924 0-3.35a1.724 1.724 0 001.066-2.573c-.94-1.543.826-3.31 2.37-2.37.996.608 2.296.07 2.572-1.065z"/>
            <path stroke-linecap="round" stroke-linejoin="round" stroke-width="1.5" d="M15 12a3 3 0 11-6 0 3 3 0 016 0z"/>
          </svg>
          Settings
        </a>

        <!-- User avatar + email + sign-out -->
        <button
          on:click={handleSignOut}
          class="w-full flex items-center gap-2.5 px-3 py-2 rounded-lg text-left
                 text-text-secondary hover:text-text-primary hover:bg-surface-hover
                 transition-all duration-150 group"
          title="Sign out"
        >
          <div
            class="w-6 h-6 rounded-md bg-gradient-accent flex items-center justify-center
                   text-[10px] font-semibold text-white shrink-0"
          >
            {initials}
          </div>
          <div class="flex-1 min-w-0">
            <p class="text-[13px] font-medium text-text-primary truncate leading-tight">
              {$auth.user?.displayName ?? 'Dev User'}
            </p>
            <p class="text-[12px] text-text-muted truncate leading-tight">
              {$auth.user?.email ?? 'dev@clippingtool.local'}
            </p>
          </div>
          <svg class="w-3.5 h-3.5 shrink-0 opacity-0 group-hover:opacity-60 transition-opacity"
            fill="none" viewBox="0 0 24 24" stroke="currentColor">
            <path stroke-linecap="round" stroke-linejoin="round" stroke-width="2"
              d="M17 16l4-4m0 0l-4-4m4 4H7m6 4v1a3 3 0 01-3 3H6a3 3 0 01-3-3V7a3 3 0 013-3h4a3 3 0 013 3v1"/>
          </svg>
        </button>
      </div>
    </aside>

    <!-- ── Main ────────────────────────────────────────────────────────────── -->
    <main class="flex-1 overflow-hidden flex flex-col min-w-0">
      <div class="flex-1 overflow-auto flex flex-col">
        <slot />
      </div>

      <footer class="px-8 py-3 border-t border-border/40 shrink-0">
        <div class="flex items-center justify-between gap-4 text-[11px] text-text-muted">
          <span>© {new Date().getFullYear()} ClippingTool</span>
          <nav class="flex items-center gap-4" aria-label="Legal">
            <a href="/privacy"      class="hover:text-text-secondary transition-colors">Privacy</a>
            <a href="/terms"        class="hover:text-text-secondary transition-colors">Terms</a>
            <a href="/data-rights"  class="hover:text-text-secondary transition-colors">Data Rights</a>
            <a href="mailto:grievance@clippingtool.com" class="hover:text-text-secondary transition-colors">Grievance</a>
          </nav>
        </div>
      </footer>
    </main>

  </div>

  <ToastContainer />
{/if}
