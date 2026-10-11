<script lang="ts">
  /**
   * Destinations page — fully wired to destinationsApi.
   *
   * Security model (PRD §7 / Architecture §6):
   *   - Stream keys / RTMP URLs are NEVER returned by the API.
   *   - They are stored encrypted at rest (AES-256-GCM) in the API.
   *   - The UI shows only name, platform, and status metadata.
   *   - Credentials are submitted ONCE at creation, and can be updated any time
   *     via the Edit modal (calls POST /v1/destinations/:id/credentials).
   *   - Delete is a soft-delete; the destination record is tombstoned, not removed.
   */
  import { onMount } from 'svelte';
  import { destinationsApi, type Destination, type DestinationPlatform } from '$lib/api/destinations';
  import LoadingSpinner from '$lib/components/ui/LoadingSpinner.svelte';
  import ErrorState from '$lib/components/ui/ErrorState.svelte';
  import ConfirmModal from '$lib/components/ui/ConfirmModal.svelte';
  import { notifications } from '$lib/stores/notifications';
  import { canDo } from '$lib/stores/rbac';
  import { currentOrgId } from '$lib/stores/organization';

  const canManageDestinations = canDo('destination.manage');

  // ── State ─────────────────────────────────────────────────────────────────
  let destinations: Destination[] = [];
  let loading   = true;
  let errorMsg  = '';
  let usingMock = false;

  // ── Mock fallback (dev without API) ──────────────────────────────────────
  const MOCK: Destination[] = [
    {
      id: 'dst-001', name: 'Main YouTube Channel',   platform: 'youtube',
      status: 'active',   created_at: new Date(Date.now() - 864e5).toISOString(),
      updated_at: new Date().toISOString(),
    },
    {
      id: 'dst-002', name: 'Official Facebook Page', platform: 'facebook',
      status: 'active',   created_at: new Date(Date.now() - 432e5).toISOString(),
      updated_at: new Date().toISOString(),
    },
    {
      id: 'dst-003', name: 'Backup RTMP Endpoint',   platform: 'rtmp_custom',
      status: 'inactive', created_at: new Date(Date.now() - 216e5).toISOString(),
      updated_at: new Date().toISOString(),
    },
  ];

  // ── Platform metadata ─────────────────────────────────────────────────────
  const PLATFORM: Record<DestinationPlatform, {
    label: string; abbr: string; bg: string; dot: string; desc: string;
    rtmpHelp: string; keyHelp: string;
  }> = {
    youtube: {
      label: 'YouTube', abbr: 'YT',
      bg: 'bg-[#ff0000]/10 border-[#ff0000]/20', dot: 'text-[#ff0000]',
      desc: 'Live stream and VOD distribution',
      rtmpHelp: 'e.g. rtmp://a.rtmp.youtube.com/live2',
      keyHelp:  'Found in YouTube Studio → Live → Stream key',
    },
    facebook: {
      label: 'Facebook', abbr: 'FB',
      bg: 'bg-[#1877f2]/10 border-[#1877f2]/20', dot: 'text-[#1877f2]',
      desc: 'Live stream via Facebook Live API',
      rtmpHelp: 'e.g. rtmps://live-api-s.facebook.com:443/rtmp/',
      keyHelp:  'Found in Meta Business Suite → Live',
    },
    twitch: {
      label: 'Twitch', abbr: 'TW',
      bg: 'bg-[#9146ff]/10 border-[#9146ff]/20', dot: 'text-[#9146ff]',
      desc: 'Live stream to Twitch channel',
      rtmpHelp: 'e.g. rtmp://live.twitch.tv/app',
      keyHelp:  'Found in Twitch Dashboard → Settings → Stream',
    },
    rtmp_custom: {
      label: 'Custom RTMP', abbr: 'RT',
      bg: 'bg-accent/10 border-accent/20', dot: 'text-accent',
      desc: 'Any custom RTMP ingest endpoint',
      rtmpHelp: 'Full RTMP URL including base path',
      keyHelp:  'Stream key or path suffix (appended to RTMP URL)',
    },
  };

  // ── Create modal state ─────────────────────────────────────────────────────
  let showCreate   = false;
  let creating     = false;
  let createPlatform: DestinationPlatform = 'youtube';
  let createName   = '';
  let createRtmpUrl = '';
  let createKey    = '';

  function openCreate(platform: DestinationPlatform) {
    createPlatform = platform;
    createName     = '';
    createRtmpUrl  = '';
    createKey      = '';
    showCreate     = true;
  }

  function closeCreate() { showCreate = false; }

  async function submitCreate() {
    if (!createName.trim()) { notifications.error('Name is required.'); return; }
    if (!$currentOrgId)     { notifications.error('No active organization.'); return; }
    creating = true;
    try {
      const dest = await destinationsApi.create({
        organization_id: $currentOrgId,
        name:             createName.trim(),
        platform:         createPlatform,
        rtmp_url:         createRtmpUrl.trim() || undefined,
        stream_key_secret: createKey.trim() || undefined,
      });
      destinations = [dest, ...destinations];
      notifications.success(`${dest.name} added.`);
      closeCreate();
    } catch {
      notifications.error('Failed to add destination. Please try again.');
    } finally {
      creating = false;
    }
  }

  // ── Edit modal state ───────────────────────────────────────────────────────
  let editTarget:    Destination | null = null;
  let editName      = '';
  let editRtmpUrl   = '';   // leave blank = don't change existing value
  let editStreamKey = '';   // leave blank = don't change existing value
  let saving        = false;

  function openEdit(dest: Destination) {
    editTarget    = dest;
    editName      = dest.name;
    editRtmpUrl   = '';   // never pre-filled — credentials are never returned
    editStreamKey = '';
  }

  function closeEdit() {
    editTarget    = null;
    editName      = '';
    editRtmpUrl   = '';
    editStreamKey = '';
  }

  async function submitEdit() {
    if (!editTarget) return;
    if (!editName.trim()) { notifications.error('Name is required.'); return; }
    saving = true;
    try {
      // Always update the name
      const updated = await destinationsApi.update(editTarget.id, editName.trim());
      destinations = destinations.map(d => d.id === updated.id ? updated : d);

      // Update credentials only if the user typed new values
      const hasNewRtmp = editRtmpUrl.trim().length > 0;
      const hasNewKey  = editStreamKey.trim().length > 0;
      if (hasNewRtmp || hasNewKey) {
        await destinationsApi.rotateCredentials(editTarget.id, {
          ...(hasNewRtmp ? { rtmp_url: editRtmpUrl.trim() }         : {}),
          ...(hasNewKey  ? { stream_key_secret: editStreamKey.trim() } : {}),
        });
        const parts = [
          hasNewRtmp ? 'RTMP URL' : '',
          hasNewKey  ? 'stream key' : '',
        ].filter(Boolean).join(' and ');
        notifications.success(`${updated.name} updated — ${parts} saved.`);
      } else {
        notifications.success('Destination updated.');
      }

      closeEdit();
    } catch {
      notifications.error('Failed to update destination.');
    } finally {
      saving = false;
    }
  }

  // ── Delete ─────────────────────────────────────────────────────────────────
  let deletingId: string | null = null;
  let deleteModalOpen = false;
  let pendingDeleteDest: Destination | null = null;

  function requestDelete(dest: Destination) {
    pendingDeleteDest = dest;
    deleteModalOpen = true;
  }

  async function confirmDelete() {
    if (!pendingDeleteDest) return;
    const dest = pendingDeleteDest;
    pendingDeleteDest = null;
    deletingId = dest.id;
    try {
      await destinationsApi.delete(dest.id);
      destinations = destinations.filter(d => d.id !== dest.id);
      notifications.success(`${dest.name} deleted.`);
    } catch {
      notifications.error('Failed to delete destination.');
    } finally {
      deletingId = null;
    }
  }

  // ── Load ───────────────────────────────────────────────────────────────────
  async function load(orgId: string) {
    loading = true; errorMsg = ''; usingMock = false;
    try {
      const resp   = await destinationsApi.list(orgId);
      destinations = resp.data;
    } catch {
      destinations = MOCK;
      usingMock    = true;
    } finally {
      loading = false;
    }
  }

  let _loadedOrgId: string | null = null;
  onMount(() => {
    if ($currentOrgId) {
      _loadedOrgId = $currentOrgId;
      load($currentOrgId);
    } else {
      loading = false;
    }
  });
  $: if ($currentOrgId && $currentOrgId !== _loadedOrgId) {
    _loadedOrgId = $currentOrgId;
    load($currentOrgId);
  }
</script>

<svelte:head><title>Destinations — ClippingTool</title></svelte:head>

<div class="h-full flex flex-col animate-fade-in">

  <!-- ── Page Header ─────────────────────────────────────────────────────── -->
  <header class="page-header">
    <div class="max-w-7xl mx-auto flex items-start justify-between gap-4 flex-wrap">
      <div>
        <h1 class="page-title">Destinations</h1>
        <p class="page-subtitle">
          Platforms your live streams forward to. Credentials encrypted at rest — never returned by the API.
        </p>
      </div>
      <div class="flex items-center gap-2 shrink-0">
        {#if usingMock}
          <span class="tag tag-amber">
            <svg class="h-3 w-3" fill="none" viewBox="0 0 24 24" stroke="currentColor" aria-hidden="true">
              <path stroke-linecap="round" stroke-linejoin="round" stroke-width="2"
                d="M12 9v2m0 4h.01M21 12a9 9 0 11-18 0 9 9 0 0118 0z"/>
            </svg>
            Demo data
          </span>
        {/if}
      </div>
    </div>
  </header>

  <!-- ── Content ─────────────────────────────────────────────────────────── -->
  <div class="page-content">
    <div class="max-w-7xl mx-auto">

      {#if loading}
        <div class="space-y-3">
          {#each Array(3) as _}
            <div class="card p-5 animate-pulse">
              <div class="flex items-center gap-4">
                <div class="w-12 h-12 rounded-xl bg-surface-elevated shrink-0"></div>
                <div class="flex-1 space-y-2">
                  <div class="h-3.5 bg-surface-elevated rounded w-1/3"></div>
                  <div class="h-2.5 bg-surface-elevated rounded w-1/4"></div>
                </div>
                <div class="h-5 bg-surface-elevated rounded-full w-16"></div>
              </div>
            </div>
          {/each}
        </div>

      {:else if errorMsg}
        <ErrorState message={errorMsg} onRetry={() => $currentOrgId && load($currentOrgId)} />

      {:else}
        <div class="space-y-4 animate-slide-up">

          <!-- ── Platform quick-add tiles ────────────────────────────────── -->
          {#if $canManageDestinations}
            <div>
              <p class="section-label">Add destination</p>
              <div class="grid grid-cols-2 sm:grid-cols-4 gap-3">
                {#each (['youtube', 'facebook', 'twitch', 'rtmp_custom'] as DestinationPlatform[]) as platform}
                  {@const meta = PLATFORM[platform]}
                  <button
                    on:click={() => openCreate(platform)}
                    class="flex items-center gap-3 px-4 py-3.5 rounded-xl border
                           bg-surface hover:bg-surface-hover transition-all duration-150
                           hover:shadow-card-hover hover:-translate-y-px text-left
                           {meta.bg}"
                    aria-label="Add {meta.label} destination"
                  >
                    <span class="w-9 h-9 rounded-lg border flex items-center justify-center
                                 text-[11px] font-bold shrink-0 {meta.bg}">
                      <span class="{meta.dot}">{meta.abbr}</span>
                    </span>
                    <div class="min-w-0">
                      <p class="text-[13px] font-semibold text-text-primary">{meta.label}</p>
                      <p class="text-[11px] text-text-muted truncate">{meta.desc}</p>
                    </div>
                  </button>
                {/each}
              </div>
            </div>
          {/if}

          <!-- ── Destination cards ─────────────────────────────────────── -->
          {#if destinations.length === 0}
            <div class="empty-state">
              <div class="w-14 h-14 rounded-2xl bg-surface-elevated border border-border
                          flex items-center justify-center mb-5">
                <svg class="h-7 w-7 text-text-muted" fill="none" viewBox="0 0 24 24" stroke="currentColor" aria-hidden="true">
                  <path stroke-linecap="round" stroke-linejoin="round" stroke-width="1.5"
                    d="M7 11l5-5m0 0l5 5m-5-5v12"/>
                </svg>
              </div>
              <p class="text-[14px] font-semibold text-text-primary mb-1">No destinations configured</p>
              <p class="text-[13px] text-text-secondary mb-5 max-w-xs">
                Connect YouTube, Facebook, Twitch, or a custom RTMP endpoint to start distributing.
              </p>
            </div>

          {:else}
            <div>
              <p class="section-label">Connected ({destinations.length})</p>
              <div class="space-y-3">
                {#each destinations as dest (dest.id)}
                  {@const meta = PLATFORM[dest.platform] ?? PLATFORM.rtmp_custom}
                  <div class="card px-5 py-4 hover:border-border-strong hover:shadow-card-hover transition-all duration-150">
                    <div class="flex items-center gap-4">

                      <!-- Platform badge -->
                      <div class="w-11 h-11 rounded-xl border flex items-center justify-center shrink-0 {meta.bg}">
                        <span class="text-[12px] font-bold {meta.dot}">{meta.abbr}</span>
                      </div>

                      <!-- Name + platform -->
                      <div class="flex-1 min-w-0">
                        <p class="text-[14px] font-semibold text-text-primary truncate">{dest.name}</p>
                        <p class="text-[12px] text-text-muted mt-0.5">{meta.label}</p>
                      </div>

                      <!-- Status + actions (Restream-style health dot pattern) -->
                      <div class="flex items-center gap-2.5 shrink-0">
                        {#if dest.status === 'active'}
                          <!-- Large health dot — Restream pattern: dot alone is not enough, pair with label -->
                          <div class="flex items-center gap-2">
                            <div class="relative flex items-center justify-center w-8 h-8 rounded-full bg-status-live/10 border border-status-live/25" title="Connection healthy">
                              <span class="w-3 h-3 rounded-full bg-status-live animate-pulse-slow"></span>
                            </div>
                            <div class="hidden sm:flex flex-col leading-none">
                              <span class="text-[11px] font-semibold text-status-live">Connected</span>
                              <span class="text-[10px] text-text-muted mt-0.5">Ready to stream</span>
                            </div>
                          </div>
                        {:else if dest.status === 'error'}
                          <div class="flex items-center gap-2">
                            <div class="relative flex items-center justify-center w-8 h-8 rounded-full bg-status-error/10 border border-status-error/25" title="Connection error">
                              <span class="w-3 h-3 rounded-full bg-status-error"></span>
                            </div>
                            <div class="hidden sm:flex flex-col leading-none">
                              <span class="text-[11px] font-semibold text-status-error">Error</span>
                              <span class="text-[10px] text-text-muted mt-0.5">Check credentials</span>
                            </div>
                          </div>
                        {:else}
                          <div class="flex items-center gap-2">
                            <div class="flex items-center justify-center w-8 h-8 rounded-full bg-surface-elevated border border-border" title="Inactive">
                              <span class="w-3 h-3 rounded-full bg-status-offline"></span>
                            </div>
                            <div class="hidden sm:flex flex-col leading-none">
                              <span class="text-[11px] font-semibold text-text-muted">Inactive</span>
                              <span class="text-[10px] text-text-muted mt-0.5">Not forwarding</span>
                            </div>
                          </div>
                        {/if}

                        {#if $canManageDestinations}
                          <button
                            on:click={() => openEdit(dest)}
                            class="btn-secondary btn-sm"
                            aria-label="Edit {dest.name}"
                          >
                            <svg class="h-3.5 w-3.5" fill="none" viewBox="0 0 24 24" stroke="currentColor" aria-hidden="true">
                              <path stroke-linecap="round" stroke-linejoin="round" stroke-width="2"
                                d="M11 5H6a2 2 0 00-2 2v11a2 2 0 002 2h11a2 2 0 002-2v-5m-1.414-9.414a2 2 0 112.828 2.828L11.828 15H9v-2.828l8.586-8.586z"/>
                            </svg>
                            Edit
                          </button>
                          <button
                            on:click={() => requestDelete(dest)}
                            disabled={deletingId === dest.id}
                            class="btn-ghost btn-icon btn-sm text-status-error/60 hover:text-status-error hover:bg-status-error/5"
                            aria-label="Delete {dest.name}"
                          >
                            {#if deletingId === dest.id}
                              <LoadingSpinner size="h-3.5 w-3.5" label="" />
                            {:else}
                              <svg class="h-3.5 w-3.5" fill="none" viewBox="0 0 24 24" stroke="currentColor" aria-hidden="true">
                                <path stroke-linecap="round" stroke-linejoin="round" stroke-width="2"
                                  d="M19 7l-.867 12.142A2 2 0 0116.138 21H7.862a2 2 0 01-1.995-1.858L5 7m5 4v6m4-6v6m1-10V4a1 1 0 00-1-1h-4a1 1 0 00-1 1v3M4 7h16"/>
                              </svg>
                            {/if}
                          </button>
                        {/if}
                      </div>
                    </div>

                    <!-- Security notice -->
                    <div class="mt-3 flex items-center gap-1.5 text-[11px] text-text-muted">
                      <svg class="h-3 w-3 shrink-0" fill="none" viewBox="0 0 24 24" stroke="currentColor" aria-hidden="true">
                        <path stroke-linecap="round" stroke-linejoin="round" stroke-width="2"
                          d="M12 15v2m-6 4h12a2 2 0 002-2v-6a2 2 0 00-2-2H6a2 2 0 00-2 2v6a2 2 0 002 2zm10-10V7a4 4 0 00-8 0v4h8z"/>
                      </svg>
                      Credentials encrypted at rest (AES-256-GCM). Never returned in API responses.
                    </div>
                  </div>
                {/each}
              </div>
            </div>
          {/if}

        </div>
      {/if}

    </div>
  </div>
</div>

<!-- ── Create destination modal ────────────────────────────────────────────── -->
{#if showCreate}
  {@const meta = PLATFORM[createPlatform]}
  <div
    class="fixed inset-0 bg-background/80 backdrop-blur-sm z-50 flex items-center justify-center p-4"
    role="dialog"
    tabindex="-1"
    aria-modal="true"
    aria-label="Add destination"
    on:click|self={closeCreate}
    on:keydown={(e) => e.key === 'Escape' && closeCreate()}
  >
    <div class="w-full max-w-md bg-surface border border-border rounded-2xl shadow-2xl animate-slide-up">

      <!-- Header -->
      <div class="px-6 pt-6 pb-4 border-b border-border/60">
        <div class="flex items-center gap-3">
          <div class="w-10 h-10 rounded-xl border flex items-center justify-center shrink-0 {meta.bg}">
            <span class="text-[12px] font-bold {meta.dot}">{meta.abbr}</span>
          </div>
          <div>
            <h2 class="text-[15px] font-semibold text-text-primary">Add {meta.label} destination</h2>
            <p class="text-[12px] text-text-muted mt-0.5">{meta.desc}</p>
          </div>
        </div>
      </div>

      <!-- Body -->
      <div class="px-6 py-5 space-y-4">

        <!-- Name -->
        <div>
          <label for="create-name" class="block text-[12px] font-medium text-text-secondary mb-1.5">
            Display name <span class="text-status-error">*</span>
          </label>
          <input
            id="create-name"
            type="text"
            bind:value={createName}
            maxlength="120"
            placeholder="e.g. Main YouTube Channel"
            class="input w-full"
            autocomplete="off"
          />
        </div>

        <!-- RTMP URL -->
        <div>
          <label for="create-rtmp" class="block text-[12px] font-medium text-text-secondary mb-1.5">
            RTMP ingest URL
          </label>
          <input
            id="create-rtmp"
            type="text"
            bind:value={createRtmpUrl}
            placeholder={meta.rtmpHelp}
            class="input w-full font-mono text-[12px]"
            autocomplete="off"
            spellcheck="false"
          />
          <p class="mt-1 text-[11px] text-text-muted">{meta.rtmpHelp}</p>
        </div>

        <!-- Stream key -->
        <div>
          <label for="create-key" class="block text-[12px] font-medium text-text-secondary mb-1.5">
            Stream key
          </label>
          <input
            id="create-key"
            type="password"
            bind:value={createKey}
            placeholder="Paste stream key here"
            class="input w-full font-mono text-[12px]"
            autocomplete="new-password"
          />
          <p class="mt-1 text-[11px] text-text-muted">{meta.keyHelp}</p>
        </div>

        <!-- Security notice -->
        <div class="rounded-lg border border-border/60 bg-surface-elevated px-4 py-3
                    flex items-start gap-2 text-[11px] text-text-muted">
          <svg class="h-3.5 w-3.5 shrink-0 mt-0.5 text-status-ok" fill="none" viewBox="0 0 24 24" stroke="currentColor" aria-hidden="true">
            <path stroke-linecap="round" stroke-linejoin="round" stroke-width="2"
              d="M12 15v2m-6 4h12a2 2 0 002-2v-6a2 2 0 00-2-2H6a2 2 0 00-2 2v6a2 2 0 002 2zm10-10V7a4 4 0 00-8 0v4h8z"/>
          </svg>
          <span>
            Stream key and RTMP URL are encrypted with AES-256-GCM before storage.
            They are <strong class="text-text-secondary">never returned</strong> by the API after submission.
          </span>
        </div>

      </div>

      <!-- Footer -->
      <div class="px-6 pb-6 flex justify-end gap-2.5">
        <button on:click={closeCreate} class="btn-ghost" disabled={creating}>Cancel</button>
        <button
          on:click={submitCreate}
          disabled={creating || !createName.trim()}
          class="btn-primary"
        >
          {#if creating}
            <LoadingSpinner size="h-4 w-4" label="" />
            Adding…
          {:else}
            Add destination
          {/if}
        </button>
      </div>

    </div>
  </div>
{/if}

<!-- ── Edit destination modal ──────────────────────────────────────────────── -->
{#if editTarget}
  <div
    class="fixed inset-0 bg-background/80 backdrop-blur-sm z-50 flex items-center justify-center p-4"
    role="dialog"
    tabindex="-1"
    aria-modal="true"
    aria-label="Edit destination"
    on:click|self={closeEdit}
    on:keydown={(e) => e.key === 'Escape' && closeEdit()}
  >
    {#if editTarget}
      {@const meta = PLATFORM[editTarget.platform] ?? PLATFORM.rtmp_custom}
    <div class="w-full max-w-md bg-surface border border-border rounded-2xl shadow-2xl animate-slide-up">

      <div class="px-6 pt-6 pb-4 border-b border-border/60">
        <div class="flex items-center gap-3">
          <div class="w-9 h-9 rounded-xl border flex items-center justify-center shrink-0 {meta.bg}">
            <span class="text-[11px] font-bold {meta.dot}">{meta.abbr}</span>
          </div>
          <div>
            <h2 class="text-[15px] font-semibold text-text-primary">Edit destination</h2>
            <p class="text-[12px] text-text-muted mt-0.5">{meta.label}</p>
          </div>
        </div>
      </div>

      <div class="px-6 py-5 space-y-4">

        <!-- Display name -->
        <div>
          <label for="edit-name" class="block text-[12px] font-medium text-text-secondary mb-1.5">
            Display name <span class="text-status-error">*</span>
          </label>
          <input
            id="edit-name"
            type="text"
            bind:value={editName}
            maxlength="120"
            class="input w-full"
            on:keydown={(e) => e.key === 'Escape' && closeEdit()}
            autocomplete="off"
          />
        </div>

        <!-- Credentials section -->
        <div class="border-t border-border/60 pt-4 space-y-3">
          <div class="flex items-center gap-2">
            <svg class="w-3.5 h-3.5 text-amber-400 shrink-0" fill="none" viewBox="0 0 24 24" stroke="currentColor">
              <path stroke-linecap="round" stroke-linejoin="round" stroke-width="2" d="M15 7a2 2 0 012 2m4 0a6 6 0 01-7.743 5.743L11 17H9v2H7v2H4a1 1 0 01-1-1v-2.586a1 1 0 01.293-.707l5.964-5.964A6 6 0 1121 9z"/>
            </svg>
            <p class="text-[12px] font-medium text-text-secondary">Update credentials</p>
            <span class="text-[11px] text-text-muted">(leave blank to keep existing)</span>
          </div>

          <!-- RTMP URL -->
          <div>
            <label for="edit-rtmp" class="block text-[11px] font-medium text-text-muted mb-1">
              RTMP ingest URL
            </label>
            <input
              id="edit-rtmp"
              type="text"
              bind:value={editRtmpUrl}
              placeholder={meta.rtmpHelp}
              class="input w-full font-mono text-[12px]"
              autocomplete="off"
              spellcheck="false"
            />
          </div>

          <!-- Stream key -->
          <div>
            <label for="edit-key" class="block text-[11px] font-medium text-text-muted mb-1">
              Stream key <span class="text-[10px] text-text-muted font-normal">— from {meta.label}</span>
            </label>
            <input
              id="edit-key"
              type="password"
              bind:value={editStreamKey}
              placeholder="Paste new stream key to update"
              class="input w-full font-mono text-[12px]"
              autocomplete="new-password"
            />
            <p class="mt-1 text-[11px] text-text-muted">{meta.keyHelp}</p>
          </div>

          <!-- Security note -->
          <div class="rounded-lg border border-border/60 bg-surface-elevated px-3 py-2
                      flex items-start gap-2 text-[11px] text-text-muted">
            <svg class="h-3 w-3 shrink-0 mt-0.5 text-status-ok" fill="none" viewBox="0 0 24 24" stroke="currentColor">
              <path stroke-linecap="round" stroke-linejoin="round" stroke-width="2" d="M12 15v2m-6 4h12a2 2 0 002-2v-6a2 2 0 00-2-2H6a2 2 0 00-2 2v6a2 2 0 002 2zm10-10V7a4 4 0 00-8 0v4h8z"/>
            </svg>
            Encrypted with AES-256-GCM. Never returned by the API.
          </div>
        </div>

      </div>

      <div class="px-6 pb-6 flex justify-end gap-2.5">
        <button on:click={closeEdit} class="btn-ghost" disabled={saving}>Cancel</button>
        <button
          on:click={submitEdit}
          disabled={saving || !editName.trim()}
          class="btn-primary"
        >
          {saving ? 'Saving…' : 'Save'}
        </button>
      </div>

    </div>
    {/if}
  </div>
{/if}

<!-- ── Delete Confirm Modal ──────────────────────────────────────────────── -->
<ConfirmModal
  bind:open={deleteModalOpen}
  title="Delete destination?"
  message={pendingDeleteDest ? `"${pendingDeleteDest.name}" will be permanently removed. This cannot be undone.` : ''}
  confirmLabel="Delete destination"
  cancelLabel="Cancel"
  destructive={true}
  on:confirm={confirmDelete}
/>
