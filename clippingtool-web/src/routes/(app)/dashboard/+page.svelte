<script lang="ts">
  import { onMount, onDestroy } from 'svelte';
  import { PUBLIC_API_URL } from '$env/static/public';
  import { auth } from '$lib/stores/auth';
  import { get_ } from '$lib/api/client';
  import { currentOrgId } from '$lib/stores/organization';
  import { streamsApi, type Stream } from '$lib/api/streams';
  import { clipsApi, type Clip } from '$lib/api/clips';
  import { recordingsApi, type RecordingSegment } from '$lib/api/recordings';
  import { notifications } from '$lib/stores/notifications';
  import { sse } from '$lib/realtime/sse';
  import LivePlayer from '$lib/components/player/LivePlayer.svelte';
  import LiveCutter from '$lib/components/editor/LiveCutter.svelte';
  import ConfirmModal from '$lib/components/ui/ConfirmModal.svelte';

  // ── Tab state ───────────────────────────────────────────────────────────────
  type Tab = 'live' | 'recorded';
  let activeTab: Tab = 'live';

  interface Stats {
    live_channels:   number;
    clips_today:     number;
    storage_used_gb: number;
    jobs_pending:    number;
  }

  // ── Fallback data ───────────────────────────────────────────────────────────
  const MOCK_STATS: Stats = { live_channels: 1, clips_today: 6, storage_used_gb: 1.4, jobs_pending: 0 };

  let stats: Stats | null = null;
  let statsLoading = true;

  // ── Instant Thumbnail URL handling ──────────────────────────────────────────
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

  // ── DVR Recording Sessions State ────────────────────────────────────────────
  interface RecordingSession {
    id: string;
    startTime: Date;
    endTime: Date;
    durationSecs: number;
    segmentCount: number;
    totalBytes: number;
    segments: RecordingSegment[];
  }

  type DvrAspect = '16:9' | '9:16' | '1:1';

  let dvrSegments: RecordingSegment[] = [];
  let dvrSessions: RecordingSession[] = [];
  let dvrLoading = false;
  let activeDvrSession: RecordingSession | null = null;
  let dvrInSecs = 0;
  let dvrOutSecs = 30;
  let dvrTitle = '';
  let dvrAspect: DvrAspect = '16:9';
  let isCreatingDvrClip = false;

  function formatFullDate(d: Date): string {
    return d.toLocaleDateString([], { month: 'short', day: 'numeric', year: 'numeric' }) + ' ' + d.toLocaleTimeString([], { hour: '2-digit', minute: '2-digit', second: '2-digit' });
  }

  function groupSegmentsIntoSessions(rawSegments: RecordingSegment[]): RecordingSession[] {
    if (!rawSegments || rawSegments.length === 0) return [];
    const sorted = [...rawSegments].sort((a, b) =>
      new Date(a.start_time).getTime() - new Date(b.start_time).getTime()
    );
    const result: RecordingSession[] = [];
    let curGroup: RecordingSegment[] = [];
    for (let i = 0; i < sorted.length; i++) {
      const seg = sorted[i];
      if (curGroup.length === 0) {
        curGroup.push(seg);
        continue;
      }
      const prev = curGroup[curGroup.length - 1];
      const prevEnd = new Date(prev.end_time).getTime();
      const curStart = new Date(seg.start_time).getTime();
      const gapMs = curStart - prevEnd;
      if (gapMs > 30000) {
        result.push(buildSession(curGroup, result.length + 1));
        curGroup = [seg];
      } else {
        curGroup.push(seg);
      }
    }
    if (curGroup.length > 0) {
      result.push(buildSession(curGroup, result.length + 1));
    }
    return result.reverse();
  }

  function buildSession(segs: RecordingSegment[], index: number): RecordingSession {
    const start = new Date(segs[0].start_time);
    const end = new Date(segs[segs.length - 1].end_time);
    const duration = Math.max(1, Math.round((end.getTime() - start.getTime()) / 1000));
    const totalBytes = segs.reduce((acc, s) => acc + (s.size_bytes || 0), 0);
    return {
      id: `session-${index}-${start.getTime()}`,
      startTime: start,
      endTime: end,
      durationSecs: duration,
      segmentCount: segs.length,
      totalBytes,
      segments: segs,
    };
  }

  function selectDvrSession(session: RecordingSession) {
    activeDvrSession = session;
    dvrInSecs = 0;
    dvrOutSecs = Math.min(session.durationSecs, 30);
    dvrTitle = `${activeStream?.name ?? 'Stream'} · DVR Clip ${session.startTime.toLocaleTimeString([], { hour: '2-digit', minute: '2-digit' })}`;
  }

  async function loadDvrRecordings(streamId: string) {
    if (!streamId) return;
    dvrLoading = true;
    try {
      const resp = await recordingsApi.list(streamId, 1000, 0);
      dvrSegments = resp.data || [];
      dvrSessions = groupSegmentsIntoSessions(dvrSegments);
      if (dvrSessions.length > 0) {
        selectDvrSession(dvrSessions[0]);
      }
    } catch (e) {
      console.warn('Failed to load DVR recordings', e);
    } finally {
      dvrLoading = false;
    }
  }

  function setDvrIn(val: number) {
    dvrInSecs = Math.max(0, Math.min(val, dvrOutSecs - 1));
  }

  function setDvrOut(val: number) {
    if (!activeDvrSession) return;
    dvrOutSecs = Math.min(activeDvrSession.durationSecs, Math.max(val, dvrInSecs + 1));
  }

  function setDvrPreset(seconds: number) {
    if (!activeDvrSession) return;
    if (seconds >= activeDvrSession.durationSecs) {
      dvrInSecs = 0;
      dvrOutSecs = activeDvrSession.durationSecs;
    } else {
      dvrOutSecs = Math.min(activeDvrSession.durationSecs, dvrInSecs + seconds);
    }
  }

  async function createClipFromDVR() {
    if (!activeDvrSession || !$currentOrgId || !activeStream) return;
    const clipDuration = dvrOutSecs - dvrInSecs;
    if (clipDuration < 1) {
      notifications.error('Clip duration must be at least 1 second.');
      return;
    }
    const sessionStartMs = activeDvrSession.startTime.getTime();
    const clipStartMs = sessionStartMs + (dvrInSecs * 1000);
    const clipEndMs = sessionStartMs + (dvrOutSecs * 1000);
    const startIso = new Date(clipStartMs).toISOString();
    const endIso = new Date(clipEndMs).toISOString();
    const title = dvrTitle.trim() || `DVR Clip ${formatDuration(clipDuration)}`;
    isCreatingDvrClip = true;
    try {
      const resp = await clipsApi.createRange({
        organization_id: $currentOrgId,
        title: dvrAspect !== '16:9' ? `${title} [${dvrAspect}]` : title,
        source_stream_id: activeStream.id,
        start_time: startIso,
        end_time: endIso,
        high_priority: true,
      });
      if (dvrAspect !== '16:9' && resp?.id) {
        try {
          localStorage.setItem(`pending_crop_${resp.id}`, dvrAspect);
        } catch {}
      }
      notifications.success(`⚡ Generating clip (${formatDuration(clipDuration)}) from DVR...`);
      await loadClips($currentOrgId);
      loadStats();
    } catch (e: any) {
      notifications.error(e?.message ?? 'Failed to create clip from DVR recording.');
    } finally {
      isCreatingDvrClip = false;
    }
  }

  // ── Live Stream State ───────────────────────────────────────────────────────
  let channels: Stream[] = [];
  let activeStream: Stream | null = null;
  let channelsLoading = true;

  $: if (activeStream?.id) {
    loadDvrRecordings(activeStream.id);
  }

  // ── Clips (shared by both tabs) ─────────────────────────────────────────────
  let clips: Clip[] = [];
  let clipsLoading = true;

  // ── Recorded tab: search + filter ──────────────────────────────────────────
  let searchQuery = '';
  type FilterStatus = 'all' | 'ready' | 'processing' | 'failed';
  let filterStatus: FilterStatus = 'all';

  $: filteredClips = clips
    .filter(c => filterStatus === 'all' || c.status === filterStatus)
    .filter(c => !searchQuery.trim() || c.title.toLowerCase().includes(searchQuery.toLowerCase().trim()));

  $: counts = {
    all:        clips.length,
    ready:      clips.filter(c => c.status === 'ready').length,
    processing: clips.filter(c => c.status === 'processing' || c.status === 'queued').length,
    failed:     clips.filter(c => c.status === 'failed').length,
  };

  // ── Delete confirmation modal state ─────────────────────────────────────────
  let deleteModalOpen = false;
  let pendingDeleteId: string | null = null;
  let streamPollTimer: ReturnType<typeof setInterval> | null = null;

  // ── Clip preview modal (shared) ─────────────────────────────────────────────
  let previewClip: Clip | null = null;
  let previewUrl = '';

  // Trim state (offsets in seconds from clip's start_time)
  let trimInSecs  = 0;
  let trimOutSecs = 30;
  let trimTitle   = '';
  let isTrimming  = false;

  // Aspect ratio multi-select for recorded trim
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

  // ── Ingest credentials ──────────────────────────────────────────────────────
  let showKey = false;
  let stationClock = '';
  let clockTimer: ReturnType<typeof setInterval> | null = null;

  // ── Live uptime counter ──────────────────────────────────────────────────────
  // Tracks how long the current stream has been live (starts when status = 'live')
  let liveStartTime: Date | null = null;
  let liveUptimeSecs = 0;

  function formatUptime(secs: number): string {
    const h = Math.floor(secs / 3600);
    const m = Math.floor((secs % 3600) / 60);
    const s = secs % 60;
    if (h > 0) return `${String(h).padStart(2,'0')}:${String(m).padStart(2,'0')}:${String(s).padStart(2,'0')}`;
    return `${String(m).padStart(2,'0')}:${String(s).padStart(2,'0')}`;
  }

  $: currentStreamKey = activeStream?.ingest_url
    ? activeStream.ingest_url.split('/').pop() || 'test-stream-c9aa0cb8'
    : 'test-stream-c9aa0cb8';

  // Derive liveStartTime from the authoritative server timestamp when available.
  // Falls back to now() only if the API hasn't returned live_started_at yet.
  $: if (activeStream?.status === 'live') {
    const serverTs = activeStream.live_started_at
      ? new Date(activeStream.live_started_at)
      : null;
    // Only update liveStartTime if server gave us a timestamp or we have none yet
    if (serverTs && (!liveStartTime || Math.abs(serverTs.getTime() - (liveStartTime?.getTime() ?? 0)) > 2000)) {
      liveStartTime = serverTs;
    } else if (!liveStartTime) {
      liveStartTime = new Date();
    }
  } else {
    liveStartTime = null;
    liveUptimeSecs = 0;
  }

  // ── Helpers ─────────────────────────────────────────────────────────────────
  function updateStationClock() {
    const now = new Date();
    stationClock = now.toTimeString().split(' ')[0] + ' UTC' + (now.getTimezoneOffset() <= 0 ? '+' : '-') + Math.abs(now.getTimezoneOffset() / 60);
    if (liveStartTime) {
      liveUptimeSecs = Math.floor((now.getTime() - liveStartTime.getTime()) / 1000);
    }
  }

  function getDurationSecs(clip: Clip): number {
    if (!clip.start_time || !clip.end_time) return 15;
    return Math.max(3, Math.floor((new Date(clip.end_time).getTime() - new Date(clip.start_time).getTime()) / 1000));
  }

  function formatDuration(secs: number): string {
    const m = Math.floor(secs / 60);
    const s = secs % 60;
    return `${String(m).padStart(2, '0')}:${String(s).padStart(2, '0')}`;
  }

  function formatDurationFromClip(clip: Clip): string {
    return formatDuration(getDurationSecs(clip));
  }

  function relativeTime(iso: string): string {
    const diff = (Date.now() - new Date(iso).getTime()) / 1000;
    if (diff < 60)    return 'just now';
    if (diff < 3600)  return `${Math.floor(diff / 60)}m ago`;
    if (diff < 86400) return `${Math.floor(diff / 3600)}h ago`;
    return `${Math.floor(diff / 86400)}d ago`;
  }

  async function copyText(txt: string, label: string) {
    try {
      await navigator.clipboard.writeText(txt);
      notifications.success(`Copied ${label} to clipboard`);
    } catch {
      notifications.error('Clipboard access denied. Copy the text manually.');
    }
  }

  // ── Data loaders ────────────────────────────────────────────────────────────
  async function loadStreams(orgId: string) {
    channelsLoading = true;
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
        srt_ingest_url: 'srt://localhost:8890?streamid=live/test-stream-c9aa0cb8',
        playback_url: `${hlsBase}/live/test-stream-c9aa0cb8/index.m3u8`,
        active_media_node_id: 'mediamtx-local-01',
        last_error: null,
        created_at: new Date().toISOString(),
        updated_at: new Date().toISOString(),
      };
    } finally {
      channelsLoading = false;
    }
  }

  async function loadClips(orgId: string) {
    clipsLoading = true;
    try {
      const res = await clipsApi.list(orgId);
      clips = res.data;

      // Automatically trigger 9:16 or 1:1 transcode for ready clips
      for (const clip of clips) {
        if (clip.status === 'ready') {
          const rawPending = localStorage.getItem(`pending_crop_${clip.id}`);
          if (rawPending) {
            localStorage.removeItem(`pending_crop_${clip.id}`);
            let payload: any = { aspect_ratio: rawPending };
            try {
              if (rawPending.startsWith('{')) payload = JSON.parse(rawPending);
            } catch {}
            clipsApi.export(clip.id, payload)
              .then(() => notifications.info(`✂️ Applying ${payload.aspect_ratio || '9:16'} transcode to ${clip.title}...`))
              .catch((err) => console.warn('Dashboard crop export failed', err));
          }
        }
      }
    } catch {
      clips = [];
    } finally {
      clipsLoading = false;
    }
  }

  async function loadStats() {
    statsLoading = true;
    try   { stats = await get_<Stats>('/v1/dashboard/stats'); }
    catch { stats = MOCK_STATS; }
    finally { statsLoading = false; }
  }

  // ── Clip preview ────────────────────────────────────────────────────────────
  async function openPreview(clip: Clip) {
    previewClip = clip;
    previewUrl  = '';
    const dur   = getDurationSecs(clip);
    trimInSecs  = 0;
    trimOutSecs = dur;
    trimTitle   = '';
    if (clip.status === 'ready' && clip.output_key) {
      try {
        const { url } = await clipsApi.download(clip.id);
        previewUrl = url;
      } catch {
        previewUrl = '';
      }
    }
  }

  async function downloadClip(clip: Clip) {
    try {
      const { url } = await clipsApi.download(clip.id);
      const a = document.createElement('a');
      a.href = url;
      a.download = `${clip.title.replace(/[^a-z0-9]/gi, '_')}.mp4`;
      a.click();
    } catch {
      notifications.error('Could not get download URL.');
    }
  }

  function requestDeleteClip(clipId: string) {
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

  // ── Trim & export — one job per selected aspect ratio ───────────────────────
  async function trimAndExport() {
    if (!previewClip || !previewClip.start_time || !$currentOrgId) return;

    const baseMs    = new Date(previewClip.start_time).getTime();
    const startMs   = baseMs + trimInSecs  * 1000;
    const endMs     = baseMs + trimOutSecs * 1000;
    const baseTitle = trimTitle.trim() || `${previewClip.title} · Trim ${formatDuration(trimInSecs)}–${formatDuration(trimOutSecs)}`;
    const aspects   = Array.from(trimAspects) as TrimAspect[];
    const multi     = aspects.length > 1;

    isTrimming = true;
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
      }
      const label = multi ? `${aspects.join(' + ')} versions` : aspects[0];
      notifications.success(`⚡ Trim queued (${label}) — remuxing in ~0.8s`);
      previewClip = null;
      if ($currentOrgId) loadClips($currentOrgId);
    } catch (e: any) {
      notifications.error(e?.message ?? 'Trim failed. The clip may not have stored segments.');
    } finally {
      isTrimming = false;
    }
  }

  // ── SSE: real-time stream status updates ────────────────────────────────────
  // When MediaMTX fires runOnReady/runOnNotReady, the API updates actual_state
  // and publishes a DomainEvent that SSE fans out as stream.live/stream.offline.
  // We update the local stream object in-place so the status badge, player, and
  // cutter all reflect the live state without a full page reload.
  function onStreamLive(event: { data: { stream_id: string } }) {
    channels = channels.map(ch =>
      ch.id === event.data.stream_id ? { ...ch, status: 'live' as const } : ch
    );
    if (activeStream?.id === event.data.stream_id) {
      activeStream = { ...activeStream, status: 'live' as const };
    }
  }

  function onStreamOffline(event: { data: { stream_id: string } }) {
    channels = channels.map(ch =>
      ch.id === event.data.stream_id ? { ...ch, status: 'stopped' as const } : ch
    );
    if (activeStream?.id === event.data.stream_id) {
      activeStream = { ...activeStream, status: 'stopped' as const };
    }
  }

  // ── Lifecycle ───────────────────────────────────────────────────────────────
  let _loadedOrgId: string | null = null;
  onMount(() => {
    updateStationClock();
    clockTimer = setInterval(updateStationClock, 1000);
    loadStats();
    if ($currentOrgId) {
      _loadedOrgId = $currentOrgId;
      loadStreams($currentOrgId);
      loadClips($currentOrgId);
      sse.connect($currentOrgId);
    }
    // Periodic poll fallback — ensures stream flips to 'live' and clips update even if SSE drops
    streamPollTimer = setInterval(() => {
      if ($currentOrgId) {
        loadStreams($currentOrgId);
        loadClips($currentOrgId);
      }
    }, 5000);
    // Listen for real-time stream status changes pushed by the API
    sse.on('stream.live',    onStreamLive as any);
    sse.on('stream.offline', onStreamOffline as any);
  });

  onDestroy(() => {
    if (clockTimer) clearInterval(clockTimer);
    if (streamPollTimer) clearInterval(streamPollTimer);
    sse.off('stream.live',    onStreamLive as any);
    sse.off('stream.offline', onStreamOffline as any);
    sse.disconnect();
  });

  // Only reload when the org actually changes (not on initial mount)
  $: if ($currentOrgId && $currentOrgId !== _loadedOrgId) {
    _loadedOrgId = $currentOrgId;
    loadStreams($currentOrgId);
    loadClips($currentOrgId);
    sse.connect($currentOrgId);
  }

  $: name = $auth.user?.displayName ?? $auth.user?.email?.split('@')[0] ?? 'Broadcaster';
</script>

<svelte:head><title>Studio — ClippingTool</title></svelte:head>
<!-- Close clip preview modal on Escape key press -->
<svelte:window on:keydown={(e) => { if (e.key === 'Escape' && previewClip) previewClip = null; }} />

<div class="flex-1 flex flex-col min-h-0 animate-fade-in">

  <!-- ── Top Status Bar ──────────────────────────────────────────────────────── -->
  <header class="px-6 py-2.5 bg-surface border-b border-border flex items-center justify-between gap-4 flex-wrap select-none shrink-0">
    <div class="flex items-center gap-3">
      {#if activeStream?.status === 'live'}
        <div class="flex items-center gap-1.5 px-2.5 py-1 rounded-full bg-accent/10 border border-accent/30 text-accent font-bold text-[10px] tracking-widest uppercase">
          <span class="w-2 h-2 rounded-full bg-accent animate-pulse"></span>
          ON AIR
        </div>
        {#if liveUptimeSecs > 0}
          <span class="font-mono text-[11px] text-status-live font-semibold tabular-nums" title="Live uptime">
            {formatUptime(liveUptimeSecs)}
          </span>
        {/if}
      {:else}
        <div class="flex items-center gap-1.5 px-2.5 py-1 rounded-full bg-surface-elevated border border-border text-text-muted font-semibold text-[10px] tracking-widest uppercase">
          <span class="w-2 h-2 rounded-full bg-status-offline"></span>
          STANDBY
        </div>
      {/if}

      <div class="h-3.5 w-px bg-border"></div>
      <span class="text-sm font-medium text-text-primary truncate max-w-xs">{activeStream?.name ?? 'Live Studio'}</span>

      {#if channels.length > 1}
        <select
          class="input w-auto py-1 px-2.5 text-xs"
          on:change={(e) => {
            const id = (e.target as HTMLSelectElement).value;
            activeStream = channels.find(c => c.id === id) ?? activeStream;
          }}
        >
          {#each channels as ch}
            <option value={ch.id} selected={ch.id === activeStream?.id}>
              {ch.name}{ch.status === 'live' ? ' · LIVE' : ''}
            </option>
          {/each}
        </select>
      {/if}
    </div>

    <span class="font-mono text-xs text-text-muted tabular-nums">{stationClock}</span>
  </header>

  <!-- ── Tab bar ──────────────────────────────────────────────────────────────── -->
  <div class="px-6 shrink-0 mt-4">
    <div class="max-w-[1680px] mx-auto">
      <div class="flex items-end gap-0 border-b border-border">
        <button
          on:click={() => (activeTab = 'live')}
          class="relative px-5 py-2.5 text-sm font-semibold transition-colors focus-visible:outline-none
                 {activeTab === 'live'
                   ? 'text-text-primary after:absolute after:bottom-0 after:inset-x-0 after:h-0.5 after:bg-accent'
                   : 'text-text-muted hover:text-text-secondary'}"
        >
          <span class="flex items-center gap-2">
            <!-- live indicator dot -->
            {#if activeStream?.status === 'live'}
              <span class="w-1.5 h-1.5 rounded-full bg-accent animate-pulse shrink-0"></span>
            {:else}
              <span class="w-1.5 h-1.5 rounded-full bg-status-offline shrink-0"></span>
            {/if}
            Live Clipping
          </span>
        </button>

        <button
          on:click={() => (activeTab = 'recorded')}
          class="relative px-5 py-2.5 text-sm font-semibold transition-colors focus-visible:outline-none
                 {activeTab === 'recorded'
                   ? 'text-text-primary after:absolute after:bottom-0 after:inset-x-0 after:h-0.5 after:bg-accent'
                   : 'text-text-muted hover:text-text-secondary'}"
        >
          <span class="flex items-center gap-2">
            Recorded Clipping
            {#if clips.length > 0}
              <span class="tag-neutral text-[10px] font-mono py-0">{clips.length}</span>
            {/if}
          </span>
        </button>
      </div>
    </div>
  </div>

  <!-- ── Tab content ──────────────────────────────────────────────────────────── -->
  <div class="flex-1 overflow-auto">
    <div class="max-w-[1680px] w-full mx-auto px-6 pt-5 pb-12">

      <!-- ═══════════════════════════════════════════════════════════════════════ -->
      <!-- TAB: LIVE CLIPPING                                                     -->
      <!-- ═══════════════════════════════════════════════════════════════════════ -->
      {#if activeTab === 'live'}
        <div class="space-y-5 animate-fade-in">
          <!-- Monitor + Cutting Suite -->
          <section class="grid grid-cols-1 lg:grid-cols-12 gap-5 items-start">

            <!-- Monitor -->
            <div class="lg:col-span-7">
              <LivePlayer
                streamKey={currentStreamKey}
                streamTitle={activeStream?.name ?? 'Program Master'}
                autoplay={true}
                muted={true}
              />
            </div>

            <!-- Cutting Suite -->
            <div class="lg:col-span-5">
              {#if activeStream}
                <LiveCutter
                  stream={activeStream}
                  onClipCreated={() => {
                    if ($currentOrgId) loadClips($currentOrgId);
                    loadStats();
                  }}
                />
              {:else if channelsLoading}
                <div class="card p-6 flex items-center justify-center h-32">
                  <div class="w-5 h-5 rounded-full border-2 border-accent border-t-transparent animate-spin"></div>
                </div>
              {:else}
                <div class="empty-state">
                  <p class="text-sm text-text-secondary">No stream selected.</p>
                </div>
              {/if}
            </div>
          </section>

          <!-- Recent clips (compact row) -->
          {#if clips.length > 0}
            <div class="flex flex-col gap-3 pt-4 border-t border-border/60">
              <div class="flex items-center justify-between">
                <span class="section-label mb-0">Recent clips ({clips.slice(0,8).length})</span>
                <button on:click={() => (activeTab = 'recorded')} class="text-xs text-accent hover:text-accent-hover font-medium transition-colors">
                  See all →
                </button>
              </div>
              <div class="grid grid-cols-2 sm:grid-cols-4 lg:grid-cols-8 gap-2">
                {#each clips.slice(0, 8) as clip (clip.id)}
                  <div
                    role="button"
                    tabindex="0"
                    on:click={() => openPreview(clip)}
                    on:keydown={(e) => { if (e.key === 'Enter' || e.key === ' ') { e.preventDefault(); openPreview(clip); } }}
                    class="card-hover cursor-pointer overflow-hidden"
                  >
                    <div class="aspect-video relative bg-surface-elevated flex items-center justify-center overflow-hidden">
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
                        <div class="relative z-10 flex items-center justify-center">
                          <div class="w-3 h-3 rounded-full border border-status-processing border-t-transparent animate-spin"></div>
                        </div>
                      {:else if clip.status === 'failed'}
                        <div class="absolute inset-0 bg-status-error/5 flex items-center justify-center">
                          <svg class="w-4 h-4 text-status-error" fill="none" viewBox="0 0 24 24" stroke="currentColor">
                            <path stroke-linecap="round" stroke-linejoin="round" stroke-width="2" d="M12 9v2m0 4h.01M21 12a9 9 0 11-18 0 9 9 0 0118 0z"/>
                          </svg>
                        </div>
                      {/if}
                      <span class="absolute bottom-1 right-1 font-mono text-[9px] bg-black/80 text-text-primary px-1 py-0.5 rounded z-10">
                        {formatDurationFromClip(clip)}
                      </span>
                    </div>
                    <p class="px-1.5 py-1 text-[10px] text-text-muted truncate">{clip.title}</p>
                  </div>
                {/each}
              </div>
            </div>
          {/if}
        </div>

      <!-- ═══════════════════════════════════════════════════════════════════════ -->
      <!-- TAB: RECORDED CLIPPING                                                 -->
      <!-- ═══════════════════════════════════════════════════════════════════════ -->
      {:else}
        <div class="space-y-6 animate-fade-in">

          <!-- Monitor + Recorded Clipper Suite -->
          <section class="grid grid-cols-1 lg:grid-cols-12 gap-5 items-start">

            <!-- Video Display Monitor -->
            <div class="lg:col-span-7 space-y-3">
              <div class="rounded-xl overflow-hidden border border-border bg-background shadow-card">
                <LivePlayer
                  streamKey={currentStreamKey}
                  streamTitle={activeStream?.name ? `${activeStream.name} (DVR Recorded Monitor)` : 'DVR Program Master'}
                  autoplay={true}
                  muted={true}
                />
              </div>

              <!-- DVR Engine status badge & quick stats -->
              <div class="flex items-center justify-between px-3.5 py-2.5 bg-surface/80 border border-border/80 rounded-lg text-xs flex-wrap gap-2">
                <div class="flex items-center gap-2">
                  <span class="w-2 h-2 rounded-full bg-accent animate-pulse"></span>
                  <span class="font-semibold text-text-primary">Continuous DVR Engine</span>
                  <span class="text-text-muted">·</span>
                  <span class="text-text-muted font-mono">{dvrSegments.length} Indexed Segments</span>
                  <span class="text-text-muted">·</span>
                  <span class="tag tag-purple text-[10px] py-0 font-mono">{dvrSessions.length} Broadcast Sessions</span>
                </div>
                <a href="/recordings" class="text-xs text-accent hover:text-accent-hover font-semibold transition-colors flex items-center gap-1">
                  Full Archive →
                </a>
              </div>
            </div>

            <!-- Recorded Clipper Controls -->
            <div class="lg:col-span-5">
              <div class="card p-5 space-y-5 border border-border shadow-card bg-surface">
                <!-- Header -->
                <div class="flex items-center justify-between pb-3 border-b border-border">
                  <div>
                    <span class="text-[10px] font-bold uppercase tracking-wider text-accent">DVR Timeline Clipper</span>
                    <h3 class="text-sm font-semibold text-text-primary mt-0.5">
                      {activeDvrSession ? formatFullDate(activeDvrSession.startTime) : 'Select Broadcast Session'}
                    </h3>
                  </div>
                  {#if activeDvrSession}
                    <span class="text-xs font-mono font-bold text-accent bg-accent/10 px-2 py-0.5 rounded border border-accent/20">
                      ✂️ {formatDuration(dvrOutSecs - dvrInSecs)}
                    </span>
                  {/if}
                </div>

                <!-- Session Selector -->
                <div class="space-y-1.5">
                  <div class="flex items-center justify-between text-xs">
                    <label for="dvr-session-select" class="text-text-secondary font-medium">Broadcast Session:</label>
                    <span class="text-text-muted text-[11px] font-mono">{dvrSessions.length} available</span>
                  </div>
                  {#if dvrLoading}
                    <div class="py-3 text-center text-xs text-text-muted flex items-center justify-center gap-2">
                      <div class="w-3.5 h-3.5 rounded-full border border-accent border-t-transparent animate-spin"></div>
                      <span>Loading DVR recordings…</span>
                    </div>
                  {:else if dvrSessions.length === 0}
                    <div class="p-3 bg-surface-elevated rounded-lg text-center text-xs text-text-muted">
                      No DVR recordings indexed yet for this channel.
                    </div>
                  {:else}
                    <select
                      id="dvr-session-select"
                      class="input w-full py-1.5 px-3 text-xs bg-surface-elevated font-mono"
                      on:change={(e) => {
                        const sess = dvrSessions.find(s => s.id === (e.target as HTMLSelectElement).value);
                        if (sess) selectDvrSession(sess);
                      }}
                    >
                      {#each dvrSessions as sess}
                        <option value={sess.id} selected={sess.id === activeDvrSession?.id}>
                          {formatFullDate(sess.startTime)} ({formatDuration(sess.durationSecs)} · {sess.segmentCount} segs)
                        </option>
                      {/each}
                    </select>
                  {/if}
                </div>

                {#if activeDvrSession}
                  <!-- Visual Scrubber & Timeline Bar -->
                  <div class="space-y-3 bg-background/60 p-3.5 rounded-lg border border-border">
                    <div class="flex items-center justify-between text-[11px] font-mono text-text-muted">
                      <span>IN: {formatDuration(dvrInSecs)}</span>
                      <span class="text-accent font-bold text-xs">Range: {formatDuration(dvrOutSecs - dvrInSecs)}</span>
                      <span>OUT: {formatDuration(dvrOutSecs)} / {formatDuration(activeDvrSession.durationSecs)}</span>
                    </div>

                    <!-- Range Bar Track -->
                    <div class="relative w-full h-7 bg-surface rounded overflow-hidden border border-border">
                      <div
                        class="absolute top-0 bottom-0 bg-accent/30 border-l-2 border-r-2 border-accent transition-all"
                        style="left: {(dvrInSecs / activeDvrSession.durationSecs) * 100}%; width: {((dvrOutSecs - dvrInSecs) / activeDvrSession.durationSecs) * 100}%;"
                      >
                        <div class="w-full h-full flex items-center justify-center text-[10px] font-mono text-accent-light font-bold truncate px-1">
                          ✂️ {formatDuration(dvrOutSecs - dvrInSecs)}
                        </div>
                      </div>
                    </div>

                    <!-- Dual Sliders: IN & OUT -->
                    <div class="space-y-2.5 pt-1">
                      <div class="space-y-1">
                        <div class="flex justify-between text-[11px]">
                          <span class="text-text-muted font-mono">[IN] Start: <strong class="text-text-primary">{formatDuration(dvrInSecs)}</strong></span>
                          <div class="flex gap-1">
                            <button class="btn-ghost text-[10px] px-1 py-0.5" on:click={() => setDvrIn(dvrInSecs - 10)}>-10s</button>
                            <button class="btn-ghost text-[10px] px-1 py-0.5" on:click={() => setDvrIn(dvrInSecs - 1)}>-1s</button>
                            <button class="btn-ghost text-[10px] px-1 py-0.5" on:click={() => setDvrIn(dvrInSecs + 1)}>+1s</button>
                            <button class="btn-ghost text-[10px] px-1 py-0.5" on:click={() => setDvrIn(dvrInSecs + 10)}>+10s</button>
                          </div>
                        </div>
                        <input
                          type="range"
                          min="0"
                          max={activeDvrSession.durationSecs}
                          step="1"
                          bind:value={dvrInSecs}
                          on:input={() => setDvrIn(dvrInSecs)}
                          class="w-full accent-accent cursor-pointer h-1.5"
                        />
                      </div>

                      <div class="space-y-1">
                        <div class="flex justify-between text-[11px]">
                          <span class="text-text-muted font-mono">[OUT] End: <strong class="text-text-primary">{formatDuration(dvrOutSecs)}</strong></span>
                          <div class="flex gap-1">
                            <button class="btn-ghost text-[10px] px-1 py-0.5" on:click={() => setDvrOut(dvrOutSecs - 10)}>-10s</button>
                            <button class="btn-ghost text-[10px] px-1 py-0.5" on:click={() => setDvrOut(dvrOutSecs - 1)}>-1s</button>
                            <button class="btn-ghost text-[10px] px-1 py-0.5" on:click={() => setDvrOut(dvrOutSecs + 1)}>+1s</button>
                            <button class="btn-ghost text-[10px] px-1 py-0.5" on:click={() => setDvrOut(dvrOutSecs + 10)}>+10s</button>
                          </div>
                        </div>
                        <input
                          type="range"
                          min="0"
                          max={activeDvrSession.durationSecs}
                          step="1"
                          bind:value={dvrOutSecs}
                          on:input={() => setDvrOut(dvrOutSecs)}
                          class="w-full accent-accent cursor-pointer h-1.5"
                        />
                      </div>
                    </div>

                    <!-- Quick Range Presets -->
                    <div class="flex items-center gap-1.5 flex-wrap pt-1">
                      <span class="text-[10px] text-text-muted uppercase font-bold tracking-wider mr-1">Presets:</span>
                      {#each [15, 30, 60, 120, 300] as s}
                        <button
                          class="btn-secondary text-[10px] px-2 py-0.5 rounded font-mono hover:border-accent hover:text-accent transition-colors"
                          on:click={() => setDvrPreset(s)}
                        >
                          {s < 60 ? `${s}s` : `${s / 60}m`}
                        </button>
                      {/each}
                      <button
                        class="btn-secondary text-[10px] px-2 py-0.5 rounded font-mono hover:border-accent hover:text-accent transition-colors"
                        on:click={() => { dvrInSecs = 0; dvrOutSecs = activeDvrSession?.durationSecs ?? 0; }}
                      >
                        Full Session
                      </button>
                    </div>
                  </div>

                  <!-- Aspect Ratio Selector -->
                  <div class="space-y-1.5">
                    <span class="text-[11px] font-medium text-text-secondary">Export Aspect Ratio:</span>
                    <div class="grid grid-cols-3 gap-2">
                      {#each ([['16:9', 'Landscape (16:9)'], ['9:16', 'Portrait / Shorts (9:16)'], ['1:1', 'Square (1:1)']] as const) as [aspect, label]}
                        <button
                          type="button"
                          on:click={() => (dvrAspect = aspect)}
                          class="p-2 rounded-lg border text-center transition-all text-xs font-semibold {dvrAspect === aspect ? 'bg-accent/15 border-accent text-accent shadow-sm' : 'bg-surface-elevated border-border text-text-muted hover:text-text-primary'}"
                        >
                          {aspect}
                        </button>
                      {/each}
                    </div>
                  </div>

                  <!-- Title Input -->
                  <div class="space-y-1">
                    <label for="dvr-clip-title" class="text-[11px] font-medium text-text-secondary">Clip Title:</label>
                    <input
                      id="dvr-clip-title"
                      type="text"
                      bind:value={dvrTitle}
                      placeholder="Title for generated clip…"
                      class="input w-full py-1.5 px-3 text-xs"
                    />
                  </div>

                  <!-- Cut Button -->
                  <button
                    on:click={createClipFromDVR}
                    disabled={isCreatingDvrClip}
                    class="btn-primary w-full py-2.5 text-xs font-bold flex items-center justify-center gap-2 shadow-lg disabled:opacity-50"
                  >
                    {#if isCreatingDvrClip}
                      <div class="w-3.5 h-3.5 rounded-full border-2 border-white border-t-transparent animate-spin"></div>
                      <span>Extracting DVR Segment…</span>
                    {:else}
                      <svg class="w-4 h-4" fill="none" viewBox="0 0 24 24" stroke="currentColor">
                        <path stroke-linecap="round" stroke-linejoin="round" stroke-width="2" d="M14.121 14.121L19 19m-7-7l7-7m-7 7l-2.879 2.879M12 12L9.121 9.121m0 5.758a3 3 0 10-4.243 4.243 3 3 0 004.243-4.243zm0-5.758a3 3 0 10-4.243-4.243 3 3 0 004.243 4.243z"/>
                      </svg>
                      <span>Cut DVR Clip ({formatDuration(dvrOutSecs - dvrInSecs)})</span>
                    {/if}
                  </button>
                {/if}
              </div>
            </div>
          </section>

          <!-- Bottom: Recorded Library & Generated Clips Grid -->
          <div class="pt-6 border-t border-border/70 space-y-4">
            <div class="flex items-center justify-between gap-4 flex-wrap">
              <div>
                <h3 class="text-sm font-semibold text-text-primary">Recorded Library & Generated Clips</h3>
                <p class="text-xs text-text-muted mt-0.5">All ready and processing clips from this organization</p>
              </div>

              <!-- Search + filter bar -->
              <div class="flex items-center gap-3 flex-wrap">
                <div class="relative w-56">
                  <input type="text" bind:value={searchQuery} placeholder="Search by title…" class="input pl-8 py-1.5 text-xs" />
                  <svg class="w-3.5 h-3.5 text-text-muted absolute left-2.5 top-2" fill="none" viewBox="0 0 24 24" stroke="currentColor">
                    <path stroke-linecap="round" stroke-linejoin="round" stroke-width="2" d="M21 21l-6-6m2-5a7 7 0 11-14 0 7 7 0 0114 0z"/>
                  </svg>
                </div>
                <div class="flex items-center gap-1.5">
                  {#each ([['all','All'], ['ready','Ready'], ['processing','Processing'], ['failed','Failed']] as const) as [val, label]}
                    <button
                      on:click={() => (filterStatus = val)}
                      class="px-2.5 py-1 rounded-full text-xs font-medium transition-colors {filterStatus === val ? 'bg-surface-elevated border border-border-strong text-text-primary' : 'text-text-muted hover:text-text-secondary'}"
                    >
                      {label} ({counts[val]})
                    </button>
                  {/each}
                </div>
                <a href="/clips" class="text-xs text-accent hover:text-accent-hover font-semibold transition-colors">Full library →</a>
              </div>
            </div>

            <!-- Clips Grid -->
            {#if clipsLoading}
              <div class="py-16 flex items-center justify-center gap-2 text-text-muted">
                <div class="w-4 h-4 rounded-full border-2 border-border-strong border-t-accent animate-spin"></div>
                <span class="text-xs">Loading clips…</span>
              </div>
            {:else if filteredClips.length === 0}
              <div class="empty-state">
                <svg class="w-8 h-8 text-text-muted mb-3" fill="none" viewBox="0 0 24 24" stroke="currentColor">
                  <path stroke-linecap="round" stroke-linejoin="round" stroke-width="1.5" d="M14.121 14.121L19 19m-7-7l7-7m-7 7l-2.879 2.879M12 12L9.121 9.121m0 5.758a3 3 0 10-4.243 4.243 3 3 0 004.243-4.243zm0-5.758a3 3 0 10-4.243-4.243 3 3 0 004.243 4.243z"/>
                </svg>
                <p class="text-sm text-text-secondary mb-3">
                  {filterStatus !== 'all' ? 'No clips match this filter.' : 'No clips created yet.'}
                </p>
                {#if filterStatus !== 'all'}
                  <button on:click={() => (filterStatus = 'all')} class="btn-secondary btn-sm">Clear filter</button>
                {/if}
              </div>
            {:else}
              <div class="grid grid-cols-1 sm:grid-cols-2 md:grid-cols-3 lg:grid-cols-4 xl:grid-cols-5 gap-3">
                {#each filteredClips as clip (clip.id)}
                  <div
                    role="button"
                    tabindex="0"
                    on:click={() => openPreview(clip)}
                    on:keydown={(e) => { if (e.key === 'Enter' || e.key === ' ') { e.preventDefault(); openPreview(clip); } }}
                    class="group card-hover overflow-hidden cursor-pointer flex flex-col"
                    aria-label="Open clip: {clip.title}"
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
                        <div class="w-full h-full bg-gradient-to-br from-surface-elevated via-surface to-background flex flex-col items-center justify-center p-2 text-center">
                          <div class="w-8 h-8 rounded-full bg-accent/20 text-accent flex items-center justify-center mb-1">
                            <svg class="w-4 h-4 ml-0.5" fill="currentColor" viewBox="0 0 24 24"><path d="M8 5v14l11-7z"/></svg>
                          </div>
                          <span class="text-[10px] font-semibold text-text-primary truncate max-w-full px-1">{clip.title}</span>
                        </div>
                      {:else if clip.status === 'processing' || clip.status === 'queued'}
                        <div class="absolute inset-0 bg-gradient-to-r from-surface via-surface-elevated to-surface animate-pulse"></div>
                        <div class="relative flex flex-col items-center gap-1 z-10">
                          <div class="w-4 h-4 rounded-full border-2 border-status-processing border-t-transparent animate-spin"></div>
                          <span class="text-[9px] font-semibold text-status-processing capitalize">{clip.status}…</span>
                        </div>
                      {:else if clip.status === 'failed'}
                        <div class="absolute inset-0 bg-status-error/5"></div>
                        <div class="relative flex flex-col items-center gap-1 z-10">
                          <svg class="w-4 h-4 text-status-error" fill="none" viewBox="0 0 24 24" stroke="currentColor">
                            <path stroke-linecap="round" stroke-linejoin="round" stroke-width="2" d="M12 9v2m0 4h.01m-6.938 4h13.856c1.54 0 2.502-1.667 1.732-3L13.732 4c-.77-1.333-2.694-1.333-3.464 0L3.34 16c-.77 1.333.192 3 1.732 3z"/>
                          </svg>
                          <span class="text-[9px] font-semibold text-status-error">Failed</span>
                        </div>
                      {/if}
                      <!-- Status badge (ready only) -->
                      {#if clip.status === 'ready'}
                        <span class="absolute top-1.5 left-1.5 tag tag-green text-[9px] z-10">{clip.status}</span>
                      {/if}
                      <!-- Duration -->
                      <span class="absolute bottom-1.5 right-1.5 font-mono text-[9px] bg-black/80 text-text-primary px-1.5 py-0.5 rounded z-10">
                        {formatDurationFromClip(clip)}
                      </span>
                      <!-- Trim hint on hover (ready only) -->
                      {#if clip.status === 'ready'}
                        <div class="absolute inset-0 bg-black/50 opacity-0 group-hover:opacity-100 flex flex-col items-center justify-center gap-1 transition-opacity z-20">
                          <div class="w-8 h-8 rounded-full bg-accent flex items-center justify-center shadow-lg">
                            <svg class="w-4 h-4 text-white" fill="none" viewBox="0 0 24 24" stroke="currentColor">
                              <path stroke-linecap="round" stroke-linejoin="round" stroke-width="2" d="M14.121 14.121L19 19m-7-7l7-7m-7 7l-2.879 2.879M12 12L9.121 9.121m0 5.758a3 3 0 10-4.243 4.243 3 3 0 004.243-4.243zm0-5.758a3 3 0 10-4.243-4.243 3 3 0 004.243 4.243z"/>
                            </svg>
                          </div>
                          <span class="text-white text-[10px] font-semibold">Preview &amp; Trim</span>
                        </div>
                      {/if}
                    </div>

                    <!-- Card body -->
                    <div class="p-2.5 flex flex-col gap-1.5 flex-1">
                      <h4 class="text-[11px] font-semibold text-text-primary truncate leading-snug" title={clip.title}>{clip.title}</h4>
                      <div class="flex items-center justify-between mt-auto pt-1 border-t border-border/40">
                        <span class="text-[10px] text-text-muted">{relativeTime(clip.created_at)}</span>
                        <button
                          on:click|stopPropagation={() => downloadClip(clip)}
                          title="Download MP4"
                          class="p-1 rounded text-text-muted hover:text-text-primary hover:bg-surface-hover transition-colors"
                          aria-label="Download"
                        >
                          <svg class="w-3 h-3" fill="none" viewBox="0 0 24 24" stroke="currentColor">
                            <path stroke-linecap="round" stroke-linejoin="round" stroke-width="2" d="M4 16v1a3 3 0 003 3h10a3 3 0 003-3v-1m-4-4l-4 4m0 0l-4-4m4 4V4"/>
                          </svg>
                        </button>
                      </div>
                    </div>
                  </div>
                {/each}
              </div>
            {/if}
          </div>
        </div>
      {/if}

    </div>
  </div>
</div>

<!-- ── Clip Preview + Trim Modal ──────────────────────────────────────────── -->
{#if previewClip}
  <div
    class="fixed inset-0 z-50 bg-black/80 backdrop-blur-sm flex items-center justify-center p-4 animate-fade-in"
    role="dialog"
    aria-modal="true"
    aria-label="Clip preview"
    tabindex="-1"
    on:click|self={() => (previewClip = null)}
    on:keydown={(e) => { if (e.key === 'Escape') previewClip = null; }}
  >
    <div class="card w-full max-w-4xl overflow-hidden flex flex-col shadow-card-hover max-h-[90vh]">

      <!-- Header -->
      <div class="px-5 py-4 border-b border-border flex items-center justify-between gap-4 shrink-0">
        <div class="min-w-0">
          <h2 class="text-sm font-semibold text-text-primary truncate">{previewClip.title}</h2>
          <p class="text-xs text-text-muted font-mono mt-0.5">{formatDurationFromClip(previewClip)} · {previewClip.id}</p>
        </div>
        <button on:click={() => (previewClip = null)} class="btn-ghost btn-icon shrink-0" aria-label="Close">
          <svg class="w-4 h-4" fill="none" viewBox="0 0 24 24" stroke="currentColor">
            <path stroke-linecap="round" stroke-linejoin="round" stroke-width="2" d="M6 18L18 6M6 6l12 12"/>
          </svg>
        </button>
      </div>

      <!-- Video -->
      <div class="aspect-video bg-background flex items-center justify-center shrink-0">
        {#if previewUrl}
          <!-- svelte-ignore a11y_media_has_caption -->
          <video src={previewUrl} controls autoplay class="w-full h-full object-contain"></video>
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

      <!-- Trim & Export panel -->
      {#if previewClip.start_time && previewClip.source_stream_id}
        <div class="px-5 py-4 border-t border-border bg-surface-elevated overflow-y-auto">
          <div class="flex items-center gap-2 mb-3">
            <svg class="w-4 h-4 text-accent shrink-0" fill="none" viewBox="0 0 24 24" stroke="currentColor">
              <path stroke-linecap="round" stroke-linejoin="round" stroke-width="2" d="M14.121 14.121L19 19m-7-7l7-7m-7 7l-2.879 2.879M12 12L9.121 9.121m0 5.758a3 3 0 10-4.243 4.243 3 3 0 004.243-4.243zm0-5.758a3 3 0 10-4.243-4.243 3 3 0 004.243 4.243z"/>
            </svg>
            <span class="text-sm font-semibold text-text-primary">Trim &amp; Export</span>
            <span class="text-[11px] text-text-muted">— create a new clip from a sub-range of this recording</span>
          </div>

          <div class="flex flex-col gap-3">
            <!-- IN/OUT readout -->
            <div class="flex items-center justify-between text-[11px] font-mono">
              <span class="text-text-muted">IN <span class="text-text-primary font-bold">{formatDuration(trimInSecs)}</span></span>
              <span class="text-accent font-bold">{formatDuration(trimDuration)} selected</span>
              <span class="text-text-muted">OUT <span class="text-text-primary font-bold">{formatDuration(trimOutSecs)}</span></span>
            </div>

            <!-- Visual bar -->
            <div class="relative h-7 bg-background rounded border border-border overflow-hidden">
              <div
                class="absolute top-0 bottom-0 bg-accent/15 border-x-2 border-accent/70 pointer-events-none"
                style="left:{(trimInSecs / clipDurationSecs) * 100}%; right:{100 - (trimOutSecs / clipDurationSecs) * 100}%"
              ></div>
            </div>

            <!-- IN and OUT sliders -->
            <div class="grid grid-cols-2 gap-3">
              <div class="flex flex-col gap-1">
                <label for="trim-in-dash" class="text-[10px] text-text-muted font-mono">← IN point</label>
                <input id="trim-in-dash" type="range" min="0" max={clipDurationSecs - 1} bind:value={trimInSecs}
                  on:input={() => { if (trimInSecs >= trimOutSecs) trimOutSecs = Math.min(clipDurationSecs, trimInSecs + 1); }}
                  class="w-full accent-accent cursor-pointer" />
              </div>
              <div class="flex flex-col gap-1">
                <label for="trim-out-dash" class="text-[10px] text-text-muted font-mono">OUT point →</label>
                <input id="trim-out-dash" type="range" min="1" max={clipDurationSecs} bind:value={trimOutSecs}
                  on:input={() => { if (trimOutSecs <= trimInSecs) trimInSecs = Math.max(0, trimOutSecs - 1); }}
                  class="w-full accent-accent cursor-pointer" />
              </div>
            </div>

            <!-- Quick presets -->
            <div class="flex items-center gap-2 flex-wrap">
              <span class="text-[10px] text-text-muted">Quick:</span>
              {#each [15, 30, 60] as secs}
                <button on:click={() => { trimInSecs = 0; trimOutSecs = Math.min(clipDurationSecs, secs); }}
                  class="px-2 py-0.5 rounded text-[10px] font-mono bg-surface hover:bg-surface-hover text-text-secondary border border-border transition-colors">First {secs}s</button>
              {/each}
              <button on:click={() => { trimInSecs = Math.max(0, clipDurationSecs - 30); trimOutSecs = clipDurationSecs; }}
                class="px-2 py-0.5 rounded text-[10px] font-mono bg-surface hover:bg-surface-hover text-text-secondary border border-border transition-colors">Last 30s</button>
              <button on:click={() => { trimInSecs = 0; trimOutSecs = clipDurationSecs; }}
                class="px-2 py-0.5 rounded text-[10px] font-mono bg-surface hover:bg-surface-hover text-text-secondary border border-border transition-colors">Full clip</button>
            </div>

            <!-- Aspect ratio tiles -->
            <div class="flex flex-col gap-1.5">
              <span class="text-[10px] text-text-muted font-mono">Output aspect ratio (multi-select)</span>
              <div class="flex items-center gap-2">
                {#each ([['16:9', 16, 9], ['9:16', 9, 16], ['1:1', 1, 1]] as const) as [ratio, w, h]}
                  {@const active = trimAspects.has(ratio)}
                  <button
                    on:click={() => toggleTrimAspect(ratio)}
                    title="{ratio} — {ratio === '16:9' ? 'Landscape / widescreen' : ratio === '9:16' ? 'Portrait / vertical short' : 'Square / Instagram'}"
                    class="relative flex flex-col items-center gap-1 p-1.5 rounded border transition-all select-none
                      {active ? 'border-accent bg-accent/10 text-accent' : 'border-border bg-surface text-text-muted hover:border-border-strong hover:text-text-secondary'}"
                  >
                    <svg width={ratio === '9:16' ? 14 : 22} height={ratio === '9:16' ? 22 : ratio === '1:1' ? 16 : 14} viewBox="0 0 {w*10} {h*10}" fill="none" xmlns="http://www.w3.org/2000/svg">
                      <rect x="0.5" y="0.5" width="{w*10 - 1}" height="{h*10 - 1}" rx="1.5"
                        stroke="currentColor" stroke-width="2"
                        fill={active ? 'currentColor' : 'none'} fill-opacity={active ? '0.15' : '0'}
                      />
                    </svg>
                    <span class="text-[9px] font-mono font-bold leading-none">{ratio}</span>
                    {#if active}
                      <span class="absolute -top-1 -right-1 w-3 h-3 rounded-full bg-accent flex items-center justify-center">
                        <svg class="w-2 h-2 text-white" fill="currentColor" viewBox="0 0 12 12">
                          <path d="M10 3L5 8.5 2 5.5" stroke="white" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round" fill="none"/>
                        </svg>
                      </span>
                    {/if}
                  </button>
                {/each}
              </div>
            </div>

            <!-- Title + Export -->
            <div class="flex items-center gap-3 pt-1">
              <input type="text" bind:value={trimTitle} placeholder="New clip title (optional)" class="input text-xs flex-1" />
              <button on:click={trimAndExport} disabled={isTrimming || trimDuration < 1} class="btn-primary flex items-center gap-1.5 shrink-0 whitespace-nowrap">
                {#if isTrimming}
                  <div class="w-3.5 h-3.5 rounded-full border-2 border-white border-t-transparent animate-spin"></div>
                  Trimming…
                {:else}
                  <svg class="w-3.5 h-3.5" fill="none" viewBox="0 0 24 24" stroke="currentColor">
                    <path stroke-linecap="round" stroke-linejoin="round" stroke-width="2.5" d="M14.121 14.121L19 19m-7-7l7-7m-7 7l-2.879 2.879M12 12L9.121 9.121m0 5.758a3 3 0 10-4.243 4.243 3 3 0 004.243-4.243zm0-5.758a3 3 0 10-4.243-4.243 3 3 0 004.243 4.243z"/>
                  </svg>
                  Export {formatDuration(trimDuration)} · {Array.from(trimAspects).join('+')}
                {/if}
              </button>
            </div>
          </div>
        </div>
      {:else}
        <div class="px-5 py-3 border-t border-border bg-surface-elevated shrink-0">
          <p class="text-[11px] text-text-muted">
            Trim unavailable — clip has no recorded segment timestamps{previewClip.source_stream_id ? '' : ' or source stream link'}.
          </p>
        </div>
      {/if}

      <!-- Footer -->
      <div class="px-5 py-3 border-t border-border flex items-center justify-between text-xs shrink-0">
        <span class="text-text-muted font-mono">H.264 / AAC · Master Quality</span>
        <div class="flex items-center gap-2">
          <button on:click={() => previewClip && copyText(previewUrl, 'Video link')} class="btn-secondary btn-sm">Copy link</button>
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
