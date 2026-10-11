<script lang="ts">
  import { onMount } from 'svelte';
  import { goto } from '$app/navigation';
  import { currentOrgId } from '$lib/stores/organization';
  import { notifications } from '$lib/stores/notifications';
  import { streamsApi, type Stream } from '$lib/api/streams';
  import { clipsApi } from '$lib/api/clips';
  import { recordingsApi, type RecordingSegment } from '$lib/api/recordings';
  import LivePlayer from '$lib/components/player/LivePlayer.svelte';

  // ── Types ───────────────────────────────────────────────────────────────────
  interface RecordingSession {
    id: string;
    startTime: Date;
    endTime: Date;
    durationSecs: number;
    segmentCount: number;
    totalBytes: number;
    segments: RecordingSegment[];
  }

  type AspectRatio = '16:9' | '9:16' | '1:1';

  // ── State ───────────────────────────────────────────────────────────────────
  let streams: Stream[] = [];
  let selectedStreamId: string = '';
  let loadingStreams = true;

  let segments: RecordingSegment[] = [];
  let sessions: RecordingSession[] = [];
  let loadingRecordings = false;
  let activeSession: RecordingSession | null = null;

  // Clipper Controls State
  let inPointSecs = 0;
  let outPointSecs = 30;
  let clipTitle = '';
  let selectedAspect: AspectRatio = '16:9';
  let isCreatingClip = false;

  $: selectedStream = streams.find(s => s.id === selectedStreamId);
  $: currentStreamKey = selectedStream?.ingest_url
    ? selectedStream.ingest_url.split('/').pop() || 'test-stream-c9aa0cb8'
    : 'test-stream-c9aa0cb8';

  // ── Helpers ─────────────────────────────────────────────────────────────────
  function formatDuration(secs: number): string {
    const s = Math.max(0, Math.floor(secs));
    const hours = Math.floor(s / 3600);
    const mins = Math.floor((s % 3600) / 60);
    const remSecs = s % 60;
    if (hours > 0) {
      return `${hours}h ${mins.toString().padStart(2, '0')}m ${remSecs.toString().padStart(2, '0')}s`;
    }
    return `${mins.toString().padStart(2, '0')}:${remSecs.toString().padStart(2, '0')}`;
  }

  function formatTimestamp(d: Date): string {
    return d.toLocaleTimeString([], { hour: '2-digit', minute: '2-digit', second: '2-digit' });
  }

  function formatFullDate(d: Date): string {
    return d.toLocaleDateString([], { month: 'short', day: 'numeric', year: 'numeric' }) + ' ' + formatTimestamp(d);
  }

  function formatBytes(bytes: number): string {
    if (!bytes || bytes <= 0) return '0 B';
    const units = ['B', 'KB', 'MB', 'GB', 'TB'];
    const i = Math.floor(Math.log(bytes) / Math.log(1024));
    return `${(bytes / Math.pow(1024, i)).toFixed(1)} ${units[i]}`;
  }

  // ── Data Processing ─────────────────────────────────────────────────────────
  function groupSegmentsIntoSessions(rawSegments: RecordingSegment[]): RecordingSession[] {
    if (!rawSegments || rawSegments.length === 0) return [];

    // Sort ascending by start_time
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

      // If gap is greater than 30s, treat as a separate broadcast session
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

    // Return newest sessions first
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

  // ── Session Selection & Scrubber Reset ──────────────────────────────────────
  function selectSession(session: RecordingSession) {
    activeSession = session;
    inPointSecs = 0;
    outPointSecs = Math.min(session.durationSecs, 30);
    const selectedStream = streams.find(s => s.id === selectedStreamId);
    clipTitle = `${selectedStream?.name ?? 'Stream'} · DVR Clip ${formatTimestamp(session.startTime)}`;
  }

  // ── Scrubber Adjustment Helpers ─────────────────────────────────────────────
  function setIn(val: number) {
    inPointSecs = Math.max(0, Math.min(val, outPointSecs - 1));
  }

  function setOut(val: number) {
    if (!activeSession) return;
    outPointSecs = Math.min(activeSession.durationSecs, Math.max(val, inPointSecs + 1));
  }

  function nudgeIn(delta: number) {
    setIn(inPointSecs + delta);
  }

  function nudgeOut(delta: number) {
    setOut(outPointSecs + delta);
  }

  function setPresetRange(seconds: number) {
    if (!activeSession) return;
    if (seconds >= activeSession.durationSecs) {
      inPointSecs = 0;
      outPointSecs = activeSession.durationSecs;
    } else {
      outPointSecs = Math.min(activeSession.durationSecs, inPointSecs + seconds);
    }
  }

  // ── Clip Creation ───────────────────────────────────────────────────────────
  async function createClipFromDVR() {
    if (!activeSession || !$currentOrgId || !selectedStreamId) return;

    const clipDuration = outPointSecs - inPointSecs;
    if (clipDuration < 1) {
      notifications.error('Clip duration must be at least 1 second.');
      return;
    }

    const sessionStartMs = activeSession.startTime.getTime();
    const clipStartMs = sessionStartMs + (inPointSecs * 1000);
    const clipEndMs = sessionStartMs + (outPointSecs * 1000);

    const startIso = new Date(clipStartMs).toISOString();
    const endIso = new Date(clipEndMs).toISOString();

    const title = clipTitle.trim() || `DVR Clip ${formatDuration(clipDuration)}`;

    isCreatingClip = true;

    try {
      // Create clip range
      const resp = await clipsApi.createRange({
        organization_id: $currentOrgId,
        title: selectedAspect !== '16:9' ? `${title} [${selectedAspect}]` : title,
        source_stream_id: selectedStreamId,
        start_time: startIso,
        end_time: endIso,
        high_priority: true,
      });

      if (selectedAspect !== '16:9' && resp?.id) {
        try {
          localStorage.setItem(`pending_crop_${resp.id}`, selectedAspect);
        } catch {}
      }

      notifications.success(`⚡ Generating clip (${formatDuration(clipDuration)}) from DVR...`);
      // Clips generating and ready clips are displayed exclusively on the clips page
      goto('/clips');
    } catch (e: any) {
      notifications.error(e?.message ?? 'Failed to create clip from DVR recording.');
    } finally {
      isCreatingClip = false;
    }
  }

  // ── Load Streams & Recordings ───────────────────────────────────────────────
  async function loadStreams() {
    if (!$currentOrgId) return;
    loadingStreams = true;
    try {
      const resp = await streamsApi.list($currentOrgId);
      streams = resp.data || [];
      if (streams.length > 0) {
        selectedStreamId = streams[0].id;
        await loadRecordings(selectedStreamId);
      }
    } catch (e: any) {
      notifications.error(e?.message ?? 'Failed to load streams.');
    } finally {
      loadingStreams = false;
    }
  }

  async function loadRecordings(streamId: string) {
    if (!streamId) return;
    loadingRecordings = true;
    activeSession = null;
    try {
      // Fetch up to 1000 latest segments
      const resp = await recordingsApi.list(streamId, 1000, 0);
      segments = resp.data || [];
      sessions = groupSegmentsIntoSessions(segments);
      if (sessions.length > 0) {
        selectSession(sessions[0]);
      }
    } catch (e: any) {
      notifications.error(e?.message ?? 'Failed to load recordings for stream.');
    } finally {
      loadingRecordings = false;
    }
  }

  function handleStreamChange() {
    if (selectedStreamId) {
      loadRecordings(selectedStreamId);
    }
  }

  let _loadedOrgId: string | null = null;
  onMount(() => {
    if ($currentOrgId) {
      _loadedOrgId = $currentOrgId;
      loadStreams();
    }
  });

  // Reload when org changes or when currentOrgId initializes
  $: if ($currentOrgId && $currentOrgId !== _loadedOrgId) {
    _loadedOrgId = $currentOrgId;
    loadStreams();
  }
</script>

<div class="p-6 max-w-7xl mx-auto space-y-6 animate-fade-in">
  <!-- Page Header -->
  <div class="flex flex-col sm:flex-row sm:items-center sm:justify-between gap-4 pb-4 border-b border-border">
    <div>
      <div class="flex items-center gap-3">
        <h1 class="text-2xl font-bold tracking-tight text-text-primary">DVR Recordings</h1>
        <span class="tag tag-green">Live Archive</span>
      </div>
      <p class="text-xs text-text-muted mt-1">
        Browse continuous DVR rolling records, inspect broadcast sessions, and create clips from non-live stream history.
      </p>
    </div>

    <!-- Channel Selector -->
    <div class="flex items-center gap-2">
      <label for="stream-select" class="text-xs font-semibold uppercase tracking-wider text-text-muted whitespace-nowrap">Channel:</label>
      <select
        id="stream-select"
        class="bg-surface border border-border rounded px-3 py-1.5 text-sm text-text-primary focus:outline-none focus:border-border-focus"
        bind:value={selectedStreamId}
        on:change={handleStreamChange}
        disabled={loadingStreams || streams.length === 0}
      >
        {#if streams.length === 0}
          <option value="">No channels found</option>
        {:else}
          {#each streams as stream}
            <option value={stream.id}>
              {stream.name} ({stream.status === 'live' ? '🔴 LIVE' : '⚪ Offline'})
            </option>
          {/each}
        {/if}
      </select>
      <button
        class="btn-secondary btn-icon"
        title="Refresh recordings"
        on:click={() => loadRecordings(selectedStreamId)}
        disabled={loadingRecordings}
      >
        <svg class="w-4 h-4 {loadingRecordings ? 'animate-spin' : ''}" fill="none" viewBox="0 0 24 24" stroke="currentColor">
          <path stroke-linecap="round" stroke-linejoin="round" stroke-width="2" d="M4 4v5h.582m15.356 2A8.001 8.001 0 004.582 9m0 0H9m11 11v-5h-.581m0 0a8.003 8.003 0 01-15.357-2m15.357 2H15" />
        </svg>
      </button>
    </div>
  </div>

  <!-- DVR Storage Architecture Info Banner -->
  <div class="card p-4 bg-gradient-to-r from-surface to-surface-elevated border border-border/80 relative overflow-hidden">
    <div class="flex flex-col md:flex-row md:items-center justify-between gap-4">
      <div class="space-y-1">
        <div class="flex items-center gap-2 text-xs font-semibold text-accent-light">
          <svg class="w-4 h-4" fill="none" viewBox="0 0 24 24" stroke="currentColor">
            <path stroke-linecap="round" stroke-linejoin="round" stroke-width="2" d="M19 11H5m14 0a2 2 0 012 2v6a2 2 0 01-2 2H5a2 2 0 01-2-2v-6a2 2 0 012-2m14 0V9a2 2 0 00-2-2M5 11V9a2 2 0 012-2m0 0V5a2 2 0 012-2h6a2 2 0 012 2v2M7 7h10" />
          </svg>
          <span>DVR Storage & Engine</span>
        </div>
        <p class="text-xs text-text-secondary leading-relaxed">
          Recordings are automatically split into 2-second segments by MediaMTX onto high-speed NVMe storage (<code class="text-[11px] bg-background/50 px-1 py-0.5 rounded text-accent">/recordings/live/&lt;key&gt;</code>) and indexed in PostgreSQL. Older segments automatically roll over to Cloudflare R2 object storage.
        </p>
      </div>
      <div class="flex items-center gap-6 shrink-0 border-t md:border-t-0 md:border-l border-border pt-3 md:pt-0 md:pl-6 text-xs">
        <div>
          <span class="text-text-muted block">Indexed Segments</span>
          <span class="font-mono text-base font-bold text-text-primary">{segments.length}</span>
        </div>
        <div>
          <span class="text-text-muted block">Broadcast Sessions</span>
          <span class="font-mono text-base font-bold text-text-primary">{sessions.length}</span>
        </div>
        <div>
          <span class="text-text-muted block">Total Duration</span>
          <span class="font-mono text-base font-bold text-accent-light">
            {formatDuration(sessions.reduce((acc, s) => acc + s.durationSecs, 0))}
          </span>
        </div>
      </div>
    </div>
  </div>

  {#if loadingRecordings}
    <div class="card p-12 flex flex-col items-center justify-center space-y-3 text-text-muted">
      <div class="w-8 h-8 rounded-full border-2 border-accent border-t-transparent animate-spin"></div>
      <span class="text-sm">Fetching DVR segments and reconstructing sessions...</span>
    </div>
  {:else if sessions.length === 0}
    <div class="card p-12 text-center space-y-3">
      <div class="w-12 h-12 rounded-full bg-surface-elevated mx-auto flex items-center justify-center text-text-muted">
        <svg class="w-6 h-6" fill="none" viewBox="0 0 24 24" stroke="currentColor">
          <path stroke-linecap="round" stroke-linejoin="round" stroke-width="2" d="M15 10l4.553-2.069A1 1 0 0121 8.82v6.36a1 1 0 01-1.447.894L15 14M3 8a2 2 0 012-2h8a2 2 0 012 2v8a2 2 0 01-2 2H5a2 2 0 01-2-2V8z" />
        </svg>
      </div>
      <h3 class="text-base font-semibold text-text-primary">No DVR Recordings Found</h3>
      <p class="text-xs text-text-muted max-w-md mx-auto">
        When you stream RTMP/SRT to this channel, MediaMTX continuously records segments here. Start streaming or select another channel.
      </p>
    </div>
  {:else}
    <div class="grid grid-cols-1 lg:grid-cols-12 gap-6">
      <!-- Left Column: Session List -->
      <div class="lg:col-span-4 space-y-4">
        <div class="flex items-center justify-between">
          <h2 class="text-sm font-semibold text-text-primary uppercase tracking-wider">
            Past Broadcasts ({sessions.length})
          </h2>
          <span class="text-xs text-text-muted">Select to clip</span>
        </div>

        <div class="space-y-2.5 max-h-[680px] overflow-y-auto pr-1">
          {#each sessions as session (session.id)}
            <!-- svelte-ignore a11y_click_events_have_key_events -->
            <!-- svelte-ignore a11y_no_noninteractive_element_interactions -->
            <div
              class="card p-3.5 cursor-pointer transition-all border {activeSession?.id === session.id ? 'border-accent bg-surface-elevated shadow-card-hover ring-1 ring-accent/30' : 'border-border hover:border-border-focus hover:bg-surface-hover'}"
              role="button"
              tabindex="0"
              on:click={() => selectSession(session)}
            >
              <div class="flex items-start justify-between gap-2">
                <div>
                  <div class="text-xs font-semibold text-text-primary">
                    {formatFullDate(session.startTime)}
                  </div>
                  <div class="text-[11px] text-text-muted mt-0.5">
                    {formatTimestamp(session.startTime)} → {formatTimestamp(session.endTime)}
                  </div>
                </div>
                <span class="tag tag-purple font-mono text-[10px]">
                  {formatDuration(session.durationSecs)}
                </span>
              </div>

              <!-- Mini visual bar -->
              <div class="w-full bg-background/80 h-1.5 rounded-full overflow-hidden mt-3 flex">
                <div class="bg-accent h-full w-full opacity-80"></div>
              </div>

              <div class="flex items-center justify-between text-[10px] text-text-muted font-mono mt-2">
                <span>{session.segmentCount} segments</span>
                <span>{formatBytes(session.totalBytes)}</span>
              </div>
            </div>
          {/each}
        </div>
      </div>

      <!-- Right Column: Video Display + VOD Timeline Clipper -->
      <div class="lg:col-span-8 space-y-5">
        <!-- Live/DVR Monitor Display -->
        <div class="rounded-xl overflow-hidden border border-border bg-background shadow-card">
          <LivePlayer
            streamKey={currentStreamKey}
            streamTitle={selectedStream?.name ? `${selectedStream.name} (DVR Playback Monitor)` : 'DVR Playback Monitor'}
            autoplay={true}
            muted={true}
          />
        </div>

        {#if activeSession}
          <div class="card p-5 space-y-6 border border-border shadow-card">
            <!-- Header for Selected Session -->
            <div class="flex flex-col sm:flex-row sm:items-center sm:justify-between gap-2 pb-4 border-b border-border">
              <div>
                <span class="text-[10px] font-bold uppercase tracking-wider text-accent">Active Session Scrubber</span>
                <h3 class="text-lg font-semibold text-text-primary mt-0.5">
                  {formatFullDate(activeSession.startTime)}
                </h3>
                <p class="text-xs text-text-muted font-mono mt-0.5">
                  Total Duration: {formatDuration(activeSession.durationSecs)} · {activeSession.segmentCount} segments
                </p>
              </div>

              <div class="flex items-center gap-2">
                <span class="text-xs text-text-muted font-mono bg-surface px-2 py-1 rounded border border-border">
                  Selected Range: <strong class="text-accent-light">{formatDuration(outPointSecs - inPointSecs)}</strong>
                </span>
              </div>
            </div>

            <!-- Visual Scrubber & Timeline Bar -->
            <div class="space-y-4 bg-background/60 p-4 rounded-lg border border-border">
              <div class="flex items-center justify-between text-xs font-mono text-text-muted">
                <span>START: {formatTimestamp(activeSession.startTime)}</span>
                <span class="text-text-primary font-bold">
                  {formatDuration(inPointSecs)} → {formatDuration(outPointSecs)}
                </span>
                <span>END: {formatTimestamp(activeSession.endTime)}</span>
              </div>

              <!-- Visual Range Bar -->
              <div class="relative w-full h-8 bg-surface rounded overflow-hidden border border-border">
                <!-- Highlighted Range Track -->
                <div
                  class="absolute top-0 bottom-0 bg-accent/30 border-l-2 border-r-2 border-accent transition-all"
                  style="left: {(inPointSecs / activeSession.durationSecs) * 100}%; width: {((outPointSecs - inPointSecs) / activeSession.durationSecs) * 100}%;"
                >
                  <div class="w-full h-full flex items-center justify-center text-[10px] font-mono text-accent-light font-bold truncate px-1">
                    ✂️ {formatDuration(outPointSecs - inPointSecs)}
                  </div>
                </div>
              </div>

              <!-- Dual Sliders: IN & OUT -->
              <div class="space-y-3 pt-2">
                <div class="space-y-1">
                  <div class="flex justify-between text-xs">
                    <label for="in-slider" class="text-text-muted font-mono">
                      [IN] Start Offset: <span class="text-text-primary font-bold">{formatDuration(inPointSecs)}</span>
                    </label>
                    <div class="flex gap-1">
                      <button class="btn-ghost text-[10px] px-1.5 py-0.5" on:click={() => nudgeIn(-10)}>-10s</button>
                      <button class="btn-ghost text-[10px] px-1.5 py-0.5" on:click={() => nudgeIn(-1)}>-1s</button>
                      <button class="btn-ghost text-[10px] px-1.5 py-0.5" on:click={() => nudgeIn(1)}>+1s</button>
                      <button class="btn-ghost text-[10px] px-1.5 py-0.5" on:click={() => nudgeIn(10)}>+10s</button>
                    </div>
                  </div>
                  <input
                    id="in-slider"
                    type="range"
                    min="0"
                    max={activeSession.durationSecs}
                    step="1"
                    bind:value={inPointSecs}
                    on:input={() => setIn(inPointSecs)}
                    class="w-full accent-accent cursor-pointer"
                  />
                </div>

                <div class="space-y-1">
                  <div class="flex justify-between text-xs">
                    <label for="out-slider" class="text-text-muted font-mono">
                      [OUT] End Offset: <span class="text-text-primary font-bold">{formatDuration(outPointSecs)}</span>
                    </label>
                    <div class="flex gap-1">
                      <button class="btn-ghost text-[10px] px-1.5 py-0.5" on:click={() => nudgeOut(-10)}>-10s</button>
                      <button class="btn-ghost text-[10px] px-1.5 py-0.5" on:click={() => nudgeOut(-1)}>-1s</button>
                      <button class="btn-ghost text-[10px] px-1.5 py-0.5" on:click={() => nudgeOut(1)}>+1s</button>
                      <button class="btn-ghost text-[10px] px-1.5 py-0.5" on:click={() => nudgeOut(10)}>+10s</button>
                    </div>
                  </div>
                  <input
                    id="out-slider"
                    type="range"
                    min="0"
                    max={activeSession.durationSecs}
                    step="1"
                    bind:value={outPointSecs}
                    on:input={() => setOut(outPointSecs)}
                    class="w-full accent-accent cursor-pointer"
                  />
                </div>
              </div>

              <!-- Quick Presets -->
              <div class="flex flex-wrap items-center gap-2 pt-2 border-t border-border/60">
                <span class="text-[11px] font-semibold text-text-muted uppercase">Duration Presets:</span>
                <button class="btn-secondary text-xs py-1 px-2.5" on:click={() => setPresetRange(30)}>30s</button>
                <button class="btn-secondary text-xs py-1 px-2.5" on:click={() => setPresetRange(60)}>1m</button>
                <button class="btn-secondary text-xs py-1 px-2.5" on:click={() => setPresetRange(300)}>5m</button>
                <button class="btn-secondary text-xs py-1 px-2.5" on:click={() => setPresetRange(600)}>10m</button>
                <button class="btn-secondary text-xs py-1 px-2.5" on:click={() => setPresetRange(900)}>15m</button>
                <button class="btn-secondary text-xs py-1 px-2.5 font-bold text-accent-light" on:click={() => setPresetRange(1800)}>30 min</button>
                <button class="btn-secondary text-xs py-1 px-2.5 font-bold text-accent-light" on:click={() => setPresetRange(3600)}>60 min</button>
                <button class="btn-secondary text-xs py-1 px-2.5" on:click={() => activeSession && setPresetRange(activeSession.durationSecs)}>Full Session</button>
              </div>
            </div>

            <!-- Clip Creation Form -->
            <div class="space-y-4 pt-2">
              <div>
                <label for="clip-title" class="block text-xs font-semibold uppercase tracking-wider text-text-muted mb-1.5">
                  Clip Title
                </label>
                <input
                  id="clip-title"
                  type="text"
                  bind:value={clipTitle}
                  placeholder="e.g. Epic Moment from Broadcast"
                  class="w-full bg-surface border border-border rounded px-3 py-2 text-sm text-text-primary focus:outline-none focus:border-border-focus"
                />
              </div>

              <!-- Aspect Ratio Selection -->
              <div>
                <span class="block text-xs font-semibold uppercase tracking-wider text-text-muted mb-1.5">
                  Aspect Ratio
                </span>
                <div class="grid grid-cols-3 gap-3">
                  <button
                    type="button"
                    class="card p-3 flex flex-col items-center gap-1.5 border transition-all text-center {selectedAspect === '16:9' ? 'border-accent bg-accent/10 ring-1 ring-accent' : 'border-border hover:border-border-focus'}"
                    on:click={() => (selectedAspect = '16:9')}
                  >
                    <svg width="24" height="15" viewBox="0 0 24 15" fill="none" class="stroke-current">
                      <rect x="1" y="1" width="22" height="13" rx="1.5" stroke-width="1.5" />
                    </svg>
                    <span class="text-xs font-bold text-text-primary">16:9</span>
                    <span class="text-[10px] text-text-muted">Landscape / Standard</span>
                  </button>

                  <button
                    type="button"
                    class="card p-3 flex flex-col items-center gap-1.5 border transition-all text-center {selectedAspect === '9:16' ? 'border-accent bg-accent/10 ring-1 ring-accent' : 'border-border hover:border-border-focus'}"
                    on:click={() => (selectedAspect = '9:16')}
                  >
                    <svg width="15" height="24" viewBox="0 0 15 24" fill="none" class="stroke-current">
                      <rect x="1" y="1" width="13" height="22" rx="1.5" stroke-width="1.5" />
                    </svg>
                    <span class="text-xs font-bold text-text-primary">9:16</span>
                    <span class="text-[10px] text-text-muted">Shorts / TikTok / Reels</span>
                  </button>

                  <button
                    type="button"
                    class="card p-3 flex flex-col items-center gap-1.5 border transition-all text-center {selectedAspect === '1:1' ? 'border-accent bg-accent/10 ring-1 ring-accent' : 'border-border hover:border-border-focus'}"
                    on:click={() => (selectedAspect = '1:1')}
                  >
                    <svg width="18" height="18" viewBox="0 0 18 18" fill="none" class="stroke-current">
                      <rect x="1" y="1" width="16" height="16" rx="1.5" stroke-width="1.5" />
                    </svg>
                    <span class="text-xs font-bold text-text-primary">1:1</span>
                    <span class="text-[10px] text-text-muted">Square / Post</span>
                  </button>
                </div>
              </div>

              <!-- Submit Action -->
              <div class="pt-2 flex flex-col sm:flex-row items-center justify-between gap-4">
                <span class="text-xs text-text-muted">
                  Lossless FFmpeg copy remux from DVR recording segments.
                </span>

                <button
                  type="button"
                  class="btn-primary w-full sm:w-auto px-6 py-2.5 flex items-center justify-center gap-2 font-semibold text-sm"
                  on:click={createClipFromDVR}
                  disabled={isCreatingClip}
                >
                  {#if isCreatingClip}
                    <div class="w-4 h-4 rounded-full border-2 border-white border-t-transparent animate-spin"></div>
                    <span>Queuing Clip...</span>
                  {:else}
                    <svg class="w-4 h-4" fill="none" viewBox="0 0 24 24" stroke="currentColor">
                      <path stroke-linecap="round" stroke-linejoin="round" stroke-width="2" d="M14.121 14.121L19 19m-7-7l7-7m-7 7l-2.879 2.879M12 12L9.121 9.121m0 5.758a3 3 0 10-4.243 4.243 3 3 0 004.243-4.243zm0-5.758a3 3 0 10-4.243-4.243 3 3 0 004.243 4.243z" />
                    </svg>
                    <span>Create Clip from DVR ({formatDuration(outPointSecs - inPointSecs)})</span>
                  {/if}
                </button>
              </div>
            </div>
          </div>
        {/if}
      </div>
    </div>
  {/if}
</div>
