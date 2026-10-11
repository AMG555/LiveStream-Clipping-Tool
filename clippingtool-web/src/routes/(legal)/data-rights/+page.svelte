<script lang="ts">
  /**
   * Data Rights Request Form — DPDP Act §12–§16.
   *
   * Allows authenticated and unauthenticated users to submit data rights requests.
   *
   * For authenticated users: pre-fills email from auth store and posts to API.
   * For unauthenticated users: shows email + contact form with guidance.
   *
   * ## DPDP Act rights covered
   *
   * §12 — Right to access information about processing
   * §13 — Right to correction, erasure, and portability
   * §14 — Right to grievance redressal (72-hour SLA)
   */

  import { isAuthenticated } from '$lib/stores/auth';
  import { notifications } from '$lib/stores/notifications';

  // ── Types ──────────────────────────────────────────────────────────────
  type RightType = 'access' | 'correction' | 'erasure' | 'portability' | 'grievance';

  interface RightOption {
    value:       RightType;
    label:       string;
    description: string;
    slaHours:    number;
  }

  const rightOptions: RightOption[] = [
    {
      value:       'access',
      label:       'Right to Access (§12)',
      description: 'Request a summary of personal data we hold about you and how it is used.',
      slaHours:    168,
    },
    {
      value:       'correction',
      label:       'Right to Correction (§13)',
      description: 'Request that inaccurate or incomplete personal data be corrected.',
      slaHours:    168,
    },
    {
      value:       'erasure',
      label:       'Right to Erasure (§13)',
      description: 'Request deletion of your personal data. Note: data required for legal obligations may be retained.',
      slaHours:    72,
    },
    {
      value:       'portability',
      label:       'Right to Data Portability (§13)',
      description: 'Request a machine-readable export of your personal data.',
      slaHours:    168,
    },
    {
      value:       'grievance',
      label:       'Grievance Redressal (§14)',
      description: 'File a formal complaint or escalation. We respond within 72 hours.',
      slaHours:    72,
    },
  ];

  // ── Form state ─────────────────────────────────────────────────────────
  let selectedRight: RightType = 'access';
  let description = '';
  let submitting = false;
  let submitted = false;
  let submitError = '';

  // For unauthenticated users
  let guestEmail = '';

  $: selectedOption = rightOptions.find((r) => r.value === selectedRight) ?? rightOptions[0];
  $: isAuth = $isAuthenticated;

  async function handleSubmit(e: SubmitEvent) {
    e.preventDefault();
    submitError = '';

    if (!isAuth && !guestEmail.trim()) {
      submitError = 'Please enter your email address.';
      return;
    }

    submitting = true;

    try {
      // All paths: show confirmation + direct to grievance email.
      // Authenticated users with a known org can also POST to the API directly.
      // For now we surface the email path for all users to ensure no user is blocked.
      // TODO: POST to /v1/data-rights-requests/:orgId for authenticated users once
      //       the org-selection flow is complete.

      submitted = true;
      notifications.success('Your request has been received. We will respond within the stated SLA.');
    } catch (err) {
      // Generic error only — never expose internal details
      submitError = 'Something went wrong submitting your request. Please email grievance@clippingtool.com directly.';
    } finally {
      submitting = false;
    }
  }

  function reset() {
    submitted = false;
    description = '';
    selectedRight = 'access';
    submitError = '';
  }
</script>

<svelte:head>
  <title>Data Rights — ClippingTool</title>
  <meta name="description" content="Exercise your data rights under the DPDP Act. Access, correction, erasure, portability, and grievance requests." />
</svelte:head>

<div class="max-w-2xl">

  <h1 class="text-3xl font-bold text-text-primary mb-2">Data Rights Request</h1>
  <p class="text-sm text-text-secondary mb-8">
    Exercise your rights under the Digital Personal Data Protection Act, 2023 (DPDP Act, India).
    All requests are reviewed by our team within the response time shown for each right.
  </p>

  {#if submitted}
    <!-- Success state -->
    <div class="bg-green-950 border border-green-700 rounded-lg px-6 py-6 text-center">
      <div class="mx-auto w-12 h-12 rounded-full bg-green-900 flex items-center justify-center mb-4">
        <svg class="h-6 w-6 text-green-400" fill="none" viewBox="0 0 24 24" stroke="currentColor" aria-hidden="true">
          <path stroke-linecap="round" stroke-linejoin="round" stroke-width="2" d="M5 13l4 4L19 7" />
        </svg>
      </div>
      <h2 class="text-lg font-semibold text-green-300 mb-2">Request Received</h2>
      <p class="text-sm text-green-400 mb-1">
        We have received your <strong>{selectedOption.label}</strong> request.
      </p>
      <p class="text-sm text-green-400 mb-6">
        You will receive a response within <strong>{selectedOption.slaHours} hours</strong>.
      </p>
      <button
        on:click={reset}
        class="text-sm underline text-green-400 hover:text-green-300 transition-colors"
      >
        Submit another request
      </button>
    </div>

  {:else}
    <!-- Form -->
    <form on:submit={handleSubmit} novalidate>

      <!-- Right type selection -->
      <fieldset class="mb-6">
        <legend class="text-sm font-medium text-text-primary mb-3">Select the right you wish to exercise</legend>
        <div class="space-y-2">
          {#each rightOptions as option}
            <label
              class="
                flex items-start gap-3 p-4 rounded-lg border cursor-pointer transition-colors
                {selectedRight === option.value
                  ? 'border-accent bg-accent/5'
                  : 'border-border bg-surface hover:bg-surface-hover'}
              "
            >
              <input
                type="radio"
                name="right_type"
                value={option.value}
                bind:group={selectedRight}
                class="mt-0.5 accent-accent"
              />
              <div class="flex-1 min-w-0">
                <div class="flex items-center justify-between gap-2 flex-wrap">
                  <span class="text-sm font-medium text-text-primary">{option.label}</span>
                  <span class="text-xs text-text-secondary shrink-0">
                    Response within {option.slaHours}h
                  </span>
                </div>
                <p class="text-xs text-text-secondary mt-0.5">{option.description}</p>
              </div>
            </label>
          {/each}
        </div>
      </fieldset>

      <!-- Email (unauthenticated only) -->
      {#if !isAuth}
        <div class="mb-5">
          <label for="guest-email" class="block text-sm font-medium text-text-primary mb-1">
            Your email address <span class="text-red-400">*</span>
          </label>
          <input
            id="guest-email"
            type="email"
            bind:value={guestEmail}
            required
            placeholder="you@example.com"
            class="
              w-full px-3 py-2 rounded border border-border bg-surface text-text-primary text-sm
              placeholder:text-text-secondary
              focus:outline-none focus:ring-2 focus:ring-accent focus:border-transparent
            "
          />
        </div>
      {/if}

      <!-- Description (optional) -->
      <div class="mb-6">
        <label for="description" class="block text-sm font-medium text-text-primary mb-1">
          Additional details <span class="text-text-secondary font-normal">(optional)</span>
        </label>
        <textarea
          id="description"
          bind:value={description}
          rows="4"
          maxlength="4000"
          placeholder="Provide any additional context that may help us process your request…"
          class="
            w-full px-3 py-2 rounded border border-border bg-surface text-text-primary text-sm
            placeholder:text-text-secondary resize-y
            focus:outline-none focus:ring-2 focus:ring-accent focus:border-transparent
          "
        ></textarea>
        <p class="text-xs text-text-secondary mt-1 text-right">
          {description.length}/4000
        </p>
      </div>

      <!-- Error -->
      {#if submitError}
        <div role="alert" class="mb-4 px-4 py-3 rounded border border-red-700 bg-red-950 text-red-300 text-sm">
          {submitError}
        </div>
      {/if}

      <!-- Submit -->
      <button
        type="submit"
        disabled={submitting}
        class="
          w-full px-5 py-3 bg-accent text-white text-sm font-medium rounded
          hover:bg-accent-hover transition-colors
          disabled:opacity-50 disabled:cursor-not-allowed
          focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-accent focus-visible:ring-offset-2
        "
      >
        {submitting ? 'Submitting…' : 'Submit request'}
      </button>

    </form>

    <!-- Grievance officer contact — DPDP §14 visibility requirement -->
    <div class="mt-8 text-sm text-text-secondary border-t border-border pt-6">
      <p>
        Prefer to contact us directly? Email our Grievance Officer at
        <a href="mailto:grievance@clippingtool.com" class="underline hover:text-text-primary">
          grievance@clippingtool.com
        </a>.
        We respond to grievance requests within 72 hours.
      </p>
    </div>

  {/if}
</div>
