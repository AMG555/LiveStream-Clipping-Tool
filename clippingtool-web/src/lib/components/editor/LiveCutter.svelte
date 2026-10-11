<script lang="ts">
  import { onMount, onDestroy } from 'svelte';
  import { PUBLIC_API_URL } from '$env/static/public';
  import { clipsApi } from '$lib/api/clips';
  import { notifications } from '$lib/stores/notifications';
  import { currentOrgId } from '$lib/stores/organization';

  export let stream: {
    id: string;
    name: string;
    status?: string;
  };
  export let onClipCreated: ((clip: any) => void) | undefined = undefined;

  let isCutting = false;
  let activeAction: string | null = null;

  // ── Selected Aspect Ratios — multi-select so one cut → multiple exports ──────
  type AspectPreset = '16:9' | '9:16' | '1:1';
  // Start with 16:9 selected by default
  let selectedAspects = new Set<AspectPreset>(['16:9']);

  function toggleAspect(a: AspectPreset) {
    const next = new Set(selectedAspects);
    if (next.has(a) && next.size === 1) return; // keep at least one selected
    if (next.has(a)) next.delete(a); else next.add(a);
    selectedAspects = next;
  }

  // Kept for session rack display — use the first selected aspect
  $: activeAspect = (['16:9', '9:16', '1:1'] as AspectPreset[]).find(a => selectedAspects.has(a)) ?? '16:9';

  // ── Advanced panel toggles (collapsed by default for clean first impression) ─
  let showDvrTimeline   = false;
  let showScheduleRange = false;
  let showLiveMarker    = false;

  // ── Mode: Live In/Out Markers Trimmer ───────────────────────────────────────
  let inMarkerTime: Date | null = null;
  let elapsedMarkedSecs = 0;
  let markerTimer: ReturnType<typeof setInterval> | null = null;

  // ── Mode: Interactive DVR Timeline Buffer ───────────────────────────────────
  // Configurable rolling DVR window: 30m, 1h, 2h, 4h
  let dvrBufferWindowSecs = 7200; // Default 2 hours
  let dvrSliderInSecs     = 7080; // 2m before live edge
  let dvrSliderOutSecs    = 7200; // Live edge

  function setDvrBufferWindow(newWindowSecs: number) {
    const ratio = newWindowSecs / dvrBufferWindowSecs;
    dvrBufferWindowSecs = newWindowSecs;
    dvrSliderInSecs = Math.max(0, Math.floor(dvrSliderInSecs * ratio));
    dvrSliderOutSecs = Math.min(newWindowSecs, Math.max(dvrSliderInSecs + 3, Math.floor(dvrSliderOutSecs * ratio)));
  }

  $: selectedDuration = Math.max(3, dvrSliderOutSecs - dvrSliderInSecs);

  // ── Simulated Waveform Audio Energy Peaks (for timeline scrub visualization) ──
  const waveformPeaks = Array.from({ length: 48 }, (_, i) => {
    // Generate realistic peaks with occasional excitement spikes
    const spike = i % 7 === 0 || i % 11 === 0 ? 0.85 : 0.35;
    return Math.min(1.0, Math.max(0.15, spike + Math.sin(i * 0.4) * 0.3 + (i % 3) * 0.1));
  });

  // ── News Editorial Tags & Title Suggestions ──────────────────────────────────
  let clipTitleInput = '';
  const QUICK_TAGS = [
    '#BreakingNews',
    '#LiveReport',
    '#PressBriefing',
    '#Exclusive',
    '#SpecialReport',
    '#Debate',
    '#Headlines',
  ];

  function applyTag(tag: string) {
    if (!clipTitleInput) clipTitleInput = `${stream.name} · ${tag}`;
    else if (!clipTitleInput.includes(tag)) clipTitleInput = `${clipTitleInput} ${tag}`;
  }

  // ── Session Render Rack (Clips created in this cutting session) ──────────────
  interface SessionClipItem {
    id: string;
    title: string;
    status: string;
    duration: number;
    outputKey?: string;
    /** The requested aspect ratio for this clip entry. */
    aspect: AspectPreset;
    /** Non-16:9 clips are created as a 16:9 copy first, then re-encoded via export. */
    exportAspect?: '9:16' | '1:1';
    createdAt: string;
    downloadUrl?: string;
  }
  let sessionClips: SessionClipItem[] = [];
  // Track all active poll intervals so we can clear them on destroy
  const _pollIntervals: ReturnType<typeof setInterval>[] = [];

  // Active clip preview modal state
  let previewClip: SessionClipItem | null = null;

  function formatTimecode(secs: number): string {
    const h = Math.floor(secs / 3600);
    const m = Math.floor((secs % 3600) / 60);
    const s = Math.floor(secs % 60);
    if (h > 0) {
      return `${h}:${String(m).padStart(2, '0')}:${String(s).padStart(2, '0')}`;
    }
    return `${String(m).padStart(2, '0')}:${String(s).padStart(2, '0')}`;
  }

  // ── Cut helper — fires one API call per selected aspect ratio ────────────────
  //
  // Strategy:
  //   • 16:9 → fast clip_copy job (remux only, no re-encode)
  //   • 9:16 / 1:1 → clip_copy first (fast), then auto-export with aspect_ratio
  //     once the copy is ready (triggered inside pollClipStatus)
  async function fireCuts(
    mode: 'lastN' | 'timeline',
    seconds: number,
    baseTitle: string
  ) {
    if (!$currentOrgId || !stream.id) {
      notifications.error('No active organization or stream selected.');
      return;
    }

    const aspects = Array.from(selectedAspects) as AspectPreset[];
    const multi   = aspects.length > 1;

    isCutting  = true;
    let anyOk  = false;

    for (const aspect of aspects) {
      const suffix = multi ? ` [${aspect}]` : '';
      const title  = `${baseTitle}${suffix}`;
      // Non-16:9: mark the desired aspect for export after copy completes
      const exportAspect = aspect !== '16:9' ? (aspect as '9:16' | '1:1') : undefined;
      try {
        const created = await clipsApi.createLastN({
          organization_id: $currentOrgId,
          title,
          source_stream_id: stream.id,
          duration_secs: seconds,
          high_priority: true,
        });
        const entry: SessionClipItem = {
          id: created.id,
          title: created.title,
          // Non-16:9: show 'encoding' so user knows a transcode is pending
          status: exportAspect ? 'encoding' : (created.status ?? 'queued'),
          duration: seconds,
          aspect,
          exportAspect,
          createdAt: new Date().toISOString(),
        };
        sessionClips = [entry, ...sessionClips];
        pollClipStatus(created.id, exportAspect);
        if (onClipCreated) onClipCreated(created);
        anyOk = true;
      } catch (e: unknown) {
        const msg = e instanceof Error ? e.message : 'Cut failed';
        notifications.error(`${aspect}: ${msg}`);
      }
    }

    isCutting   = false;
    activeAction = null;
    if (anyOk) {
      const label = multi ? `${aspects.join(' + ')} versions` : aspects[0];
      notifications.success(`⚡ ${seconds}s clip cut (${label}) — remuxing in ~0.8s`);
      clipTitleInput = '';
    }
  }

  // ── 1-Click Quick Cut ───────────────────────────────────────────────────────
  async function executeQuickCut(seconds: number, label: string) {
    activeAction = `quick-${seconds}`;
    const now      = new Date();
    const timeStr  = now.toLocaleTimeString([], { hour: '2-digit', minute: '2-digit', second: '2-digit' });
    const title    = clipTitleInput.trim() || `${stream.name} · ${label} (${timeStr})`;
    await fireCuts('lastN', seconds, title);
  }

  // ── Cut From DVR Timeline Slider ────────────────────────────────────────────
  async function executeTimelineCut() {
    activeAction = 'timeline';
    const now = Date.now();
    const inMsFromLive  = (dvrBufferWindowSecs - dvrSliderInSecs) * 1000;
    const outMsFromLive = (dvrBufferWindowSecs - dvrSliderOutSecs) * 1000;
    const startDate = new Date(now - inMsFromLive);
    const endDate   = new Date(now - outMsFromLive);
    const duration  = Math.max(3, Math.floor((endDate.getTime() - startDate.getTime()) / 1000));
    const timeStr   = endDate.toLocaleTimeString([], { hour: '2-digit', minute: '2-digit' });
    const title     = clipTitleInput.trim() || `${stream.name} · DVR ${formatTimecode(duration)} (${timeStr})`;

    if (!$currentOrgId || !stream.id) {
      notifications.error('No active organization or stream selected.');
      return;
    }

    // If OUT point is essentially at live edge (within 5 seconds), createLastN is fastest
    if (dvrSliderOutSecs >= dvrBufferWindowSecs - 5) {
      await fireCuts('lastN', duration, title);
      return;
    }

    // Otherwise, clip the exact past wall-clock window from DVR archive
    const aspects = Array.from(selectedAspects) as AspectPreset[];
    const multi   = aspects.length > 1;

    isCutting  = true;
    let anyOk  = false;

    for (const aspect of aspects) {
      const suffix = multi ? ` [${aspect}]` : '';
      const clipTitle = `${title}${suffix}`;
      const exportAspect = aspect !== '16:9' ? (aspect as '9:16' | '1:1') : undefined;
      try {
        const created = await clipsApi.createRange({
          organization_id: $currentOrgId,
          title: clipTitle,
          source_stream_id: stream.id,
          start_time: startDate.toISOString(),
          end_time: endDate.toISOString(),
          high_priority: true,
        });
        const entry: SessionClipItem = {
          id: created.id,
          title: created.title,
          status: exportAspect ? 'encoding' : (created.status ?? 'queued'),
          duration,
          aspect,
          exportAspect,
          createdAt: new Date().toISOString(),
        };
        sessionClips = [entry, ...sessionClips];
        pollClipStatus(created.id, exportAspect);
        if (onClipCreated) onClipCreated(created);
        anyOk = true;
      } catch (e: unknown) {
        const msg = e instanceof Error ? e.message : 'DVR Cut failed';
        notifications.error(`${aspect}: ${msg}`);
      }
    }

    isCutting    = false;
    activeAction = null;
    if (anyOk) {
      const label = multi ? `${aspects.join(' + ')} versions` : aspects[0];
      notifications.success(`⚡ ${duration}s DVR clip cut (${label}) — remuxing from archive`);
      clipTitleInput = '';
    }
  }

  // ── Live In/Out Marker Cutting ───────────────────────────────────────────────
  function setInMarker() {
    inMarkerTime = new Date();
    elapsedMarkedSecs = 0;
    if (markerTimer) clearInterval(markerTimer);

    markerTimer = setInterval(() => {
      if (inMarkerTime) {
        elapsedMarkedSecs = Math.max(0, Math.floor((Date.now() - inMarkerTime.getTime()) / 1000));
      }
    }, 1000);

    notifications.success('▶ IN point recorded! Broadcast marker running.');
  }

  function clearInMarker() {
    inMarkerTime = null;
    elapsedMarkedSecs = 0;
    if (markerTimer) {
      clearInterval(markerTimer);
      markerTimer = null;
    }
  }

  async function setOutAndClip() {
    if (!inMarkerTime || !$currentOrgId || !stream.id) return;

    const outTime   = new Date();
    const duration  = Math.max(3, Math.floor((outTime.getTime() - inMarkerTime.getTime()) / 1000));
    const timeStr   = outTime.toLocaleTimeString([], { hour: '2-digit', minute: '2-digit' });
    const baseTitle = clipTitleInput.trim() || `${stream.name} · Mark ${formatTimecode(duration)} (${timeStr})`;

    const aspects = Array.from(selectedAspects) as AspectPreset[];
    const multi   = aspects.length > 1;

    isCutting    = true;
    activeAction = 'marker';
    let anyOk    = false;

    for (const aspect of aspects) {
      const title = `${baseTitle}${multi ? ` [${aspect}]` : ''}`;
      const exportAspect = aspect !== '16:9' ? (aspect as '9:16' | '1:1') : undefined;
      try {
        const created = await clipsApi.createRange({
          organization_id: $currentOrgId,
          title,
          source_stream_id: stream.id,
          start_time: inMarkerTime.toISOString(),
          end_time: outTime.toISOString(),
          high_priority: true,
        });
        const entry: SessionClipItem = {
          id: created.id,
          title: created.title,
          status: exportAspect ? 'encoding' : (created.status ?? 'queued'),
          duration,
          aspect,
          exportAspect,
          createdAt: new Date().toISOString(),
        };
        sessionClips = [entry, ...sessionClips];
        pollClipStatus(created.id, exportAspect);
        if (onClipCreated) onClipCreated(created);
        anyOk = true;
      } catch (e: unknown) {
        notifications.error(`${aspect}: ${e instanceof Error ? e.message : 'Marker clip failed'}`);
      }
    }

    isCutting    = false;
    activeAction = null;
    if (anyOk) {
      const label = multi ? `${aspects.join(' + ')} versions` : aspects[0];
      notifications.success(`⚡ ${duration}s marker clip cut (${label}) — remuxing in ~0.8s`);
      clipTitleInput = '';
      clearInMarker();
    }
  }

  // ── Mode: Broadcast Schedule Rundown (Wall-Clock Range) ───────────────────
  let scheduleStartDate = new Date().toISOString().slice(0, 10);
  let scheduleStartTimeStr = '';
  let scheduleEndTimeStr = '';

  function initScheduleTimeDefaults() {
    const now = new Date();
    const past = new Date(now.getTime() - 30 * 60 * 1000);
    const pad = (n: number) => String(n).padStart(2, '0');
    scheduleStartDate    = past.toISOString().slice(0, 10);
    scheduleStartTimeStr = `${pad(past.getHours())}:${pad(past.getMinutes())}:00`;
    scheduleEndTimeStr   = `${pad(now.getHours())}:${pad(now.getMinutes())}:00`;
  }

  function setSchedulePreset(minutesAgo: number) {
    const now = new Date();
    const past = new Date(now.getTime() - minutesAgo * 60 * 1000);
    const pad = (n: number) => String(n).padStart(2, '0');
    scheduleStartDate    = past.toISOString().slice(0, 10);
    scheduleStartTimeStr = `${pad(past.getHours())}:${pad(past.getMinutes())}:00`;
    scheduleEndTimeStr   = `${pad(now.getHours())}:${pad(now.getMinutes())}:00`;
  }

  async function executeScheduleRangeCut() {
    if (!$currentOrgId || !stream.id) {
      notifications.error('No active organization or stream selected.');
      return;
    }
    if (!scheduleStartTimeStr || !scheduleEndTimeStr) {
      notifications.error('Please enter both Start and End broadcast timecodes.');
      return;
    }

    const startObj = new Date(`${scheduleStartDate}T${scheduleStartTimeStr}`);
    const endObj   = new Date(`${scheduleStartDate}T${scheduleEndTimeStr}`);

    if (isNaN(startObj.getTime()) || isNaN(endObj.getTime())) {
      notifications.error('Invalid time format. Please use HH:MM:SS.');
      return;
    }

    if (endObj.getTime() <= startObj.getTime()) {
      notifications.error('End timecode must be after Start timecode.');
      return;
    }

    const duration = Math.max(1, Math.floor((endObj.getTime() - startObj.getTime()) / 1000));
    const title = clipTitleInput.trim() || `${stream.name} · Broadcast (${scheduleStartTimeStr}–${scheduleEndTimeStr})`;

    const aspects = Array.from(selectedAspects) as AspectPreset[];
    const multi   = aspects.length > 1;

    isCutting    = true;
    activeAction = 'schedule';
    let anyOk    = false;

    for (const aspect of aspects) {
      const clipTitle = `${title}${multi ? ` [${aspect}]` : ''}`;
      const exportAspect = aspect !== '16:9' ? (aspect as '9:16' | '1:1') : undefined;
      try {
        const created = await clipsApi.createRange({
          organization_id: $currentOrgId,
          title: clipTitle,
          source_stream_id: stream.id,
          start_time: startObj.toISOString(),
          end_time: endObj.toISOString(),
          high_priority: true,
        });
        const entry: SessionClipItem = {
          id: created.id,
          title: created.title,
          status: exportAspect ? 'encoding' : (created.status ?? 'queued'),
          duration,
          aspect,
          exportAspect,
          createdAt: new Date().toISOString(),
        };
        sessionClips = [entry, ...sessionClips];
        pollClipStatus(created.id, exportAspect);
        if (onClipCreated) onClipCreated(created);
        anyOk = true;
      } catch (e: unknown) {
        notifications.error(`${aspect}: ${e instanceof Error ? e.message : 'Broadcast cut failed'}`);
      }
    }

    isCutting    = false;
    activeAction = null;
    if (anyOk) {
      const label = multi ? `${aspects.join(' + ')} versions` : aspects[0];
      notifications.success(`⚡ Broadcast clip cut (${label}) — remuxing in seconds`);
      clipTitleInput = '';
    }
  }

  // ── Poll for ready status ───────────────────────────────────────────────────
  //
  // If exportAspect is set, once the initial copy is 'ready' this function
  // automatically kicks off a re-encode via POST /v1/clips/:id/export with
  // the desired aspect_ratio, then continues polling the same clip ID.
  function pollClipStatus(clipId: string, exportAspect?: '9:16' | '1:1') {
    let attempts = 0;
    let exportTriggered = false;
    const MAX_ATTEMPTS = 120; // 4 minutes (export re-encode takes longer)
    const interval = setInterval(async () => {
      attempts++;
      try {
        const c = await clipsApi.get(clipId);

        // Non-16:9: when the copy finishes, trigger the export re-encode
        if (exportAspect && !exportTriggered && c.status === 'ready') {
          exportTriggered = true;
          try {
            await clipsApi.export(clipId, { aspect_ratio: exportAspect });
            // Mark as encoding so the rack shows progress
            sessionClips = sessionClips.map(item =>
              item.id === clipId ? { ...item, status: 'encoding' } : item
            );
            // Keep polling — export will flip the clip back to 'ready'
            return;
          } catch (e) {
            notifications.error(`Export ${exportAspect} failed: ${e instanceof Error ? e.message : String(e)}`);
            // Fall through to mark failed
          }
        }

        if (c.status === 'ready' || c.status === 'failed' || attempts >= MAX_ATTEMPTS) {
          clearInterval(interval);
          // Remove from tracked intervals
          const idx = _pollIntervals.indexOf(interval);
          if (idx !== -1) _pollIntervals.splice(idx, 1);
          // Once ready, fetch a proper presigned download URL
          let downloadUrl: string | undefined;
          if (c.status === 'ready') {
            try {
              const { url } = await clipsApi.download(clipId);
              downloadUrl = url;
            } catch {
              // downloadUrl stays undefined; UI will hide download actions
            }
          }
          sessionClips = sessionClips.map((item) =>
            item.id === clipId
              ? {
                  ...item,
                  status: c.status,
                  outputKey: c.output_key ?? undefined,
                  downloadUrl,
                }
              : item
          );
        } else if (!exportAspect || exportTriggered) {
          // Update status in rack for normal (16:9) clips or after export triggered
          sessionClips = sessionClips.map(item =>
            item.id === clipId ? { ...item, status: c.status } : item
          );
        }
      } catch {
        if (attempts >= MAX_ATTEMPTS) clearInterval(interval);
      }
    }, 2000);
    _pollIntervals.push(interval);
  }

  // ── Copy direct video link ──────────────────────────────────────────────────
  async function copyClipLink(item: SessionClipItem) {
    try {
      const { url } = await clipsApi.download(item.id);
      navigator.clipboard.writeText(url);
      notifications.success('📋 Clip MP4 link copied to clipboard!');
    } catch {
      notifications.error('Could not get clip link. The clip may not be ready yet.');
    }
  }

  // ── Download clip ───────────────────────────────────────────────────────────
  async function downloadClipItem(item: SessionClipItem) {
    try {
      const { url } = await clipsApi.download(item.id);
      const a = document.createElement('a');
      a.href = url;
      a.download = `${item.title.replace(/[^a-z0-9]/gi, '_')}.mp4`;
      a.click();
    } catch {
      notifications.error('Could not download clip. The clip may not be ready yet.');
    }
  }

  // ── Frame Accurate Nudging ─────────────────────────────────────────────────
  function nudgeIn(deltaSecs: number) {
    dvrSliderInSecs = Math.max(0, Math.min(dvrSliderOutSecs - 3, dvrSliderInSecs + deltaSecs));
  }
  function nudgeOut(deltaSecs: number) {
    dvrSliderOutSecs = Math.min(dvrBufferWindowSecs, Math.max(dvrSliderInSecs + 3, dvrSliderOutSecs + deltaSecs));
  }

  // ── Keyboard shortcuts ──────────────────────────────────────────────────────
  function handleKeyDown(e: KeyboardEvent) {
    const tag = (e.target as HTMLElement)?.tagName?.toLowerCase();
    if (tag === 'input' || tag === 'textarea' || tag === 'select') return;

    const cutMap: Record<string, [number, string]> = {
      '1': [30, 'Last 30s'],   '2': [60, 'Last 1m'],
      '3': [120, 'Last 2m'],   '4': [300, 'Last 5m'],
      '5': [600, 'Last 10m'],  '6': [900, 'Last 15m'],
      '7': [1800, 'Last 30m'], '8': [3600, 'Last 1h'],
    };
    if (cutMap[e.key]) {
      e.preventDefault();
      const [secs, label] = cutMap[e.key];
      executeQuickCut(secs, label);
    } else if (e.key === 'i' || e.key === 'I') {
      setInMarker();
    } else if (e.key === 'o' || e.key === 'O') {
      if (inMarkerTime) setOutAndClip();
    } else if (e.key === '[') {
      nudgeIn(-1);
    } else if (e.key === ']') {
      nudgeOut(1);
    }
  }

  onMount(() => {
    window.addEventListener('keydown', handleKeyDown);
  });

  onDestroy(() => {
    if (markerTimer) clearInterval(markerTimer);
    // Clear any in-flight clip status poll intervals
    for (const iv of _pollIntervals) clearInterval(iv);
    window.removeEventListener('keydown', handleKeyDown);
  });
</script>

<!-- ── Main Cutting Console ────────────────────────────────────────────────── -->
<div class="flex flex-col gap-4 bg-surface border border-border rounded-xl p-5 shadow-card">

  <!-- ── Header ─────────────────────────────────────────────────────────────── -->
  <div class="flex items-center justify-between gap-3 border-b border-border/60 pb-3">
    <div class="flex items-center gap-2.5">
      <div class="w-8 h-8 rounded-lg bg-accent/15 border border-accent/30 flex items-center justify-center shrink-0">
        <svg class="w-4 h-4 text-accent" fill="none" viewBox="0 0 24 24" stroke="currentColor">
          <path stroke-linecap="round" stroke-linejoin="round" stroke-width="2.5" d="M14.121 14.121L19 19m-7-7l7-7m-7 7l-2.879 2.879M12 12L9.121 9.121m0 5.758a3 3 0 10-4.243 4.243 3 3 0 004.243-4.243zm0-5.758a3 3 0 10-4.243-4.243 3 3 0 004.243 4.243z"/>
        </svg>
      </div>
      <div>
        <h2 class="text-sm font-semibold text-text-primary tracking-tight">Live Clipping</h2>
        <p class="text-[11px] text-text-muted">
          DVR buffer cuts ·
          <span class="text-status-live font-semibold">~0.8s remux</span>
          <span class="opacity-50">· no re-encode</span>
        </p>
      </div>
    </div>

    <!-- Output aspect ratios — multi-select: one cut fires a job per ticked format -->
    <div class="flex items-center gap-1" title="Select one or more output formats — each ticked format creates a separate clip">
      {#each ([
        { key: '16:9', label: '16:9', sublabel: 'YouTube', w: 28, h: 17 },
        { key: '9:16', label: '9:16', sublabel: 'Shorts',  w: 17, h: 28 },
        { key: '1:1',  label: '1:1',  sublabel: 'Feed',    w: 22, h: 22 },
      ] as const) as fmt}
        {@const active = selectedAspects.has(fmt.key)}
        <button
          on:click={() => toggleAspect(fmt.key)}
          title="{active ? 'Deselect' : 'Select'} {fmt.label} ({fmt.sublabel})"
          class="relative flex flex-col items-center gap-1 px-2 py-1.5 rounded-lg border transition-all
                 {active
                   ? 'bg-accent/10 border-accent/40 text-accent shadow-inner-top'
                   : 'bg-background border-border text-text-muted hover:border-border-strong hover:text-text-secondary'}"
        >
          {#if active}
            <span class="absolute -top-1 -right-1 w-3 h-3 rounded-full bg-accent flex items-center justify-center">
              <svg class="w-2 h-2 text-white" fill="currentColor" viewBox="0 0 12 12"><path d="M10 3L5 8.5 2 5.5" stroke="white" stroke-width="1.5" fill="none" stroke-linecap="round"/></svg>
            </span>
          {/if}
          <svg width={fmt.w} height={fmt.h} viewBox="0 0 {fmt.w} {fmt.h}" fill="none">
            <rect x="0.5" y="0.5" width={fmt.w - 1} height={fmt.h - 1} rx="2"
              stroke="currentColor" stroke-width="1.5"
              fill={active ? 'rgba(232,0,13,0.08)' : 'rgba(255,255,255,0.04)'}
            />
            {#if fmt.key === '16:9'}
              <line x1="4" y1="7" x2="24" y2="7" stroke="currentColor" stroke-width="1" opacity="0.4"/>
              <line x1="4" y1="10" x2="18" y2="10" stroke="currentColor" stroke-width="1" opacity="0.25"/>
            {:else if fmt.key === '9:16'}
              <line x1="3" y1="10" x2="14" y2="10" stroke="currentColor" stroke-width="1" opacity="0.4"/>
              <line x1="3" y1="13" x2="11" y2="13" stroke="currentColor" stroke-width="1" opacity="0.25"/>
            {:else}
              <line x1="3" y1="9" x2="19" y2="9" stroke="currentColor" stroke-width="1" opacity="0.4"/>
              <line x1="3" y1="13" x2="15" y2="13" stroke="currentColor" stroke-width="1" opacity="0.25"/>
            {/if}
          </svg>
          <span class="text-[9px] font-bold tracking-wide leading-none">{fmt.label}</span>
          <span class="text-[8px] leading-none opacity-60">{fmt.sublabel}</span>
        </button>
      {/each}
    </div>
  </div>

  <!-- ── How-to callout (stream offline) ────────────────────────────────────── -->
  {#if stream.status !== 'live'}
    <div class="flex items-start gap-2.5 px-3.5 py-3 rounded-lg bg-status-processing/5 border border-status-processing/20 text-[12px] text-text-secondary leading-relaxed">
      <svg class="w-4 h-4 text-status-processing shrink-0 mt-0.5" fill="none" viewBox="0 0 24 24" stroke="currentColor">
        <path stroke-linecap="round" stroke-linejoin="round" stroke-width="2" d="M13 16h-1v-4h-1m1-4h.01M21 12a9 9 0 11-18 0 9 9 0 0118 0z"/>
      </svg>
      <span>
        Stream is offline. Start streaming from OBS to <code class="font-mono text-text-primary bg-surface-elevated px-1 rounded">rtmp://localhost:1935/live</code> — clipping unlocks automatically once the feed is live.
        <br/><span class="text-text-muted text-[11px] mt-0.5 block">To clip recorded footage, go to <a href="/clips" class="text-accent hover:underline">Clips library</a> and open any clip.</span>
      </span>
    </div>
  {/if}

  <!-- ── Newsroom Quick Cut Presets ─────────────────────────────────────────── -->
  <div class="flex flex-col gap-1.5">
    <div class="flex items-center justify-between text-[11px] font-medium text-text-muted px-0.5">
      <span>Breaking Soundbites</span>
      <span>Broadcast Shows</span>
    </div>
    <div class="grid grid-cols-4 gap-1.5">
      {#each ([
        { s: 30,   label: '30s', key: '1', color: 'hover:border-accent/50 hover:text-accent' },
        { s: 60,   label: '1m',  key: '2', color: 'hover:border-status-live/50 hover:text-status-live' },
        { s: 120,  label: '2m',  key: '3', color: 'hover:border-status-processing/50 hover:text-status-processing' },
        { s: 300,  label: '5m',  key: '4', color: 'hover:border-border-strong' },
        { s: 600,  label: '10m', key: '5', color: 'hover:border-border-strong' },
        { s: 900,  label: '15m', key: '6', color: 'hover:border-border-strong' },
        { s: 1800, label: '30m', key: '7', color: 'hover:border-accent/50 hover:text-accent' },
        { s: 3600, label: '1h',  key: '8', color: 'hover:border-status-live/50 hover:text-status-live' },
      ] as const) as btn}
        <button
          on:click={() => executeQuickCut(btn.s, `Last ${btn.label}`)}
          disabled={isCutting}
          title="Save the last {btn.label} of the live stream (Key: {btn.key})"
          class="group flex flex-col items-center justify-center py-2 rounded-lg bg-surface-elevated border border-border {btn.color} hover:bg-surface-hover active:scale-[0.98] transition-all disabled:opacity-40"
        >
          <span class="text-xs font-bold text-text-primary group-hover:inherit transition-colors">{btn.label}</span>
          <span class="studio-key mt-0.5 transition-colors">{btn.key}</span>
        </button>
      {/each}
    </div>
  </div>

  <!-- ── DVR Timeline (collapsible) ──────────────────────────────────────────── -->
  <div class="flex flex-col gap-0">
    <button
      on:click={() => (showDvrTimeline = !showDvrTimeline)}
      class="flex items-center justify-between w-full px-3 py-2.5 rounded-lg border border-border bg-background hover:bg-surface-hover text-xs font-medium text-text-secondary transition-colors"
    >
      <span class="flex items-center gap-2">
        <svg class="w-3.5 h-3.5 text-text-muted" fill="none" viewBox="0 0 24 24" stroke="currentColor">
          <path stroke-linecap="round" stroke-linejoin="round" stroke-width="2" d="M4 6h16M4 10h16M4 14h16M4 18h16"/>
        </svg>
        Custom range (48h DVR Scrub)
        {#if showDvrTimeline}
          <span class="font-mono text-status-live text-[10px]">{formatTimecode(selectedDuration)}</span>
        {/if}
      </span>
      <svg class="w-3.5 h-3.5 transition-transform {showDvrTimeline ? 'rotate-180' : ''}" fill="none" viewBox="0 0 24 24" stroke="currentColor">
        <path stroke-linecap="round" stroke-linejoin="round" stroke-width="2" d="M19 9l-7 7-7-7"/>
      </svg>
    </button>

    {#if showDvrTimeline}
    <div class="flex flex-col gap-2.5 bg-background border border-t-0 border-border/60 rounded-b-lg px-3 pb-3 pt-2.5">
      <!-- Buffer Scope Selector & Readout -->
      <div class="flex items-center justify-between gap-1 pb-1 border-b border-border/40 flex-wrap">
        <span class="text-[10px] text-text-muted font-medium">48h DVR Scope:</span>
        <div class="flex items-center gap-1 flex-wrap">
          {#each ([{ s: 1800, l: '30m' }, { s: 3600, l: '1h' }, { s: 7200, l: '2h' }, { s: 14400, l: '4h' }, { s: 43200, l: '12h' }, { s: 86400, l: '24h' }, { s: 172800, l: '48h' }] as const) as win}
            <button
              on:click={() => setDvrBufferWindow(win.s)}
              class="px-1.5 py-0.5 rounded text-[10px] font-mono border transition-colors {dvrBufferWindowSecs === win.s ? 'bg-accent/20 border-accent text-accent font-bold' : 'bg-surface border-border text-text-muted hover:text-text-primary'}"
            >{win.l}</button>
          {/each}
        </div>
      </div>

      <!-- Duration readout -->
      <div class="flex items-center justify-between text-[11px] font-mono text-text-muted">
        <span>−{formatTimecode(dvrBufferWindowSecs)}</span>
        <span class="text-status-live font-bold text-xs">{formatTimecode(selectedDuration)} selected</span>
        <span class="text-accent font-bold">LIVE EDGE</span>
      </div>

    <!-- Waveform + selection zone -->
    <div class="relative h-16 bg-surface-elevated rounded-lg border border-border/60 overflow-hidden flex flex-col justify-end p-1 select-none">
      <div class="absolute inset-x-2 inset-y-1 flex items-end justify-between gap-[2px] opacity-30 pointer-events-none">
        {#each waveformPeaks as peak}
          <div class="flex-1 bg-gradient-to-t from-accent/80 via-accent/40 to-status-live/50 rounded-t" style="height: {peak * 100}%;"></div>
        {/each}
      </div>

      <!-- Selected region -->
      <div
        class="absolute top-0 bottom-0 bg-accent/10 border-x-2 border-accent/60 pointer-events-none"
        style="left: {(dvrSliderInSecs / dvrBufferWindowSecs) * 100}%; right: {100 - (dvrSliderOutSecs / dvrBufferWindowSecs) * 100}%;"
      >
        <div class="w-full h-full flex items-center justify-center">
          <span class="px-2 py-0.5 rounded bg-background/90 font-mono text-[10px] text-text-primary font-bold border border-border">
            {formatTimecode(selectedDuration)}
          </span>
        </div>
      </div>

      <!-- IN/OUT sliders — left half = IN, right half = OUT -->
      <div class="relative z-10 flex items-center justify-between pt-1">
        <input type="range" min="0" max={dvrBufferWindowSecs - 5} bind:value={dvrSliderInSecs}  class="w-1/2 accent-accent cursor-pointer" title="← Drag to set clip start (IN point)" />
        <input type="range" min={dvrSliderInSecs + 3} max={dvrBufferWindowSecs} bind:value={dvrSliderOutSecs} class="w-1/2 accent-accent cursor-pointer" title="Drag to set clip end (OUT point) →" />
      </div>
    </div>

      <!-- Quick presets -->
      <div class="flex items-center gap-1.5 flex-wrap">
        <span class="text-[10px] text-text-muted shrink-0">Quick:</span>
        {#each ([30, 60, 120, 300, 600, 900, 1800, 3600] as const) as secs}
          <button
            on:click={() => { dvrSliderInSecs = Math.max(0, dvrBufferWindowSecs - secs); dvrSliderOutSecs = dvrBufferWindowSecs; }}
            class="px-2 py-1 rounded bg-surface hover:bg-surface-hover text-text-secondary text-[10px] font-mono border border-border transition-colors"
          >{secs < 60 ? `${secs}s` : secs < 3600 ? `${secs/60}m` : `${secs/3600}h`}</button>
        {/each}
      </div>

      <!-- ── Custom period ────────────────────────────────────────────────────── -->
      <div class="flex flex-col gap-1.5 pt-1 border-t border-border/40">
        <span class="text-[10px] text-text-muted font-medium">Custom period</span>
        <div class="flex items-center gap-2">
          <!-- H -->
          <div class="flex items-center gap-1">
            <input
              type="number" min="0" max="4"
              value={Math.floor(selectedDuration / 3600)}
              on:change={(e) => {
                const h = Math.max(0, Math.min(4, parseInt((e.target as HTMLInputElement).value) || 0));
                const cur = selectedDuration;
                const newSecs = h * 3600 + (cur % 3600);
                dvrSliderInSecs = Math.max(0, dvrBufferWindowSecs - Math.min(dvrBufferWindowSecs, newSecs));
                dvrSliderOutSecs = dvrBufferWindowSecs;
              }}
              class="input w-12 text-center font-mono text-xs py-1 px-1"
            />
            <span class="text-[10px] text-text-muted">h</span>
          </div>
          <!-- M -->
          <div class="flex items-center gap-1">
            <input
              type="number" min="0" max="59"
              value={Math.floor((selectedDuration % 3600) / 60)}
              on:change={(e) => {
                const m = Math.max(0, Math.min(59, parseInt((e.target as HTMLInputElement).value) || 0));
                const s = selectedDuration % 60;
                const newSecs = Math.floor(selectedDuration / 3600) * 3600 + m * 60 + s;
                dvrSliderInSecs = Math.max(0, dvrBufferWindowSecs - Math.min(dvrBufferWindowSecs - 3, newSecs));
                dvrSliderOutSecs = dvrBufferWindowSecs;
              }}
              class="input w-12 text-center font-mono text-xs py-1 px-1"
            />
            <span class="text-[10px] text-text-muted">m</span>
          </div>
          <!-- S -->
          <div class="flex items-center gap-1">
            <input
              type="number" min="0" max="59"
              value={selectedDuration % 60}
              on:change={(e) => {
                const s = Math.max(0, Math.min(59, parseInt((e.target as HTMLInputElement).value) || 0));
                const m = Math.floor((selectedDuration % 3600) / 60);
                const newSecs = Math.floor(selectedDuration / 3600) * 3600 + m * 60 + s;
                dvrSliderInSecs = Math.max(0, dvrBufferWindowSecs - Math.min(dvrBufferWindowSecs - 3, Math.max(3, newSecs)));
                dvrSliderOutSecs = dvrBufferWindowSecs;
              }}
              class="input w-12 text-center font-mono text-xs py-1 px-1"
            />
            <span class="text-[10px] text-text-muted">s</span>
          </div>
          <span class="text-[10px] text-text-muted font-mono ml-1">= {formatTimecode(selectedDuration)}</span>
        </div>
      </div>

      <!-- Cut button -->
      <button on:click={executeTimelineCut} disabled={isCutting} class="btn-primary btn-sm w-full flex items-center justify-center gap-1.5">
        <svg class="w-3.5 h-3.5" fill="none" viewBox="0 0 24 24" stroke="currentColor">
          <path stroke-linecap="round" stroke-linejoin="round" stroke-width="2.5" d="M14.121 14.121L19 19m-7-7l7-7m-7 7l-2.879 2.879M12 12L9.121 9.121m0 5.758a3 3 0 10-4.243 4.243 3 3 0 004.243-4.243zm0-5.758a3 3 0 10-4.243-4.243 3 3 0 004.243 4.243z"/>
        </svg>
        {isCutting && activeAction === 'timeline' ? 'Extracting…' : `Cut ${formatTimecode(selectedDuration)}`}
      </button>
    </div>
    {/if}
  </div>

  <!-- ── Live Marker (collapsible) ──────────────────────────────────────────── -->
  <div class="flex flex-col gap-0">
    <button
      on:click={() => (showLiveMarker = !showLiveMarker)}
      class="flex items-center justify-between w-full px-3 py-2.5 rounded-lg border border-border bg-background hover:bg-surface-hover text-xs font-medium text-text-secondary transition-colors {inMarkerTime ? 'border-accent/40' : ''}"
    >
      <span class="flex items-center gap-2">
        <svg class="w-3.5 h-3.5 text-text-muted" fill="none" viewBox="0 0 24 24" stroke="currentColor">
          <path stroke-linecap="round" stroke-linejoin="round" stroke-width="2" d="M15 10l4.553-2.069A1 1 0 0121 8.82v6.36a1 1 0 01-1.447.894L15 14M3 8a2 2 0 012-2h8a2 2 0 012 2v8a2 2 0 01-2 2H5a2 2 0 01-2-2V8z"/>
        </svg>
        Mark IN / OUT
        {#if inMarkerTime}
          <span class="w-1.5 h-1.5 rounded-full bg-accent animate-ping"></span>
          <span class="font-mono text-accent font-bold text-[10px]">REC {formatTimecode(elapsedMarkedSecs)}</span>
        {/if}
      </span>
      <svg class="w-3.5 h-3.5 transition-transform {showLiveMarker ? 'rotate-180' : ''}" fill="none" viewBox="0 0 24 24" stroke="currentColor">
        <path stroke-linecap="round" stroke-linejoin="round" stroke-width="2" d="M19 9l-7 7-7-7"/>
      </svg>
    </button>

    {#if showLiveMarker}
    <div class="bg-background border border-t-0 border-border/60 rounded-b-lg px-3 pb-3 pt-2.5">
      <div class="grid grid-cols-2 gap-2">
        {#if !inMarkerTime}
          <button on:click={setInMarker} class="btn-secondary btn-sm py-2 text-xs font-semibold flex items-center justify-center gap-1.5 hover:border-status-live/60 hover:text-status-live">
            <span class="w-1.5 h-1.5 rounded-full bg-status-live"></span>
            Set IN <kbd class="text-[9px] ml-1">I</kbd>
          </button>
        {:else}
          <button on:click={clearInMarker} class="btn-danger btn-sm py-2 text-xs font-semibold flex items-center justify-center gap-1.5">
            ✕ Cancel
          </button>
        {/if}
        <button
          on:click={setOutAndClip}
          disabled={!inMarkerTime || isCutting}
          class="btn-primary btn-sm py-2 text-xs font-bold flex items-center justify-center gap-1.5 disabled:opacity-30 {inMarkerTime ? 'animate-pulse' : ''}"
        >
          <svg class="w-3 h-3" fill="currentColor" viewBox="0 0 24 24"><path d="M6 19h4V5H6v14zm8-14v14h4V5h-4z"/></svg>
          Set OUT & Save <kbd class="text-[9px] ml-1">O</kbd>
        </button>
      </div>
    </div>
    {/if}
  </div>

  <!-- ── Broadcast Rundown / Schedule Timecode (collapsible) ───────────────────── -->
  <div class="flex flex-col gap-0">
    <button
      on:click={() => {
        showScheduleRange = !showScheduleRange;
        if (showScheduleRange && !scheduleStartTimeStr) initScheduleTimeDefaults();
      }}
      class="flex items-center justify-between w-full px-3 py-2.5 rounded-lg border border-border bg-background hover:bg-surface-hover text-xs font-medium text-text-secondary transition-colors"
    >
      <span class="flex items-center gap-2">
        <svg class="w-3.5 h-3.5 text-text-muted" fill="none" viewBox="0 0 24 24" stroke="currentColor">
          <path stroke-linecap="round" stroke-linejoin="round" stroke-width="2" d="M12 8v4l3 3m6-3a9 9 0 11-18 0 9 9 0 0118 0z" />
        </svg>
        Broadcast Schedule (48h Wall-Clock Rundown)
      </span>
      <svg class="w-3.5 h-3.5 transition-transform {showScheduleRange ? 'rotate-180' : ''}" fill="none" viewBox="0 0 24 24" stroke="currentColor">
        <path stroke-linecap="round" stroke-linejoin="round" stroke-width="2" d="M19 9l-7 7-7-7"/>
      </svg>
    </button>

    {#if showScheduleRange}
    <div class="flex flex-col gap-2.5 bg-background border border-t-0 border-border/60 rounded-b-lg px-3 pb-3 pt-2.5">
      <!-- Quick rundown presets -->
      <div class="flex items-center gap-1.5 flex-wrap">
        <span class="text-[10px] text-text-muted shrink-0">Rundown:</span>
        <button on:click={() => setSchedulePreset(15)} class="px-2 py-0.5 rounded bg-surface text-text-secondary text-[10px] font-mono border border-border hover:bg-surface-hover transition-colors">-15m Block</button>
        <button on:click={() => setSchedulePreset(30)} class="px-2 py-0.5 rounded bg-surface text-text-secondary text-[10px] font-mono border border-border hover:bg-surface-hover transition-colors">-30m Bulletin</button>
        <button on:click={() => setSchedulePreset(60)} class="px-2 py-0.5 rounded bg-surface text-text-secondary text-[10px] font-mono border border-border hover:bg-surface-hover transition-colors">-1h Program</button>
      </div>

      <!-- Timecode inputs -->
      <div class="grid grid-cols-2 gap-2">
        <div class="flex flex-col gap-1">
          <label for="sched-start" class="text-[10px] text-text-muted uppercase font-mono tracking-wider">Start Time (HH:MM:SS)</label>
          <input id="sched-start" type="text" bind:value={scheduleStartTimeStr} placeholder="14:00:00" class="input font-mono text-xs py-1.5 px-2" />
        </div>
        <div class="flex flex-col gap-1">
          <label for="sched-end" class="text-[10px] text-text-muted uppercase font-mono tracking-wider">End Time (HH:MM:SS)</label>
          <input id="sched-end" type="text" bind:value={scheduleEndTimeStr} placeholder="14:30:00" class="input font-mono text-xs py-1.5 px-2" />
        </div>
      </div>

      <!-- Cut Schedule Range Button -->
      <button
        on:click={executeScheduleRangeCut}
        disabled={isCutting}
        class="btn-primary btn-sm w-full flex items-center justify-center gap-1.5"
      >
        <svg class="w-3.5 h-3.5" fill="none" viewBox="0 0 24 24" stroke="currentColor">
          <path stroke-linecap="round" stroke-linejoin="round" stroke-width="2.5" d="M14.121 14.121L19 19m-7-7l7-7m-7 7l-2.879 2.879M12 12L9.121 9.121m0 5.758a3 3 0 10-4.243 4.243 3 3 0 004.243-4.243zm0-5.758a3 3 0 10-4.243-4.243 3 3 0 004.243 4.243z"/>
        </svg>
        {isCutting && activeAction === 'schedule' ? 'Extracting Broadcast Segment…' : 'Cut Scheduled Broadcast Block'}
      </button>
    </div>
    {/if}
  </div>

  <!-- ── Clip Title ──────────────────────────────────────────────────────────── -->
  <div class="flex flex-col gap-1.5">
    <input
      type="text"
      bind:value={clipTitleInput}
      placeholder="Clip title (optional)"
      class="input text-xs"
    />

    <div class="flex items-center gap-1.5 flex-wrap pt-0.5">
      {#each QUICK_TAGS as tag}
        <button
          on:click={() => applyTag(tag)}
          class="px-2 py-0.5 rounded text-[10px] font-mono bg-surface-elevated hover:bg-surface-hover text-text-muted hover:text-text-secondary border border-border hover:border-border-strong transition-colors"
        >
          {tag}
        </button>
      {/each}
    </div>
  </div>

  <!-- ── 5. Session Rack ────────────────────────────────────────────────────── -->
  {#if sessionClips.length > 0}
    <div class="flex flex-col gap-2 pt-2 border-t border-border/60">
      <div class="flex items-center justify-between">
        <span class="section-label mb-0">Session ({sessionClips.length})</span>
        <span class="text-[10px] text-status-live font-mono font-medium">MP4 ready</span>
      </div>

      <div class="flex flex-col gap-1.5 max-h-56 overflow-y-auto pr-1">
        {#each sessionClips as item (item.id)}
          <div class="flex items-center gap-2 p-2.5 rounded-lg bg-surface-elevated border border-border hover:border-border-strong transition-all">
            <!-- Thumbnail / spinner -->
            <div class="w-14 h-9 rounded bg-background relative overflow-hidden shrink-0 border border-border flex items-center justify-center">
              {#if item.status === 'ready'}
                <img
                  src={`${PUBLIC_API_URL}/v1/dev/mock-storage/org/${$currentOrgId}/thumbnails/${item.id}/output_thumb.jpg`}
                  alt=""
                  class="w-full h-full object-cover"
                  on:error={(e) => { (e.currentTarget as HTMLElement).style.display = 'none'; }}
                />
                <span class="absolute bottom-0.5 right-0.5 bg-black/80 text-[8px] font-mono px-1 rounded text-text-primary">
                  {formatTimecode(item.duration)}
                </span>
              {:else}
                <div class="w-3 h-3 rounded-full border-2 border-accent border-t-transparent animate-spin"></div>
              {/if}
            </div>

            <!-- Details -->
            <div class="flex-1 min-w-0">
              <h4 class="text-xs font-semibold text-text-primary truncate">{item.title}</h4>
              <div class="flex items-center gap-1.5 mt-0.5 text-[10px] text-text-muted">
                <span class="font-mono">{item.aspect}</span>
                <span>·</span>
                {#if item.status === 'ready'}
                  <span class="text-status-live font-semibold">Ready</span>
                {:else if item.status === 'encoding'}
                  <span class="text-yellow-400 font-medium">Re-encoding {item.exportAspect ?? item.aspect}…</span>
                {:else if item.status === 'failed'}
                  <span class="text-red-400 font-semibold">Failed</span>
                {:else}
                  <span class="text-status-processing font-medium capitalize">{item.status}…</span>
                {/if}
              </div>
            </div>

            <!-- Actions -->
            <div class="flex items-center gap-1 shrink-0">
              {#if item.status === 'ready'}
                <button
                  on:click={() => (previewClip = item)}
                  title="Preview clip"
                  class="p-1.5 rounded bg-surface hover:bg-surface-hover text-text-muted hover:text-text-primary border border-border transition-colors"
                  aria-label="Preview clip"
                >
                  <svg class="w-3.5 h-3.5" fill="currentColor" viewBox="0 0 24 24">
                    <path d="M8 5v14l11-7z"/>
                  </svg>
                </button>

                <button
                  on:click={() => copyClipLink(item)}
                  title="Copy video link"
                  class="p-1.5 rounded bg-surface hover:bg-surface-hover text-text-muted hover:text-text-primary border border-border transition-colors"
                  aria-label="Copy video link"
                >
                  <svg class="w-3.5 h-3.5" fill="none" viewBox="0 0 24 24" stroke="currentColor">
                    <path stroke-linecap="round" stroke-linejoin="round" stroke-width="2" d="M8 16H6a2 2 0 01-2-2V6a2 2 0 012-2h8a2 2 0 012 2v2m-6 12h8a2 2 0 002-2v-8a2 2 0 00-2-2h-8a2 2 0 00-2 2v8a2 2 0 002 2z" />
                  </svg>
                </button>

                <button
                  on:click={() => downloadClipItem(item)}
                  title="Download MP4"
                  class="p-1.5 rounded bg-status-live/10 hover:bg-status-live/20 text-status-live border border-status-live/20 transition-colors"
                  aria-label="Download MP4"
                >
                  <svg class="w-3.5 h-3.5" fill="none" viewBox="0 0 24 24" stroke="currentColor">
                    <path stroke-linecap="round" stroke-linejoin="round" stroke-width="2" d="M4 16v1a3 3 0 003 3h10a3 3 0 003-3v-1m-4-4l-4 4m0 0l-4-4m4 4V4"/>
                  </svg>
                </button>
              {/if}
            </div>
          </div>
        {/each}
      </div>
    </div>
  {/if}
</div>

<!-- ── Clip Preview Modal ─────────────────────────────────────────────────── -->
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
    <div class="card w-full max-w-3xl overflow-hidden flex flex-col shadow-card-hover">
      <!-- Header -->
      <div class="px-5 py-4 border-b border-border flex items-center justify-between gap-4">
        <div class="min-w-0">
          <h2 class="text-sm font-semibold text-text-primary truncate">{previewClip.title}</h2>
          <p class="text-xs text-text-muted font-mono mt-0.5">{formatTimecode(previewClip.duration)} · {previewClip.id}</p>
        </div>
        <button
          on:click={() => (previewClip = null)}
          class="btn-ghost btn-icon shrink-0"
          aria-label="Close preview"
        >
          <svg class="w-4 h-4" fill="none" viewBox="0 0 24 24" stroke="currentColor">
            <path stroke-linecap="round" stroke-linejoin="round" stroke-width="2" d="M6 18L18 6M6 6l12 12"/>
          </svg>
        </button>
      </div>

      <!-- Video -->
      <div class="aspect-video bg-background flex items-center justify-center">
        {#if previewClip.downloadUrl}
          <!-- svelte-ignore a11y_media_has_caption -->
          <video src={previewClip.downloadUrl} controls autoplay class="w-full h-full object-contain"></video>
        {:else}
          <span class="text-text-muted text-xs">Clip not yet ready for playback.</span>
        {/if}
      </div>

      <!-- Footer -->
      <div class="px-5 py-3 border-t border-border flex items-center justify-between text-xs">
        <span class="text-text-muted font-mono">H.264 / AAC · Master Quality</span>
        <button
          on:click={() => previewClip && downloadClipItem(previewClip)}
          class="btn-primary btn-sm flex items-center gap-1.5"
        >
          <svg class="w-3.5 h-3.5" fill="none" viewBox="0 0 24 24" stroke="currentColor">
            <path stroke-linecap="round" stroke-linejoin="round" stroke-width="2" d="M4 16v1a3 3 0 003 3h10a3 3 0 003-3v-1m-4-4l-4 4m0 0l-4-4m4 4V4"/>
          </svg>
          Download MP4
        </button>
      </div>
    </div>
  </div>
{/if}
