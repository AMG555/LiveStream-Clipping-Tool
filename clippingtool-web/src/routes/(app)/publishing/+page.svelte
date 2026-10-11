<script lang="ts">
  /**
   * Publishing page — fully wired to publishingApi.
   *
   * Flow:
   *   1. Load publishing jobs for the current org.
   *   2. "Publish Clip" opens a modal: pick a clip (status=ready) + destination.
   *   3. On submit: POST /v1/publishing → job enqueued → table refreshes.
   *   4. Status updates are polled every 5s while any job is running/pending.
   *
   * Architecture note:
   *   Publishing jobs are processed by the worker (publishing queue).
   *   The worker reads destination credentials (decrypted from DB),
   *   then calls ffmpeg to forward the clip to the RTMP endpoint.
   *   All execution is async — the UI only tracks job status.
   */
  import { onMount, onDestroy } from 'svelte';
  import { publishingApi, type PublishingJob, type Platform } from '$lib/api/publishing';
  import { clipsApi, type Clip }                from '$lib/api/clips';
  import { destinationsApi, type Destination }  from '$lib/api/destinations';
  import LoadingSpinner from '$lib/components/ui/LoadingSpinner.svelte';
  import ErrorState    from '$lib/components/ui/ErrorState.svelte';
  import { notifications }  from '$lib/stores/notifications';
  import { canDo }          from '$lib/stores/rbac';
  import { currentOrgId }   from '$lib/stores/organization';

  const canPublish = canDo('publish.create');

  // ── State ─────────────────────────────────────────────────────────────────
  let jobs: PublishingJob[] = [];
  let loading   = true;
  let errorMsg  = '';
  let usingMock = false;
  let pollTimer: ReturnType<typeof setInterval> | null = null;

  // ── Mock fallback ─────────────────────────────────────────────────────────
  const MOCK_JOBS: PublishingJob[] = [
    {
      id: 'pub-001', organization_id: 'mock', clip_id: 'clip-001', destination_id: 'dst-001',
      clip_title: 'Match Highlights — Final Quarter', destination_name: 'Main YouTube Channel',
      platform: 'youtube', status: 'completed',
      scheduled_at: null, started_at: new Date(Date.now() - 1000 * 60 * 20).toISOString(),
      completed_at: new Date(Date.now() - 1000 * 60 * 18).toISOString(),
      error_message: null, created_at: new Date(Date.now() - 1000 * 60 * 25).toISOString(),
    },
    {
      id: 'pub-002', organization_id: 'mock', clip_id: 'clip-002', destination_id: 'dst-002',
      clip_title: 'Product Launch Keynote Intro', destination_name: 'Official Facebook Page',
      platform: 'facebook', status: 'running',
      scheduled_at: null, started_at: new Date(Date.now() - 1000 * 60 * 4).toISOString(),
      completed_at: null, error_message: null,
      created_at: new Date(Date.now() - 1000 * 60 * 4).toISOString(),
    },
    {
      id: 'pub-003', organization_id: 'mock', clip_id: 'clip-003', destination_id: 'dst-001',
      clip_title: 'Opening Ceremony Wide Shot', destination_name: 'Main YouTube Channel',
      platform: 'youtube', status: 'pending',
      scheduled_at: new Date(Date.now() + 1000 * 60 * 60 * 2).toISOString(),
      started_at: null, completed_at: null, error_message: null,
      created_at: new Date(Date.now() - 1000 * 60 * 2).toISOString(),
    },
    {
      id: 'pub-004', organization_id: 'mock', clip_id: 'clip-004', destination_id: 'dst-003',
      clip_title: 'Crowd Reaction Montage', destination_name: 'Backup RTMP Endpoint',
      platform: 'rtmp', status: 'failed',
      scheduled_at: null, started_at: new Date(Date.now() - 1000 * 60 * 60 * 3).toISOString(),
      completed_at: new Date(Date.now() - 1000 * 60 * 60 * 3).toISOString(),
      error_message: 'RTMP connection refused: endpoint unreachable',
      created_at: new Date(Date.now() - 1000 * 60 * 60 * 3).toISOString(),
    },
  ];

  // ── Derived stats ──────────────────────────────────────────────────────────
  $: stats = {
    total:     jobs.length,
    running:   jobs.filter(j => j.status === 'running').length,
    pending:   jobs.filter(j => j.status === 'queued' || j.status === 'pending').length,
    completed: jobs.filter(j => j.status === 'completed').length,
    failed:    jobs.filter(j => j.status === 'failed').length,
  };

  $: hasActive = jobs.some(j => j.status === 'running' || j.status === 'queued' || j.status === 'pending');

  // ── Platform display ───────────────────────────────────────────────────────
  const PLAT_ABBR:  Record<string, string> = { youtube: 'YT', facebook: 'FB', rtmp: 'RT', custom: 'CS' };
  const PLAT_COLOR: Record<string, string> = {
    youtube:  'bg-[#ff0000]/10 text-[#ff0000]',
    facebook: 'bg-[#1877f2]/10 text-[#1877f2]',
    rtmp:     'bg-accent/10 text-accent',
    custom:   'bg-surface-elevated text-text-secondary',
  };

  function formatDate(iso: string | null): string {
    if (!iso) return '—';
    return new Date(iso).toLocaleDateString([], {
      month: 'short', day: 'numeric', hour: '2-digit', minute: '2-digit',
    });
  }

  function formatRelative(iso: string): string {
    const diff = Date.now() - new Date(iso).getTime();
    const mins = Math.floor(diff / 60000);
    if (mins < 1)  return 'just now';
    if (mins < 60) return `${mins}m ago`;
    const hrs = Math.floor(mins / 60);
    if (hrs < 24) return `${hrs}h ago`;
    return new Date(iso).toLocaleDateString([], { month: 'short', day: 'numeric' });
  }

  // ── Load + polling ─────────────────────────────────────────────────────────
  async function load(orgId: string) {
    loading = true; errorMsg = ''; usingMock = false;
    try {
      const resp = await publishingApi.list(orgId);
      jobs       = resp.data;
    } catch {
      jobs      = MOCK_JOBS;
      usingMock = true;
    } finally {
      loading = false;
    }
  }

  function startPolling(orgId: string) {
    stopPolling();
    pollTimer = setInterval(async () => {
      if (!hasActive || usingMock) return;
      try {
        const resp = await publishingApi.list(orgId);
        jobs       = resp.data;
      } catch { /* silent — don't thrash error state during background poll */ }
    }, 5000);
  }

  function stopPolling() {
    if (pollTimer !== null) { clearInterval(pollTimer); pollTimer = null; }
  }

  let _loadedOrgId: string | null = null;
  onMount(() => {
    if ($currentOrgId) {
      _loadedOrgId = $currentOrgId;
      load($currentOrgId);
      startPolling($currentOrgId);
    } else {
      loading = false;
    }
  });
  onDestroy(stopPolling);

  $: if ($currentOrgId && $currentOrgId !== _loadedOrgId) {
    _loadedOrgId = $currentOrgId;
    load($currentOrgId);
    startPolling($currentOrgId);
  }

  // ── Create (Publish Clip) modal ────────────────────────────────────────────
  let showModal      = false;
  let modalLoading   = false;  // loading clips + destinations for modal
  let submitting     = false;

  let modalClips:        Clip[]        = [];
  let modalDestinations: Destination[] = [];
  let selectedClipId    = '';
  let selectedDestId    = '';
  let scheduledAt       = '';          // '' = immediate

  async function openModal() {
    if (!$currentOrgId) { notifications.error('No active organization.'); return; }
    showModal    = true;
    modalLoading = true;
    selectedClipId = ''; selectedDestId = ''; scheduledAt = '';
    try {
      const [cResp, dResp] = await Promise.all([
        clipsApi.list($currentOrgId, 50, 0),
        destinationsApi.list($currentOrgId),
      ]);
      // Only show clips that are ready to publish
      modalClips        = (cResp.data as Clip[]).filter((c: Clip) => c.status === 'ready');
      modalDestinations = dResp.data.filter(d => d.status === 'active');
    } catch {
      notifications.error('Could not load clips or destinations.');
      showModal = false;
    } finally {
      modalLoading = false;
    }
  }

  function closeModal() { showModal = false; }

  async function submitPublish() {
    if (!selectedClipId)  { notifications.error('Select a clip.'); return; }
    if (!selectedDestId)  { notifications.error('Select a destination.'); return; }
    if (!$currentOrgId)   { notifications.error('No active organization.'); return; }

    submitting = true;
    try {
      const job = await publishingApi.create({
        organization_id: $currentOrgId,
        clip_id:         selectedClipId,
        destination_id:  selectedDestId,
        scheduled_at:    scheduledAt ? new Date(scheduledAt).toISOString() : null,
      });
      jobs = [{ ...job, clip_title: modalClips.find(c => c.id === selectedClipId)?.title,
                         destination_name: modalDestinations.find(d => d.id === selectedDestId)?.name,
                         platform: modalDestinations.find(d => d.id === selectedDestId)?.platform as Platform | undefined,
               }, ...jobs];
      notifications.success('Publishing job created.');
      closeModal();
    } catch {
      notifications.error('Failed to create publishing job.');
    } finally {
      submitting = false;
    }
  }
</script>

<svelte:head><title>Publishing — ClippingTool</title></svelte:head>

<div class="h-full flex flex-col animate-fade-in">

  <!-- ── Page Header ─────────────────────────────────────────────────────── -->
  <header class="page-header">
    <div class="max-w-7xl mx-auto flex items-start justify-between gap-4 flex-wrap">
      <div>
        <h1 class="page-title">Publishing</h1>
        <p class="page-subtitle">
          Schedule and track clip exports to YouTube, Facebook, and custom RTMP destinations.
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
        {#if $canPublish}
          <button class="btn-primary" on:click={openModal}>
            <svg class="h-4 w-4" fill="none" viewBox="0 0 24 24" stroke="currentColor" aria-hidden="true">
              <path stroke-linecap="round" stroke-linejoin="round" stroke-width="2"
                d="M7 11l5-5m0 0l5 5m-5-5v12"/>
            </svg>
            Publish Clip
          </button>
        {/if}
      </div>
    </div>
  </header>

  <!-- ── Content ─────────────────────────────────────────────────────────── -->
  <div class="page-content">
    <div class="max-w-7xl mx-auto space-y-5">

      {#if loading}
        <div class="grid grid-cols-4 gap-3">
          {#each Array(4) as _}
            <div class="card p-4 animate-pulse space-y-2">
              <div class="h-5 bg-surface-elevated rounded w-1/2"></div>
              <div class="h-3 bg-surface-elevated rounded w-2/3"></div>
            </div>
          {/each}
        </div>
        <div class="card overflow-hidden animate-pulse">
          <div class="p-4 space-y-3">
            {#each Array(4) as _}
              <div class="h-10 bg-surface-elevated rounded"></div>
            {/each}
          </div>
        </div>

      {:else if errorMsg}
        <ErrorState message={errorMsg} onRetry={() => $currentOrgId && load($currentOrgId)} />

      {:else if jobs.length === 0}
        <div class="empty-state animate-slide-up">
          <div class="w-14 h-14 rounded-2xl bg-surface-elevated border border-border
                      flex items-center justify-center mb-5">
            <svg class="h-7 w-7 text-text-muted" fill="none" viewBox="0 0 24 24" stroke="currentColor" aria-hidden="true">
              <path stroke-linecap="round" stroke-linejoin="round" stroke-width="1.5"
                d="M7 11l5-5m0 0l5 5m-5-5v12"/>
            </svg>
          </div>
          <p class="text-[14px] font-semibold text-text-primary mb-1">No publishing jobs yet</p>
          <p class="text-[13px] text-text-secondary mb-5 max-w-xs">
            Select a ready clip and a configured destination to start publishing.
          </p>
          {#if $canPublish}
            <button class="btn-primary" on:click={openModal}>Publish your first clip</button>
          {/if}
        </div>

      {:else}
        <!-- ── Summary stats ─────────────────────────────────────────────── -->
        <div class="grid grid-cols-2 sm:grid-cols-4 gap-3 animate-slide-up">

          <div class="stat-card">
            <span class="section-label mb-1">Total</span>
            <span class="text-[26px] font-bold text-text-primary tabular">{stats.total}</span>
          </div>

          <div class="stat-card">
            <span class="section-label mb-1">Running / Pending</span>
            <div class="flex items-baseline gap-2">
              <span class="text-[26px] font-bold tabular
                           {stats.running > 0 ? 'text-status-processing' : 'text-text-muted'}">
                {stats.running + stats.pending}
              </span>
              {#if stats.running > 0}
                <span class="status-dot-live animate-pulse-slow"></span>
              {/if}
            </div>
          </div>

          <div class="stat-card">
            <span class="section-label mb-1">Completed</span>
            <span class="text-[26px] font-bold tabular
                         {stats.completed > 0 ? 'text-status-live' : 'text-text-muted'}">
              {stats.completed}
            </span>
          </div>

          <div class="stat-card">
            <span class="section-label mb-1">Failed</span>
            <span class="text-[26px] font-bold tabular
                         {stats.failed > 0 ? 'text-status-error' : 'text-text-muted'}">
              {stats.failed}
            </span>
          </div>

        </div>

        <!-- ── Jobs table ────────────────────────────────────────────────── -->
        <div class="card overflow-hidden animate-slide-up">
          <div class="px-5 py-3 border-b border-border/60 flex items-center justify-between">
            <span class="section-label mb-0">Publishing Queue</span>
            {#if hasActive && !usingMock}
              <span class="flex items-center gap-1.5 text-[11px] text-text-muted">
                <span class="status-dot-live animate-pulse-slow"></span>
                Auto-refreshing
              </span>
            {/if}
          </div>

          <table class="data-table" role="grid" aria-label="Publishing jobs">
            <thead>
              <tr>
                <th>Clip</th>
                <th class="hidden sm:table-cell">Destination</th>
                <th class="hidden md:table-cell">Scheduled / Completed</th>
                <th>Status</th>
                <th class="hidden lg:table-cell">Created</th>
              </tr>
            </thead>
            <tbody>
              {#each jobs as job (job.id)}
                <tr>

                  <!-- Clip name -->
                  <td>
                    <p class="text-[13px] font-medium text-text-primary truncate max-w-[200px]">
                      {job.clip_title ?? job.clip_id}
                    </p>
                    {#if job.error_message}
                      <p class="text-[11px] text-status-error mt-0.5 truncate max-w-[200px]">
                        {job.error_message}
                      </p>
                    {/if}
                  </td>

                  <!-- Destination + platform badge -->
                  <td class="hidden sm:table-cell">
                    <div class="flex items-center gap-2">
                      <span class="w-6 h-6 rounded text-[9px] font-bold flex items-center justify-center shrink-0
                                   {PLAT_COLOR[job.platform ?? 'custom'] ?? PLAT_COLOR.custom}">
                        {PLAT_ABBR[job.platform ?? 'custom'] ?? 'CS'}
                      </span>
                      <span class="text-[13px] text-text-secondary truncate max-w-[160px]">
                        {job.destination_name ?? job.destination_id}
                      </span>
                    </div>
                  </td>

                  <!-- Time column -->
                  <td class="hidden md:table-cell text-[12px] text-text-secondary tabular-nums">
                    {#if (job.status === 'pending' || job.status === 'queued') && job.scheduled_at}
                      <div class="flex items-center gap-1.5">
                        <svg class="h-3 w-3 text-status-processing shrink-0" fill="none"
                             viewBox="0 0 24 24" stroke="currentColor" aria-hidden="true">
                          <path stroke-linecap="round" stroke-linejoin="round" stroke-width="2"
                            d="M12 8v4l3 3m6-3a9 9 0 11-18 0 9 9 0 0118 0z"/>
                        </svg>
                        {formatDate(job.scheduled_at)}
                      </div>
                    {:else if job.completed_at}
                      {formatDate(job.completed_at)}
                    {:else}
                      —
                    {/if}
                  </td>

                  <!-- Status tag -->
                  <td>
                    {#if job.status === 'completed'}
                      <span class="tag tag-green">
                        <svg class="h-3 w-3" fill="none" viewBox="0 0 24 24" stroke="currentColor" aria-hidden="true">
                          <path stroke-linecap="round" stroke-linejoin="round" stroke-width="2.5" d="M5 13l4 4L19 7"/>
                        </svg>
                        Done
                      </span>
                    {:else if job.status === 'running'}
                      <span class="tag tag-amber">
                        <LoadingSpinner size="h-2.5 w-2.5" label="" />
                        Running
                      </span>
                    {:else if job.status === 'queued' || job.status === 'pending'}
                      <span class="tag tag-purple">
                        {job.scheduled_at ? 'Scheduled' : 'Queued'}
                      </span>
                    {:else if job.status === 'failed'}
                      <span class="tag tag-red">Failed</span>
                    {:else if job.status === 'cancelled'}
                      <span class="tag tag-neutral">Cancelled</span>
                    {/if}
                  </td>

                  <!-- Created (desktop) -->
                  <td class="hidden lg:table-cell text-[12px] text-text-muted">
                    {formatRelative(job.created_at)}
                  </td>

                </tr>
              {/each}
            </tbody>
          </table>
        </div>

      {/if}

    </div>
  </div>
</div>

<!-- ── Publish Clip modal ───────────────────────────────────────────────────── -->
{#if showModal}
  <div
    class="fixed inset-0 bg-background/80 backdrop-blur-sm z-50 flex items-center justify-center p-4"
    role="dialog"
    tabindex="-1"
    aria-modal="true"
    aria-label="Publish clip"
    on:click|self={closeModal}
    on:keydown={(e) => e.key === 'Escape' && closeModal()}
  >
    <div class="w-full max-w-md bg-surface border border-border rounded-2xl shadow-2xl animate-slide-up">

      <!-- Header -->
      <div class="px-6 pt-6 pb-4 border-b border-border/60">
        <h2 class="text-[15px] font-semibold text-text-primary">Publish Clip</h2>
        <p class="text-[12px] text-text-muted mt-0.5">
          Deliver a ready clip to a configured destination via RTMP.
        </p>
      </div>

      <!-- Body -->
      <div class="px-6 py-5 space-y-4">

        {#if modalLoading}
          <div class="flex items-center justify-center py-8 gap-3 text-[13px] text-text-muted">
            <LoadingSpinner size="h-5 w-5" label="" />
            Loading clips and destinations…
          </div>

        {:else}

          <!-- Clip picker -->
          <div>
            <label for="pub-clip" class="block text-[12px] font-medium text-text-secondary mb-1.5">
              Clip <span class="text-status-error">*</span>
              <span class="ml-1 text-text-muted font-normal">(status = ready)</span>
            </label>
            {#if modalClips.length === 0}
              <div class="rounded-lg border border-border/60 bg-surface-elevated px-4 py-3
                          text-[12px] text-text-muted text-center">
                No ready clips found. Create and export a clip first.
              </div>
            {:else}
              <select
                id="pub-clip"
                bind:value={selectedClipId}
                class="input w-full"
              >
                <option value="" disabled>Select a clip…</option>
                {#each modalClips as clip}
                  <option value={clip.id}>{clip.title}</option>
                {/each}
              </select>
            {/if}
          </div>

          <!-- Destination picker -->
          <div>
            <label for="pub-dest" class="block text-[12px] font-medium text-text-secondary mb-1.5">
              Destination <span class="text-status-error">*</span>
              <span class="ml-1 text-text-muted font-normal">(status = active)</span>
            </label>
            {#if modalDestinations.length === 0}
              <div class="rounded-lg border border-border/60 bg-surface-elevated px-4 py-3
                          text-[12px] text-text-muted text-center">
                No active destinations. Add one on the <a href="/destinations" class="text-accent hover:underline">Destinations</a> page.
              </div>
            {:else}
              <select
                id="pub-dest"
                bind:value={selectedDestId}
                class="input w-full"
              >
                <option value="" disabled>Select a destination…</option>
                {#each modalDestinations as dest}
                  <option value={dest.id}>{dest.name}</option>
                {/each}
              </select>
            {/if}
          </div>

          <!-- Optional schedule -->
          <div>
            <label for="pub-schedule" class="block text-[12px] font-medium text-text-secondary mb-1.5">
              Schedule for <span class="text-text-muted font-normal">(leave blank to publish immediately)</span>
            </label>
            <input
              id="pub-schedule"
              type="datetime-local"
              bind:value={scheduledAt}
              class="input w-full"
            />
          </div>

          <!-- Info notice -->
          <div class="rounded-lg border border-border/60 bg-surface-elevated px-4 py-3
                      flex items-start gap-2 text-[11px] text-text-muted">
            <svg class="h-3.5 w-3.5 shrink-0 mt-0.5" fill="none" viewBox="0 0 24 24" stroke="currentColor" aria-hidden="true">
              <path stroke-linecap="round" stroke-linejoin="round" stroke-width="2"
                d="M13 16h-1v-4h-1m1-4h.01M21 12a9 9 0 11-18 0 9 9 0 0118 0z"/>
            </svg>
            <span>
              Publishing is async. The worker reads destination credentials (encrypted), then
              pushes the clip to the RTMP endpoint via FFmpeg.
              Track progress in the table below — status refreshes every 5 seconds.
            </span>
          </div>

        {/if}
      </div>

      <!-- Footer -->
      <div class="px-6 pb-6 flex justify-end gap-2.5">
        <button on:click={closeModal} class="btn-ghost" disabled={submitting}>Cancel</button>
        <button
          on:click={submitPublish}
          disabled={submitting || modalLoading || !selectedClipId || !selectedDestId}
          class="btn-primary"
        >
          {#if submitting}
            <LoadingSpinner size="h-4 w-4" label="" />
            Queuing…
          {:else}
            Publish
          {/if}
        </button>
      </div>

    </div>
  </div>
{/if}
