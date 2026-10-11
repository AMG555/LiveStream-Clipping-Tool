<script lang="ts">
  /**
   * Terms of Service — includes data protection clause per DPDP Act requirements.
   *
   * DPDP Act obligation: data processing terms must be available to data principals.
   */

  const LAST_UPDATED = '2025-01-01';
  const SUPPORT_EMAIL = 'support@clippingtool.com';
  const GRIEVANCE_EMAIL = 'grievance@clippingtool.com';
</script>

<svelte:head>
  <title>Terms of Service — ClippingTool</title>
  <meta name="description" content="ClippingTool Terms of Service." />
</svelte:head>

<article class="prose prose-invert max-w-none">

  <h1 class="text-3xl font-bold text-text-primary mb-2">Terms of Service</h1>
  <p class="text-sm text-text-secondary mb-10">Last updated: {LAST_UPDATED}</p>

  <section class="mb-10">
    <h2 class="text-xl font-semibold text-text-primary mb-3">1. Acceptance of Terms</h2>
    <p class="text-text-secondary text-sm">
      By creating an account or using ClippingTool, you agree to these Terms of Service.
      If you are accepting on behalf of an organisation, you represent that you have
      authority to bind that organisation to these terms.
    </p>
  </section>

  <section class="mb-10">
    <h2 class="text-xl font-semibold text-text-primary mb-3">2. Service Description</h2>
    <p class="text-text-secondary text-sm">
      ClippingTool provides live-streaming management, recording, video clipping, and
      multi-destination publishing services (the "Service"). The Service is provided
      as-is subject to the SLAs published in your plan documentation.
    </p>
  </section>

  <section class="mb-10">
    <h2 class="text-xl font-semibold text-text-primary mb-3">3. User Responsibilities</h2>
    <ul class="space-y-1 text-text-secondary text-sm list-disc list-inside">
      <li>You are responsible for all content uploaded or streamed through your account.</li>
      <li>You must not upload content that infringes third-party intellectual property rights.</li>
      <li>You must not use the Service for illegal, defamatory, or harmful purposes.</li>
      <li>You are responsible for maintaining the confidentiality of your account credentials.</li>
      <li>You must notify us immediately of any unauthorised access to your account.</li>
    </ul>
  </section>

  <section class="mb-10">
    <h2 class="text-xl font-semibold text-text-primary mb-3">4. Acceptable Use</h2>
    <p class="text-text-secondary text-sm mb-2">The following are prohibited:</p>
    <ul class="space-y-1 text-text-secondary text-sm list-disc list-inside">
      <li>Attempting to gain unauthorised access to other tenants' data</li>
      <li>Using automated tools to scrape or bulk-download content</li>
      <li>Sharing account credentials with persons not authorised within your organisation</li>
      <li>Using the Service to distribute malware, spam, or phishing content</li>
      <li>Reverse-engineering, decompiling, or disassembling the Service</li>
    </ul>
  </section>

  <section class="mb-10">
    <h2 class="text-xl font-semibold text-text-primary mb-3">5. Intellectual Property</h2>
    <p class="text-text-secondary text-sm">
      You retain ownership of all content you upload or create using the Service.
      You grant ClippingTool a limited, non-exclusive licence to process, store,
      and transmit your content solely as necessary to provide the Service.
      ClippingTool retains all rights in the platform software, design, and branding.
    </p>
  </section>

  <!-- ── Data protection clause — DPDP Act requirement ─────────────────── -->
  <section class="mb-10 border border-border rounded-lg px-5 py-5 bg-surface">
    <h2 class="text-xl font-semibold text-text-primary mb-3">6. Data Protection</h2>
    <p class="text-text-secondary text-sm mb-3">
      ClippingTool processes personal data as a Data Fiduciary under the Digital
      Personal Data Protection Act, 2023 (DPDP Act, India).
    </p>
    <ul class="space-y-2 text-sm text-text-secondary">
      <li>
        <span class="font-medium text-text-primary">Lawful basis:</span>
        Personal data is processed on the basis of consent, contract performance,
        and legal obligation as detailed in our
        <a href="/privacy" class="underline hover:text-text-primary">Privacy Policy</a>.
      </li>
      <li>
        <span class="font-medium text-text-primary">Your rights:</span>
        You have rights to access, correction, erasure, portability, and grievance
        redressal under DPDP Act §12–§16. Exercise these via the
        <a href="/data-rights" class="underline hover:text-text-primary">Data Rights</a> page.
      </li>
      <li>
        <span class="font-medium text-text-primary">Data security:</span>
        We implement commercially reasonable technical and organisational measures
        to protect your data. See our
        <a href="/privacy#security" class="underline hover:text-text-primary">Security section</a>.
      </li>
      <li>
        <span class="font-medium text-text-primary">Breach notification:</span>
        In the event of a personal data breach, we will notify the Data Protection
        Board and affected data principals within 72 hours as required by the DPDP Act.
      </li>
      <li>
        <span class="font-medium text-text-primary">Grievance Officer:</span>
        <a href="mailto:{GRIEVANCE_EMAIL}" class="underline hover:text-text-primary">{GRIEVANCE_EMAIL}</a>
        — responds within 72 hours.
      </li>
    </ul>
  </section>

  <section class="mb-10">
    <h2 class="text-xl font-semibold text-text-primary mb-3">7. Limitation of Liability</h2>
    <p class="text-text-secondary text-sm">
      To the maximum extent permitted by law, ClippingTool shall not be liable for
      indirect, incidental, special, consequential, or punitive damages arising from
      your use of the Service. Our total liability shall not exceed the fees paid by
      you in the 12 months preceding the event giving rise to the claim.
    </p>
  </section>

  <section class="mb-10">
    <h2 class="text-xl font-semibold text-text-primary mb-3">8. Termination</h2>
    <p class="text-text-secondary text-sm">
      You may close your account at any time. We may suspend or terminate your access
      for material breach of these terms with 7 days written notice, or immediately
      for severe violations (e.g. illegal content, security attacks). Upon termination,
      you may request export of your data within 30 days per §13 of the DPDP Act.
    </p>
  </section>

  <section class="mb-10">
    <h2 class="text-xl font-semibold text-text-primary mb-3">9. Governing Law</h2>
    <p class="text-text-secondary text-sm">
      These terms are governed by the laws of India. Disputes shall be subject to
      the exclusive jurisdiction of the courts in Bangalore, Karnataka, India.
    </p>
  </section>

  <section class="mb-10">
    <h2 class="text-xl font-semibold text-text-primary mb-3">10. Contact</h2>
    <p class="text-text-secondary text-sm">
      For general enquiries: <a href="mailto:{SUPPORT_EMAIL}" class="underline hover:text-text-primary">{SUPPORT_EMAIL}</a><br />
      For data / privacy matters: <a href="mailto:{GRIEVANCE_EMAIL}" class="underline hover:text-text-primary">{GRIEVANCE_EMAIL}</a>
    </p>
  </section>

</article>
