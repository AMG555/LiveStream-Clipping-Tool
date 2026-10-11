<script lang="ts">
  import { onMount } from 'svelte';
  import type { Action } from 'svelte/action';

  /** Svelte action — focuses the node on mount (used for inline rename input). */
  const focus: Action<HTMLElement> = (node) => { node.focus(); };

  import { notifications } from '$lib/stores/notifications';
  import { canDo } from '$lib/stores/rbac';
  import { currentOrgId } from '$lib/stores/organization';
  import { streamsApi, type Stream, type CreatedStream, type OrgQuota, type StreamDestination } from '$lib/api/streams';
  import { destinationsApi, type Destination } from '$lib/api/destinations';
  import LivePlayer from '$lib/components/player/LivePlayer.svelte';

  // ── RBAC capabilities ─────────────────────────────────────────────────────
  const canCreateStream = canDo('stream.create');
  const canRotateKey    = canDo('stream.rotate_key');
  const canDeleteStream = canDo('stream.delete');

  // ── State ─────────────────────────────────────────────────────────────────
  let channels: Stream[]  = [];
  let loading             = true;
  let errorMsg            = '';
  let previewingChannelId: string | null = null;

  // Quota
  let quota: OrgQuota | null = null;

  // Tracks revealed stream keys per channel id.
  // Persisted in sessionStorage so they survive page navigation within the tab,
  // but are cleared when the tab is closed (correct security tradeoff).
  const SESSION_KEY = 'ct_revealed_keys';
  function loadRevealedKeys(): Record<string, string> {
    try { return JSON.parse(sessionStorage.getItem(SESSION_KEY) ?? '{}'); }
    catch { return {}; }
  }
  function saveRevealedKeys(keys: Record<string, string>) {
    try { sessionStorage.setItem(SESSION_KEY, JSON.stringify(keys)); }
    catch { /* storage unavailable — no-op */ }
  }

  let revealedKeys: Record<string, string> = loadRevealedKeys();
  let copiedId: string | null = null;

  // New channel creation form state
  let showCreateForm   = false;
  let newChannelName   = '';
  let creating         = false;
  let justCreated: CreatedStream | null = null; // hold for key reveal modal

  // Inline delete confirmation state — stores the channel id pending deletion
  let deleteConfirmId: string | null = null;
  let deleting = false;

  // Inline rename state
  let renamingId: string | null = null;
  let renameValue = '';
  let renaming = false;

  function startRename(ch: Stream) {
    renamingId  = ch.id;
    renameValue = ch.name;
  }

  function cancelRename() {
    renamingId  = null;
    renameValue = '';
  }

  async function confirmRename(ch: Stream) {
    const trimmed = renameValue.trim();
    if (!trimmed || trimmed === ch.name) { cancelRename(); return; }
    renaming = true;
    try {
      const updated = await streamsApi.update(ch.id, trimmed);
      channels = channels.map((c) => c.id === ch.id ? { ...c, name: updated.name } : c);
      notifications.success(`Channel renamed to "${updated.name}".`);
      cancelRename();
    } catch (e: unknown) {
      notifications.error(e instanceof Error ? e.message : 'Failed to rename channel');
    } finally {
      renaming = false;
    }
  }

  // ── Derived ───────────────────────────────────────────────────────────────
  $: orgId = $currentOrgId;
  $: atQuotaLimit = quota !== null && quota.current_streams >= quota.max_concurrent_streams;
  $: quotaLabel   = quota ? `${quota.current_streams} / ${quota.max_concurrent_streams}` : null;

  // ── Helpers ───────────────────────────────────────────────────────────────

  /** Map backend actual_state → simple UI display state */
  function displayState(s: Stream): 'live' | 'idle' | 'error' | 'pending' {
    if (s.status === 'live') return 'live';
    if (s.status === 'failed') return 'error';
    if (['stopped', 'ready'].includes(s.status)) return 'idle';
    return 'pending'; // provisioning / starting / stopping / degraded / recovering
  }

  async function load() {
    if (!orgId) return;
    loading = true;
    errorMsg = '';
    try {
      const [listResult, quotaResult] = await Promise.all([
        streamsApi.list(orgId),
        streamsApi.getQuota(orgId).catch(() => null), // quota endpoint optional — don't fail page
      ]);
      channels = listResult.data;
      quota = quotaResult;
    } catch (e: unknown) {
      errorMsg = e instanceof Error ? e.message : 'Failed to load channels';
      notifications.error(errorMsg);
    } finally {
      loading = false;
    }
  }

  async function createChannel() {
    if (!orgId || !newChannelName.trim()) return;
    if (atQuotaLimit) {
      notifications.error(`Channel limit reached (${quotaLabel}). Upgrade your plan to add more.`);
      return;
    }
    creating = true;
    try {
      const created = await streamsApi.create({
        organization_id: orgId,
        name: newChannelName.trim(),
        enable_recording: true,
      });
      justCreated = created;         // trigger key-reveal modal
      // Persist the key immediately so it survives navigation within this tab
      revealedKeys = { ...revealedKeys, [created.id]: created.stream_key };
      saveRevealedKeys(revealedKeys);
      showCreateForm = false;
      newChannelName = '';
      notifications.success(`Channel "${created.name}" created.`);
      await load();
    } catch (e: unknown) {
      const msg = e instanceof Error ? e.message : 'Failed to create channel';
      // Surface quota-exceeded errors with a friendly message
      const isQuotaError = msg.toLowerCase().includes('quota') || msg.toLowerCase().includes('limit') || msg.includes('429');
      notifications.error(isQuotaError
        ? `Channel limit reached (${quotaLabel ?? 'plan limit'}). Upgrade your plan to add more.`
        : msg
      );
    } finally {
      creating = false;
    }
  }

  // Tracks which channel IDs are currently mid-rotate to prevent double-firing.
  let rotatingIds = new Set<string>();

  async function rotateKey(ch: Stream) {
    if (!$canRotateKey) return;
    if (rotatingIds.has(ch.id)) return;   // already in-flight — ignore
    rotatingIds = new Set(rotatingIds).add(ch.id);
    try {
      const result = await streamsApi.rotateKey(ch.id);
      revealedKeys = { ...revealedKeys, [ch.id]: result.stream_key };
      saveRevealedKeys(revealedKeys);
      channels = channels.map((c) =>
        c.id === ch.id
          ? { ...c, ingest_url: result.ingest_url, srt_ingest_url: result.srt_ingest_url }
          : c
      );
      notifications.success('New ingest key generated. Update your encoder with the new RTMP URL.');
    } catch (e: unknown) {
      const msg = e instanceof Error ? e.message : 'Failed to rotate ingest key';
      notifications.error(msg);
    } finally {
      const next = new Set(rotatingIds);
      next.delete(ch.id);
      rotatingIds = next;
    }
  }

  /** Ask for inline confirmation before deleting */
  function requestDelete(ch: Stream) {
    if (!$canDeleteStream) return;
    deleteConfirmId = ch.id;
  }

  function cancelDelete() {
    deleteConfirmId = null;
  }

  async function confirmDelete(ch: Stream) {
    if (!$canDeleteStream) return;
    deleting = true;
    try {
      await streamsApi.delete(ch.id);
      notifications.success(`Channel "${ch.name}" deleted.`);
      deleteConfirmId = null;
      await load();
    } catch (e: unknown) {
      const msg = e instanceof Error ? e.message : 'Failed to delete channel';
      notifications.error(msg);
    } finally {
      deleting = false;
    }
  }

  async function copy(text: string, id: string, label: string) {
    try {
      await navigator.clipboard.writeText(text);
      copiedId = `${id}-${label}`;
      notifications.success(`${label} copied.`);
      setTimeout(() => { copiedId = null; }, 2000);
    } catch {
      notifications.error('Clipboard access denied. Please copy manually.');
    }
  }

  /** Dismiss the just-created stream key modal and clear the key from memory. */
  function dismissCreatedModal() {
    justCreated = null;
  }

  // ── Restream destinations per channel ────────────────────────────────────
  // streamDestinations[channelId] = array of linked destinations
  // availableDestinations = all org destinations (for picker)
  let streamDestinations: Record<string, StreamDestination[]> = {};
  let availableDestinations: Destination[] = [];
  let showDestinationPicker: string | null = null;  // channel id with picker open
  let linkingDest = false;

  async function loadStreamDestinations(channelId: string) {
    try {
      const res = await streamsApi.listDestinations(channelId);
      streamDestinations = { ...streamDestinations, [channelId]: res.data };
    } catch {
      // Non-fatal — restream feature just won't show
    }
  }

  async function loadAllDestinations() {
    if (!orgId) return;
    try {
      const res = await destinationsApi.list(orgId);
      availableDestinations = res.data;
    } catch {
      availableDestinations = [];
    }
  }

  function toggleDestinationPicker(channelId: string) {
    if (showDestinationPicker === channelId) {
      showDestinationPicker = null;
    } else {
      showDestinationPicker = channelId;
      loadAllDestinations();
    }
  }

  async function linkDestination(channelId: string, destId: string) {
    linkingDest = true;
    try {
      await streamsApi.addDestination(channelId, destId);
      await loadStreamDestinations(channelId);
      notifications.success('Destination linked — stream will restream here when live.');
    } catch {
      notifications.error('Failed to link destination.');
    } finally {
      linkingDest = false;
    }
  }

  async function unlinkDestination(channelId: string, destId: string) {
    try {
      await streamsApi.removeDestination(channelId, destId);
      streamDestinations = {
        ...streamDestinations,
        [channelId]: (streamDestinations[channelId] ?? []).filter(d => d.destination_id !== destId),
      };
      notifications.success('Destination unlinked.');
    } catch {
      notifications.error('Failed to unlink destination.');
    }
  }

  let _loadedOrgId: string | null = null;
  onMount(() => {
    if (orgId) {
      _loadedOrgId = orgId;
      load();
    } else {
      loading = false;
    }
  });

  // Reload when org changes
  $: if (orgId && orgId !== _loadedOrgId) {
    _loadedOrgId = orgId;
    load();
  }

  // Load restream destinations for all channels when channels list is ready
  $: if (channels.length > 0) {
    for (const ch of channels) {
      if (!streamDestinations[ch.id]) loadStreamDestinations(ch.id);
    }
  }
</script>

<svelte:head><title>Channels — ClippingTool</title></svelte:head>

<!-- ── One-time stream-key reveal modal ──────────────────────────────────── -->
{#if justCreated}
  <div
    class="fixed inset-0 bg-black/70 backdrop-blur-sm z-50 flex items-center justify-center p-4"
    role="dialog"
    aria-modal="true"
    aria-labelledby="modal-title"
  >
    <div class="card w-full max-w-lg p-6 space-y-4">
      <div class="flex items-start gap-3">
        <div class="w-9 h-9 rounded-full bg-amber-500/20 flex items-center justify-center shrink-0">
          <svg class="w-5 h-5 text-amber-400" fill="none" viewBox="0 0 24 24" stroke="currentColor">
            <path stroke-linecap="round" stroke-linejoin="round" stroke-width="2" d="M12 9v2m0 4h.01M21 12a9 9 0 11-18 0 9 9 0 0118 0z"/>
          </svg>
        </div>
        <div>
          <h2 id="modal-title" class="text-[15px] font-semibold text-text-primary">Save your stream key</h2>
          <p class="text-[13px] text-text-muted mt-0.5">
            This is the only time the full stream key is shown. Copy it now and store it securely.
          </p>
        </div>
      </div>

      <!-- OBS setup note -->
      <p class="text-[12px] text-text-muted bg-surface rounded-lg px-3 py-2 border border-border/50">
        In OBS: <strong class="text-text-secondary">Settings → Stream</strong> — paste the server URL and stream key into their separate fields.
      </p>

      <div class="space-y-3">
        <!-- RTMP Server URL (without the key) — paste into OBS "Server" field -->
        {#if justCreated.ingest_url}
          {@const rtmpServer = justCreated.ingest_url.substring(0, justCreated.ingest_url.lastIndexOf('/') + 1)}
          <div class="bg-background/50 border border-border/50 rounded-lg px-4 py-3">
            <p class="text-[12px] font-semibold text-text-muted uppercase tracking-[0.08em] mb-2">RTMP Server URL <span class="normal-case font-normal">(OBS "Server" field)</span></p>
            <div class="flex items-center gap-2">
              <code class="flex-1 text-[13px] font-mono text-text-primary/80 truncate">{rtmpServer}</code>
              <button
                on:click={() => copy(rtmpServer, justCreated!.id, 'RTMP Server')}
                class="shrink-0 text-[12px] text-text-muted hover:text-accent transition-colors"
              >Copy</button>
            </div>
          </div>
        {/if}

        <!-- Stream Key — the sensitive one, paste into OBS "Stream Key" field -->
        <div class="bg-amber-950/20 border border-amber-500/20 rounded-lg px-4 py-3">
          <div class="flex items-center justify-between mb-2">
            <p class="text-[12px] font-semibold text-amber-400 uppercase tracking-[0.08em]">Stream Key <span class="normal-case font-normal text-amber-500/70">(OBS "Stream Key" field — save this now)</span></p>
            <button
              on:click={() => copy(justCreated!.stream_key, justCreated!.id, 'Stream key')}
              class="text-[12px] text-amber-400 hover:text-amber-300 transition-colors font-medium"
            >Copy</button>
          </div>
          <code class="block text-[13px] font-mono text-amber-200/90 break-all">{justCreated.stream_key}</code>
        </div>

        {#if justCreated.srt_ingest_url}
          <div class="bg-background/50 border border-border/50 rounded-lg px-4 py-3">
            <p class="text-[12px] font-semibold text-text-muted uppercase tracking-[0.08em] mb-2">SRT Ingest URL</p>
            <div class="flex items-center gap-2">
              <code class="flex-1 text-[13px] font-mono text-text-primary/80 truncate">{justCreated.srt_ingest_url}</code>
              <button
                on:click={() => copy(justCreated!.srt_ingest_url ?? '', justCreated!.id, 'SRT URL')}
                class="shrink-0 text-[12px] text-text-muted hover:text-accent transition-colors"
              >Copy</button>
            </div>
          </div>
        {/if}
      </div>

      <button
        on:click={dismissCreatedModal}
        class="btn-primary w-full"
      >
        I've saved my stream key — close
      </button>
    </div>
  </div>
{/if}

<!-- ── New channel form modal ─────────────────────────────────────────────── -->
{#if showCreateForm}
  <div
    class="fixed inset-0 bg-black/60 backdrop-blur-sm z-40 flex items-center justify-center p-4"
    role="dialog"
    aria-modal="true"
    aria-labelledby="create-modal-title"
  >
    <div class="card w-full max-w-md p-6 space-y-4">
      <h2 id="create-modal-title" class="text-[15px] font-semibold text-text-primary">New Channel</h2>

      {#if atQuotaLimit && quota}
        <div class="rounded-lg border border-amber-500/25 bg-amber-950/20 px-4 py-3 text-[13px] text-amber-300">
          Channel limit reached ({quota.current_streams}/{quota.max_concurrent_streams}).
          Delete an existing channel to free a slot, or upgrade your plan.
        </div>
      {/if}

      <div>
        <label for="channel-name" class="block text-[13px] font-medium text-text-secondary mb-1.5">
          Channel name
        </label>
        <input
          id="channel-name"
          type="text"
          bind:value={newChannelName}
          placeholder="e.g. Morning Show"
          maxlength="128"
          class="input w-full"
          disabled={atQuotaLimit}
          on:keydown={(e) => e.key === 'Enter' && !atQuotaLimit && createChannel()}
        />
      </div>

      <div class="flex gap-2 justify-end">
        <button
          on:click={() => { showCreateForm = false; newChannelName = ''; }}
          class="btn-secondary"
        >Cancel</button>
        <button
          on:click={createChannel}
          disabled={!newChannelName.trim() || creating || atQuotaLimit}
          class="btn-primary"
          title={atQuotaLimit ? `Channel limit reached (${quotaLabel})` : undefined}
        >
          {creating ? 'Creating…' : 'Create Channel'}
        </button>
      </div>
    </div>
  </div>
{/if}

<div class="flex-1 flex flex-col animate-fade-in">

  <header class="page-header">
    <div class="max-w-6xl flex items-center justify-between gap-4">
      <div>
        <h1 class="page-title">Channels</h1>
        <p class="page-subtitle">RTMP / SRT ingest endpoints for your live streams.</p>
      </div>

      <div class="flex items-center gap-3">
        <!-- Quota pill -->
        {#if quota}
          <span
            class="text-[12px] font-medium px-2.5 py-1 rounded-full border
                   {atQuotaLimit
                     ? 'bg-amber-950/30 border-amber-500/30 text-amber-400'
                     : 'bg-surface border-border text-text-muted'}"
            title="Total channels allowed on this plan. Delete a channel to free a slot."
          >
            {quota.current_streams} / {quota.max_concurrent_streams} channel{quota.max_concurrent_streams === 1 ? '' : 's'}
          </span>
        {/if}

        {#if $canCreateStream}
          <button
            class="btn-primary {atQuotaLimit ? 'opacity-50 cursor-not-allowed' : ''}"
            on:click={() => { if (!atQuotaLimit) showCreateForm = true; }}
            disabled={atQuotaLimit}
            title={atQuotaLimit ? `Channel limit reached (${quotaLabel}). Upgrade to add more.` : undefined}
          >
            <svg class="w-4 h-4" fill="none" viewBox="0 0 24 24" stroke="currentColor" aria-hidden="true">
              <path stroke-linecap="round" stroke-linejoin="round" stroke-width="2" d="M12 4v16m8-8H4"/>
            </svg>
            New Channel
          </button>
        {/if}
      </div>
    </div>
  </header>

  <div class="page-content flex-1">
    <div class="max-w-6xl space-y-3">

      {#if !orgId}
        <p class="text-[13px] text-text-muted mt-8">Select an organization to view channels.</p>

      {:else if loading}
        {#each Array(3) as _}
          <div class="card p-5 animate-pulse space-y-3">
            <div class="flex items-center gap-3">
              <div class="w-2 h-2 rounded-full bg-surface-hover"></div>
              <div class="h-3 w-40 bg-surface-hover rounded-full"></div>
              <div class="h-5 w-12 bg-surface-hover rounded-full ml-2"></div>
            </div>
            <div class="grid sm:grid-cols-2 gap-3 mt-3">
              <div class="h-14 bg-surface-hover rounded-lg"></div>
              <div class="h-14 bg-surface-hover rounded-lg"></div>
            </div>
          </div>
        {/each}

      {:else if errorMsg}
        <div class="card p-6 border-status-error/30 mt-4">
          <p class="text-[13px] text-status-error">{errorMsg}</p>
          <button class="btn-secondary btn-sm mt-3" on:click={load}>Retry</button>
        </div>

      {:else if channels.length === 0}
        <div class="empty-state mt-8">
          <div class="w-12 h-12 rounded-2xl bg-surface-elevated border border-border flex items-center justify-center mb-4">
            <svg class="w-6 h-6 text-text-muted" fill="none" viewBox="0 0 24 24" stroke="currentColor">
              <path stroke-linecap="round" stroke-linejoin="round" stroke-width="1.5" d="M15 10l4.553-2.069A1 1 0 0121 8.82v6.36a1 1 0 01-1.447.894L15 14M3 8a2 2 0 012-2h8a2 2 0 012 2v8a2 2 0 01-2 2H5a2 2 0 01-2-2V8z"/>
            </svg>
          </div>
          <h3 class="text-[15px] font-semibold text-text-primary mb-1">No channels yet</h3>
          <p class="text-[13px] text-text-muted mb-5 max-w-xs">Create a channel to get your RTMP / SRT ingest URL and stream key.</p>
          {#if $canCreateStream}
            <button class="btn-primary" on:click={() => showCreateForm = true} disabled={atQuotaLimit}>
              Create your first channel
            </button>
          {/if}
        </div>

      {:else}
        {#each channels as ch (ch.id)}
          {@const state = displayState(ch)}
          {@const linkedDests = streamDestinations[ch.id] ?? []}
          <div class="card p-5 hover:border-border-strong transition-all duration-150 group">
            <!-- Header row -->
            <div class="flex items-center justify-between gap-4 mb-4">
              <div class="flex items-center gap-3 min-w-0">
                <!-- Status indicator -->
                {#if state === 'live'}
                  <span class="status-dot-live" title="Live"></span>
                {:else if state === 'error'}
                  <span class="status-dot-error" title="Error"></span>
                {:else if state === 'pending'}
                  <span class="status-dot-pending animate-pulse" title={ch.status}></span>
                {:else}
                  <span class="status-dot-offline" title="Offline"></span>
                {/if}

                <!-- Inline rename input or channel name -->
                {#if renamingId === ch.id}
                  <form
                    class="flex items-center gap-1.5"
                    on:submit|preventDefault={() => confirmRename(ch)}
                  >
                    <input
                      type="text"
                      bind:value={renameValue}
                      maxlength="128"
                      class="input text-[14px] font-semibold py-0.5 px-2 h-7 w-48"
                      disabled={renaming}
                      on:keydown={(e) => e.key === 'Escape' && cancelRename()}
                      use:focus
                    />
                    <button
                      type="submit"
                      disabled={renaming || !renameValue.trim()}
                      class="btn-primary btn-sm h-7 px-2.5 text-[12px]"
                    >{renaming ? '…' : 'Save'}</button>
                    <button
                      type="button"
                      on:click={cancelRename}
                      class="btn-ghost btn-sm h-7 px-2 text-[12px] text-text-muted"
                    >Cancel</button>
                  </form>
                {:else}
                  <button
                    class="group/name flex items-center gap-1.5 text-left"
                    title="Click to rename channel"
                    on:click={() => startRename(ch)}
                  >
                    <h3 class="text-[15px] font-semibold text-text-primary truncate group-hover/name:text-accent transition-colors">{ch.name}</h3>
                    <svg class="w-3 h-3 text-text-muted opacity-0 group-hover/name:opacity-100 transition-opacity shrink-0" fill="none" viewBox="0 0 24 24" stroke="currentColor">
                      <path stroke-linecap="round" stroke-linejoin="round" stroke-width="2" d="M11 5H6a2 2 0 00-2 2v11a2 2 0 002 2h11a2 2 0 002-2v-5m-1.414-9.414a2 2 0 112.828 2.828L11.828 15H9v-2.828l8.586-8.586z"/>
                    </svg>
                  </button>
                {/if}

                {#if state === 'live'}
                  <span class="tag-green font-semibold">Live</span>
                {:else if state === 'error'}
                  <span class="tag-red">Error</span>
                {:else if state === 'pending'}
                  <span class="tag-amber">{ch.status}</span>
                {:else}
                  <span class="tag-neutral">Idle</span>
                {/if}
              </div>

              <div class="flex items-center gap-2 shrink-0">
                {#if state === 'live'}
                  <button
                    class="btn-secondary btn-sm flex items-center gap-1.5 text-emerald-400 border-emerald-500/30"
                    on:click={() => previewingChannelId = previewingChannelId === ch.id ? null : ch.id}
                  >
                    <span class="w-1.5 h-1.5 rounded-full bg-emerald-400 animate-pulse"></span>
                    {previewingChannelId === ch.id ? 'Close Monitor' : 'Live Monitor'}
                  </button>

                  <a href="/dashboard" class="btn-primary btn-sm flex items-center gap-1">
                    <span>⚡ Cut in Studio</span>
                  </a>
                {/if}

                {#if $canDeleteStream}
                  {#if deleteConfirmId === ch.id}
                    <!-- Inline confirmation -->
                    <div class="flex items-center gap-1.5 animate-fade-in">
                      <span class="text-[12px] text-text-muted">Delete?</span>
                      <button
                        class="btn-sm px-2.5 py-1 rounded text-[12px] font-medium bg-status-error/15 text-status-error hover:bg-status-error/25 border border-status-error/30 transition-colors"
                        disabled={deleting}
                        on:click={() => confirmDelete(ch)}
                      >{deleting ? '…' : 'Yes, delete'}</button>
                      <button
                        class="btn-ghost btn-sm text-text-muted"
                        on:click={cancelDelete}
                      >Cancel</button>
                    </div>
                  {:else}
                    <button
                      class="btn-ghost btn-sm text-status-error hover:bg-status-error/10"
                      title="Delete channel"
                      on:click={() => requestDelete(ch)}
                    >
                      <svg class="w-3.5 h-3.5" fill="none" viewBox="0 0 24 24" stroke="currentColor">
                        <path stroke-linecap="round" stroke-linejoin="round" stroke-width="1.5" d="M19 7l-.867 12.142A2 2 0 0116.138 21H7.862a2 2 0 01-1.995-1.858L5 7m5 4v6m4-6v6m1-10V4a1 1 0 00-1-1h-4a1 1 0 00-1 1v3M4 7h16"/>
                      </svg>
                    </button>
                  {/if}
                {/if}
              </div>
            </div>

            <!-- Inline Live Stream Video Player (if opened) -->
            {#if previewingChannelId === ch.id}
              <div class="mb-4 max-w-2xl mx-auto rounded-xl overflow-hidden border border-border/80 shadow-2xl animate-slide-down">
                <LivePlayer
                  streamKey={ch.ingest_url ? ch.ingest_url.split('/').pop() || 'test-stream-c9aa0cb8' : 'test-stream-c9aa0cb8'}
                  streamTitle={ch.name}
                  autoplay={true}
                  muted={true}
                />
              </div>
            {/if}

            <!-- RTMP Server URL + Stream Key + optional SRT — split for OBS -->
            <div class="grid sm:grid-cols-2 gap-3">
              <!-- RTMP Server URL (no stream key) — paste into OBS "Server" field -->
              <div class="bg-background/50 border border-border/50 rounded-lg px-4 py-3">
                <div class="flex items-center justify-between mb-2">
                  <p class="text-[12px] font-semibold text-text-muted uppercase tracking-[0.08em]">
                    RTMP Server <span class="normal-case font-normal opacity-70">(OBS: Server)</span>
                  </p>
                  <div class="flex items-center gap-2">
                    {#if ch.ingest_url}
                      {@const rtmpServer = ch.ingest_url.substring(0, ch.ingest_url.lastIndexOf('/') + 1)}
                      <button
                        on:click={() => copy(rtmpServer, ch.id, 'RTMP Server')}
                        class="text-[12px] transition-colors
                               {copiedId === `${ch.id}-RTMP Server` ? 'text-green-400' : 'text-text-muted hover:text-text-secondary'}"
                      >
                        {copiedId === `${ch.id}-RTMP Server` ? '✓ Copied' : 'Copy'}
                      </button>
                    {/if}
                    {#if $canRotateKey}
                      <!-- Rotate: regenerates ingest URL + SRT URL with a new random path -->
                      <button
                        on:click={() => rotateKey(ch)}
                        disabled={rotatingIds.has(ch.id)}
                        class="flex items-center gap-1 text-[12px] text-text-muted hover:text-text-secondary transition-colors disabled:opacity-40 disabled:cursor-not-allowed"
                        title="Generate a new random ingest URL — disconnects active encoders"
                      >
                        <svg class="w-3 h-3 {rotatingIds.has(ch.id) ? 'animate-spin' : ''}" fill="none" viewBox="0 0 24 24" stroke="currentColor">
                          <path stroke-linecap="round" stroke-linejoin="round" stroke-width="2" d="M4 4v5h.582m15.356 2A8.001 8.001 0 004.582 9m0 0H9m11 11v-5h-.581m0 0a8.003 8.003 0 01-15.357-2m15.357 2H15"/>
                        </svg>
                        {rotatingIds.has(ch.id) ? 'Rotating…' : 'Rotate'}
                      </button>
                    {/if}
                  </div>
                </div>
                {#if ch.ingest_url}
                  {@const rtmpServer = ch.ingest_url.substring(0, ch.ingest_url.lastIndexOf('/') + 1)}
                  <code class="block text-[13px] font-mono text-text-primary/80 truncate">{rtmpServer}</code>
                {:else}
                  <span class="text-[13px] text-text-muted italic">Provisioning…</span>
                {/if}
              </div>

              <!-- Stream Key — auto-generated, read-only (rotate to regenerate) -->
              <div class="bg-background/50 border border-border/50 rounded-lg px-4 py-3">
                <div class="flex items-center justify-between mb-2">
                  <div class="flex items-center gap-1.5">
                    <p class="text-[12px] font-semibold text-text-muted uppercase tracking-[0.08em]">
                      Stream Key <span class="normal-case font-normal opacity-70">(OBS: Stream Key)</span>
                    </p>
                    <span class="text-[11px] text-amber-500/70 font-medium">sensitive</span>
                  </div>

                  <!-- Actions: copy | rotate -->
                  <div class="flex items-center gap-2">
                    {#if revealedKeys[ch.id]}
                      <button
                        on:click={() => copy(revealedKeys[ch.id], ch.id, 'Stream key')}
                        class="text-[12px] transition-colors
                               {copiedId === `${ch.id}-Stream key` ? 'text-green-400' : 'text-text-muted hover:text-text-secondary'}"
                      >{copiedId === `${ch.id}-Stream key` ? '✓ Copied' : 'Copy'}</button>
                    {/if}

                    {#if $canRotateKey}
                      <button
                        on:click={() => rotateKey(ch)}
                        disabled={rotatingIds.has(ch.id)}
                        class="flex items-center gap-1 text-[12px] text-text-muted hover:text-text-secondary transition-colors disabled:opacity-40 disabled:cursor-not-allowed"
                        title="Generate a new random stream key — disconnects active encoders"
                      >
                        <svg class="w-3 h-3 {rotatingIds.has(ch.id) ? 'animate-spin' : ''}" fill="none" viewBox="0 0 24 24" stroke="currentColor">
                          <path stroke-linecap="round" stroke-linejoin="round" stroke-width="2" d="M4 4v5h.582m15.356 2A8.001 8.001 0 004.582 9m0 0H9m11 11v-5h-.581m0 0a8.003 8.003 0 01-15.357-2m15.357 2H15"/>
                        </svg>
                        {rotatingIds.has(ch.id) ? 'Rotating…' : 'Rotate'}
                      </button>
                    {/if}
                  </div>
                </div>

                {#if revealedKeys[ch.id]}
                  <code class="block text-[13px] font-mono text-text-primary/80 truncate">{revealedKeys[ch.id]}</code>
                {:else}
                  <span class="text-[13px] font-mono text-text-muted tracking-[0.25em]">{ch.stream_key_hint}</span>
                {/if}
              </div>
            </div>

            <!-- SRT URL (if present) -->
            {#if ch.srt_ingest_url}
              <div class="mt-3 bg-background/50 border border-border/50 rounded-lg px-4 py-3">
                <div class="flex items-center justify-between mb-2">
                  <p class="text-[12px] font-semibold text-text-muted uppercase tracking-[0.08em]">SRT Ingest URL</p>
                  <div class="flex items-center gap-2">
                    <button
                      on:click={() => copy(ch.srt_ingest_url!, ch.id, 'SRT URL')}
                      class="text-[12px] transition-colors
                             {copiedId === `${ch.id}-SRT URL` ? 'text-green-400' : 'text-text-muted hover:text-text-secondary'}"
                    >
                      {copiedId === `${ch.id}-SRT URL` ? '✓ Copied' : 'Copy'}
                    </button>
                    {#if $canRotateKey}
                      <button
                        on:click={() => rotateKey(ch)}
                        disabled={rotatingIds.has(ch.id)}
                        class="flex items-center gap-1 text-[12px] text-text-muted hover:text-text-secondary transition-colors disabled:opacity-40 disabled:cursor-not-allowed"
                        title="Generate a new stream key — updates both RTMP and SRT URLs"
                      >
                        <svg class="w-3 h-3 {rotatingIds.has(ch.id) ? 'animate-spin' : ''}" fill="none" viewBox="0 0 24 24" stroke="currentColor">
                          <path stroke-linecap="round" stroke-linejoin="round" stroke-width="2" d="M4 4v5h.582m15.356 2A8.001 8.001 0 004.582 9m0 0H9m11 11v-5h-.581m0 0a8.003 8.003 0 01-15.357-2m15.357 2H15"/>
                        </svg>
                        {rotatingIds.has(ch.id) ? 'Rotating…' : 'Rotate'}
                      </button>
                    {/if}
                  </div>
                </div>
                <code class="block text-[13px] font-mono text-text-primary/80 truncate">{ch.srt_ingest_url}</code>
              </div>
            {/if}

            <!-- ── Restream Destinations ─────────────────────────────────── -->
            <div class="mt-3 bg-background/50 border border-border/50 rounded-lg px-4 py-3">
              <div class="flex items-center justify-between mb-2">
                <div class="flex items-center gap-2">
                  <p class="text-[12px] font-semibold text-text-muted uppercase tracking-[0.08em]">Restream Destinations</p>
                  {#if linkedDests.length > 0}
                    <span class="text-[11px] font-mono bg-accent/10 text-accent px-1.5 py-0.5 rounded">{linkedDests.length}</span>
                  {/if}
                </div>
                {#if $canRotateKey}
                  <button
                    on:click={() => toggleDestinationPicker(ch.id)}
                    class="flex items-center gap-1 text-[12px] text-accent hover:text-accent-hover transition-colors font-medium"
                    title="Link a destination for live restreaming"
                  >
                    <svg class="w-3 h-3" fill="none" viewBox="0 0 24 24" stroke="currentColor">
                      <path stroke-linecap="round" stroke-linejoin="round" stroke-width="2" d="M12 4v16m8-8H4"/>
                    </svg>
                    Add
                  </button>
                {/if}
              </div>

              {#if linkedDests.length === 0 && showDestinationPicker !== ch.id}
                <p class="text-[12px] text-text-muted italic">No destinations linked. Add one to enable live restreaming.</p>
              {:else}
                <div class="space-y-1.5">
                  {#each linkedDests as dest (dest.id)}
                    <div class="flex items-center justify-between gap-2">
                      <div class="flex items-center gap-2 min-w-0">
                        <span class="text-[11px] font-semibold px-1.5 py-0.5 rounded bg-surface-elevated border border-border text-text-muted uppercase tracking-wide shrink-0">{dest.platform.replace('_',' ')}</span>
                        <span class="text-[13px] text-text-primary truncate">{dest.name}</span>
                      </div>
                      {#if $canRotateKey}
                        <button
                          on:click={() => unlinkDestination(ch.id, dest.destination_id)}
                          class="shrink-0 p-1 rounded text-text-muted hover:text-status-error hover:bg-status-error/10 transition-colors"
                          title="Unlink destination"
                        >
                          <svg class="w-3 h-3" fill="none" viewBox="0 0 24 24" stroke="currentColor">
                            <path stroke-linecap="round" stroke-linejoin="round" stroke-width="2" d="M6 18L18 6M6 6l12 12"/>
                          </svg>
                        </button>
                      {/if}
                    </div>
                  {/each}
                </div>
              {/if}

              <!-- Destination picker dropdown -->
              {#if showDestinationPicker === ch.id}
                <div class="mt-2 border-t border-border/50 pt-2">
                  {#if availableDestinations.length === 0}
                    <p class="text-[12px] text-text-muted">
                      No destinations configured.
                      <a href="/destinations" class="text-accent hover:underline">Add one →</a>
                    </p>
                  {:else}
                    {@const unlinkedDests = availableDestinations.filter(d => !linkedDests.some(ld => ld.destination_id === d.id))}
                    {#if unlinkedDests.length === 0}
                      <p class="text-[12px] text-text-muted">All destinations are already linked.</p>
                    {:else}
                      <p class="text-[11px] text-text-muted mb-1.5">Select a destination to link:</p>
                      <div class="space-y-1">
                        {#each unlinkedDests as dest (dest.id)}
                          <button
                            on:click={() => { linkDestination(ch.id, dest.id); showDestinationPicker = null; }}
                            disabled={linkingDest}
                            class="w-full flex items-center gap-2 px-2 py-1.5 rounded hover:bg-surface-hover text-left transition-colors disabled:opacity-50"
                          >
                            <span class="text-[11px] font-semibold px-1.5 py-0.5 rounded bg-surface-elevated border border-border text-text-muted uppercase tracking-wide shrink-0">{dest.platform.replace('_',' ')}</span>
                            <span class="text-[13px] text-text-primary truncate">{dest.name}</span>
                          </button>
                        {/each}
                      </div>
                    {/if}
                  {/if}
                  <button
                    on:click={() => showDestinationPicker = null}
                    class="mt-1.5 text-[11px] text-text-muted hover:text-text-secondary transition-colors"
                  >Cancel</button>
                </div>
              {/if}
            </div>

            <!-- Error message if failed -->
            {#if ch.last_error}
              <p class="mt-2 text-[12px] text-status-error truncate">{ch.last_error}</p>
            {/if}
          </div>
        {/each}
      {/if}

    </div>
  </div>
</div>
