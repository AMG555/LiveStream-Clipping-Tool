<script lang="ts">
  /**
   * Privacy Notice — DPDP Act §5 compliant privacy policy.
   *
   * Required contents per DPDP Act, 2023 §5(1):
   * (a) Personal data collected
   * (b) Purposes for which data is processed
   * (c) How to exercise rights under §12-§16
   * (d) How to contact the grievance officer
   *
   * Last reviewed: 2025 — must be updated when data processing changes.
   */

  const LAST_UPDATED = '2025-01-01';
  const GRIEVANCE_EMAIL = 'grievance@clippingtool.com';
  const SUPPORT_EMAIL = 'support@clippingtool.com';
</script>

<svelte:head>
  <title>Privacy Policy — ClippingTool</title>
  <meta name="description" content="ClippingTool privacy policy — how we collect, use, and protect your personal data." />
</svelte:head>

<article class="prose prose-invert max-w-none">

  <h1 class="text-3xl font-bold text-text-primary mb-2">Privacy Policy</h1>
  <p class="text-sm text-text-secondary mb-10">Last updated: {LAST_UPDATED}</p>

  <!-- ── 1. Who we are ─────────────────────────────────────────────────── -->
  <section class="mb-10">
    <h2 class="text-xl font-semibold text-text-primary mb-3">1. Who We Are</h2>
    <p class="text-text-secondary">
      ClippingTool ("we", "our", "us") is a multi-tenant SaaS platform for live
      streaming, recording, and video clipping. We are the Data Fiduciary as defined
      under the Digital Personal Data Protection Act, 2023 (DPDP Act, India).
    </p>
  </section>

  <!-- ── 2. Data we collect ─────────────────────────────────────────────── -->
  <section class="mb-10">
    <h2 class="text-xl font-semibold text-text-primary mb-3">2. Personal Data We Collect</h2>
    <div class="overflow-x-auto">
      <table class="w-full text-sm border-collapse">
        <thead>
          <tr class="border-b border-border">
            <th class="text-left py-2 pr-4 text-text-primary font-medium">Data</th>
            <th class="text-left py-2 pr-4 text-text-primary font-medium">Purpose</th>
            <th class="text-left py-2 text-text-primary font-medium">Legal Basis</th>
          </tr>
        </thead>
        <tbody class="text-text-secondary">
          <tr class="border-b border-border/50">
            <td class="py-2 pr-4">Email address</td>
            <td class="py-2 pr-4">Account creation, login, notifications</td>
            <td class="py-2">Consent + Contract performance</td>
          </tr>
          <tr class="border-b border-border/50">
            <td class="py-2 pr-4">Display name, avatar</td>
            <td class="py-2 pr-4">Profile display within your organization</td>
            <td class="py-2">Consent</td>
          </tr>
          <tr class="border-b border-border/50">
            <td class="py-2 pr-4">Uploaded video files</td>
            <td class="py-2 pr-4">Core service — processing, clipping, publishing</td>
            <td class="py-2">Contract performance</td>
          </tr>
          <tr class="border-b border-border/50">
            <td class="py-2 pr-4">Stream metadata</td>
            <td class="py-2 pr-4">Live channel management</td>
            <td class="py-2">Contract performance</td>
          </tr>
          <tr class="border-b border-border/50">
            <td class="py-2 pr-4">IP address (consent records)</td>
            <td class="py-2 pr-4">Regulatory audit trail (DPDP §6(7))</td>
            <td class="py-2">Legal obligation</td>
          </tr>
          <tr class="border-b border-border/50">
            <td class="py-2 pr-4">Usage analytics (if consented)</td>
            <td class="py-2 pr-4">Product improvement</td>
            <td class="py-2">Consent</td>
          </tr>
          <tr>
            <td class="py-2 pr-4">Audit logs</td>
            <td class="py-2 pr-4">Security, compliance, dispute resolution</td>
            <td class="py-2">Legal obligation + Legitimate interest</td>
          </tr>
        </tbody>
      </table>
    </div>
  </section>

  <!-- ── 3. Third parties ───────────────────────────────────────────────── -->
  <section class="mb-10">
    <h2 class="text-xl font-semibold text-text-primary mb-3">3. Third-Party Services</h2>
    <ul class="space-y-2 text-text-secondary text-sm">
      <li>
        <span class="font-medium text-text-primary">Clerk</span> —
        Authentication provider. Stores your email and identity tokens.
        <a href="https://clerk.com/privacy" target="_blank" rel="noopener" class="underline">Clerk Privacy Policy</a>.
      </li>
      <li>
        <span class="font-medium text-text-primary">Cloudflare R2</span> —
        Object storage for uploaded videos, clips, and recordings.
        Stored under your organization's namespace; not shared with other tenants.
      </li>
      <li>
        <span class="font-medium text-text-primary">YouTube / Facebook</span> —
        Only if you connect a destination and initiate a live stream.
        Your stream data is transmitted to their platforms per their own privacy policies.
      </li>
      <li>
        <span class="font-medium text-text-primary">Hetzner Cloud</span> —
        Infrastructure provider. Compute and managed database hosting.
        Data centres located in the EU.
      </li>
    </ul>
  </section>

  <!-- ── 4. Data retention ──────────────────────────────────────────────── -->
  <section class="mb-10">
    <h2 class="text-xl font-semibold text-text-primary mb-3">4. Data Retention</h2>
    <ul class="space-y-1 text-text-secondary text-sm list-disc list-inside">
      <li>Account data: retained while your account is active; deleted within 30 days of erasure request</li>
      <li>Video assets / recordings: retained per your plan's DVR window; configurable in Settings</li>
      <li>Audit logs: retained for 2 years for legal/security compliance</li>
      <li>Consent records: retained permanently for regulatory audit trail (DPDP §6(7))</li>
      <li>Data rights requests: retained for 3 years</li>
    </ul>
  </section>

  <!-- ── 5. Your rights ─────────────────────────────────────────────────── -->
  <section class="mb-10">
    <h2 class="text-xl font-semibold text-text-primary mb-3">5. Your Rights (DPDP Act §12–§16)</h2>
    <p class="text-text-secondary text-sm mb-3">
      As a data principal under the DPDP Act, 2023, you have the following rights:
    </p>
    <ul class="space-y-2 text-sm text-text-secondary">
      <li>
        <span class="font-medium text-text-primary">§12 Right to Access</span> —
        Request a summary of personal data we hold about you.
      </li>
      <li>
        <span class="font-medium text-text-primary">§13 Right to Correction & Erasure</span> —
        Request correction of inaccurate data or complete erasure.
      </li>
      <li>
        <span class="font-medium text-text-primary">§13 Right to Data Portability</span> —
        Request your data in a machine-readable format.
      </li>
      <li>
        <span class="font-medium text-text-primary">§14 Right to Grievance Redressal</span> —
        File a complaint with our Grievance Officer. Response within 72 hours.
      </li>
      <li>
        <span class="font-medium text-text-primary">§6(4) Right to Withdraw Consent</span> —
        Withdraw any optional consent at any time via your
        <a href="/data-rights" class="underline hover:text-text-primary">Data Rights</a> page.
      </li>
    </ul>

    <p class="mt-4 text-sm text-text-secondary">
      To exercise any right, use the
      <a href="/data-rights" class="underline hover:text-text-primary">Data Rights Request</a>
      form or email <a href="mailto:{GRIEVANCE_EMAIL}" class="underline hover:text-text-primary">{GRIEVANCE_EMAIL}</a>.
    </p>
  </section>

  <!-- ── 6. Grievance officer ──────────────────────────────────────────── -->
  <section class="mb-10">
    <h2 class="text-xl font-semibold text-text-primary mb-3">6. Grievance Officer</h2>
    <!-- DPDP Act §14 — Name, address, and contact of Grievance Officer required -->
    <div class="bg-surface border border-border rounded-lg px-5 py-4 text-sm text-text-secondary">
      <p class="font-medium text-text-primary mb-1">Grievance Officer — ClippingTool</p>
      <p>Email: <a href="mailto:{GRIEVANCE_EMAIL}" class="underline hover:text-text-primary">{GRIEVANCE_EMAIL}</a></p>
      <p class="mt-1 text-xs">Response time: within 72 hours for grievance requests.</p>
    </div>
  </section>

  <!-- ── 7. Security ────────────────────────────────────────────────────── -->
  <section class="mb-10">
    <h2 class="text-xl font-semibold text-text-primary mb-3">7. Security</h2>
    <p class="text-text-secondary text-sm">
      We implement technical and organisational measures including TLS 1.2+ in transit,
      AES-256 at rest, row-level security for tenant isolation, time-limited presigned
      URLs for media access, and structured audit logging. We maintain a
      breach notification runbook and will notify affected data principals and the
      Data Protection Board within 72 hours of a confirmed breach per DPDP Act obligations.
    </p>
  </section>

  <!-- ── 8. Changes ────────────────────────────────────────────────────── -->
  <section class="mb-10">
    <h2 class="text-xl font-semibold text-text-primary mb-3">8. Changes to This Policy</h2>
    <p class="text-text-secondary text-sm">
      Material changes will be communicated via email (if you have service notification
      consent) and a banner on next login. Continued use after 30 days of notice
      constitutes acceptance of updated terms.
    </p>
  </section>

  <!-- Contact -->
  <p class="text-xs text-text-secondary border-t border-border pt-6 mt-6">
    General enquiries:
    <a href="mailto:{SUPPORT_EMAIL}" class="underline hover:text-text-primary">{SUPPORT_EMAIL}</a>
  </p>

</article>
