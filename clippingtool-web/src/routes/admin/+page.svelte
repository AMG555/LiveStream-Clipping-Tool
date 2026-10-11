<script lang="ts">
  /**
   * Platform Super Admin Dashboard — /admin
   *
   * STRICT ACCESS CONTROL:
   *  - Accessible ONLY to platform super administrators (email in PLATFORM_ADMIN_EMAILS).
   *  - All other visitors get a clean 404.
   *
   * TABS:
   *  1. Overview   — KPI cards + infra topology + tenant organizations
   *  2. Users      — list all users, invite by email+role+org, deactivate/reactivate
   */

  import { goto } from '$app/navigation';
  import { auth, isAuthenticated, isAuthLoading } from '$lib/stores/auth';
  import { get_, post_, patch_, del } from '$lib/api/client';
  import { signOut } from '$lib/auth/supabase';

  // ── Types ──────────────────────────────────────────────────────────────────
  interface AdminStats {
    total_organizations: number;
    active_streams: number;
    total_users: number;
    media_nodes: { total_nodes: number; total_capacity: number; active_streams: number };
    active_workers: number;
  }

  interface AdminOrg {
    id: string;
    name: string;
    slug: string;
    plan_tier: string;
    status: string;
    created_at: string;
    max_concurrent_streams: number;
    active_stream_count: number;
    owner_email: string | null;
    owner_name: string | null;
  }

  interface UserMembership {
    org_id: string;
    org_name: string;
    org_slug: string;
    role: string;
  }

  interface AdminUser {
    id: string;
    email: string;
    display_name: string | null;
    status: string;
    auth_user_id: string | null;
    created_at: string;
    memberships: UserMembership[];
  }

  // ── State ──────────────────────────────────────────────────────────────────
  let activeTab: 'overview' | 'users' = 'overview';

  let stats: AdminStats | null = null;
  let organizations: AdminOrg[] = [];
  let users: AdminUser[] = [];
  let isLoading = true;
  let errorMsg = '';
  let successMsg = '';

  // ── Provision Tenant Modal ─────────────────────────────────────────────────
  let showProvisionModal = false;
  let modalName = '';
  let modalSlug = '';
  let modalOwnerEmail = '';
  let modalOwnerName = '';
  let modalQuota = 2;
  let modalPlan = 'starter';
  let isProvisioning = false;
  let modalError = '';

  // ── Invite User Modal ──────────────────────────────────────────────────────
  let showInviteModal = false;
  let inviteEmail = '';
  let inviteDisplayName = '';
  let inviteOrgId = '';
  let inviteRole = 'editor';
  let isInviting = false;
  let inviteError = '';

  // ── Inline deactivate confirmation ────────────────────────────────────────
  let deactivateConfirmId: string | null = null;
  let isDeactivating = false;

  // ── Delete user confirmation modal ────────────────────────────────────────
  let deleteConfirmUser: AdminUser | null = null;
  let isDeleting = false;
  let deleteError = '';

  // ── Helpers ────────────────────────────────────────────────────────────────
  function handleNameInput(e: Event) {
    const val = (e.target as HTMLInputElement).value;
    modalName = val;
    modalSlug = val
      .toLowerCase()
      .trim()
      .replace(/[^a-z0-9]+/g, '-')
      .replace(/^-+|-+$/g, '');
  }

  function flash(msg: string) {
    successMsg = msg;
    setTimeout(() => (successMsg = ''), 4000);
  }

  // ── Data loading ──────────────────────────────────────────────────────────
  async function loadOverview() {
    try {
      const [statsResp, orgsResp] = await Promise.all([
        get_<AdminStats>('/v1/admin/stats'),
        get_<{ data: AdminOrg[] }>('/v1/admin/organizations'),
      ]);
      stats = statsResp;
      organizations = orgsResp.data;
    } catch (err) {
      errorMsg = 'Failed to load platform data.';
    }
  }

  async function loadUsers() {
    try {
      const resp = await get_<{ data: AdminUser[] }>('/v1/admin/users');
      users = resp.data;
    } catch (err) {
      errorMsg = 'Failed to load users.';
    }
  }

  async function loadData() {
    isLoading = true;
    errorMsg = '';
    await Promise.all([loadOverview(), loadUsers()]);
    isLoading = false;
  }

  // ── Organization actions ───────────────────────────────────────────────────
  async function handleProvision() {
    modalError = '';
    if (!modalName.trim() || !modalSlug.trim() || !modalOwnerEmail.trim()) {
      modalError = 'Organization Name, Slug, and Master Owner Email are required.';
      return;
    }
    isProvisioning = true;
    try {
      await post_('/v1/admin/organizations', {
        name: modalName.trim(),
        slug: modalSlug.trim(),
        owner_email: modalOwnerEmail.trim(),
        owner_name: modalOwnerName.trim() || undefined,
        max_concurrent_streams: modalQuota,
        plan_tier: modalPlan,
      });
      showProvisionModal = false;
      modalName = modalSlug = modalOwnerEmail = modalOwnerName = '';
      modalQuota = 2;
      flash('Tenant organization provisioned successfully.');
      await loadData();
    } catch (err: any) {
      modalError = err?.message || 'Failed to provision organization.';
    } finally {
      isProvisioning = false;
    }
  }

  async function handleUpdateQuota(org: AdminOrg, delta: number) {
    const newQuota = Math.max(1, Math.min(100, org.max_concurrent_streams + delta));
    if (newQuota === org.max_concurrent_streams) return;
    try {
      await patch_(`/v1/admin/organizations/${org.id}/quota`, { max_concurrent_streams: newQuota });
      org.max_concurrent_streams = newQuota;
      organizations = [...organizations];
    } catch (err: any) {
      errorMsg = err?.message || 'Failed to update quota.';
    }
  }

  async function handleToggleStatus(org: AdminOrg) {
    const next = org.status === 'active' ? 'suspended' : 'active';
    try {
      await patch_(`/v1/admin/organizations/${org.id}/status`, { status: next });
      org.status = next;
      organizations = [...organizations];
    } catch (err: any) {
      errorMsg = err?.message || 'Failed to update status.';
    }
  }

  // ── User actions ───────────────────────────────────────────────────────────
  async function handleInviteUser() {
    inviteError = '';
    if (!inviteEmail.trim() || !inviteOrgId) {
      inviteError = 'Email and Organization are required.';
      return;
    }
    isInviting = true;
    try {
      await post_('/v1/admin/users/invite', {
        email: inviteEmail.trim(),
        display_name: inviteDisplayName.trim() || undefined,
        organization_id: inviteOrgId,
        role: inviteRole,
      });
      showInviteModal = false;
      const invitedEmail = inviteEmail;
      inviteEmail = inviteDisplayName = inviteOrgId = '';
      inviteRole = 'editor';
      flash(`User invited successfully. They can log in with ${invitedEmail} after account creation.`);
      await loadUsers();
    } catch (err: any) {
      inviteError = err?.message || 'Failed to invite user.';
    } finally {
      isInviting = false;
    }
  }

  async function handleDeleteUser() {
    if (!deleteConfirmUser) return;
    deleteError = '';
    isDeleting = true;
    try {
      await del(`/v1/admin/users/${deleteConfirmUser.id}`);
      const deletedEmail = deleteConfirmUser.email;
      users = users.filter(u => u.id !== deleteConfirmUser!.id);
      deleteConfirmUser = null;
      flash(`User ${deletedEmail} permanently deleted.`);
    } catch (err: any) {
      deleteError = err?.message || 'Failed to delete user.';
    } finally {
      isDeleting = false;
    }
  }

  async function handleUserStatus(u: AdminUser, status: 'active' | 'deactivated') {
    isDeactivating = true;
    try {
      await patch_(`/v1/admin/users/${u.id}/status`, { status });
      u.status = status;
      users = [...users];
      deactivateConfirmId = null;
      flash(`User ${u.email} ${status === 'active' ? 'reactivated' : 'deactivated'}.`);
    } catch (err: any) {
      errorMsg = err?.message || 'Failed to update user status.';
    } finally {
      isDeactivating = false;
    }
  }

  async function handleSignOut() {
    await signOut();
    auth.clearUser();
    goto('/login');
  }

  // Fire as soon as platform admin auth resolves — reactive handles both fast
  // and slow auth resolution (same pattern as app layout org fetch).
  let adminDataFetched = false;
  $: if ($isAuthenticated && $auth.user?.isPlatformAdmin && !adminDataFetched) {
    adminDataFetched = true;
    loadData();
  }
</script>

<svelte:head>
  <title>{$auth.user?.isPlatformAdmin ? 'Platform Super Admin — ClippingTool' : '404 Not Found'}</title>
</svelte:head>

<!-- ── SECURITY GUARD ─────────────────────────────────────────────────────── -->
{#if !$isAuthLoading && (!$isAuthenticated || !$auth.user?.isPlatformAdmin)}
  <div class="min-h-screen bg-background flex flex-col items-center justify-center p-6 text-center">
    <div class="w-16 h-16 rounded-2xl bg-surface-elevated border border-border/60 flex items-center justify-center mb-6">
      <svg class="w-8 h-8 text-text-muted" fill="none" viewBox="0 0 24 24" stroke="currentColor">
        <path stroke-linecap="round" stroke-linejoin="round" stroke-width="2"
          d="M12 9v2m0 4h.01m-6.938 4h13.856c1.54 0 2.502-1.667 1.732-3L13.732 4c-.77-1.333-2.694-1.333-3.464 0L3.34 16c-.77 1.333.192 3 1.732 3z"/>
      </svg>
    </div>
    <h1 class="text-5xl font-black text-text-primary mb-2">404</h1>
    <p class="text-sm text-text-muted mb-8">Page not found.</p>
    <a href="/" class="px-5 py-2.5 rounded-xl bg-surface hover:bg-surface-hover border border-border/80 text-text-primary text-sm font-medium transition-all">Return to Home</a>
  </div>

{:else if $isAuthLoading}
  <div class="min-h-screen bg-background flex items-center justify-center">
    <div class="flex items-center gap-3 text-text-secondary text-sm">
      <svg class="animate-spin w-5 h-5 text-accent" fill="none" viewBox="0 0 24 24">
        <circle class="opacity-25" cx="12" cy="12" r="10" stroke="currentColor" stroke-width="4"/>
        <path class="opacity-75" fill="currentColor" d="M4 12a8 8 0 018-8V0C5.373 0 0 5.373 0 12h4z"/>
      </svg>
      <span>Authenticating…</span>
    </div>
  </div>

{:else}
<!-- ── PLATFORM SUPER ADMIN PORTAL ─────────────────────────────────────────── -->
<div class="min-h-screen bg-background text-text-primary flex flex-col">

  <!-- Header -->
  <header class="border-b border-border/70 bg-surface/80 backdrop-blur-md sticky top-0 z-30 px-6 py-3.5 flex items-center justify-between">
    <div class="flex items-center gap-3">
      <div class="w-8 h-8 rounded-lg bg-gradient-accent flex items-center justify-center shadow-glow-accent">
        <svg class="w-4 h-4 text-white" fill="none" viewBox="0 0 24 24" stroke="currentColor">
          <path stroke-linecap="round" stroke-linejoin="round" stroke-width="2.5" d="M13 10V3L4 14h7v7l9-11h-7z"/>
        </svg>
      </div>
      <div>
        <div class="flex items-center gap-2">
          <span class="font-bold text-sm tracking-tight">ClippingTool</span>
          <span class="px-2 py-0.5 rounded-md text-[10px] font-extrabold uppercase tracking-wider bg-rose-500/15 text-rose-400 border border-rose-500/30">Super Admin</span>
        </div>
        <p class="text-[11px] text-text-muted">Master Infrastructure & Tenant Controller</p>
      </div>
    </div>
    <div class="flex items-center gap-3">
      <span class="text-xs text-text-secondary bg-surface-elevated px-3 py-1.5 rounded-lg border border-border/60">{$auth.user?.email}</span>
      <a href="/dashboard" class="text-xs text-text-secondary hover:text-text-primary bg-surface-elevated hover:bg-surface-hover px-3 py-1.5 rounded-lg border border-border/60 transition-colors">Tenant View</a>
      <button on:click={handleSignOut} class="text-xs text-red-400 hover:text-red-300 bg-red-500/10 hover:bg-red-500/20 px-3 py-1.5 rounded-lg border border-red-500/30 transition-colors font-medium">Sign Out</button>
    </div>
  </header>

  <!-- Tab bar -->
  <div class="border-b border-border/60 bg-surface/50 px-6">
    <div class="max-w-7xl mx-auto flex gap-0">
      {#each [['overview', 'Overview'], ['users', 'User Management']] as [tab, label]}
        <button
          on:click={() => activeTab = tab as any}
          class="px-4 py-3 text-[13px] font-medium border-b-2 transition-colors
                 {activeTab === tab
                   ? 'border-accent text-accent'
                   : 'border-transparent text-text-muted hover:text-text-secondary'}"
        >{label}</button>
      {/each}
    </div>
  </div>

  <!-- Main -->
  <main class="flex-1 max-w-7xl w-full mx-auto p-6 space-y-5">

    <!-- Toast messages -->
    {#if successMsg}
      <div class="p-3.5 rounded-xl bg-emerald-500/15 border border-emerald-500/30 text-emerald-400 text-sm flex items-center gap-2 animate-fade-in">
        <svg class="w-4 h-4 shrink-0" fill="none" viewBox="0 0 24 24" stroke="currentColor"><path stroke-linecap="round" stroke-linejoin="round" stroke-width="2" d="M5 13l4 4L19 7"/></svg>
        <span>{successMsg}</span>
      </div>
    {/if}
    {#if errorMsg}
      <div class="p-3.5 rounded-xl bg-rose-500/15 border border-rose-500/30 text-rose-400 text-sm flex items-center gap-2">
        <svg class="w-4 h-4 shrink-0" fill="none" viewBox="0 0 24 24" stroke="currentColor"><path stroke-linecap="round" stroke-linejoin="round" stroke-width="2" d="M6 18L18 6M6 6l12 12"/></svg>
        <span>{errorMsg}</span>
        <button class="ml-auto text-rose-400/60 hover:text-rose-400" on:click={() => errorMsg = ''}>✕</button>
      </div>
    {/if}

    <!-- ── OVERVIEW TAB ──────────────────────────────────────────────────── -->
    {#if activeTab === 'overview'}

      <!-- KPI Cards -->
      <div class="grid grid-cols-1 md:grid-cols-4 gap-4">
        <div class="bg-surface-elevated rounded-2xl border border-border/70 p-5 shadow-sm">
          <div class="flex items-center justify-between text-text-muted mb-2">
            <span class="text-xs font-medium uppercase tracking-wider">Live Streams</span>
            <div class="w-2 h-2 rounded-full bg-emerald-400 animate-pulse"></div>
          </div>
          <div class="flex items-baseline gap-2">
            <span class="text-3xl font-black text-text-primary">{stats?.active_streams ?? 0}</span>
            <span class="text-xs text-text-muted">active channels</span>
          </div>
          <p class="text-[11px] text-text-muted mt-2">Pilot baseline: 2 concurrent streams active</p>
        </div>

        <div class="bg-surface-elevated rounded-2xl border border-border/70 p-5 shadow-sm">
          <div class="flex items-center justify-between text-text-muted mb-2">
            <span class="text-xs font-medium uppercase tracking-wider">Client Tenants</span>
            <svg class="w-4 h-4 text-accent" fill="none" viewBox="0 0 24 24" stroke="currentColor"><path stroke-linecap="round" stroke-linejoin="round" stroke-width="2" d="M19 21V5a2 2 0 00-2-2H7a2 2 0 00-2 2v16m14 0h2m-2 0h-5m-9 0H3m2 0h5M9 7h1m-1 4h1m4-4h1m-1 4h1m-5 10v-5a1 1 0 011-1h2a1 1 0 011 1v5m-4 0h4"/></svg>
          </div>
          <div class="flex items-baseline gap-2">
            <span class="text-3xl font-black text-text-primary">{stats?.total_organizations ?? 0}</span>
            <span class="text-xs text-text-muted">provisioned</span>
          </div>
          <p class="text-[11px] text-text-muted mt-2">RLS-isolated tenant organizations</p>
        </div>

        <div class="bg-surface-elevated rounded-2xl border border-border/70 p-5 shadow-sm">
          <div class="flex items-center justify-between text-text-muted mb-2">
            <span class="text-xs font-medium uppercase tracking-wider">Media Nodes</span>
            <span class="px-2 py-0.5 rounded text-[10px] bg-emerald-500/15 text-emerald-400 font-semibold border border-emerald-500/30">Vultr Mumbai</span>
          </div>
          <div class="flex items-baseline gap-2">
            <span class="text-3xl font-black text-text-primary">{stats?.media_nodes?.total_nodes ?? 1}</span>
            <span class="text-xs text-text-muted">/ {stats?.media_nodes?.total_capacity ?? 50} max streams</span>
          </div>
          <p class="text-[11px] text-text-muted mt-2">$48/mo plan · 160 GB NVMe (12h local + 48h R2)</p>
        </div>

        <div class="bg-surface-elevated rounded-2xl border border-border/70 p-5 shadow-sm">
          <div class="flex items-center justify-between text-text-muted mb-2">
            <span class="text-xs font-medium uppercase tracking-wider">Worker Pool</span>
            <svg class="w-4 h-4 text-purple-400" fill="none" viewBox="0 0 24 24" stroke="currentColor"><path stroke-linecap="round" stroke-linejoin="round" stroke-width="2" d="M9 3v2m6-2v2M9 19v2m6-2v2M5 9H3m2 6H3m18-6h-2m2 6h-2M7 19h10a2 2 0 002-2V7a2 2 0 00-2-2H7a2 2 0 00-2 2v10a2 2 0 002 2zM9 9h6v6H9V9z"/></svg>
          </div>
          <div class="flex items-baseline gap-2">
            <span class="text-3xl font-black text-text-primary">{stats?.active_workers ?? 0}</span>
            <span class="text-xs text-text-muted">online workers</span>
          </div>
          <p class="text-[11px] text-text-muted mt-2">Redis queue processing: transcode / clipping</p>
        </div>
      </div>

      <!-- Infra Topology Banner -->
      <div class="bg-surface-elevated rounded-2xl border border-border/70 p-5 shadow-sm">
        <div class="flex flex-col lg:flex-row lg:items-center justify-between gap-4">
          <div class="space-y-1">
            <div class="flex items-center gap-2">
              <span class="text-sm font-semibold text-text-primary">Ingest & Storage Topology</span>
              <span class="text-[10px] font-mono px-2 py-0.5 rounded bg-surface border border-border/60 text-accent">vc2-4c-8gb · 4 vCPU / 8 GB RAM / 160 GB NVMe · $48/mo</span>
            </div>
            <p class="text-xs text-text-secondary leading-relaxed">Tiered DVR Active: 12-hour local NVMe rolling buffer (~65 GB for 2 streams, 95 GB free safety margin) + 12h–48h warm Cloudflare R2 object storage ($0 egress).</p>
          </div>
          <div class="flex items-center gap-2">
            <span class="text-xs px-2.5 py-1 rounded-lg bg-surface border border-border/70 text-text-secondary font-mono">RTMP: 1935</span>
            <span class="text-xs px-2.5 py-1 rounded-lg bg-surface border border-border/70 text-text-secondary font-mono">SRT: 8890</span>
            <span class="text-xs px-2.5 py-1 rounded-lg bg-surface border border-border/70 text-text-secondary font-mono">HLS: 8888</span>
          </div>
        </div>
      </div>

      <!-- Client Organizations -->
      <div class="bg-surface-elevated rounded-2xl border border-border/70 p-6 shadow-sm space-y-4">
        <div class="flex items-center justify-between">
          <div>
            <h2 class="text-base font-bold text-text-primary">Client Organizations</h2>
            <p class="text-xs text-text-secondary">Provision tenants, assign stream quotas, and govern client access.</p>
          </div>
          <button
            on:click={() => (showProvisionModal = true)}
            class="py-2 px-4 rounded-xl bg-accent hover:bg-accent/90 text-white text-xs font-semibold transition-all shadow-glow-accent flex items-center gap-2"
          >
            <svg class="w-4 h-4" fill="none" viewBox="0 0 24 24" stroke="currentColor"><path stroke-linecap="round" stroke-linejoin="round" stroke-width="2" d="M12 4v16m8-8H4"/></svg>
            Provision New Tenant
          </button>
        </div>

        {#if isLoading}
          <div class="p-8 text-center text-text-muted text-sm">Loading…</div>
        {:else if organizations.length === 0}
          <div class="p-8 text-center border border-dashed border-border rounded-xl text-text-muted text-sm">No organizations yet.</div>
        {:else}
          <div class="overflow-x-auto">
            <table class="w-full text-left text-sm">
              <thead>
                <tr class="border-b border-border/60 text-xs font-medium text-text-muted uppercase tracking-wider">
                  <th class="py-3 px-4">Organization</th>
                  <th class="py-3 px-4">Client Master Owner</th>
                  <th class="py-3 px-4">Channel Quota</th>
                  <th class="py-3 px-4">Status</th>
                  <th class="py-3 px-4">Created</th>
                  <th class="py-3 px-4 text-right">Actions</th>
                </tr>
              </thead>
              <tbody class="divide-y divide-border/40">
                {#each organizations as org}
                  <tr class="hover:bg-surface/50 transition-colors">
                    <td class="py-3.5 px-4">
                      <div class="font-semibold text-text-primary">{org.name}</div>
                      <div class="text-[11px] font-mono text-text-muted">/{org.slug} · <span class="capitalize">{org.plan_tier}</span></div>
                    </td>
                    <td class="py-3.5 px-4">
                      <div class="text-text-primary text-xs font-medium">{org.owner_email ?? '—'}</div>
                      <div class="text-[11px] text-text-muted">{org.owner_name ?? 'Tenant Owner'}</div>
                    </td>
                    <td class="py-3.5 px-4">
                      <div class="flex items-center gap-2">
                        <span class="font-mono text-xs font-bold text-text-primary">{org.active_stream_count} / {org.max_concurrent_streams}</span>
                        <span class="text-[10px] text-text-muted">streams</span>
                      </div>
                      <div class="w-32 h-1.5 bg-surface rounded-full overflow-hidden mt-1.5 border border-border/40">
                        <div class="h-full bg-accent rounded-full transition-all" style="width: {Math.min(100, (org.active_stream_count / Math.max(1, org.max_concurrent_streams)) * 100)}%"></div>
                      </div>
                    </td>
                    <td class="py-3.5 px-4">
                      {#if org.status === 'active'}
                        <span class="inline-flex items-center gap-1 px-2.5 py-0.5 rounded-full text-[11px] font-semibold bg-emerald-500/15 text-emerald-400 border border-emerald-500/30">
                          <span class="w-1.5 h-1.5 rounded-full bg-emerald-400"></span>Active
                        </span>
                      {:else}
                        <span class="inline-flex items-center gap-1 px-2.5 py-0.5 rounded-full text-[11px] font-semibold bg-amber-500/15 text-amber-400 border border-amber-500/30">
                          <span class="w-1.5 h-1.5 rounded-full bg-amber-400"></span>Suspended
                        </span>
                      {/if}
                    </td>
                    <td class="py-3.5 px-4 text-xs text-text-muted">{new Date(org.created_at).toLocaleDateString()}</td>
                    <td class="py-3.5 px-4 text-right">
                      <div class="inline-flex items-center gap-2">
                        <div class="inline-flex items-center rounded-lg border border-border/70 bg-surface p-0.5">
                          <button on:click={() => handleUpdateQuota(org, -1)} disabled={org.max_concurrent_streams <= 1} class="w-6 h-6 flex items-center justify-center text-xs font-bold text-text-muted hover:text-text-primary disabled:opacity-30 rounded hover:bg-surface-hover" title="Decrease quota">-</button>
                          <span class="px-2 text-xs font-mono font-bold text-text-primary">{org.max_concurrent_streams}</span>
                          <button on:click={() => handleUpdateQuota(org, 1)} disabled={org.max_concurrent_streams >= 100} class="w-6 h-6 flex items-center justify-center text-xs font-bold text-text-muted hover:text-text-primary disabled:opacity-30 rounded hover:bg-surface-hover" title="Increase quota">+</button>
                        </div>
                        <button on:click={() => handleToggleStatus(org)} class="px-2.5 py-1 text-xs rounded-lg border border-border/70 bg-surface hover:bg-surface-hover text-text-secondary hover:text-text-primary transition-colors">
                          {org.status === 'active' ? 'Suspend' : 'Activate'}
                        </button>
                      </div>
                    </td>
                  </tr>
                {/each}
              </tbody>
            </table>
          </div>
        {/if}
      </div>

    <!-- ── USERS TAB ────────────────────────────────────────────────────── -->
    {:else if activeTab === 'users'}

      <div class="bg-surface-elevated rounded-2xl border border-border/70 p-6 shadow-sm space-y-4">
        <div class="flex items-center justify-between">
          <div>
            <h2 class="text-base font-bold text-text-primary">Platform Users</h2>
            <p class="text-xs text-text-secondary">Invite users by email, assign org role access, and manage account status.</p>
          </div>
          <button
            on:click={() => (showInviteModal = true)}
            class="py-2 px-4 rounded-xl bg-accent hover:bg-accent/90 text-white text-xs font-semibold transition-all shadow-glow-accent flex items-center gap-2"
          >
            <svg class="w-4 h-4" fill="none" viewBox="0 0 24 24" stroke="currentColor"><path stroke-linecap="round" stroke-linejoin="round" stroke-width="2" d="M18 9v3m0 0v3m0-3h3m-3 0h-3m-2-5a4 4 0 11-8 0 4 4 0 018 0zM3 20a6 6 0 0112 0v1H3v-1z"/></svg>
            Invite User
          </button>
        </div>

        {#if isLoading}
          <div class="p-8 text-center text-text-muted text-sm">Loading users…</div>
        {:else if users.length === 0}
          <div class="p-8 text-center border border-dashed border-border rounded-xl text-text-muted text-sm">No users found.</div>
        {:else}
          <div class="overflow-x-auto">
            <table class="w-full text-left text-sm">
              <thead>
                <tr class="border-b border-border/60 text-xs font-medium text-text-muted uppercase tracking-wider">
                  <th class="py-3 px-4">User</th>
                  <th class="py-3 px-4">Organizations & Roles</th>
                  <th class="py-3 px-4">Auth Status</th>
                  <th class="py-3 px-4">Status</th>
                  <th class="py-3 px-4">Joined</th>
                  <th class="py-3 px-4 text-right">Actions</th>
                </tr>
              </thead>
              <tbody class="divide-y divide-border/40">
                {#each users as u}
                  <tr class="hover:bg-surface/50 transition-colors {u.status === 'deactivated' ? 'opacity-50' : ''}">
                    <td class="py-3.5 px-4">
                      <div class="font-semibold text-text-primary text-xs">{u.email}</div>
                      {#if u.display_name}
                        <div class="text-[11px] text-text-muted">{u.display_name}</div>
                      {/if}
                    </td>
                    <td class="py-3.5 px-4">
                      {#if u.memberships && u.memberships.length > 0}
                        <div class="flex flex-wrap gap-1">
                          {#each u.memberships as m}
                            <span class="inline-flex items-center gap-1 px-2 py-0.5 rounded text-[10px] font-medium bg-surface border border-border/60 text-text-secondary">
                              <span class="text-text-muted font-mono">{m.org_slug}</span>
                              <span class="text-accent capitalize">{m.role}</span>
                            </span>
                          {/each}
                        </div>
                      {:else}
                        <span class="text-[11px] text-text-muted italic">No org access</span>
                      {/if}
                    </td>
                    <td class="py-3.5 px-4">
                      {#if u.auth_user_id}
                        <span class="inline-flex items-center gap-1 text-[11px] text-emerald-400">
                          <span class="w-1.5 h-1.5 rounded-full bg-emerald-400"></span>Linked
                        </span>
                      {:else}
                        <span class="inline-flex items-center gap-1 text-[11px] text-amber-400">
                          <span class="w-1.5 h-1.5 rounded-full bg-amber-400"></span>Pending login
                        </span>
                      {/if}
                    </td>
                    <td class="py-3.5 px-4">
                      {#if u.status === 'active'}
                        <span class="inline-flex items-center gap-1 px-2.5 py-0.5 rounded-full text-[11px] font-semibold bg-emerald-500/15 text-emerald-400 border border-emerald-500/30">Active</span>
                      {:else}
                        <span class="inline-flex items-center gap-1 px-2.5 py-0.5 rounded-full text-[11px] font-semibold bg-rose-500/15 text-rose-400 border border-rose-500/30">Deactivated</span>
                      {/if}
                    </td>
                    <td class="py-3.5 px-4 text-xs text-text-muted">{new Date(u.created_at).toLocaleDateString()}</td>
                    <td class="py-3.5 px-4 text-right">
                      {#if deactivateConfirmId === u.id}
                        <div class="inline-flex items-center gap-1.5 animate-fade-in">
                          <span class="text-[11px] text-text-muted">Deactivate?</span>
                          <button
                            disabled={isDeactivating}
                            on:click={() => handleUserStatus(u, 'deactivated')}
                            class="px-2.5 py-1 text-[11px] rounded font-medium bg-rose-500/15 text-rose-400 hover:bg-rose-500/25 border border-rose-500/30 transition-colors"
                          >{isDeactivating ? '…' : 'Yes'}</button>
                          <button on:click={() => deactivateConfirmId = null} class="px-2.5 py-1 text-[11px] rounded text-text-muted hover:text-text-secondary border border-border/60 transition-colors">Cancel</button>
                        </div>
                      {:else}
                        <div class="inline-flex items-center gap-2">
                          {#if u.status === 'active'}
                            <!-- Can't deactivate/delete yourself -->
                            {#if u.email !== $auth.user?.email}
                              <button
                                on:click={() => deactivateConfirmId = u.id}
                                class="px-2.5 py-1 text-[11px] rounded-lg border border-border/70 bg-surface hover:bg-rose-500/10 hover:border-rose-500/30 hover:text-rose-400 text-text-secondary transition-colors"
                              >Deactivate</button>
                              <button
                                on:click={() => { deleteConfirmUser = u; deleteError = ''; }}
                                class="px-2.5 py-1 text-[11px] rounded-lg border border-border/70 bg-surface hover:bg-red-600/10 hover:border-red-600/30 hover:text-red-400 text-text-muted transition-colors"
                                title="Permanently delete user"
                              >Delete</button>
                            {:else}
                              <span class="text-[11px] text-text-muted italic px-2">You</span>
                            {/if}
                          {:else}
                            <button
                              on:click={() => handleUserStatus(u, 'active')}
                              class="px-2.5 py-1 text-[11px] rounded-lg border border-border/70 bg-surface hover:bg-emerald-500/10 hover:border-emerald-500/30 hover:text-emerald-400 text-text-secondary transition-colors"
                            >Reactivate</button>
                            <button
                              on:click={() => { deleteConfirmUser = u; deleteError = ''; }}
                              class="px-2.5 py-1 text-[11px] rounded-lg border border-border/70 bg-surface hover:bg-red-600/10 hover:border-red-600/30 hover:text-red-400 text-text-muted transition-colors"
                              title="Permanently delete user"
                            >Delete</button>
                          {/if}
                        </div>
                      {/if}
                    </td>
                  </tr>
                {/each}
              </tbody>
            </table>
          </div>
        {/if}
      </div>

    {/if}
  </main>
</div>

<!-- ── PROVISION TENANT MODAL ─────────────────────────────────────────────── -->
{#if showProvisionModal}
  <div class="fixed inset-0 z-50 bg-black/75 backdrop-blur-sm flex items-center justify-center p-4">
    <div class="bg-surface-elevated rounded-2xl border border-border/80 max-w-lg w-full p-6 shadow-2xl animate-scale-in">
      <div class="flex items-center justify-between mb-5">
        <div>
          <h3 class="text-lg font-bold text-text-primary">Provision Client Organization</h3>
          <p class="text-xs text-text-secondary mt-0.5">Creates isolated tenant workspace and provisions master admin account.</p>
        </div>
        <button on:click={() => (showProvisionModal = false)} class="text-text-muted hover:text-text-primary p-1.5 rounded-lg hover:bg-surface transition-colors" aria-label="Close">
          <svg class="w-5 h-5" fill="none" viewBox="0 0 24 24" stroke="currentColor"><path stroke-linecap="round" stroke-linejoin="round" stroke-width="2" d="M6 18L18 6M6 6l12 12"/></svg>
        </button>
      </div>

      {#if modalError}
        <div class="mb-4 p-3 rounded-xl bg-rose-500/15 border border-rose-500/30 text-rose-400 text-xs">{modalError}</div>
      {/if}

      <form on:submit|preventDefault={handleProvision} class="space-y-4">
        <div>
          <label for="modalName" class="block text-xs font-medium text-text-secondary mb-1">Organization Name</label>
          <input id="modalName" type="text" required value={modalName} on:input={handleNameInput} placeholder="e.g. Star Sports Network" class="w-full px-3 py-2 rounded-lg bg-background border border-border/70 text-text-primary text-sm placeholder:text-text-muted focus:outline-none focus:ring-1 focus:ring-accent"/>
        </div>
        <div>
          <label for="modalSlug" class="block text-xs font-medium text-text-secondary mb-1">URL Slug</label>
          <input id="modalSlug" type="text" required bind:value={modalSlug} placeholder="e.g. star-sports" class="w-full px-3 py-2 rounded-lg bg-background border border-border/70 text-text-primary text-sm font-mono placeholder:text-text-muted focus:outline-none focus:ring-1 focus:ring-accent"/>
        </div>
        <div>
          <label for="modalOwnerEmail" class="block text-xs font-medium text-text-secondary mb-1">Client Master Account Email</label>
          <input id="modalOwnerEmail" type="email" required bind:value={modalOwnerEmail} placeholder="e.g. admin@starsports.com" class="w-full px-3 py-2 rounded-lg bg-background border border-border/70 text-text-primary text-sm placeholder:text-text-muted focus:outline-none focus:ring-1 focus:ring-accent"/>
          <p class="text-[11px] text-text-muted mt-1">Granted Owner role. User logs in to activate.</p>
        </div>
        <div>
          <label for="modalOwnerName" class="block text-xs font-medium text-text-secondary mb-1">Display Name <span class="text-text-muted">(optional)</span></label>
          <input id="modalOwnerName" type="text" bind:value={modalOwnerName} placeholder="e.g. John Doe" class="w-full px-3 py-2 rounded-lg bg-background border border-border/70 text-text-primary text-sm placeholder:text-text-muted focus:outline-none focus:ring-1 focus:ring-accent"/>
        </div>
        <div>
          <div class="flex items-center justify-between text-xs font-medium text-text-secondary mb-1">
            <span>Channel Quota</span>
            <span class="font-bold text-accent">{modalQuota} Channel{modalQuota === 1 ? '' : 's'}</span>
          </div>
          <input type="range" min="1" max="100" step="1" bind:value={modalQuota} class="w-full accent-accent"/>
          <div class="flex justify-between text-[10px] text-text-muted mt-1 font-mono">
            <span>1</span><span>Pilot: 2</span><span>10</span><span>50</span><span>100</span>
          </div>
        </div>
        <div>
          <label for="modalPlan" class="block text-xs font-medium text-text-secondary mb-1">Subscription Plan</label>
          <select id="modalPlan" bind:value={modalPlan} class="w-full px-3 py-2 rounded-lg bg-background border border-border/70 text-text-primary text-sm focus:outline-none focus:ring-1 focus:ring-accent">
            <option value="starter">Starter (Pilot Tier)</option>
            <option value="professional">Professional</option>
            <option value="enterprise">Enterprise</option>
          </select>
        </div>
        <div class="flex items-center justify-end gap-3 pt-3 border-t border-border/60">
          <button type="button" on:click={() => (showProvisionModal = false)} class="px-4 py-2 rounded-xl border border-border/70 text-xs font-medium text-text-secondary hover:text-text-primary bg-surface hover:bg-surface-hover transition-colors">Cancel</button>
          <button type="submit" disabled={isProvisioning} class="px-5 py-2 rounded-xl bg-accent hover:bg-accent/90 text-white text-xs font-semibold transition-all shadow-glow-accent disabled:opacity-50 flex items-center gap-2">
            {#if isProvisioning}
              <svg class="animate-spin w-3.5 h-3.5" fill="none" viewBox="0 0 24 24"><circle class="opacity-25" cx="12" cy="12" r="10" stroke="currentColor" stroke-width="4"/><path class="opacity-75" fill="currentColor" d="M4 12a8 8 0 018-8V0C5.373 0 0 5.373 0 12h4z"/></svg>
              Provisioning…
            {:else}
              Provision Organization
            {/if}
          </button>
        </div>
      </form>
    </div>
  </div>
{/if}

<!-- ── INVITE USER MODAL ───────────────────────────────────────────────────── -->
{#if showInviteModal}
  <div class="fixed inset-0 z-50 bg-black/75 backdrop-blur-sm flex items-center justify-center p-4">
    <div class="bg-surface-elevated rounded-2xl border border-border/80 max-w-md w-full p-6 shadow-2xl animate-scale-in">
      <div class="flex items-center justify-between mb-5">
        <div>
          <h3 class="text-lg font-bold text-text-primary">Invite User</h3>
          <p class="text-xs text-text-secondary mt-0.5">Pre-provision access by email. User signs in to activate their account.</p>
        </div>
        <button on:click={() => (showInviteModal = false)} class="text-text-muted hover:text-text-primary p-1.5 rounded-lg hover:bg-surface transition-colors" aria-label="Close">
          <svg class="w-5 h-5" fill="none" viewBox="0 0 24 24" stroke="currentColor"><path stroke-linecap="round" stroke-linejoin="round" stroke-width="2" d="M6 18L18 6M6 6l12 12"/></svg>
        </button>
      </div>

      {#if inviteError}
        <div class="mb-4 p-3 rounded-xl bg-rose-500/15 border border-rose-500/30 text-rose-400 text-xs">{inviteError}</div>
      {/if}

      <form on:submit|preventDefault={handleInviteUser} class="space-y-4">
        <div>
          <label for="inviteEmail" class="block text-xs font-medium text-text-secondary mb-1">Email Address</label>
          <input id="inviteEmail" type="email" required bind:value={inviteEmail} placeholder="user@example.com" class="w-full px-3 py-2 rounded-lg bg-background border border-border/70 text-text-primary text-sm placeholder:text-text-muted focus:outline-none focus:ring-1 focus:ring-accent"/>
        </div>
        <div>
          <label for="inviteDisplayName" class="block text-xs font-medium text-text-secondary mb-1">Display Name <span class="text-text-muted">(optional)</span></label>
          <input id="inviteDisplayName" type="text" bind:value={inviteDisplayName} placeholder="e.g. Jane Smith" class="w-full px-3 py-2 rounded-lg bg-background border border-border/70 text-text-primary text-sm placeholder:text-text-muted focus:outline-none focus:ring-1 focus:ring-accent"/>
        </div>
        <div>
          <label for="inviteOrg" class="block text-xs font-medium text-text-secondary mb-1">Organization</label>
          <select id="inviteOrg" required bind:value={inviteOrgId} class="w-full px-3 py-2 rounded-lg bg-background border border-border/70 text-text-primary text-sm focus:outline-none focus:ring-1 focus:ring-accent">
            <option value="" disabled>Select organization…</option>
            {#each organizations.filter(o => o.status === 'active') as org}
              <option value={org.id}>{org.name} ({org.slug})</option>
            {/each}
          </select>
        </div>
        <div>
          <label for="inviteRole" class="block text-xs font-medium text-text-secondary mb-1">Role</label>
          <select id="inviteRole" bind:value={inviteRole} class="w-full px-3 py-2 rounded-lg bg-background border border-border/70 text-text-primary text-sm focus:outline-none focus:ring-1 focus:ring-accent">
            <option value="viewer">Viewer — read-only access</option>
            <option value="editor">Editor — create clips &amp; manage streams</option>
            <option value="administrator">Administrator — full org control</option>
            <option value="owner">Owner — billing &amp; member management</option>
          </select>
          <p class="text-[11px] text-text-muted mt-1">
            {#if inviteRole === 'viewer'}View streams, clips and recordings. Cannot create or modify anything.
            {:else if inviteRole === 'editor'}Create &amp; manage streams and clips. Cannot manage members or billing.
            {:else if inviteRole === 'administrator'}Full org control including inviting members. Cannot transfer ownership.
            {:else}Full control including billing and org deletion.{/if}
          </p>
        </div>
        <div class="flex items-center justify-end gap-3 pt-3 border-t border-border/60">
          <button type="button" on:click={() => (showInviteModal = false)} class="px-4 py-2 rounded-xl border border-border/70 text-xs font-medium text-text-secondary hover:text-text-primary bg-surface hover:bg-surface-hover transition-colors">Cancel</button>
          <button type="submit" disabled={isInviting} class="px-5 py-2 rounded-xl bg-accent hover:bg-accent/90 text-white text-xs font-semibold transition-all shadow-glow-accent disabled:opacity-50 flex items-center gap-2">
            {#if isInviting}
              <svg class="animate-spin w-3.5 h-3.5" fill="none" viewBox="0 0 24 24"><circle class="opacity-25" cx="12" cy="12" r="10" stroke="currentColor" stroke-width="4"/><path class="opacity-75" fill="currentColor" d="M4 12a8 8 0 018-8V0C5.373 0 0 5.373 0 12h4z"/></svg>
              Inviting…
            {:else}
              Send Invite
            {/if}
          </button>
        </div>
      </form>
    </div>
  </div>
{/if}

<!-- ── DELETE USER CONFIRMATION MODAL ─────────────────────────────────────── -->
{#if deleteConfirmUser}
  <div class="fixed inset-0 z-50 bg-black/80 backdrop-blur-sm flex items-center justify-center p-4">
    <div class="bg-surface-elevated rounded-2xl border border-red-500/40 max-w-sm w-full p-6 shadow-2xl animate-scale-in">
      <div class="flex items-start gap-4 mb-5">
        <div class="w-10 h-10 rounded-xl bg-red-500/15 border border-red-500/30 flex items-center justify-center shrink-0">
          <svg class="w-5 h-5 text-red-400" fill="none" viewBox="0 0 24 24" stroke="currentColor">
            <path stroke-linecap="round" stroke-linejoin="round" stroke-width="2" d="M19 7l-.867 12.142A2 2 0 0116.138 21H7.862a2 2 0 01-1.995-1.858L5 7m5 4v6m4-6v6m1-10V4a1 1 0 00-1-1h-4a1 1 0 00-1 1v3M4 7h16"/>
          </svg>
        </div>
        <div>
          <h3 class="text-base font-bold text-text-primary">Permanently delete user?</h3>
          <p class="text-xs text-text-secondary mt-1">
            This will permanently remove <span class="font-semibold text-text-primary">{deleteConfirmUser.email}</span> and all their org memberships.
            <strong class="text-red-400">This cannot be undone.</strong>
          </p>
        </div>
      </div>

      {#if deleteError}
        <div class="mb-4 p-3 rounded-xl bg-rose-500/15 border border-rose-500/30 text-rose-400 text-xs">{deleteError}</div>
      {/if}

      <div class="flex items-center justify-end gap-3">
        <button
          on:click={() => { deleteConfirmUser = null; deleteError = ''; }}
          class="px-4 py-2 rounded-xl border border-border/70 text-xs font-medium text-text-secondary hover:text-text-primary bg-surface hover:bg-surface-hover transition-colors"
        >Cancel</button>
        <button
          disabled={isDeleting}
          on:click={handleDeleteUser}
          class="px-5 py-2 rounded-xl bg-red-600 hover:bg-red-500 text-white text-xs font-semibold transition-all disabled:opacity-50 flex items-center gap-2"
        >
          {#if isDeleting}
            <svg class="animate-spin w-3.5 h-3.5" fill="none" viewBox="0 0 24 24"><circle class="opacity-25" cx="12" cy="12" r="10" stroke="currentColor" stroke-width="4"/><path class="opacity-75" fill="currentColor" d="M4 12a8 8 0 018-8V0C5.373 0 0 5.373 0 12h4z"/></svg>
            Deleting…
          {:else}
            Delete Permanently
          {/if}
        </button>
      </div>
    </div>
  </div>
{/if}

{/if}
