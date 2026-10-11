<script lang="ts">
  /**
   * ConsentBanner — DPDP Act §6 compliant cookie/consent notice.
   *
   * Shown to users who have not yet made a consent choice.
   * Presents granular per-purpose toggles (not a single "Accept All").
   *
   * ## DPDP Act §6 compliance
   *
   * - §6(1): Each purpose has its own toggle — consent is specific, not blanket.
   * - §6(2): Description of each purpose is shown inline.
   * - §6(4): "Decline optional" button is as prominent as "Save preferences".
   * - §6(7): Choices are persisted to the consent store (localStorage + server).
   *
   * ## UX rules enforced
   *
   * - Platform Service is always on and its toggle is disabled (required for service)
   * - All optional purposes default to OFF (opt-in, not opt-out)
   * - Dark patterns are avoided: no pre-ticked optional boxes, no "Accept All" only
   */

  import { onMount } from 'svelte';
  import { consent, showConsentBanner } from '$lib/stores/consent';
  import type { ConsentPurpose } from '$lib/stores/consent';

  // Local state — mirrors the store until the user saves
  let purposes: Record<ConsentPurpose, boolean> = {
    platform_service:          true,   // always on
    service_notifications:     false,
    marketing_communications:  false,
    analytics_improvement:     false,
    third_party_integrations:  false,
  };

  const purposeLabels: Record<ConsentPurpose, { label: string; description: string; required: boolean }> = {
    platform_service: {
      label:       'Platform Service',
      description: 'Essential for the core service to function. Cannot be disabled.',
      required:    true,
    },
    service_notifications: {
      label:       'Service Notifications',
      description: 'Transactional alerts: stream status, export completion, billing events.',
      required:    false,
    },
    marketing_communications: {
      label:       'Marketing & Product Updates',
      description: 'Occasional emails about new features, tips, and offers.',
      required:    false,
    },
    analytics_improvement: {
      label:       'Product Analytics',
      description: 'Anonymised usage data to help us improve the product.',
      required:    false,
    },
    third_party_integrations: {
      label:       'Third-Party Integrations',
      description: 'Sharing data with platforms you connect (e.g. YouTube, Facebook).',
      required:    false,
    },
  };

  const orderedPurposes: ConsentPurpose[] = [
    'platform_service',
    'service_notifications',
    'marketing_communications',
    'analytics_improvement',
    'third_party_integrations',
  ];

  function savePreferences() {
    consent.saveAll(purposes);
  }

  function declineOptional() {
    // Accept only the required service — decline all optional purposes
    consent.saveAll({
      platform_service:          true,
      service_notifications:     false,
      marketing_communications:  false,
      analytics_improvement:     false,
      third_party_integrations:  false,
    });
  }
</script>

{#if $showConsentBanner}
  <!-- Backdrop overlay — semi-transparent to indicate blocking interaction -->
  <div
    class="fixed inset-0 z-40 bg-black/60 backdrop-blur-sm"
    aria-hidden="true"
  ></div>

  <!-- Banner panel — positioned at bottom, full width on mobile, max-lg constrained -->
  <!-- Use <div role="dialog"> — <aside> is a landmark and cannot also be role="dialog" -->
  <div
    role="dialog"
    aria-modal="true"
    aria-labelledby="consent-banner-title"
    aria-describedby="consent-banner-desc"
    class="
      fixed bottom-0 left-0 right-0 z-50
      bg-surface border-t border-border shadow-2xl
      max-h-[90vh] overflow-y-auto
    "
  >
    <div class="max-w-4xl mx-auto px-6 py-6">

      <!-- Header -->
      <div class="mb-4">
        <h2 id="consent-banner-title" class="text-lg font-semibold text-text-primary">
          Your Privacy Choices
        </h2>
        <p id="consent-banner-desc" class="mt-1 text-sm text-text-secondary">
          We use personal data to provide and improve ClippingTool.
          Choose which purposes you consent to below.
          You can change your choices at any time from
          <a href="/data-rights" class="underline hover:text-text-primary">Data Rights</a>
          or
          <a href="/privacy" class="underline hover:text-text-primary">Privacy Policy</a>.
        </p>
        <!-- DPDP Act §14 grievance contact — must be readily visible -->
        <p class="mt-1 text-xs text-text-secondary">
          Questions? Contact our
          <a href="mailto:grievance@clippingtool.com" class="underline hover:text-text-primary">
            Grievance Officer
          </a>.
        </p>
      </div>

      <!-- Purpose toggles -->
      <ul class="space-y-3 mb-6" role="list">
        {#each orderedPurposes as purposeKey}
          {@const meta = purposeLabels[purposeKey]}
          <li class="flex items-start gap-4 py-3 px-4 rounded-lg bg-surface-hover border border-border/50">
            <!-- Toggle -->
            <div class="shrink-0 mt-0.5">
              <button
                role="switch"
                aria-checked={purposes[purposeKey]}
                aria-label="Toggle {meta.label}"
                disabled={meta.required}
                on:click={() => {
                  if (!meta.required) {
                    purposes[purposeKey] = !purposes[purposeKey];
                  }
                }}
                class="
                  relative inline-flex h-5 w-9 rounded-full transition-colors
                  focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-accent focus-visible:ring-offset-2 focus-visible:ring-offset-surface
                  {purposes[purposeKey] ? 'bg-accent' : 'bg-border'}
                  {meta.required ? 'opacity-60 cursor-not-allowed' : 'cursor-pointer'}
                "
              >
                <span
                  class="
                    absolute top-0.5 left-0.5 h-4 w-4 rounded-full bg-white shadow transition-transform
                    {purposes[purposeKey] ? 'translate-x-4' : 'translate-x-0'}
                  "
                ></span>
                <span class="sr-only">{purposes[purposeKey] ? 'On' : 'Off'}</span>
              </button>
            </div>

            <!-- Label + description -->
            <div class="flex-1 min-w-0">
              <div class="flex items-center gap-2">
                <span class="text-sm font-medium text-text-primary">{meta.label}</span>
                {#if meta.required}
                  <span class="text-xs text-text-secondary bg-surface border border-border px-1.5 py-0.5 rounded">
                    Required
                  </span>
                {/if}
              </div>
              <p class="mt-0.5 text-xs text-text-secondary">{meta.description}</p>
            </div>
          </li>
        {/each}
      </ul>

      <!-- Action buttons — §6(4): decline must be as easy as accept -->
      <div class="flex flex-col-reverse sm:flex-row gap-3">
        <button
          on:click={declineOptional}
          class="
            flex-1 sm:flex-none px-5 py-2.5 text-sm font-medium rounded
            border border-border text-text-secondary
            hover:text-text-primary hover:bg-surface-hover
            transition-colors focus-visible:outline-none focus-visible:ring-2
            focus-visible:ring-accent focus-visible:ring-offset-2
          "
        >
          Decline optional
        </button>

        <button
          on:click={savePreferences}
          class="
            flex-1 sm:flex-none px-5 py-2.5 text-sm font-medium rounded
            bg-accent text-white hover:bg-accent-hover
            transition-colors focus-visible:outline-none focus-visible:ring-2
            focus-visible:ring-accent focus-visible:ring-offset-2
          "
        >
          Save preferences
        </button>
      </div>

    </div>
  </div>
{/if}
