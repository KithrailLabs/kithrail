<script lang="ts">
  import type { Snapshot } from './client';
  import Badge from './Badge.svelte';

  let {publication}:{publication:Snapshot['publication']}=$props();
  let route=$derived(publication?.route);
  let status=$derived(route?.mode==='enrolled'?'enabled':
    route?.mode==='paused'?'paused':
    route?.mode==='delegated'?'permission':
    !route||route.mode==='proposal'?'draft':'blocked');
</script>
<span title={route?.detail}><Badge value={status} text={route?.label??'Proposals only'}/></span>
