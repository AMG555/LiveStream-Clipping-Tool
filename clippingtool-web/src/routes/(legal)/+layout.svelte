<script lang="ts">
  /**
   * Legal route group layout.
   *
   * Provides a clean, minimal layout for:
   * - /privacy    — Privacy Notice (DPDP Act §5 compliant)
   * - /terms      — Terms of Service
   * - /data-rights — Data rights request form (DPDP Act §12-§16)
   *
   * Intentionally lightweight — no auth guard, accessible to all users
   * including unauthenticated visitors browsing before signing up.
   */
</script>

<div class="min-h-screen bg-background">

  <!-- Top navigation bar -->
  <header class="border-b border-border bg-surface">
    <div class="max-w-4xl mx-auto px-6 py-4 flex items-center justify-between">
      <a href="/" class="text-lg font-bold text-text-primary hover:text-accent transition-colors">
        ClippingTool
      </a>
      <nav class="flex items-center gap-4 text-sm text-text-secondary">
        <a href="/privacy"      class="hover:text-text-primary transition-colors">Privacy</a>
        <a href="/terms"        class="hover:text-text-primary transition-colors">Terms</a>
        <a href="/data-rights"  class="hover:text-text-primary transition-colors">Data Rights</a>
        <a href="/login"        class="hover:text-text-primary transition-colors">Sign In</a>
      </nav>
    </div>
  </header>

  <!-- Page content -->
  <main class="max-w-4xl mx-auto px-6 py-12">
    <slot />
  </main>

  <!-- Footer -->
  <footer class="border-t border-border mt-16">
    <div class="max-w-4xl mx-auto px-6 py-6 flex flex-wrap items-center justify-between gap-3 text-xs text-text-secondary">
      <span>© {new Date().getFullYear()} ClippingTool. All rights reserved.</span>
      <div class="flex items-center gap-4">
        <a href="/privacy"     class="hover:text-text-primary transition-colors">Privacy Policy</a>
        <a href="/terms"       class="hover:text-text-primary transition-colors">Terms</a>
        <a href="/data-rights" class="hover:text-text-primary transition-colors">Data Rights</a>
        <!-- DPDP Act §14 — grievance officer contact required -->
        <a href="mailto:grievance@clippingtool.com" class="hover:text-text-primary transition-colors">
          Grievance Officer
        </a>
      </div>
    </div>
  </footer>

</div>
