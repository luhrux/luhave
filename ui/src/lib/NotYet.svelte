<script lang="ts">
  // Honest placeholder for functionality that is scheduled but not built yet.
  // Shows no buttons, so nothing pretends to work.
  let { phase, what }: { phase: number; what: string } = $props();
</script>

<div class="notice">
  <span class="badge">Phase {phase}</span>
  <span>{what}</span>
</div>
