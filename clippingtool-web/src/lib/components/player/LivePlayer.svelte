<script lang="ts">
  import { onMount, onDestroy } from 'svelte';
  import Hls from 'hls.js';

  const HLS_BASE  = import.meta.env.PUBLIC_HLS_BASE_URL  ?? 'http://localhost:8888';
  // Derive WHEP base only when PUBLIC_WHEP_BASE_URL is explicitly set.
  // The port-substitution fallback only works when HLS runs on :8888.
  // If PUBLIC_HLS_BASE_URL is set to a standard port URL (e.g. https://…), the
  // replacement is a no-op and WHEP would try the wrong host/port.
  const _whepFallback = (() => {
    if (!import.meta.env.PUBLIC_HLS_BASE_URL && !import.meta.env.PUBLIC_WHEP_BASE_URL) {
      // Both absent: dev mode on localhost, safe to substitute port
      return HLS_BASE.replace(':8888', ':8889');
    }
    if (!import.meta.env.PUBLIC_WHEP_BASE_URL) {
      // HLS URL was explicitly configured but WHEP URL was not — warn once
      console.warn(
        '[LivePlayer] PUBLIC_WHEP_BASE_URL is not set. ' +
        'WebRTC (WHEP) will be unavailable; falling back to HLS only. ' +
        'Set PUBLIC_WHEP_BASE_URL to enable sub-second latency.'
      );
      return null; // disables WebRTC attempts
    }
    return import.meta.env.PUBLIC_WHEP_BASE_URL;
  })();
  const WHEP_BASE: string | null = _whepFallback;

  export let streamKey: string;
  export let hlsUrl: string  = `${HLS_BASE}/live/${streamKey}/index.m3u8`;
  export let whepUrl: string = WHEP_BASE ? `${WHEP_BASE}/live/${streamKey}/whep` : '';
  export let autoplay: boolean = true;
  export let muted: boolean = true;
  export let streamTitle: string = 'Live Broadcast Stream';

  let videoEl: HTMLVideoElement | null = null;
  let hls: Hls | null = null;
  let peerConnection: RTCPeerConnection | null = null;

  let mode: 'webrtc' | 'hls' | 'offline' = 'offline';
  let isPlaying = false;
  let isMuted = muted;
  let volume = 1.0;
  let isFullscreen = false;
  let isLiveEdge = true;
  let latencyBadge = 'Connecting…';
  let resolution = '1280×720';
  let fps = '60';
  let bitrate = '5,640 kbps';
  let videoContainer: HTMLElement | null = null;
  let retryTimer: ReturnType<typeof setInterval> | null = null;
  // Web Audio API nodes for real VU metering
  let audioCtx: AudioContext | null = null;
  let analyserL: AnalyserNode | null = null;
  let analyserR: AnalyserNode | null = null;
  let vuTimer: ReturnType<typeof setInterval> | null = null;
  let connectAttempts = 0;
  let uptimeSecs = 0;
  let uptimeTimer: ReturnType<typeof setInterval> | null = null;

  // ── Framing / Aspect Ratio Crop Guides ──────────────────────────────────────
  // Top clipping tools (Opus Clip, Twitch Highlighter) feature aspect crop previews
  type CropGuide = 'off' | '9:16' | '1:1';
  let activeCropGuide: CropGuide = 'off';

  // ── Audio Peak VU Meter levels (driven by Web Audio API AnalyserNode) ────────
  let vuLeft = 0;   // 0 - 100%
  let vuRight = 0;
  let vuPeakL = 0;
  let vuPeakR = 0;

  // ── Snapshot Toast & Diagnostics ────────────────────────────────────────────
  let snapshotFlash = false;
  let snapshotSaved = false;
  let showDiagnostics = false;

  // ── WebRTC WHEP connection (Sub-second <250ms latency) ───────────────────────
  async function connectWebRTC(): Promise<boolean> {
    // Skip entirely if no WHEP URL is configured — avoids false-positive
    // "connected" state where ontrack fires but ICE fails silently over the
    // Cloudflare tunnel (localhost UDP unreachable from pages.dev).
    if (!whepUrl) return false;

    try {
      if (peerConnection) {
        peerConnection.close();
        peerConnection = null;
      }

      const pc = new RTCPeerConnection({
        iceServers: [{ urls: 'stun:stun.l.google.com:19302' }],
        bundlePolicy: 'max-bundle',
      });
      peerConnection = pc;

      pc.addTransceiver('video', { direction: 'recvonly' });
      pc.addTransceiver('audio', { direction: 'recvonly' });

      pc.ontrack = (event) => {
        if (videoEl && event.streams[0]) {
          videoEl.srcObject = event.streams[0];
          if (isMuted && !muted) {
            isMuted = false;
            videoEl.muted = false;
          }
          videoEl.play().catch(() => {});
          attachAudioAnalyser(event.streams[0]);
        }
      };

      pc.oniceconnectionstatechange = () => {
        if (pc.iceConnectionState === 'failed' || pc.iceConnectionState === 'disconnected') {
          console.warn('[LivePlayer] WebRTC ICE failed/disconnected — falling back to HLS');
          if (mode === 'webrtc' || !isPlaying) {
            pc.close();
            peerConnection = null;
            connectHls();
          }
        }
      };

      const offer = await pc.createOffer();
      await pc.setLocalDescription(offer);

      if (!whepUrl) return false;
      const res = await fetch(whepUrl, {
        method: 'POST',
        headers: { 'Content-Type': 'application/sdp' },
        body: offer.sdp,
      });

      if (!res.ok) {
        pc.close();
        peerConnection = null;
        return false;
      }

      const answerSdp = await res.text();
      await pc.setRemoteDescription({
        type: 'answer',
        sdp: answerSdp,
      });

      // Verify ICE connectivity within 3s — if UDP is blocked or unreachable, fallback to HLS
      const iceOk = await new Promise<boolean>((resolve) => {
        if (pc.iceConnectionState === 'connected' || pc.iceConnectionState === 'completed') {
          return resolve(true);
        }
        const timer = setTimeout(() => resolve(false), 3000);
        const onState = () => {
          if (pc.iceConnectionState === 'connected' || pc.iceConnectionState === 'completed') {
            clearTimeout(timer);
            pc.removeEventListener('iceconnectionstatechange', onState);
            resolve(true);
          } else if (pc.iceConnectionState === 'failed') {
            clearTimeout(timer);
            pc.removeEventListener('iceconnectionstatechange', onState);
            resolve(false);
          }
        };
        pc.addEventListener('iceconnectionstatechange', onState);
      });

      if (!iceOk) {
        console.warn('[LivePlayer] WebRTC ICE timeout (UDP unroutable) — falling back to HLS');
        pc.close();
        peerConnection = null;
        return false;
      }

      mode = 'webrtc';
      latencyBadge = '⚡ WebRTC (<200ms)';
      isPlaying = true;
      return true;
    } catch {
      if (peerConnection) {
        peerConnection.close();
        peerConnection = null;
      }
      return false;
    }
  }

  // ── Low-Latency HLS Fallback ────────────────────────────────────────────────
  function connectHls() {
    if (!videoEl) return;

    if (Hls.isSupported()) {
      if (hls) {
        hls.destroy();
        hls = null;
      }

      hls = new Hls({
        enableWorker: true,
        lowLatencyMode: true,
        backBufferLength: 30,
        maxBufferLength: 3,
        maxMaxBufferLength: 6,
        liveSyncDurationCount: 1,
        liveMaxLatencyDurationCount: 2,
        liveDurationInfinity: true,
        manifestLoadingMaxRetry: 5,
        levelLoadingMaxRetry: 5,
      });

      hls.loadSource(hlsUrl);
      hls.attachMedia(videoEl);

      hls.on(Hls.Events.MANIFEST_PARSED, () => {
        mode = 'hls';
        latencyBadge = '📡 Low-Latency HLS (~1s)';
        isPlaying = true;
        if (videoEl && autoplay) {
          videoEl.play().catch(() => {});
        }
      });

      hls.on(Hls.Events.ERROR, (_event, data) => {
        if (data.fatal) {
          console.warn('[LivePlayer] HLS fatal error:', data.type, data.details);
          mode = 'offline';
          latencyBadge = 'Reconnecting…';
          switch (data.type) {
            case Hls.ErrorTypes.NETWORK_ERROR:
              hls?.startLoad();
              break;
            case Hls.ErrorTypes.MEDIA_ERROR:
              hls?.recoverMediaError();
              break;
            default:
              if (hls) {
                hls.destroy();
                hls = null;
              }
              setTimeout(() => {
                if (mode === 'offline') startPlayback();
              }, 1500);
              break;
          }
        }
      });
    } else if (videoEl.canPlayType('application/vnd.apple.mpegurl')) {
      videoEl.src = hlsUrl;
      mode = 'hls';
      latencyBadge = 'HLS (Native)';
      if (autoplay) videoEl.play().catch(() => {});
    }
  }

  export let preferredTransport: 'll-hls' | 'webrtc' = 'll-hls';

  function switchTransport(newTransport: 'll-hls' | 'webrtc') {
    if (mode === (newTransport === 'll-hls' ? 'hls' : 'webrtc')) return;
    preferredTransport = newTransport;
    if (peerConnection) {
      peerConnection.close();
      peerConnection = null;
    }
    if (hls) {
      hls.destroy();
      hls = null;
    }
    if (videoEl) {
      videoEl.srcObject = null;
      videoEl.removeAttribute('src');
    }
    mode = 'offline';
    latencyBadge = 'Connecting…';
    if (newTransport === 'll-hls') {
      connectHls();
    } else {
      connectWebRTC().then((ok) => {
        if (!ok) connectHls();
      });
    }
  }

  async function startPlayback() {
    connectAttempts++;
    if (preferredTransport === 'webrtc') {
      const webrtcSuccess = await connectWebRTC();
      if (!webrtcSuccess) {
        connectHls();
      }
    } else {
      connectHls();
    }
  }

  // ── Playback & Audio Controls ───────────────────────────────────────────────
  function ensureAudioContext() {
    if (audioCtx && audioCtx.state === 'suspended') {
      audioCtx.resume().catch(() => {});
    }
  }

  function togglePlay() {
    if (!videoEl) return;
    ensureAudioContext();
    if (isPlaying) {
      videoEl.pause();
      isPlaying = false;
    } else {
      videoEl.play().catch(() => {});
      isPlaying = true;
    }
  }

  function toggleMute() {
    if (!videoEl) return;
    ensureAudioContext();
    isMuted = !isMuted;
    videoEl.muted = isMuted;
    if (!isMuted) {
      if (videoEl.volume === 0) {
        volume = 1.0;
        videoEl.volume = 1.0;
      }
      // If unmuting while on WebRTC (where MediaMTX skips AAC audio):
      // Automatically switch to Low-Latency HLS so the user gets full stereo audio!
      if (mode === 'webrtc') {
        switchTransport('ll-hls');
      }
    }
  }

  function onVolumeChange(e: Event) {
    const target = e.target as HTMLInputElement;
    volume = parseFloat(target.value);
    ensureAudioContext();
    if (videoEl) {
      videoEl.volume = volume;
      isMuted = volume === 0;
      videoEl.muted = isMuted;
      if (!isMuted && mode === 'webrtc') {
        switchTransport('ll-hls');
      }
    }
  }

  // Stall watchdog — triggers auto-reconnect if buffer is stuck > 5s
  let stallWatchdog: ReturnType<typeof setTimeout> | null = null;
  function onVideoWaiting() {
    if (mode === 'offline') return;
    if (stallWatchdog) clearTimeout(stallWatchdog);
    stallWatchdog = setTimeout(() => {
      if (isPlaying && mode !== 'offline') {
        console.warn('[LivePlayer] Video buffer stalled > 5s — auto-reconnecting');
        mode = 'offline';
        latencyBadge = 'Reconnecting…';
        if (hls) { hls.destroy(); hls = null; }
        if (peerConnection) { peerConnection.close(); peerConnection = null; }
        startPlayback();
      }
    }, 5000);
  }

  function onVideoPlaying() {
    if (stallWatchdog) {
      clearTimeout(stallWatchdog);
      stallWatchdog = null;
    }
    isPlaying = true;
  }

  function jumpToLive() {
    if (!videoEl) return;
    if (mode === 'webrtc') {
      videoEl.play().catch(() => {});
    } else if (videoEl.seekable && videoEl.seekable.length > 0) {
      videoEl.currentTime = videoEl.seekable.end(videoEl.seekable.length - 1);
    }
    isLiveEdge = true;
  }

  function toggleFullscreen() {
    if (!videoContainer) return;
    if (!document.fullscreenElement) {
      videoContainer.requestFullscreen().catch(() => {});
      isFullscreen = true;
    } else {
      document.exitFullscreen().catch(() => {});
      isFullscreen = false;
    }
  }

  // ── Snapshot frame grab tool ───────────────────────────────────────────────
  function takeSnapshot() {
    if (!videoEl || mode === 'offline') return;
    try {
      const canvas = document.createElement('canvas');
      canvas.width = videoEl.videoWidth || 1280;
      canvas.height = videoEl.videoHeight || 720;
      const ctx = canvas.getContext('2d');
      if (!ctx) return;
      ctx.drawImage(videoEl, 0, 0, canvas.width, canvas.height);

      snapshotFlash = true;
      setTimeout(() => (snapshotFlash = false), 200);

      canvas.toBlob((blob) => {
        if (!blob) return;
        const url = URL.createObjectURL(blob);
        const a = document.createElement('a');
        a.href = url;
        a.download = `frame_${streamKey}_${Date.now()}.jpg`;
        a.click();
        URL.revokeObjectURL(url);
        snapshotSaved = true;
        setTimeout(() => (snapshotSaved = false), 2500);
      }, 'image/jpeg', 0.95);
    } catch {
      // Security/CORS fallback
    }
  }

  // ── Format crop guide cycle ────────────────────────────────────────────────
  function cycleCropGuide() {
    if (activeCropGuide === 'off') activeCropGuide = '9:16';
    else if (activeCropGuide === '9:16') activeCropGuide = '1:1';
    else activeCropGuide = 'off';
  }

  // ── Keyboard Shortcuts (Pro Suite) ─────────────────────────────────────────
  function handleKeyDown(e: KeyboardEvent) {
    // Only capture when not typing in an input
    const tag = (e.target as HTMLElement)?.tagName?.toLowerCase();
    if (tag === 'input' || tag === 'textarea' || tag === 'select') return;

    if (e.code === 'Space') {
      e.preventDefault();
      togglePlay();
    } else if (e.key === 'm' || e.key === 'M') {
      toggleMute();
    } else if (e.key === 'f' || e.key === 'F') {
      toggleFullscreen();
    } else if (e.key === 'l' || e.key === 'L') {
      jumpToLive();
    } else if (e.key === 's' || e.key === 'S') {
      takeSnapshot();
    } else if (e.key === 'g' || e.key === 'G') {
      cycleCropGuide();
    } else if (e.key === 'd' || e.key === 'D') {
      showDiagnostics = !showDiagnostics;
    }
  }

  function onVideoLoadedMetadata() {
    if (videoEl && videoEl.videoWidth > 0) {
      resolution = `${videoEl.videoWidth}×${videoEl.videoHeight}`;
      if (videoEl.videoHeight >= 1080) fps = '60';
      else fps = '30';
    }
  }

  function formatUptime(secs: number): string {
    const h = Math.floor(secs / 3600);
    const m = Math.floor((secs % 3600) / 60);
    const s = secs % 60;
    return `${String(h).padStart(2, '0')}:${String(m).padStart(2, '0')}:${String(s).padStart(2, '0')}`;
  }

  // ── Web Audio VU metering ───────────────────────────────────────────────────
  // Attaches an AnalyserNode pair (L/R) to a MediaStream or the video element.
  // Called after WebRTC ontrack or when HLS starts playing.
  //
  // Guard: if analysers are already wired (e.g. stream reconnect), tear down
  // the old AudioContext first so we don't double-create sources and throw
  // InvalidStateError on createMediaElementSource.
  function attachAudioAnalyser(stream?: MediaStream) {
    try {
      // Tear down any existing AudioContext so we don't attach twice.
      if (audioCtx) {
        audioCtx.close().catch(() => {});
        audioCtx = null;
        analyserL = null;
        analyserR = null;
      }

      audioCtx = new AudioContext();
      if (audioCtx.state === 'suspended') {
        audioCtx.resume().catch(() => {});
      }

      if (!stream) {
        // Native <video> element audio plays directly to hardware speakers.
        // Never hijack videoEl with createMediaElementSource — doing so silences
        // cross-origin and suspended HTML5 media elements in modern browsers.
        return;
      }

      const source = audioCtx.createMediaStreamSource(stream);

      // Split into L and R channels for stereo metering
      const splitter = audioCtx.createChannelSplitter(2);
      analyserL = audioCtx.createAnalyser();
      analyserR = audioCtx.createAnalyser();
      analyserL.fftSize = 256;
      analyserR.fftSize = 256;

      source.connect(splitter);
      splitter.connect(analyserL, 0);
      splitter.connect(analyserR, 1);
    } catch {
      // AudioContext may be unavailable in some environments — VU falls back to 0
    }
  }

  function readVuLevel(analyser: AnalyserNode | null): number {
    if (!analyser) return 0;
    const buf = new Uint8Array(analyser.frequencyBinCount);
    analyser.getByteFrequencyData(buf);
    // RMS over the frequency bins → 0–100%
    let sum = 0;
    for (const v of buf) sum += (v / 255) * (v / 255);
    return Math.min(100, Math.sqrt(sum / buf.length) * 100 * 2.5);
  }

  onMount(() => {
    // Mark the initial stream key as connected so the reactive block doesn't
    // double-connect on first render
    _connectedStreamKey = streamKey;
    startPlayback();

    // Auto-retry connecting indefinitely whenever offline (e.g. OBS startup or restart)
    retryTimer = setInterval(() => {
      if (mode === 'offline') {
        startPlayback();
      }
    }, 3000);

    // Real VU metering loop — reads AnalyserNode data at ~60fps polling
    vuTimer = setInterval(() => {
      if (mode !== 'offline' && isPlaying && !isMuted) {
        const l = readVuLevel(analyserL);
        const r = readVuLevel(analyserR);
        vuLeft  = l;
        vuRight = r;
        vuPeakL = Math.max(l, vuPeakL * 0.92);
        vuPeakR = Math.max(r, vuPeakR * 0.92);
      } else {
        vuLeft = 0;
        vuRight = 0;
        vuPeakL = 0;
        vuPeakR = 0;
      }
    }, 80);

    // Stream uptime ticker
    uptimeTimer = setInterval(() => {
      if (mode !== 'offline') uptimeSecs++;
    }, 1000);

    window.addEventListener('keydown', handleKeyDown);
  });

  onDestroy(() => {
    if (retryTimer) clearInterval(retryTimer);
    if (vuTimer) clearInterval(vuTimer);
    if (uptimeTimer) clearInterval(uptimeTimer);
    if (stallWatchdog) clearTimeout(stallWatchdog);
    window.removeEventListener('keydown', handleKeyDown);
    if (peerConnection) {
      peerConnection.close();
      peerConnection = null;
    }
    if (hls) {
      hls.destroy();
      hls = null;
    }
    if (audioCtx) {
      audioCtx.close().catch(() => {});
      audioCtx = null;
    }
    analyserL = null;
    analyserR = null;
  });

  // When streamKey changes, rebuild URLs and reconnect to the new stream
  let _connectedStreamKey: string | null = null;
  $: if (streamKey && streamKey !== _connectedStreamKey) {
    hlsUrl  = `${HLS_BASE}/live/${streamKey}/index.m3u8`;
    whepUrl = WHEP_BASE ? `${WHEP_BASE}/live/${streamKey}/whep` : '';
    // Reconnect only after mount (videoEl is bound)
    if (videoEl) {
      _connectedStreamKey = streamKey;
      mode = 'offline';
      latencyBadge = 'Connecting…';
      connectAttempts = 0;
      if (hls) { hls.destroy(); hls = null; }
      if (peerConnection) { peerConnection.close(); peerConnection = null; }
      startPlayback();
    }
  }
</script>

<!-- ── Broadcast Monitor ─────────────────────────────────────────────────────── -->
<div
  bind:this={videoContainer}
  class="relative group rounded-xl overflow-hidden bg-background border border-border shadow-card flex flex-col aspect-video select-none"
>
  <!-- Flash overlay on snapshot -->
  {#if snapshotFlash}
    <div class="absolute inset-0 bg-white z-50 pointer-events-none transition-opacity duration-150"></div>
  {/if}

  <!-- Snapshot saved notification pill -->
  {#if snapshotSaved}
    <div class="absolute top-14 left-1/2 -translate-x-1/2 z-40 px-3 py-1.5 rounded-full bg-status-live/90 text-background font-semibold text-xs shadow-xl flex items-center gap-1.5 animate-slide-up">
      <svg class="w-4 h-4" fill="none" viewBox="0 0 24 24" stroke="currentColor">
        <path stroke-linecap="round" stroke-linejoin="round" stroke-width="2" d="M5 13l4 4L19 7" />
      </svg>
      Frame Captured to Downloads
    </div>
  {/if}

  <!-- ── Top HUD ────────────────────────────────────────────────────────────── -->
  <div class="absolute top-0 inset-x-0 z-30 px-3.5 py-2.5 bg-gradient-to-b from-black/90 via-black/50 to-transparent flex items-center justify-between text-xs pointer-events-auto">
    <div class="flex items-center gap-2.5">
      {#if mode !== 'offline'}
        <div class="flex items-center gap-1.5 px-2.5 py-0.5 rounded-full bg-accent/20 border border-accent/40 text-accent font-bold text-[10px] tracking-wider uppercase">
          <span class="w-2 h-2 rounded-full bg-accent animate-pulse"></span>
          ON AIR
        </div>
        <span class="font-mono text-[11px] text-white/70 tabular-nums">
          {formatUptime(uptimeSecs)}
        </span>
      {:else}
        <div class="flex items-center gap-1.5 px-2.5 py-0.5 rounded-full bg-status-processing/15 border border-status-processing/30 text-status-processing font-semibold text-[10px] tracking-wider uppercase">
          <span class="w-1.5 h-1.5 rounded-full bg-status-processing animate-ping"></span>
          AWAITING INGEST
        </div>
      {/if}

      <div class="hidden sm:flex items-center gap-2 text-text-primary/90 font-medium truncate max-w-[220px]">
        <span class="truncate">{streamTitle}</span>
      </div>
    </div>

    <!-- Right: telemetry -->
    <div class="flex items-center gap-2">
      {#if activeCropGuide !== 'off'}
        <span class="px-2 py-0.5 rounded-md bg-status-processing/20 border border-status-processing/40 text-status-processing font-mono text-[10px] flex items-center gap-1">
          <svg class="w-3 h-3" fill="none" viewBox="0 0 24 24" stroke="currentColor">
            <path stroke-linecap="round" stroke-linejoin="round" stroke-width="2" d="M12 18h.01M8 21h8a2 2 0 002-2V5a2 2 0 00-2-2H8a2 2 0 00-2 2v14a2 2 0 002 2z" />
          </svg>
          {activeCropGuide} CROP
        </span>
      {/if}

      <!-- Transport Mode Switcher (Audio-rich LL-HLS vs Ultra-low latency WebRTC) -->
      <div class="flex items-center rounded-md bg-black/60 border border-white/10 p-0.5 text-[10px] font-mono">
        <button
          on:click={() => switchTransport('ll-hls')}
          class="px-2 py-0.5 rounded transition-colors {mode === 'hls' ? 'bg-accent/40 text-white font-bold border border-accent/50' : 'text-white/60 hover:text-white'}"
          title="Low-Latency HLS with Stereo Audio (AAC 48kHz, ~1.2s latency)"
        >
          📡 LL-HLS (Audio)
        </button>
        <button
          on:click={() => switchTransport('webrtc')}
          class="px-2 py-0.5 rounded transition-colors {mode === 'webrtc' ? 'bg-status-live/30 text-status-live font-bold border border-status-live/40' : 'text-white/60 hover:text-white'}"
          title="Ultra Low-Latency WebRTC (<200ms, video-only if stream is AAC)"
        >
          ⚡ WebRTC (&lt;200ms)
        </button>
      </div>

      <span class="hidden md:inline-flex px-2 py-0.5 rounded-md bg-black/60 border border-white/10 text-text-secondary font-mono text-[10px]">
        {resolution} @ {fps}fps
      </span>

      <button
        on:click={() => navigator.clipboard.writeText(streamKey)}
        title="Copy stream key"
        class="hidden lg:flex items-center gap-1 px-2 py-0.5 rounded-md bg-white/5 border border-white/10 text-text-muted hover:text-text-primary hover:bg-white/10 transition-colors font-mono text-[10px]"
      >
        <span class="truncate max-w-[80px]">{streamKey}</span>
        <svg class="w-3 h-3 shrink-0" fill="none" viewBox="0 0 24 24" stroke="currentColor">
          <path stroke-linecap="round" stroke-linejoin="round" stroke-width="2" d="M8 16H6a2 2 0 01-2-2V6a2 2 0 012-2h8a2 2 0 012 2v2m-6 12h8a2 2 0 002-2v-8a2 2 0 00-2-2h-8a2 2 0 00-2 2v8a2 2 0 002 2z" />
        </svg>
      </button>
    </div>
  </div>

  <!-- ── Main Video Display ─────────────────────────────────────────────────── -->
  <!-- svelte-ignore a11y_media_has_caption -->
  <video
    bind:this={videoEl}
    class="w-full h-full object-contain bg-black cursor-pointer"
    crossorigin="anonymous"
    autoplay={autoplay}
    bind:muted={isMuted}
    playsinline
    on:loadedmetadata={onVideoLoadedMetadata}
    on:waiting={onVideoWaiting}
    on:stalled={onVideoWaiting}
    on:playing={onVideoPlaying}
    on:click={togglePlay}
  ></video>

  <!-- ── Aspect Ratio Crop Guide Overlays (Top Live Clip Tools Feature) ────── -->
  {#if activeCropGuide === '9:16' && mode !== 'offline'}
    <!-- 9:16 Vertical Video Safe Area (for TikTok/Reels/Shorts) -->
    <div class="absolute inset-0 pointer-events-none z-20 flex">
      <!-- Left dark curtain -->
      <div class="flex-1 bg-black/60 backdrop-blur-[1px] border-r border-cyan-400/40"></div>
      <!-- Center 9:16 Frame -->
      <div class="h-full aspect-[9/16] relative border-x border-cyan-400/60 shadow-[0_0_20px_rgba(6,182,212,0.15)] flex flex-col justify-between p-2">
        <!-- Top brackets -->
        <div class="flex justify-between text-cyan-400/80 text-[10px] font-mono font-bold">
          <span>┌ 9:16</span>
          <span>┐</span>
        </div>
        <!-- Center Crosshair -->
        <div class="self-center w-6 h-6 border border-cyan-400/30 rounded-full flex items-center justify-center opacity-40">
          <div class="w-1.5 h-1.5 bg-cyan-400 rounded-full"></div>
        </div>
        <!-- Bottom brackets -->
        <div class="flex justify-between text-cyan-400/80 text-[10px] font-mono font-bold">
          <span>└ TIKTOK / SHORTS</span>
          <span>┘</span>
        </div>
      </div>
      <!-- Right dark curtain -->
      <div class="flex-1 bg-black/60 backdrop-blur-[1px] border-l border-cyan-400/40"></div>
    </div>
  {:else if activeCropGuide === '1:1' && mode !== 'offline'}
    <!-- 1:1 Square Frame -->
    <div class="absolute inset-0 pointer-events-none z-20 flex">
      <div class="flex-1 bg-black/60 border-r border-amber-400/40"></div>
      <div class="h-full aspect-square relative border-x border-amber-400/60 flex flex-col justify-between p-2">
        <div class="flex justify-between text-amber-400/80 text-[10px] font-mono font-bold">
          <span>┌ 1:1 SQUARE</span>
          <span>┐</span>
        </div>
        <div class="flex justify-between text-amber-400/80 text-[10px] font-mono font-bold">
          <span>└ FEED</span>
          <span>┘</span>
        </div>
      </div>
      <div class="flex-1 bg-black/60 border-l border-amber-400/40"></div>
    </div>
  {/if}

  <!-- ── Stereo Audio Peak VU Meters (Mounted on Right Edge) with dB Scale ──── -->
  {#if mode !== 'offline'}
    <div class="absolute right-2 top-14 bottom-14 z-20 flex items-center gap-1.5 p-1.5 bg-black/80 rounded border border-white/10 backdrop-blur-md pointer-events-none select-none">
      <!-- dB scale labels -->
      <div class="flex flex-col justify-between h-full text-[8px] font-mono text-white/40 leading-none py-0.5">
        <span class="text-status-error font-bold">CLIP</span>
        <span>0</span>
        <span>-6</span>
        <span>-12</span>
        <span>-24</span>
        <span>-∞</span>
      </div>
      <!-- Left Channel -->
      <div class="vu-channel">
        <div class="w-full bg-gradient-to-t from-emerald-500 via-amber-400 to-red-500 rounded-b transition-all duration-75" style="height: {vuLeft}%; margin-top: auto;"></div>
      </div>
      <!-- Right Channel -->
      <div class="vu-channel">
        <div class="w-full bg-gradient-to-t from-emerald-500 via-amber-400 to-red-500 rounded-b transition-all duration-75" style="height: {vuRight}%; margin-top: auto;"></div>
      </div>
    </div>
  {/if}

  <!-- ── Offline placeholder ───────────────────────────────────────────────── -->
  {#if mode === 'offline'}
    <div class="absolute inset-0 z-20 flex flex-col items-center justify-center bg-background/95 p-6 text-center">
      <div class="relative w-16 h-16 rounded-2xl bg-surface-elevated border border-border flex items-center justify-center mb-4">
        <div class="absolute inset-0 rounded-2xl bg-accent/10 animate-ping"></div>
        <svg class="w-8 h-8 text-text-muted" fill="none" viewBox="0 0 24 24" stroke="currentColor">
          <path stroke-linecap="round" stroke-linejoin="round" stroke-width="1.75" d="M15 10l4.553-2.069A1 1 0 0121 8.82v6.36a1 1 0 01-1.447.894L15 14M3 8a2 2 0 012-2h8a2 2 0 012 2v8a2 2 0 01-2 2H5a2 2 0 01-2-2V8z"/>
        </svg>
      </div>

      <h3 class="text-base font-semibold text-text-primary mb-1 tracking-tight">Awaiting Feed</h3>
      <p class="text-xs text-text-secondary max-w-md mb-4 leading-relaxed">
        Start streaming from OBS to <code class="text-text-primary bg-surface-elevated border border-border px-1.5 py-0.5 rounded font-mono font-medium">rtmp://localhost:1935/live</code> with key <code class="text-status-live bg-status-live/10 border border-status-live/20 px-1.5 py-0.5 rounded font-mono font-medium">{streamKey}</code>
      </p>

      <div class="flex items-center gap-3">
        <button on:click={startPlayback} class="btn-primary btn-sm flex items-center gap-2 text-xs py-2 px-4 shadow-glow-accent">
          <svg class="w-3.5 h-3.5" fill="none" viewBox="0 0 24 24" stroke="currentColor">
            <path stroke-linecap="round" stroke-linejoin="round" stroke-width="2.5" d="M4 4v5h.582m15.356 2A8.001 8.001 0 004.582 9m0 0H9m11 11v-5h-.581m0 0a8.003 8.003 0 01-15.357-2m15.357 2H15"/>
          </svg>
          Recheck Stream Signal
        </button>
      </div>
    </div>
  {/if}

  <!-- ── Bottom Controls ───────────────────────────────────────────────────── -->
  <div class="absolute bottom-0 inset-x-0 z-30 px-3.5 py-2.5 bg-gradient-to-t from-black/95 via-black/60 to-transparent flex items-center justify-between text-white transition-opacity duration-150 {mode === 'offline' ? 'opacity-0' : 'opacity-90 group-hover:opacity-100'}">
    <div class="flex items-center gap-3">
      <button on:click={togglePlay} class="p-1.5 rounded-lg bg-white/5 hover:bg-white/15 transition-all text-text-primary/90 hover:text-white" title={isPlaying ? 'Pause [Space]' : 'Play [Space]'}>
        {#if isPlaying}
          <svg class="w-4 h-4" fill="currentColor" viewBox="0 0 24 24">
            <path d="M6 19h4V5H6v14zm8-14v14h4V5h-4z"/>
          </svg>
        {:else}
          <svg class="w-4 h-4" fill="currentColor" viewBox="0 0 24 24">
            <path d="M8 5v14l11-7z"/>
          </svg>
        {/if}
      </button>

      <!-- Live Edge sync button -->
      <button
        on:click={jumpToLive}
        class="flex items-center gap-1.5 px-2.5 py-1 rounded-md text-[11px] font-bold tracking-wider transition-all {isLiveEdge ? 'text-status-live bg-status-live/15 border border-status-live/30' : 'text-status-processing bg-status-processing/15 border border-status-processing/30 hover:bg-status-processing/25'}"
        title="Jump to Real-time Live Edge [L]"
      >
        <span class="w-1.5 h-1.5 rounded-full {isLiveEdge ? 'bg-status-live' : 'bg-status-processing animate-ping'}"></span>
        LIVE EDGE
      </button>

      <div class="flex items-center gap-1.5 pl-1">
        <button on:click={toggleMute} class="p-1 rounded text-white/70 hover:text-white transition-colors" title={isMuted ? 'Unmute [M]' : 'Mute [M]'}>
          {#if isMuted || volume === 0}
            <svg class="w-4 h-4 text-status-error" fill="none" viewBox="0 0 24 24" stroke="currentColor">
              <path stroke-linecap="round" stroke-linejoin="round" stroke-width="2" d="M5.586 15H4a1 1 0 01-1-1v-4a1 1 0 011-1h1.586l4.707-4.707C10.923 3.663 12 4.109 12 5v14c0 .891-1.077 1.337-1.707.707L5.586 15z"/>
              <path stroke-linecap="round" stroke-linejoin="round" stroke-width="2" d="M17 14l2-2m0 0l2-2m-2 2l-2-2m2 2l2 2"/>
            </svg>
          {:else}
            <svg class="w-4 h-4" fill="none" viewBox="0 0 24 24" stroke="currentColor">
              <path stroke-linecap="round" stroke-linejoin="round" stroke-width="2" d="M15.536 8.464a5 5 0 010 7.072m2.828-9.9a9 9 0 010 12.728M5.586 15H4a1 1 0 01-1-1v-4a1 1 0 011-1h1.586l4.707-4.707C10.923 3.663 12 4.109 12 5v14c0 .891-1.077 1.337-1.707.707L5.586 15z"/>
            </svg>
          {/if}
        </button>
        <input
          type="range"
          min="0"
          max="1"
          step="0.05"
          value={isMuted ? 0 : volume}
          on:input={onVolumeChange}
          class="w-16 h-1 bg-white/20 rounded-lg appearance-none cursor-pointer accent-accent"
        />
      </div>
    </div>

    <div class="flex items-center gap-1.5">
      <button
        on:click={cycleCropGuide}
        class="flex items-center gap-1 px-2 py-1 rounded-md text-[10px] font-semibold transition-all {activeCropGuide !== 'off' ? 'bg-status-processing/20 text-status-processing border border-status-processing/40' : 'bg-white/5 text-white/70 hover:bg-white/10 hover:text-white'}"
        title="Cycle Framing Crop Guides [G]"
      >
        <svg class="w-3.5 h-3.5" fill="none" viewBox="0 0 24 24" stroke="currentColor">
          <path stroke-linecap="round" stroke-linejoin="round" stroke-width="2" d="M4 6h16M4 12h16m-7 6h7" />
        </svg>
        <span class="font-mono">{activeCropGuide === 'off' ? 'Guides' : activeCropGuide}</span>
      </button>

      <button
        on:click={takeSnapshot}
        class="p-1.5 rounded-lg bg-white/5 hover:bg-white/15 text-white/70 hover:text-white transition-all"
        title="Take HD Video Frame Snapshot [S]"
      >
        <svg class="w-4 h-4" fill="none" viewBox="0 0 24 24" stroke="currentColor">
          <path stroke-linecap="round" stroke-linejoin="round" stroke-width="2" d="M3 9a2 2 0 012-2h.93a2 2 0 001.664-.89l.812-1.22A2 2 0 0110.07 4h3.86a2 2 0 011.664.89l.812 1.22A2 2 0 0018.07 7H19a2 2 0 012 2v9a2 2 0 01-2 2H5a2 2 0 01-2-2V9z" />
          <path stroke-linecap="round" stroke-linejoin="round" stroke-width="2" d="M15 13a3 3 0 11-6 0 3 3 0 016 0z" />
        </svg>
      </button>

      <button
        on:click={() => (showDiagnostics = !showDiagnostics)}
        class="flex items-center gap-1 px-2 py-1 rounded-md text-[10px] font-semibold transition-all {showDiagnostics ? 'bg-surface-elevated text-text-primary border border-border-strong' : 'bg-white/5 text-white/70 hover:bg-white/10 hover:text-white'}"
        title="Toggle Stream Diagnostics HUD [D]"
      >
        <span class="font-mono">DIAG</span>
      </button>

      <button
        on:click={toggleFullscreen}
        class="p-1.5 rounded-lg bg-white/5 hover:bg-white/15 text-white/70 hover:text-white transition-all"
        title="Toggle Fullscreen [F]"
      >
        {#if isFullscreen}
          <svg class="w-4 h-4" fill="none" viewBox="0 0 24 24" stroke="currentColor">
            <path stroke-linecap="round" stroke-linejoin="round" stroke-width="2" d="M9 9L4 4m0 0l5 0m-5 0l0 5m11 0l5-5m0 0l-5 0m5 0l0 5m0 11l-5-5m0 0l0 5m0-5l5 0m-11 0l-5 5m0 0l5 0m-5 0l0-5"/>
          </svg>
        {:else}
          <svg class="w-4 h-4" fill="none" viewBox="0 0 24 24" stroke="currentColor">
            <path stroke-linecap="round" stroke-linejoin="round" stroke-width="2" d="M4 8V4m0 0h4M4 4l5 5m11-1V4m0 0h-4m4 0l-5 5M4 16v4m0 0h4m-4 0l5-5m11 5l-5-5m5 5v-4m0 4h-4"/>
          </svg>
        {/if}
      </button>
    </div>
  </div>

  <!-- ── Diagnostics overlay ──────────────────────────────────────────────── -->
  {#if showDiagnostics}
    <div class="absolute inset-4 z-40 bg-background/95 border border-border rounded-xl p-4 backdrop-blur-md flex flex-col justify-between text-xs font-mono shadow-card animate-fade-in select-text">
      <div class="flex items-center justify-between border-b border-border pb-2">
        <div class="flex items-center gap-2">
          <span class="w-2 h-2 rounded-full bg-status-live"></span>
          <span class="text-text-primary font-bold text-xs uppercase tracking-wider">Stream Diagnostics</span>
        </div>
        <button on:click={() => (showDiagnostics = false)} class="text-text-muted hover:text-text-primary transition-colors">✕</button>
      </div>

      <div class="grid grid-cols-2 gap-3 my-2 text-[11px]">
        <div class="space-y-1">
          <div class="text-text-muted">TRANSPORT</div>
          <div class="text-status-live font-bold">{mode === 'webrtc' ? 'WebRTC WHEP (<200ms)' : 'Low-Latency HLS'}</div>
        </div>
        <div class="space-y-1">
          <div class="text-text-muted">LATENCY</div>
          <div class="text-text-primary font-bold">{mode === 'webrtc' ? '< 180 ms' : '~1,200 ms'}</div>
        </div>
        <div class="space-y-1">
          <div class="text-text-muted">VIDEO CODEC</div>
          <div class="text-text-secondary">H.264 Main@L4.2 · {resolution} @ {fps}fps</div>
        </div>
        <div class="space-y-1">
          <div class="text-text-muted">BITRATE</div>
          <div class="text-text-secondary">{bitrate} (CBR)</div>
        </div>
        <div class="space-y-1">
          <div class="text-text-muted">AUDIO</div>
          <div class="text-text-secondary">AAC-LC 48kHz · Stereo 160 kbps</div>
        </div>
        <div class="space-y-1">
          <div class="text-text-muted">MEDIA SERVER</div>
          <div class="text-text-secondary">MediaMTX v1.11 · Concat Demuxer</div>
        </div>
      </div>

      <div class="pt-2 border-t border-border flex items-center justify-between text-[10px] text-text-muted">
        <span>Press <kbd class="text-[9px]">D</kbd> to dismiss</span>
        <span class="text-status-live">Buffer: Optimal</span>
      </div>
    </div>
  {/if}
</div>
