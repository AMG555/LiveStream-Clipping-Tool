<script lang="ts">
  /**
   * Assets page — enterprise grade.
   * Secure upload flow: browser → API (get presigned URL) → R2 directly.
   * R2 credentials never touch the browser.
   */
  import { onMount } from 'svelte';
  import { post } from '$lib/api/client';
  import { assetsApi, type Asset } from '$lib/api/assets';
  import LoadingSpinner from '$lib/components/ui/LoadingSpinner.svelte';
  import ErrorState from '$lib/components/ui/ErrorState.svelte';
  import { notifications } from '$lib/stores/notifications';
  import { canDo } from '$lib/stores/rbac';
  import { currentOrgId } from '$lib/stores/organization';

  const canUpload      = canDo('asset.upload');
  const canDeleteAsset = canDo('asset.delete');

  // ── Mock fallback (dev without API) ──────────────────────────────────────
  const MOCK_ASSETS: Asset[] = [
    {
      id: 'ast-001', organization_id: 'mock', name: 'product-launch-keynote-raw.mp4',
      type: 'upload', size_bytes: 4_812_456_960, duration_secs: 7320,
      mime_type: 'video/mp4',
      created_at: new Date(Date.now() - 1000 * 60 * 60 * 3).toISOString(),
    },
    {
      id: 'ast-002', organization_id: 'mock', name: 'stage-b-full-recording.mov',
      type: 'upload', size_bytes: 2_134_118_400, duration_secs: null,
      mime_type: 'video/quicktime',
      created_at: new Date(Date.now() - 1000 * 60 * 22).toISOString(),
    },
    {
      id: 'ast-003', organization_id: 'mock', name: 'interview-b-roll-v2.mp4',
      type: 'upload', size_bytes: 987_234_304, duration_secs: 1842,
      mime_type: 'video/mp4',
      created_at: new Date(Date.now() - 1000 * 60 * 60 * 24).toISOString(),
    },
    {
      id: 'ast-004', organization_id: 'mock', name: 'crowd-cam-raw-export.mkv',
      type: 'recording', size_bytes: 756_908_032, duration_secs: null,
      mime_type: 'video/x-matroska',
      created_at: new Date(Date.now() - 1000 * 60 * 60 * 48).toISOString(),
    },
  ];

  let assets: Asset[]  = [];
  let loading          = true;
  let errorMsg         = '';
  let usingMock        = false;
  let isDragOver       = false;

  // Upload state
  let uploading       = false;
  let uploadProgress  = 0;
  let uploadFilename  = '';
  let fileInput: HTMLInputElement;

  // Allowed MIME types with display labels
  const ALLOWED_TYPES: Record<string, string> = {
    'video/mp4':         'MP4',
    'video/quicktime':   'MOV',
    'video/webm':        'WebM',
    'video/x-matroska':  'MKV',
  };
  const MAX_SIZE = 20 * 1024 * 1024 * 1024; // 20 GiB

  function formatBytes(bytes: number): string {
    if (!bytes) return '—';
    if (bytes < 1024 * 1024)       return `${(bytes / 1024).toFixed(1)} KB`;
    if (bytes < 1024 * 1024 * 1024) return `${(bytes / (1024 * 1024)).toFixed(1)} MB`;
    return `${(bytes / (1024 * 1024 * 1024)).toFixed(2)} GB`;
  }

  function formatDate(iso: string): string {
    return new Date(iso).toLocaleDateString([], {
      year: 'numeric', month: 'short', day: 'numeric',
    });
  }

  // Extension badge colour
  function extColor(mime: string | null): string {
    const map: Record<string, string> = {
      'video/mp4':        'bg-blue-500/10 text-blue-400',
      'video/quicktime':  'bg-violet-500/10 text-violet-400',
      'video/webm':       'bg-emerald-500/10 text-emerald-400',
      'video/x-matroska': 'bg-amber-500/10 text-amber-400',
    };
    return map[mime ?? ''] ?? 'bg-surface-elevated text-text-secondary';
  }

  function extLabel(mime: string | null): string {
    if (!mime) return '?';
    return ALLOWED_TYPES[mime] ?? mime.split('/')[1]?.toUpperCase() ?? '?';
  }

  async function load(orgId: string) {
    loading = true; errorMsg = ''; usingMock = false;
    try {
      const resp = await assetsApi.list(orgId);
      assets     = resp.data;
    } catch {
      assets    = MOCK_ASSETS;
      usingMock = true;
    } finally {
      loading = false;
    }
  }

  async function handleFile(file: File) {
    if (!ALLOWED_TYPES[file.type]) {
      notifications.error(`Unsupported file type. Use MP4, MOV, WebM, or MKV.`);
      return;
    }
    if (file.size > MAX_SIZE) {
      notifications.error('File exceeds the 20 GiB limit.');
      return;
    }

    uploading       = true;
    uploadProgress  = 0;
    uploadFilename  = file.name;

    try {
      if (!$currentOrgId) {
        notifications.error('No active organization. Please reload.');
        return;
      }
      // Step 1: API returns a presigned R2 URL (credentials stay server-side)
      const { upload_url } = await post<{
        upload_url: string;
        asset_id:   string;
        expires_at: string;
      }>(`/v1/assets/organizations/${$currentOrgId}/upload-url`, {
        filename:     file.name,
        content_type: file.type,
        size_bytes:   file.size,
      });

      // Step 2: PUT directly to R2 — never proxied through our API
      const uploadResp = await fetch(upload_url, {
        method:  'PUT',
        body:    file,
        headers: { 'Content-Type': file.type },
      });

      if (!uploadResp.ok) throw new Error('R2 upload rejected');

      notifications.success(`${file.name} uploaded successfully.`);
      if ($currentOrgId) await load($currentOrgId);
    } catch {
      notifications.error('Upload failed. Please try again.');
    } finally {
      uploading      = false;
      uploadProgress = 0;
      uploadFilename = '';
      if (fileInput) fileInput.value = '';
    }
  }

  function handleFileSelect(e: Event) {
    const input = e.target as HTMLInputElement;
    const file  = input.files?.[0];
    if (file) handleFile(file);
  }

  function handleDrop(e: DragEvent) {
    e.preventDefault();
    isDragOver = false;
    const file = e.dataTransfer?.files?.[0];
    if (file) handleFile(file);
  }

  function handleDragOver(e: DragEvent) {
    e.preventDefault();
    isDragOver = true;
  }

  function handleDragLeave() {
    isDragOver = false;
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

<svelte:head><title>Assets — ClippingTool</title></svelte:head>

<div class="h-full flex flex-col animate-fade-in">

  <!-- ── Page Header ─────────────────────────────────────────────────────── -->
  <header class="page-header">
    <div class="max-w-7xl mx-auto flex items-start justify-between gap-4 flex-wrap">
      <div>
        <h1 class="page-title">Assets</h1>
        <p class="page-subtitle">
          Uploaded video files used as clip sources. Max 20 GiB per file.
        </p>
      </div>

      <div class="flex items-center gap-2 shrink-0">
        {#if usingMock}
          <span class="tag tag-amber">
            <svg class="h-3 w-3" fill="none" viewBox="0 0 24 24" stroke="currentColor" aria-hidden="true">
              <path stroke-linecap="round" stroke-linejoin="round" stroke-width="2" d="M12 9v2m0 4h.01M21 12a9 9 0 11-18 0 9 9 0 0118 0z"/>
            </svg>
            Demo data
          </span>
        {/if}

        {#if uploading}
          <div class="flex items-center gap-2 text-[13px] text-text-secondary">
            <LoadingSpinner size="h-4 w-4" label="" />
            <span>Uploading <span class="text-text-primary font-medium">{uploadFilename}</span>…</span>
          </div>
        {:else if $canUpload}
          <!-- Hidden file input -->
          <input
            bind:this={fileInput}
            type="file"
            accept="video/mp4,video/quicktime,video/webm,video/x-matroska"
            on:change={handleFileSelect}
            class="hidden"
            aria-label="Select video file to upload"
          />
          <button class="btn-primary" on:click={() => fileInput?.click()}>
            <svg class="h-4 w-4" fill="none" viewBox="0 0 24 24" stroke="currentColor" aria-hidden="true">
              <path stroke-linecap="round" stroke-linejoin="round" stroke-width="2"
                d="M4 16v1a3 3 0 003 3h10a3 3 0 003-3v-1m-4-8l-4-4m0 0L8 8m4-4v12"/>
            </svg>
            Upload Asset
          </button>
        {/if}
      </div>
    </div>
  </header>

  <!-- ── Content ─────────────────────────────────────────────────────────── -->
  <div class="page-content">
    <div class="max-w-7xl mx-auto space-y-5">

      {#if loading}
        <!-- Skeleton table -->
        <div class="card overflow-hidden animate-pulse">
          <div class="p-4 space-y-3">
            {#each Array(4) as _}
              <div class="flex items-center gap-4">
                <div class="w-8 h-8 rounded-lg bg-surface-elevated shrink-0"></div>
                <div class="flex-1 space-y-1.5">
                  <div class="h-3 bg-surface-elevated rounded w-1/2"></div>
                  <div class="h-2.5 bg-surface-elevated rounded w-1/4"></div>
                </div>
                <div class="h-2.5 bg-surface-elevated rounded w-16 hidden sm:block"></div>
                <div class="h-5 bg-surface-elevated rounded-full w-14"></div>
              </div>
            {/each}
          </div>
        </div>

      {:else if errorMsg}
        <ErrorState message={errorMsg} onRetry={() => $currentOrgId && load($currentOrgId)} />

      {:else}

        <!-- ── Drop zone (always visible, collapses when has assets) ──────── -->
        <div
          role="button"
          tabindex="0"
          aria-label="Drop zone: drag and drop a video file here or click to browse"
          on:dragover={handleDragOver}
          on:dragleave={handleDragLeave}
          on:drop={handleDrop}
          on:click={() => !uploading && fileInput?.click()}
          on:keydown={(e) => e.key === 'Enter' && !uploading && fileInput?.click()}
          class="rounded-xl border-2 border-dashed px-6 py-8 text-center cursor-pointer
                 transition-all duration-200 select-none
                 {isDragOver
                   ? 'border-accent bg-accent/5 shadow-glow-accent'
                   : 'border-border hover:border-border-strong hover:bg-surface-hover/40'}"
        >
          <div class="flex flex-col items-center gap-2 pointer-events-none">
            <div class="w-10 h-10 rounded-xl bg-surface-elevated border border-border
                        flex items-center justify-center mb-1
                        {isDragOver ? 'border-accent/40 bg-accent/10' : ''}">
              <svg class="h-5 w-5 {isDragOver ? 'text-accent' : 'text-text-muted'}"
                   fill="none" viewBox="0 0 24 24" stroke="currentColor" aria-hidden="true">
                <path stroke-linecap="round" stroke-linejoin="round" stroke-width="1.5"
                  d="M4 16v1a3 3 0 003 3h10a3 3 0 003-3v-1m-4-8l-4-4m0 0L8 8m4-4v12"/>
              </svg>
            </div>
            {#if isDragOver}
              <p class="text-[13px] font-medium text-accent">Drop to upload</p>
            {:else}
              <p class="text-[13px] font-medium text-text-primary">
                Drag &amp; drop a video file, or <span class="text-accent">browse</span>
              </p>
              <p class="text-[12px] text-text-muted">
                MP4, MOV, WebM, MKV · Up to 20 GiB
              </p>
            {/if}
          </div>
        </div>

        <!-- ── Upload progress bar ─────────────────────────────────────────── -->
        {#if uploading}
          <div class="card p-4">
            <div class="flex items-center gap-3 mb-3">
              <div class="w-8 h-8 rounded-lg bg-accent/10 flex items-center justify-center shrink-0">
                <svg class="h-4 w-4 text-accent" fill="none" viewBox="0 0 24 24" stroke="currentColor" aria-hidden="true">
                  <path stroke-linecap="round" stroke-linejoin="round" stroke-width="2"
                    d="M4 16v1a3 3 0 003 3h10a3 3 0 003-3v-1m-4-8l-4-4m0 0L8 8m4-4v12"/>
                </svg>
              </div>
              <div class="flex-1 min-w-0">
                <p class="text-[13px] font-medium text-text-primary truncate">{uploadFilename}</p>
                <p class="text-[11px] text-text-muted mt-0.5">Uploading directly to secure storage…</p>
              </div>
              <LoadingSpinner size="h-4 w-4" label="" />
            </div>
            <div class="h-1 rounded-full bg-surface-elevated overflow-hidden">
              <div
                class="h-full bg-gradient-accent rounded-full transition-all duration-300"
                style="width: {uploadProgress}%"
                role="progressbar"
                aria-valuenow={uploadProgress}
                aria-valuemin={0}
                aria-valuemax={100}
              ></div>
            </div>
          </div>
        {/if}

        <!-- ── Assets table ───────────────────────────────────────────────── -->
        {#if assets.length > 0}
          <div class="card overflow-hidden animate-slide-up">
            <div class="px-5 py-3 border-b border-border/60 flex items-center justify-between">
              <span class="section-label mb-0">
                {assets.length} {assets.length === 1 ? 'file' : 'files'}
              </span>
              <span class="text-[11px] text-text-muted">
                Uploads go directly to Cloudflare R2 via signed URL
              </span>
            </div>
            <table class="data-table" role="grid" aria-label="Uploaded assets">
              <thead>
                <tr>
                  <th>File</th>
                  <th class="hidden sm:table-cell">Size</th>
                  <th class="hidden md:table-cell">Uploaded</th>
                  <th>Status</th>
                  <th class="w-10"></th>
                </tr>
              </thead>
              <tbody>
                {#each assets as asset (asset.id)}
                  <tr>
                    <!-- File info -->
                    <td>
                      <div class="flex items-center gap-3">
                        <!-- Type badge -->
                        <span class="shrink-0 w-9 h-9 rounded-lg flex items-center justify-center
                                     text-[10px] font-bold tracking-wide
                                     {extColor(asset.mime_type)}">
                          {extLabel(asset.mime_type)}
                        </span>
                        <div class="min-w-0">
                          <p class="text-[13px] font-medium text-text-primary truncate max-w-[240px]">
                            {asset.name}
                          </p>
                          <p class="text-[11px] text-text-muted mt-0.5">
                            {asset.mime_type ?? asset.type}
                            {#if asset.duration_secs}
                              · {Math.floor(asset.duration_secs / 60)}m {asset.duration_secs % 60 | 0}s
                            {/if}
                          </p>
                        </div>
                      </div>
                    </td>

                    <!-- Size -->
                    <td class="hidden sm:table-cell text-[13px] text-text-secondary tabular-nums">
                      {formatBytes(asset.size_bytes)}
                    </td>

                    <!-- Date -->
                    <td class="hidden md:table-cell text-[13px] text-text-secondary">
                      {formatDate(asset.created_at)}
                    </td>

                    <!-- Type tag (upload / recording / clip_export) -->
                    <td>
                      {#if asset.type === 'upload'}
                        <span class="tag tag-green">Upload</span>
                      {:else if asset.type === 'recording'}
                        <span class="tag tag-purple">Recording</span>
                      {:else if asset.type === 'clip_export'}
                        <span class="tag tag-blue">Clip export</span>
                      {:else}
                        <span class="tag tag-neutral">{asset.type}</span>
                      {/if}
                    </td>

                    <!-- Actions -->
                    <td>
                      <button
                        class="btn-ghost btn-icon btn-sm"
                        aria-label="Options for {asset.name}"
                      >
                        <svg class="h-4 w-4" fill="currentColor" viewBox="0 0 24 24" aria-hidden="true">
                          <circle cx="5"  cy="12" r="1.5"/>
                          <circle cx="12" cy="12" r="1.5"/>
                          <circle cx="19" cy="12" r="1.5"/>
                        </svg>
                      </button>
                    </td>
                  </tr>
                {/each}
              </tbody>
            </table>
          </div>

        {:else if !uploading}
          <!-- No assets yet (below drop zone) -->
          <p class="text-center text-[13px] text-text-muted py-4">
            No assets uploaded yet. Drag a file above or click Upload Asset.
          </p>
        {/if}

      {/if}

    </div>
  </div>
</div>
