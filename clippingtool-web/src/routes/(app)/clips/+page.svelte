<script lang="ts">
  import { onMount, onDestroy } from 'svelte';
  import { PUBLIC_API_URL } from '$env/static/public';
  import LoadingSpinner from '$lib/components/ui/LoadingSpinner.svelte';
  import ErrorState from '$lib/components/ui/ErrorState.svelte';
  import ConfirmModal from '$lib/components/ui/ConfirmModal.svelte';
  import { canDo } from '$lib/stores/rbac';
  import { clipsApi, type Clip } from '$lib/api/clips';
  import { streamsApi, type Stream } from '$lib/api/streams';
  import { currentOrgId } from '$lib/stores/organization';
  import { notifications } from '$lib/stores/notifications';
  import LivePlayer from '$lib/components/player/LivePlayer.svelte';
  import LiveCutter from '$lib/components/editor/LiveCutter.svelte';

  const canCreateClip = canDo('clip.create');
  const canDeleteClip = canDo('clip.delete');

  let clips: Clip[] = [];
  let loading = true;
  let errorMsg = '';

  // ── Search & Filter State ───────────────────────────────────────────────────
  let searchQuery = '';
  type FilterStatus = 'all' | 'ready' | 'in-progress' | 'failed';
  let filterStatus: FilterStatus = 'all';
  type ViewMode = 'grid' | 'table';
  let viewMode: ViewMode = 'grid';

  // ── Collapsible Top Live Studio Deck ────────────────────────────────────────
  let showLiveStudio = false;
  let channels: Stream[] = [];
  let activeStream: Stream | null = null;

  // ── Delete confirmation modal state ─────────────────────────────────────────
  let deleteModalOpen = false;
  let pendingDeleteId: string | null = null;

  // ── Clip Preview + Trim State ───────────────────────────────────────────────
  let previewClip: Clip | null = null;
  let previewVideoUrl = '';

  // Trim panel state (offsets in seconds relative to clip start)
  let trimInSecs  = 0;
  let trimOutSecs = 30;
  let trimTitle   = '';
  let isTrimming  = false;

  // Aspect ratio multi-select for recorded trim (same as LiveCutter)
  type TrimAspect = '16:9' | '9:16' | '1:1';
  let trimAspects = new Set<TrimAspect>(['16:9']);
  function toggleTrimAspect(a: TrimAspect) {
    const next = new Set(trimAspects);
    if (next.has(a) && next.size === 1) return;
    if (next.has(a)) next.delete(a); else next.add(a);
    trimAspects = next;
  }

  $: clipDurationSecs = previewClip ? getDurationSecs(previewClip) : 30;
  $: trimDuration     = Math.max(1, trimOutSecs - trimInSecs);

  let failedThumbs = new Set<string>();

  function getThumbnailUrl(clip: Clip): string {
    if (!clip.output_key) return '';
    const cleanBase = (PUBLIC_API_URL || '').replace(/\/+$/, '');
    const cleanKey = clip.output_key
      .replace(/^\/+/, '')
      .replace(/\.mp4$/i, '_thumb.jpg')
      .replace('clips/', 'thumbnails/');
    return `${cleanBase}/v1/dev/mock-storage/${cleanKey}`;
  }

  function handleThumbError(clipId: string, e: Event) {
    const img = e.currentTarget as HTMLImageElement;
    if (img && img.src.includes('/thumbnails/')) {
      img.src = img.src.replace('/thumbnails/', '/clips/');
      return;
    }
    failedThumbs.add(clipId);
    failedThumbs = new Set(failedThumbs);
  }

  $: currentStreamKey = activeStream?.ingest_url
    ? activeStream.ingest_url.split('/').pop() || 'test-stream-c9aa0cb8'
    : 'test-stream-c9aa0cb8';

  function getDurationSecs(clip: Clip): number {
    if (!clip.start_time || !clip.end_time) return 15;
    return Math.max(3, Math.floor((new Date(clip.end_time).getTime() - new Date(clip.start_time).getTime()) / 1000));
  }

  function formatDuration(secs: number): string {
    const m = Math.floor(secs / 60);
    const s = secs % 60;
    return `${String(m).padStart(2,'0')}:${String(s).padStart(2,'0')}`;
  }

  function formatRelative(iso: string): string {
    const diff = Date.now() - new Date(iso).getTime();
    const mins = Math.floor(diff / 60000);
    if (mins < 1)  return 'just now';
    if (mins < 60) return `${mins}m ago`;
    const hrs = Math.floor(mins / 60);
    if (hrs < 24)  return `${hrs}h ago`;
    return new Date(iso).toLocaleDateString([], { month: 'short', day: 'numeric' });
  }

  $: filteredClips = clips
    .filter((c) => {
      if (filterStatus === 'all')         return true;
      if (filterStatus === 'in-progress') return c.status === 'processing' || c.status === 'queued';
      return c.status === filterStatus;
    })
    .filter((c) => !searchQuery.trim() || c.title.toLowerCase().includes(searchQuery.toLowerCase().trim()));

  $: counts = {
    all:          clips.length,
    ready:        clips.filter(c => c.status === 'ready').length,
    'in-progress': clips.filter(c => c.status === 'processing' || c.status === 'queued').length,
    failed:       clips.filter(c => c.status === 'failed').length,
  };

  $: orgId = $currentOrgId;

  async function loadStreamsList() {
    if (!orgId) return;
    try {
      const res = await streamsApi.list(orgId);
      channels = res.data;
      const live = channels.find(c => c.status === 'live');
      activeStream = live ?? channels[0] ?? null;
    } catch {
      const hlsBase = import.meta.env.PUBLIC_HLS_BASE_URL ?? 'http://localhost:8888';
      activeStream = {
        id: 'b2e63e5b-723a-4302-b342-2444baa7809d',
        name: 'OBS Master Channel',
        status: 'live',
        desired_state: 'live',
        stream_key_hint: 'test-str****',
        ingest_url: 'rtmp://localhost:1935/live/test-stream-c9aa0cb8',
        srt_ingest_url: null,
        playback_url: `${hlsBase}/live/test-stream-c9aa0cb8/index.m3u8`,
        active_media_node_id: null,
        last_error: null,
        created_at: new Date().toISOString(),
        updated_at: new Date().toISOString(),
      };
    }
  }

  let pollInterval: any = null;

  async function loadClips(silent = false) {
    if (!orgId) return;
    if (!silent) {
      loading = true;
      errorMsg = '';
    }
    try {
      const result = await clipsApi.list(orgId);
      clips = result.data;

      // Check and process any pending crops for newly ready clips
      for (const clip of clips) {
        if (clip.status === 'ready') {
          const rawPending = localStorage.getItem(`pending_crop_${clip.id}`);
          if (rawPending) {
            localStorage.removeItem(`pending_crop_${clip.id}`);
            let payload: any = { aspect_ratio: rawPending };
            try {
              if (rawPending.startsWith('{')) {
                payload = JSON.parse(rawPending);
              }
            } catch {}
            clipsApi.export(clip.id, payload)
              .then(() => notifications.info(`✂️ Applying ${payload.aspect_ratio || '9:16'} transcode to ${clip.title}...`))
              .catch((err) => console.warn('Crop export failed', err));
          }
        }
      }
    } catch (e: any) {
      if (!silent) {
        errorMsg = e?.message ?? 'Failed to load clips';
        clips = [];
      }
    } finally {
      if (!silent) loading = false;
    }
  }

  function hasAnyPendingCrops(): boolean {
    if (typeof localStorage === 'undefined') return false;
    try {
      for (let i = 0; i < localStorage.length; i++) {
        const k = localStorage.key(i);
        if (k && k.startsWith('pending_crop_')) return true;
      }
    } catch {}
    return false;
  }

  function startPollingIfGenerating() {
    const hasGenerating = clips.some(c => c.status === 'processing' || c.status === 'queued') || hasAnyPendingCrops();
    if (hasGenerating && !pollInterval) {
      pollInterval = setInterval(() => {
        loadClips(true);
      }, 1500);
    } else if (!hasGenerating && pollInterval) {
      clearInterval(pollInterval);
      pollInterval = null;
    }
  }

  $: if (clips) {
    startPollingIfGenerating();
  }

  onDestroy(() => {
    if (pollInterval) {
      clearInterval(pollInterval);
      pollInterval = null;
    }
  });

  // ── Clip Studio / Editor State ───────────────────────────────────────────────
  type ExportAspect = '16:9' | '9:16' | '1:1';
  let studioTab: 'style' | 'trim' = 'style';
  let editorAspect: ExportAspect = '16:9';
  let enableCaptions = false;
  let captionText = '';
  let captionPosition: 'top' | 'center' | 'bottom' = 'bottom';
  let captionFontSize: 24 | 32 | 42 = 32;
  let captionColor = '#FFFFFF';
  let captionBg = true;

  let enableLogo = false;
  let logoText = '';
  let logoPosition: 'top_left' | 'top_right' | 'bottom_left' | 'bottom_right' = 'top_right';
  let isExportingClip = false;

  async function openPreview(clip: Clip) {
    previewClip = clip;
    previewVideoUrl = '';
    const dur = getDurationSecs(clip);
    trimInSecs  = 0;
    trimOutSecs = dur;
    trimTitle   = clip.title;
    studioTab   = 'style';

    // Detect initial aspect ratio from title if present
    if (clip.title.includes('9:16')) {
      editorAspect = '9:16';
    } else if (clip.title.includes('1:1')) {
      editorAspect = '1:1';
    } else {
      editorAspect = '16:9';
    }

    enableCaptions = false;
    captionText = '';
    enableLogo = false;
    logoText = '';

    if (clip.status === 'ready' && clip.output_key) {
      try {
        const { url } = await clipsApi.download(clip.id);
        previewVideoUrl = url;
      } catch {
        previewVideoUrl = '';
      }
    }
  }

  async function exportStyledClip() {
    if (!previewClip) return;
    isExportingClip = true;
    try {
      const payload: any = {
        aspect_ratio: editorAspect,
      };

      if (enableCaptions && captionText.trim()) {
        payload.text_overlay = {
          text: captionText.trim(),
          font_size: captionFontSize,
          color: captionColor,
          position: captionPosition,
          background_opacity: captionBg ? 0.8 : 0.0,
        };
      }

      if (enableLogo) {
        payload.logo_key = logoText.trim() ? `text:${logoText.trim()}` : 'text:CLIPPINGTOOL';
        payload.logo_position = logoPosition;
      }

      await clipsApi.export(previewClip.id, payload);
      notifications.success(`⚡ Transcoding clip to ${editorAspect}${enableCaptions ? ' with captions' : ''}...`);
      previewClip = null;
      loadClips();
    } catch (e: any) {
      notifications.error(e?.message ?? 'Failed to export styled clip.');
    } finally {
      isExportingClip = false;
    }
  }

  async function downloadClip(clip: Clip, e?: Event) {
    if (e) e.stopPropagation();
    try {
      const { url } = await clipsApi.download(clip.id);
      const a = document.createElement('a');
      a.href = url;
      a.download = `${clip.title.replace(/[^a-z0-9]/gi, '_')}.mp4`;
      a.click();
    } catch {
      notifications.error('Could not get download URL. The clip may not be ready yet.');
    }
  }

  async function copyClipUrl(clip: Clip, e?: Event) {
    if (e) e.stopPropagation();
    try {
      const { url } = await clipsApi.download(clip.id);
      try {
        await navigator.clipboard.writeText(url);
        notifications.success('Copied video link to clipboard');
      } catch {
        notifications.error('Clipboard access denied. Copy the link manually.');
      }
    } catch {
      notifications.error('Could not get clip URL. The clip may not be ready yet.');
    }
  }

  function requestDeleteClip(clipId: string, e?: Event) {
    if (e) e.stopPropagation();
    pendingDeleteId = clipId;
    deleteModalOpen = true;
  }

  async function confirmDeleteClip() {
    if (!pendingDeleteId) return;
    const id = pendingDeleteId;
    pendingDeleteId = null;
    try {
      await clipsApi.delete(id);
      clips = clips.filter(c => c.id !== id);
      notifications.success('Clip deleted.');
    } catch {
      notifications.error('Failed to delete clip.');
    }
  }

  // ── Trim & Export a sub-range — one job per selected aspect ratio ────────────
  async function trimAndExport() {
    if (!previewClip || !previewClip.start_time || !$currentOrgId) return;

    const baseMs   = new Date(previewClip.start_time).getTime();
    const startMs  = baseMs + trimInSecs  * 1000;
    const endMs    = baseMs + trimOutSecs * 1000;
    const baseTitle = trimTitle.trim() || `${previewClip.title} · Trim ${formatDuration(trimInSecs)}–${formatDuration(trimOutSecs)}`;
    const aspects  = Array.from(trimAspects) as TrimAspect[];
    const multi    = aspects.length > 1;

    isTrimming = true;
    let anyOk  = false;
    try {
      for (const aspect of aspects) {
        const title = `${baseTitle}${multi ? ` [${aspect}]` : ''}`;
        const created = await clipsApi.createRange({
          organization_id: $currentOrgId,
          title,
          source_stream_id: previewClip.source_stream_id ?? undefined,
          start_time: new Date(startMs).toISOString(),
          end_time:   new Date(endMs).toISOString(),
          high_priority: true,
        });
        if (aspect !== '16:9' && created?.id) {
          localStorage.setItem(`pending_crop_${created.id}`, aspect);
        }
        anyOk = true;
      }
      const label = multi ? `${aspects.join(' + ')} versions` : aspects[0];
      notifications.success(`⚡ Trim queued (${label}) — remuxing in ~0.8s`);
      previewClip = null;
      loadClips();
    } catch (e: any) {
      notifications.error(e?.message ?? 'Trim failed. The clip may not have stored segments.');
    } finally {
      isTrimming = false;
    }
  }

  let _loadedOrgId: string | null = null;
  onMount(() => {
    if (orgId) {
      _loadedOrgId = orgId;
      loadClips();
      loadStreamsList();
    }
  });

  // Only reload when the org actually changes (not on initial mount)
  $: if (orgId && orgId !== _loadedOrgId) {
    _loadedOrgId = orgId;
    loadClips();
    loadStreamsList();
  }
</script>

<svelte:head><title>Clips — ClippingTool</title></svelte:head>

<div class="flex-1 flex flex-col min-h-0 animate-fade-in">

  <!-- ── Page Header ───────────────────────────────────────────────────────── -->
  <div class="px-8 pt-7 pb-0 border-b border-border bg-background shrink-0">
    <div class="max-w-[1680px] mx-auto">

      <!-- Title row -->
      <div class="flex items-start justify-between gap-4 mb-5 flex-wrap">
        <div>
          <div class="flex items-center gap-2.5">
            <h1 class="page-title">Clips</h1>
            <span class="tag-neutral font-mono">{clips.length}</span>
          </div>
          <p class="page-subtitle">Stream cuts and recorded exports ready to download or re-trim.</p>
        </div>

        <div class="flex items-center gap-2 mt-1">
          <!-- Search -->
          <div class="relative">
            <input
              type="text"
              bind:value={searchQuery}
              placeholder="Search by title…"
              class="input pl-8 py-1.5 text-xs w-52"
            />
            <svg class="w-3.5 h-3.5 text-text-muted absolute left-2.5 top-[9px]" fill="none" viewBox="0 0 24 24" stroke="currentColor">
              <path stroke-linecap="round" stroke-linejoin="round" stroke-width="2" d="M21 21l-6-6m2-5a7 7 0 11-14 0 7 7 0 0114 0z" />
            </svg>
          </div>

          <!-- View toggle -->
          <div class="flex items-center gap-0.5 bg-surface border border-border p-0.5 rounded-lg">
            <button
              on:click={() => (viewMode = 'grid')}
              class="p-1.5 rounded transition-colors {viewMode === 'grid' ? 'bg-surface-elevated text-text-primary' : 'text-text-muted hover:text-text-secondary'}"
              title="Grid view"
            >
              <svg class="w-3.5 h-3.5" fill="none" viewBox="0 0 24 24" stroke="currentColor">
                <path stroke-linecap="round" stroke-linejoin="round" stroke-width="2" d="M4 6a2 2 0 012-2h2a2 2 0 012 2v2a2 2 0 01-2 2H6a2 2 0 01-2-2V6zM14 6a2 2 0 012-2h2a2 2 0 012 2v2a2 2 0 01-2 2h-2a2 2 0 01-2-2V6zM4 16a2 2 0 012-2h2a2 2 0 012 2v2a2 2 0 01-2 2H6a2 2 0 01-2-2v-2zM14 16a2 2 0 012-2h2a2 2 0 012 2v2a2 2 0 01-2 2h-2a2 2 0 01-2-2v-2z" />
              </svg>
            </button>
            <button
              on:click={() => (viewMode = 'table')}
              class="p-1.5 rounded transition-colors {viewMode === 'table' ? 'bg-surface-elevated text-text-primary' : 'text-text-muted hover:text-text-secondary'}"
              title="Table view"
            >
              <svg class="w-3.5 h-3.5" fill="none" viewBox="0 0 24 24" stroke="currentColor">
                <path stroke-linecap="round" stroke-linejoin="round" stroke-width="2" d="M4 6h16M4 12h16M4 18h16" />
              </svg>
            </button>
          </div>

          <!-- Live Studio toggle -->
          <button
            on:click={() => (showLiveStudio = !showLiveStudio)}
            class="btn-secondary flex items-center gap-2 {showLiveStudio ? 'border-accent/50 text-accent' : ''}"
          >
            <svg class="w-4 h-4" fill="none" viewBox="0 0 24 24" stroke="currentColor">
              <path stroke-linecap="round" stroke-linejoin="round" stroke-width="2" d="M15 10l4.553-2.069A1 1 0 0121 8.82v6.36a1 1 0 01-1.447.894L15 14M3 8a2 2 0 012-2h8a2 2 0 012 2v8a2 2 0 01-2 2H5a2 2 0 01-2-2V8z" />
            </svg>
            {showLiveStudio ? 'Hide Live Studio' : 'Live Studio'}
          </button>
        </div>
      </div>

      <!-- ── Tab bar (sits flush on the border-b of the header) ────────────── -->
      <div class="flex items-end gap-0">
        {#each ([
          ['all',         'All Clips',  counts.all],
          ['ready',       'Ready',      counts.ready],
          ['in-progress', 'Processing', counts['in-progress']],
          ['failed',      'Failed',     counts.failed],
        ] as const) as [val, label, count]}
          <button
            on:click={() => (filterStatus = val)}
            class="relative px-5 py-2.5 text-sm font-semibold transition-colors focus-visible:outline-none select-none
                   {filterStatus === val
                     ? 'text-text-primary after:absolute after:bottom-0 after:inset-x-0 after:h-0.5 after:bg-accent after:rounded-t'
                     : 'text-text-muted hover:text-text-secondary'}"
          >
            <span class="flex items-center gap-2">
              {label}
              {#if count > 0}
                <span class="tag text-[10px] font-mono py-0 px-1.5 min-w-[20px] text-center
                  {val === 'ready'       ? 'tag-green'
                  : val === 'failed'     ? 'tag-red'
                  : val === 'in-progress'? 'tag-amber'
                  : 'tag-neutral'}">{count}</span>
              {/if}
            </span>
          </button>
        {/each}
      </div>

    </div>
  </div>

  <!-- ── Collapsible Live Studio Drawer ─────────────────────────────────────── -->
  {#if showLiveStudio}
    <div class="bg-surface border-b border-border px-8 py-5 animate-slide-up shrink-0">
      <div class="max-w-[1680px] mx-auto space-y-4">
        <div class="flex items-center justify-between">
          <div class="flex items-center gap-2">
            <span class="status-dot-live"></span>
            <span class="section-label mb-0">Live Studio — clip directly from the active stream</span>
          </div>
          <button on:click={() => (showLiveStudio = false)} class="btn-ghost btn-sm">✕ Close</button>
        </div>

        <div class="grid grid-cols-1 lg:grid-cols-12 gap-5 items-start">
          <div class="lg:col-span-7">
            <LivePlayer streamKey={currentStreamKey} streamTitle={activeStream?.name ?? 'Live Stream'} />
          </div>
          <div class="lg:col-span-5">
            {#if activeStream}
              <LiveCutter stream={activeStream} onClipCreated={() => loadClips()} />
            {/if}
          </div>
        </div>
      </div>
    </div>
  {/if}

  <!-- ── Main content ────────────────────────────────────────────────────────── -->
  <div class="flex-1 overflow-auto">
    <main class="max-w-[1680px] w-full mx-auto px-8 py-6 pb-12">
      {#if loading}
        <div class="py-24 flex flex-col items-center justify-center gap-3">
          <LoadingSpinner size="h-8 w-8" label="" />
          <span class="text-xs text-text-muted">Loading clips…</span>
        </div>
      {:else if errorMsg}
        <ErrorState message={errorMsg} onRetry={loadClips} />
      {:else if filteredClips.length === 0}
        <div class="empty-state my-8 max-w-sm mx-auto">
          <svg class="w-8 h-8 text-text-muted mb-3" fill="none" viewBox="0 0 24 24" stroke="currentColor">
            <path stroke-linecap="round" stroke-linejoin="round" stroke-width="1.5" d="M14.121 14.121L19 19m-7-7l7-7m-7 7l-2.879 2.879M12 12L9.121 9.121m0 5.758a3 3 0 10-4.243 4.243 3 3 0 004.243-4.243zm0-5.758a3 3 0 10-4.243-4.243 3 3 0 004.243 4.243z"/>
          </svg>
          <h3 class="text-sm font-semibold text-text-primary mb-1">No clips found</h3>
          <p class="text-xs text-text-secondary mb-4">
            {filterStatus !== 'all' ? 'Try clearing the filter.' : 'Use the Live Studio to create your first clip.'}
          </p>
          {#if filterStatus === 'all'}
            <button on:click={() => (showLiveStudio = true)} class="btn-primary btn-sm">Open Live Studio</button>
          {:else}
            <button on:click={() => (filterStatus = 'all')} class="btn-secondary btn-sm">Clear filter</button>
          {/if}
        </div>
      {:else if viewMode === 'grid'}
        <!-- ── Grid ──────────────────────────────────────────────────────────── -->
        <div class="grid grid-cols-1 sm:grid-cols-2 md:grid-cols-3 lg:grid-cols-4 gap-4">
          {#each filteredClips as clip (clip.id)}
            <!-- svelte-ignore a11y_click_events_have_key_events -->
            <!-- svelte-ignore a11y_no_noninteractive_element_interactions -->
            <article
              on:click={() => openPreview(clip)}
              class="group card-hover overflow-hidden cursor-pointer flex flex-col"
            >
              <!-- Thumbnail -->
              <div class="aspect-video relative bg-surface-elevated overflow-hidden flex items-center justify-center">
                {#if clip.status === 'ready' && clip.output_key && !failedThumbs.has(clip.id)}
                  <img
                    src={getThumbnailUrl(clip)}
                    alt={clip.title}
                    loading="lazy"
                    class="w-full h-full object-cover group-hover:scale-105 transition-transform duration-200"
                    on:error={(e) => handleThumbError(clip.id, e)}
                  />
                {:else if clip.status === 'ready'}
                  <!-- Elegant fallback video slate for ready clips -->
                  <div class="w-full h-full bg-gradient-to-br from-surface-elevated via-surface to-background flex flex-col items-center justify-center p-3 text-center">
                    <div class="w-10 h-10 rounded-full bg-accent/20 text-accent flex items-center justify-center mb-1.5 shadow-inner">
                      <svg class="w-5 h-5 ml-0.5" fill="currentColor" viewBox="0 0 24 24"><path d="M8 5v14l11-7z"/></svg>
                    </div>
                    <span class="text-[11px] font-semibold text-text-primary truncate max-w-full px-2">{clip.title}</span>
                    <span class="text-[9px] text-text-muted mt-0.5 font-mono">H.264 MP4</span>
                  </div>
                {:else if clip.status === 'processing' || clip.status === 'queued'}
                  <!-- Shimmer skeleton while processing -->
                  <div class="absolute inset-0 bg-gradient-to-r from-surface via-surface-elevated to-surface animate-pulse"></div>
                  <div class="relative flex flex-col items-center gap-1.5 z-10">
                    <div class="w-5 h-5 rounded-full border-2 border-status-processing border-t-transparent animate-spin"></div>
                    <span class="text-[10px] font-semibold text-status-processing capitalize">{clip.status}…</span>
                  </div>
                {:else if clip.status === 'failed'}
                  <!-- Failed state -->
                  <div class="absolute inset-0 bg-status-error/5"></div>
                  <div class="relative flex flex-col items-center gap-1 z-10">
                    <svg class="w-5 h-5 text-status-error" fill="none" viewBox="0 0 24 24" stroke="currentColor">
                      <path stroke-linecap="round" stroke-linejoin="round" stroke-width="2" d="M12 9v2m0 4h.01m-6.938 4h13.856c1.54 0 2.502-1.667 1.732-3L13.732 4c-.77-1.333-2.694-1.333-3.464 0L3.34 16c-.77 1.333.192 3 1.732 3z"/>
                    </svg>
                    <span class="text-[10px] font-semibold text-status-error">Failed</span>
                  </div>
                {/if}
                <!-- Duration -->
                <span class="absolute bottom-2 right-2 font-mono text-[10px] font-bold bg-black/80 text-text-primary px-1.5 py-0.5 rounded z-10">
                  {formatDuration(getDurationSecs(clip))}
                </span>
                <!-- Status badge (only for ready — processing/failed have inline treatment above) -->
                {#if clip.status === 'ready'}
                  <span class="absolute top-2 left-2 tag tag-green z-10">{clip.status}</span>
                {/if}
                <!-- Play overlay (ready only) -->
                {#if clip.status === 'ready'}
                  <div class="absolute inset-0 bg-black/50 opacity-0 group-hover:opacity-100 flex items-center justify-center transition-opacity z-20">
                    <div class="w-10 h-10 rounded-full bg-accent text-white flex items-center justify-center shadow-lg">
                      <svg class="w-5 h-5 ml-0.5" fill="currentColor" viewBox="0 0 24 24"><path d="M8 5v14l11-7z"/></svg>
                    </div>
                  </div>
                {/if}
              </div>

              <!-- Card body -->
              <div class="p-3.5 flex flex-col gap-2 flex-1">
                <h3 class="text-xs font-semibold text-text-primary truncate leading-snug" title={clip.title}>{clip.title}</h3>
                <div class="flex items-center gap-1.5 text-[10px] text-text-muted">
                  <span>{formatRelative(clip.created_at)}</span>
                  <span>·</span>
                  <span class="font-mono">H.264 MP4</span>
                </div>

                <!-- Actions -->
                <div class="flex items-center justify-between mt-auto pt-2 border-t border-border/40">
                  <div class="flex items-center gap-1">
                    <button on:click={(e) => copyClipUrl(clip, e)} title="Copy link" class="p-1 rounded text-text-muted hover:text-text-primary hover:bg-surface-hover transition-colors" aria-label="Copy link">
                      <svg class="w-3.5 h-3.5" fill="none" viewBox="0 0 24 24" stroke="currentColor"><path stroke-linecap="round" stroke-linejoin="round" stroke-width="2" d="M8 16H6a2 2 0 01-2-2V6a2 2 0 012-2h8a2 2 0 012 2v2m-6 12h8a2 2 0 002-2v-8a2 2 0 00-2-2h-8a2 2 0 00-2 2v8a2 2 0 002 2z" /></svg>
                    </button>
                    <button on:click={(e) => downloadClip(clip, e)} title="Download MP4" class="p-1 rounded text-text-muted hover:text-text-primary hover:bg-surface-hover transition-colors" aria-label="Download">
                      <svg class="w-3.5 h-3.5" fill="none" viewBox="0 0 24 24" stroke="currentColor"><path stroke-linecap="round" stroke-linejoin="round" stroke-width="2" d="M4 16v1a3 3 0 003 3h10a3 3 0 003-3v-1m-4-4l-4 4m0 0l-4-4m4 4V4"/></svg>
                    </button>
                  </div>
                  {#if $canDeleteClip}
                    <button on:click={(e) => requestDeleteClip(clip.id, e)} title="Delete" class="p-1 rounded text-text-muted hover:text-status-error hover:bg-status-error/10 transition-colors" aria-label="Delete clip">
                      <svg class="w-3.5 h-3.5" fill="none" viewBox="0 0 24 24" stroke="currentColor"><path stroke-linecap="round" stroke-linejoin="round" stroke-width="2" d="M19 7l-.867 12.142A2 2 0 0116.138 21H7.862a2 2 0 01-1.995-1.858L5 7m5 4v6m4-6v6m1-10V4a1 1 0 00-1-1h-4a1 1 0 00-1 1v3M4 7h16" /></svg>
                    </button>
                  {/if}
                </div>
              </div>
            </article>
          {/each}
        </div>
      {:else}
        <!-- ── Table ──────────────────────────────────────────────────────────── -->
        <div class="card overflow-hidden">
          <table class="data-table">
            <thead>
              <tr>
                <th class="w-16">Preview</th>
                <th>Title</th>
                <th>Duration</th>
                <th>Status</th>
                <th>Created</th>
                <th class="text-right">Actions</th>
              </tr>
            </thead>
            <tbody>
              {#each filteredClips as clip (clip.id)}
                <!-- svelte-ignore a11y_click_events_have_key_events -->
                <tr class="cursor-pointer" on:click={() => openPreview(clip)}>
                  <td>
                    <div class="w-14 h-9 rounded bg-surface-elevated overflow-hidden border border-border relative flex items-center justify-center">
                      {#if clip.status === 'ready' && clip.output_key && !failedThumbs.has(clip.id)}
                        <img
                          src={getThumbnailUrl(clip)}
                          alt=""
                          loading="lazy"
                          class="w-full h-full object-cover"
                          on:error={(e) => handleThumbError(clip.id, e)}
                        />
                      {:else if clip.status === 'ready'}
                        <div class="w-full h-full bg-surface-elevated flex items-center justify-center text-accent">
                          <svg class="w-4 h-4" fill="currentColor" viewBox="0 0 24 24"><path d="M8 5v14l11-7z"/></svg>
                        </div>
                      {:else if clip.status === 'processing' || clip.status === 'queued'}
                        <div class="absolute inset-0 bg-gradient-to-r from-surface via-surface-elevated to-surface animate-pulse"></div>
                        <div class="relative z-10 w-3 h-3 rounded-full border border-status-processing border-t-transparent animate-spin"></div>
                      {:else if clip.status === 'failed'}
                        <svg class="w-3.5 h-3.5 text-status-error" fill="none" viewBox="0 0 24 24" stroke="currentColor">
                          <path stroke-linecap="round" stroke-linejoin="round" stroke-width="2" d="M12 9v2m0 4h.01m-6.938 4h13.856c1.54 0 2.502-1.667 1.732-3L13.732 4c-.77-1.333-2.694-1.333-3.464 0L3.34 16c-.77 1.333.192 3 1.732 3z"/>
                        </svg>
                      {/if}
                    </div>
                  </td>
                  <td>
                    <div class="font-semibold text-text-primary truncate max-w-xs" title={clip.title}>{clip.title}</div>
                    <div class="font-mono text-[10px] text-text-muted mt-0.5">{clip.id}</div>
                  </td>
                  <td class="font-mono tabular-nums">{formatDuration(getDurationSecs(clip))}</td>
                  <td>
                    <span class="tag {clip.status === 'ready' ? 'tag-green' : clip.status === 'failed' ? 'tag-red' : 'tag-amber'}">
                      {clip.status}
                    </span>
                  </td>
                  <td class="text-text-muted">{formatRelative(clip.created_at)}</td>
                  <!-- svelte-ignore a11y_click_events_have_key_events -->
                  <td class="text-right" on:click|stopPropagation>
                    <div class="inline-flex items-center gap-1.5">
                      <button on:click={(e) => copyClipUrl(clip, e)} title="Copy link" class="p-1 rounded text-text-muted hover:text-text-primary hover:bg-surface-hover transition-colors" aria-label="Copy link">
                        <svg class="w-3.5 h-3.5" fill="none" viewBox="0 0 24 24" stroke="currentColor"><path stroke-linecap="round" stroke-linejoin="round" stroke-width="2" d="M8 16H6a2 2 0 01-2-2V6a2 2 0 012-2h8a2 2 0 012 2v2m-6 12h8a2 2 0 002-2v-8a2 2 0 00-2-2h-8a2 2 0 00-2 2v8a2 2 0 002 2z" /></svg>
                      </button>
                      <button on:click={(e) => downloadClip(clip, e)} title="Download MP4" class="p-1 rounded text-status-live hover:bg-status-live/10 transition-colors" aria-label="Download">
                        <svg class="w-3.5 h-3.5" fill="none" viewBox="0 0 24 24" stroke="currentColor"><path stroke-linecap="round" stroke-linejoin="round" stroke-width="2" d="M4 16v1a3 3 0 003 3h10a3 3 0 003-3v-1m-4-4l-4 4m0 0l-4-4m4 4V4"/></svg>
                      </button>
                      {#if $canDeleteClip}
                        <button on:click={(e) => requestDeleteClip(clip.id, e)} title="Delete" class="p-1 rounded text-status-error hover:bg-status-error/10 transition-colors" aria-label="Delete">
                          <svg class="w-3.5 h-3.5" fill="none" viewBox="0 0 24 24" stroke="currentColor"><path stroke-linecap="round" stroke-linejoin="round" stroke-width="2" d="M19 7l-.867 12.142A2 2 0 0116.138 21H7.862a2 2 0 01-1.995-1.858L5 7m5 4v6m4-6v6m1-10V4a1 1 0 00-1-1h-4a1 1 0 00-1 1v3M4 7h16" /></svg>
                        </button>
                      {/if}
                    </div>
                  </td>
                </tr>
              {/each}
            </tbody>
          </table>
        </div>
      {/if}
    </main>
  </div>
</div>

<!-- ── Clip Preview + Trim Modal ──────────────────────────────────────────── -->
{#if previewClip}
  <!-- svelte-ignore a11y_click_events_have_key_events -->
  <!-- svelte-ignore a11y_no_noninteractive_element_interactions -->
  <div
    class="fixed inset-0 z-50 bg-black/80 backdrop-blur-sm flex items-center justify-center p-4 animate-fade-in"
    role="dialog"
    aria-modal="true"
    aria-label="Clip preview"
    tabindex="-1"
    on:click|self={() => (previewClip = null)}
  >
    <div class="card w-full max-w-4xl overflow-hidden flex flex-col shadow-card-hover max-h-[90vh]">

      <!-- Header -->
      <div class="px-5 py-4 border-b border-border flex items-center justify-between gap-4 shrink-0">
        <div class="min-w-0">
          <h2 class="text-sm font-semibold text-text-primary truncate">{previewClip.title}</h2>
          <p class="text-xs text-text-muted font-mono mt-0.5">
            {formatDuration(getDurationSecs(previewClip))} · {previewClip.id}
          </p>
        </div>
        <button on:click={() => (previewClip = null)} class="btn-ghost btn-icon shrink-0" aria-label="Close">
          <svg class="w-4 h-4" fill="none" viewBox="0 0 24 24" stroke="currentColor">
            <path stroke-linecap="round" stroke-linejoin="round" stroke-width="2" d="M6 18L18 6M6 6l12 12"/>
          </svg>
        </button>
      </div>

      <!-- Video player with Live Studio Overlays -->
      <div class="relative aspect-video bg-black flex items-center justify-center shrink-0 overflow-hidden select-none">
        {#if previewVideoUrl}
          <!-- svelte-ignore a11y_media_has_caption -->
          <video src={previewVideoUrl} controls autoplay class="w-full h-full object-contain"></video>

          <!-- ── Safe Area Crop Guidelines / Darkened Side Masks ── -->
          {#if editorAspect === '9:16'}
            <!-- Left Darkened Mask -->
            <div class="absolute top-0 bottom-0 left-0 pointer-events-none bg-black/60 backdrop-blur-[1px] border-r border-accent/40"
                 style="width: 35.9%;"></div>
            <!-- Right Darkened Mask -->
            <div class="absolute top-0 bottom-0 right-0 pointer-events-none bg-black/60 backdrop-blur-[1px] border-l border-accent/40"
                 style="width: 35.9%;"></div>
            <!-- Center 9:16 Vertical Safe Box -->
            <div class="absolute top-2 bottom-2 pointer-events-none border-2 border-dashed border-accent/70 rounded flex flex-col justify-between items-center py-2"
                 style="aspect-ratio: 9/16;">
              <span class="px-2 py-0.5 rounded bg-black/80 text-[10px] font-mono text-accent font-semibold tracking-wide border border-accent/40 shadow-sm">
                📱 9:16 Vertical Safe Area
              </span>
            </div>
          {:else if editorAspect === '1:1'}
            <!-- Left Darkened Mask -->
            <div class="absolute top-0 bottom-0 left-0 pointer-events-none bg-black/60 backdrop-blur-[1px] border-r border-accent/40"
                 style="width: 21.8%;"></div>
            <!-- Right Darkened Mask -->
            <div class="absolute top-0 bottom-0 right-0 pointer-events-none bg-black/60 backdrop-blur-[1px] border-l border-accent/40"
                 style="width: 21.8%;"></div>
            <!-- Center 1:1 Square Safe Box -->
            <div class="absolute top-2 bottom-2 pointer-events-none border-2 border-dashed border-accent/70 rounded flex flex-col justify-between items-center py-2"
                 style="aspect-ratio: 1/1;">
              <span class="px-2 py-0.5 rounded bg-black/80 text-[10px] font-mono text-accent font-semibold tracking-wide border border-accent/40 shadow-sm">
                ⏹️ 1:1 Square Safe Area
              </span>
            </div>
          {/if}

          <!-- ── Live Caption / Hook / Subtitle Preview ── -->
          {#if enableCaptions && captionText.trim()}
            <div
              class="absolute left-1/2 -translate-x-1/2 pointer-events-none z-20 max-w-[85%] text-center px-3 py-1 rounded transition-all shadow-xl font-bold tracking-tight uppercase"
              style="
                {captionPosition === 'top' ? 'top: 10%;' : captionPosition === 'center' ? 'top: 50%; transform: translate(-50%, -50%);' : 'bottom: 12%;'}
                font-size: {captionFontSize === 24 ? '12px' : captionFontSize === 32 ? '16px' : '22px'};
                color: {captionColor};
                background-color: {captionBg ? 'rgba(0,0,0,0.8)' : 'transparent'};
                text-shadow: 0 2px 4px rgba(0,0,0,0.9);
              "
            >
              {captionText}
            </div>
          {/if}

          <!-- ── Live Logo / Watermark Preview ── -->
          {#if enableLogo}
            <div
              class="absolute pointer-events-none z-20 px-2 py-0.5 rounded bg-black/75 border border-white/20 text-white font-mono text-[10px] font-bold tracking-wider shadow-md backdrop-blur-sm"
              style="
                {logoPosition.includes('top') ? 'top: 12px;' : 'bottom: 12px;'}
                {logoPosition.includes('left') ? 'left: 12px;' : 'right: 12px;'}
              "
            >
              ⚡ {logoText.trim() || 'CLIPPING TOOL'}
            </div>
          {/if}

        {:else if previewClip.status !== 'ready'}
          <div class="flex flex-col items-center gap-2 text-text-muted">
            <div class="w-5 h-5 rounded-full border-2 border-border-strong border-t-status-processing animate-spin"></div>
            <span class="text-xs capitalize">{previewClip.status}…</span>
          </div>
        {:else}
          <div class="flex flex-col items-center gap-2 text-text-muted">
            <div class="w-5 h-5 rounded-full border-2 border-border-strong border-t-accent animate-spin"></div>
            <span class="text-xs">Loading…</span>
          </div>
        {/if}
      </div>

      <!-- ── Clip Studio Control Deck ─────────────────────────────────────────── -->
      <div class="px-5 py-3 border-t border-border bg-surface-elevated overflow-y-auto max-h-[42vh] flex flex-col gap-3">
        <!-- Tabs -->
        <div class="flex items-center gap-4 border-b border-border pb-2 text-xs font-semibold">
          <button
            on:click={() => (studioTab = 'style')}
            class="flex items-center gap-1.5 transition-colors pb-1 border-b-2 {studioTab === 'style' ? 'border-accent text-accent' : 'border-transparent text-text-muted hover:text-text-primary'}"
          >
            <span>🎨 Aspect, Captions & Logo</span>
          </button>
          {#if previewClip.start_time && previewClip.source_stream_id}
            <button
              on:click={() => (studioTab = 'trim')}
              class="flex items-center gap-1.5 transition-colors pb-1 border-b-2 {studioTab === 'trim' ? 'border-accent text-accent' : 'border-transparent text-text-muted hover:text-text-primary'}"
            >
              <span>✂️ Precision Trim ({formatDuration(trimDuration)})</span>
            </button>
          {/if}
        </div>

        {#if studioTab === 'style'}
          <!-- ── Aspect Ratio Presets ── -->
          <div class="flex flex-col gap-1.5">
            <span class="text-[10px] text-text-muted font-mono uppercase tracking-wider">1. Aspect Ratio (Auto-Crop / Reframe)</span>
            <div class="grid grid-cols-3 gap-2">
              {#each ([['16:9', 'Landscape / Full', 'YouTube, Twitch'], ['9:16', 'Portrait / Vertical', 'TikTok, Shorts, Reels'], ['1:1', 'Square', 'Instagram, X feed']] as const) as [ratio, title, sub]}
                {@const active = editorAspect === ratio}
                <button
                  on:click={() => (editorAspect = ratio)}
                  class="flex flex-col items-start p-2 rounded border transition-all text-left {active ? 'border-accent bg-accent/10 ring-1 ring-accent' : 'border-border bg-surface hover:border-border-strong'}"
                >
                  <div class="flex items-center justify-between w-full mb-1">
                    <span class="text-xs font-bold font-mono {active ? 'text-accent' : 'text-text-primary'}">{ratio}</span>
                    {#if active}
                      <span class="w-2 h-2 rounded-full bg-accent"></span>
                    {/if}
                  </div>
                  <span class="text-[11px] font-semibold text-text-primary">{title}</span>
                  <span class="text-[10px] text-text-muted truncate">{sub}</span>
                </button>
              {/each}
            </div>
          </div>

          <!-- ── Captions / Headlines ── -->
          <div class="flex flex-col gap-2 pt-1 border-t border-border/60">
            <div class="flex items-center justify-between">
              <label class="flex items-center gap-2 cursor-pointer select-none">
                <input type="checkbox" bind:checked={enableCaptions} class="checkbox accent-accent w-3.5 h-3.5" />
                <span class="text-xs font-bold text-text-primary">Burn-in Headline / Captions</span>
              </label>
              <span class="text-[10px] text-text-muted font-mono">Dynamic text overlay</span>
            </div>

            {#if enableCaptions}
              <div class="grid grid-cols-1 md:grid-cols-2 gap-2 bg-background p-2.5 rounded border border-border">
                <div class="flex flex-col gap-1">
                  <span class="text-[10px] text-text-muted font-mono">Headline text</span>
                  <input
                    type="text"
                    bind:value={captionText}
                    placeholder="e.g. INSANE MOMENT 🔥"
                    class="input text-xs w-full font-bold"
                  />
                </div>

                <div class="flex items-center gap-3">
                  <!-- Position -->
                  <div class="flex flex-col gap-1 flex-1">
                    <span class="text-[10px] text-text-muted font-mono">Position</span>
                    <div class="flex rounded border border-border overflow-hidden">
                      {#each (['top', 'center', 'bottom'] as const) as pos}
                        <button
                          type="button"
                          on:click={() => (captionPosition = pos)}
                          class="flex-1 py-1 text-[10px] font-mono capitalize transition-colors {captionPosition === pos ? 'bg-accent text-white font-bold' : 'bg-surface text-text-muted hover:text-text-primary'}"
                        >
                          {pos}
                        </button>
                      {/each}
                    </div>
                  </div>

                  <!-- Color -->
                  <div class="flex flex-col gap-1">
                    <span class="text-[10px] text-text-muted font-mono">Color</span>
                    <div class="flex items-center gap-1.5 pt-0.5">
                      {#each (['#FFFFFF', '#FFD700', '#00E5FF', '#39FF14', '#FF3366'] as const) as col}
                        <button
                          type="button"
                          on:click={() => (captionColor = col)}
                          class="w-4 h-4 rounded-full border transition-transform {captionColor === col ? 'scale-125 ring-2 ring-accent border-white' : 'border-border/60 hover:scale-110'}"
                          style="background-color: {col};"
                          title="{col}"
                        ></button>
                      {/each}
                    </div>
                  </div>
                </div>
              </div>
            {/if}
          </div>

          <!-- ── Logo / Watermark Badge ── -->
          <div class="flex flex-col gap-2 pt-1 border-t border-border/60">
            <div class="flex items-center justify-between">
              <label class="flex items-center gap-2 cursor-pointer select-none">
                <input type="checkbox" bind:checked={enableLogo} class="checkbox accent-accent w-3.5 h-3.5" />
                <span class="text-xs font-bold text-text-primary">Watermark Badge / Brand Logo</span>
              </label>
              <span class="text-[10px] text-text-muted font-mono">Brand watermark</span>
            </div>

            {#if enableLogo}
              <div class="grid grid-cols-1 md:grid-cols-2 gap-2 bg-background p-2.5 rounded border border-border">
                <div class="flex flex-col gap-1">
                  <span class="text-[10px] text-text-muted font-mono">Badge text / handle</span>
                  <input
                    type="text"
                    bind:value={logoText}
                    placeholder="e.g. STREAM CLIP or @streamer"
                    class="input text-xs w-full font-mono"
                  />
                </div>

                <div class="flex flex-col gap-1">
                  <span class="text-[10px] text-text-muted font-mono">Badge corner</span>
                  <div class="grid grid-cols-4 gap-1">
                    {#each ([['top_left', 'TL'], ['top_right', 'TR'], ['bottom_left', 'BL'], ['bottom_right', 'BR']] as const) as [pos, label]}
                      <button
                        type="button"
                        on:click={() => (logoPosition = pos)}
                        class="py-1 text-[10px] font-mono rounded border transition-colors {logoPosition === pos ? 'border-accent bg-accent/20 text-accent font-bold' : 'border-border bg-surface text-text-muted hover:text-text-primary'}"
                      >
                        {label}
                      </button>
                    {/each}
                  </div>
                </div>
              </div>
            {/if}
          </div>

          <!-- Direct Export Styled Clip Button -->
          <div class="pt-2">
            <button
              on:click={exportStyledClip}
              disabled={isExportingClip || previewClip.status !== 'ready'}
              class="btn-primary w-full py-2.5 flex items-center justify-center gap-2 text-xs font-bold shadow-md"
            >
              {#if isExportingClip}
                <div class="w-4 h-4 rounded-full border-2 border-white border-t-transparent animate-spin"></div>
                Transcoding {editorAspect} clip…
              {:else}
                <svg class="w-4 h-4" fill="none" viewBox="0 0 24 24" stroke="currentColor">
                  <path stroke-linecap="round" stroke-linejoin="round" stroke-width="2" d="M13 10V3L4 14h7v7l9-11h-7z" />
                </svg>
                Render & Export {editorAspect} Clip {enableCaptions ? '+ Captions' : ''} {enableLogo ? '+ Watermark' : ''}
              {/if}
            </button>
          </div>
        {:else}
          <!-- ── Precision Trim Sub-Clip ── -->
          <div class="flex flex-col gap-3">
            <div class="flex items-center justify-between text-[11px] font-mono">
              <span class="text-text-muted">IN: <span class="text-text-primary font-bold">{formatDuration(trimInSecs)}</span></span>
              <span class="text-accent font-bold">Duration: {formatDuration(trimDuration)}</span>
              <span class="text-text-muted">OUT: <span class="text-text-primary font-bold">{formatDuration(trimOutSecs)}</span></span>
            </div>

            <!-- Visual trim bar -->
            <div class="relative h-8 bg-background rounded border border-border overflow-hidden select-none">
              <div
                class="absolute top-0 bottom-0 bg-accent/15 border-x-2 border-accent/70 pointer-events-none"
                style="left:{(trimInSecs / clipDurationSecs) * 100}%; right:{100 - (trimOutSecs / clipDurationSecs) * 100}%"
              ></div>
              <input
                type="range" min="0" max={clipDurationSecs - 1}
                bind:value={trimInSecs}
                on:input={() => { if (trimInSecs >= trimOutSecs) trimOutSecs = Math.min(clipDurationSecs, trimInSecs + 1); }}
                class="absolute inset-0 w-full opacity-0 cursor-pointer z-10"
              />
            </div>

            <div class="grid grid-cols-2 gap-3">
              <div class="flex flex-col gap-1">
                <label for="clips-trim-in" class="text-[10px] text-text-muted font-mono">IN point (seconds)</label>
                <input
                  id="clips-trim-in"
                  type="range" min="0" max={clipDurationSecs - 1}
                  bind:value={trimInSecs}
                  on:input={() => { if (trimInSecs >= trimOutSecs) trimOutSecs = Math.min(clipDurationSecs, trimInSecs + 1); }}
                  class="w-full accent-accent cursor-pointer"
                />
              </div>
              <div class="flex flex-col gap-1">
                <label for="clips-trim-out" class="text-[10px] text-text-muted font-mono">OUT point (seconds)</label>
                <input
                  id="clips-trim-out"
                  type="range" min="1" max={clipDurationSecs}
                  bind:value={trimOutSecs}
                  on:input={() => { if (trimOutSecs <= trimInSecs) trimInSecs = Math.max(0, trimOutSecs - 1); }}
                  class="w-full accent-accent cursor-pointer"
                />
              </div>
            </div>

            <!-- Quick selects -->
            <div class="flex items-center gap-2 flex-wrap">
              <span class="text-[10px] text-text-muted">Quick select:</span>
              {#each [15, 30, 60] as secs}
                <button
                  on:click={() => { trimInSecs = 0; trimOutSecs = Math.min(clipDurationSecs, secs); }}
                  class="px-2 py-0.5 rounded text-[10px] font-mono bg-surface hover:bg-surface-hover text-text-secondary border border-border"
                >First {secs}s</button>
              {/each}
              <button
                on:click={() => { trimInSecs = Math.max(0, clipDurationSecs - 30); trimOutSecs = clipDurationSecs; }}
                class="px-2 py-0.5 rounded text-[10px] font-mono bg-surface hover:bg-surface-hover text-text-secondary border border-border"
              >Last 30s</button>
              <button
                on:click={() => { trimInSecs = 0; trimOutSecs = clipDurationSecs; }}
                class="px-2 py-0.5 rounded text-[10px] font-mono bg-surface hover:bg-surface-hover text-text-secondary border border-border"
              >Full clip</button>
            </div>

            <!-- Title & Trim Export Button -->
            <div class="flex items-center gap-3 pt-1">
              <input
                type="text"
                bind:value={trimTitle}
                placeholder="Sub-clip title (optional)"
                class="input text-xs flex-1"
              />
              <button
                on:click={trimAndExport}
                disabled={isTrimming || trimDuration < 1}
                class="btn-primary flex items-center gap-1.5 shrink-0 whitespace-nowrap"
              >
                {#if isTrimming}
                  <div class="w-3.5 h-3.5 rounded-full border-2 border-white border-t-transparent animate-spin"></div>
                  Trimming…
                {:else}
                  <svg class="w-3.5 h-3.5" fill="none" viewBox="0 0 24 24" stroke="currentColor">
                    <path stroke-linecap="round" stroke-linejoin="round" stroke-width="2.5" d="M14.121 14.121L19 19m-7-7l7-7m-7 7l-2.879 2.879M12 12L9.121 9.121m0 5.758a3 3 0 10-4.243 4.243 3 3 0 004.243-4.243zm0-5.758a3 3 0 10-4.243-4.243 3 3 0 004.243 4.243z"/>
                  </svg>
                  Export Sub-clip ({formatDuration(trimDuration)})
                {/if}
              </button>
            </div>
          </div>
        {/if}
      </div>

      <!-- Footer actions -->
      <div class="px-5 py-3 border-t border-border flex items-center justify-between text-xs shrink-0">
        <span class="text-text-muted font-mono">H.264 / AAC · Master Quality</span>
        <div class="flex items-center gap-2">
          <button on:click={() => previewClip && copyClipUrl(previewClip)} class="btn-secondary btn-sm">Copy link</button>
          <button on:click={() => previewClip && downloadClip(previewClip)} class="btn-primary btn-sm flex items-center gap-1.5">
            <svg class="w-3.5 h-3.5" fill="none" viewBox="0 0 24 24" stroke="currentColor">
              <path stroke-linecap="round" stroke-linejoin="round" stroke-width="2" d="M4 16v1a3 3 0 003 3h10a3 3 0 003-3v-1m-4-4l-4 4m0 0l-4-4m4 4V4"/>
            </svg>
            Download MP4
          </button>
        </div>
      </div>

    </div>
  </div>
{/if}

<!-- ── Delete Confirm Modal ──────────────────────────────────────────────── -->
<ConfirmModal
  bind:open={deleteModalOpen}
  title="Delete this clip?"
  message="This action cannot be undone. The clip file will be permanently removed."
  confirmLabel="Delete clip"
  cancelLabel="Cancel"
  destructive={true}
  on:confirm={confirmDeleteClip}
/>
