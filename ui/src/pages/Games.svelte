<script lang="ts">
  import PageHeader from "../lib/PageHeader.svelte";
  import NotYet from "../lib/NotYet.svelte";
</script>

<PageHeader title="Game Profiles" />
<NotYet phase={7} what="Automatic game detection, per-game recording settings, manual games and exclusions. Detection only reads process names from the OS. It never injects into or reads from game processes." />
