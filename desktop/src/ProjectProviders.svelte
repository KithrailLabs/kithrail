<script lang="ts">
  import {untrack} from 'svelte';
  import {ShieldCheck} from '@lucide/svelte';
  import type {Desk} from './workspace.svelte';
  import {projectRevisionNotice} from './client';
  import ProviderOptions,{hosted} from './ProviderOptions.svelte';

  let {ws}:Desk=$props();
  const d=untrack(()=>ws.data!);
  const {project,spec}=d.view!;
  const current=spec.allowed_providers.filter(hosted);
  const retained=spec.allowed_providers.filter(id=>!hosted(id));
  let selected=$state([...current]);
  let stale=$derived(d.spec_hash!==ws.data?.spec_hash||ws.project!==project);
  let changed=$derived(current.length!==selected.length||selected.some(id=>!current.includes(id)));
  let affected=$derived(d.bindings.filter(b=>b.projects.includes(project)&&!b.disabled&&
    current.includes(b.provider)&&!selected.includes(b.provider)));
  async function save(e:SubmitEvent){
    e.preventDefault();
    if(ws.working||!changed||stale)return;
    await ws.act('update_project',{project,expected:d.spec_hash,
      spec:{...spec,allowed_providers:[...retained,...selected].sort()}},
      'Provider permissions updated. Review local access before resuming work.');
  }
</script>

<form onsubmit={save}>
  <h3>{spec.name}</h3>
  <ProviderOptions bind:selected disabled={ws.working||stale} expanded local={retained.includes('local')}/>
  <div class="hint"><ShieldCheck size={17}/><span>{projectRevisionNotice(ws.data!)} Local model licenses and account limits stay unchanged.</span></div>
  {#if affected.length}
    <p class="amber">Removing access blocks {affected.length} connected {affected.length===1?'model':'models'} on this device. Before re-enrolling, withdraw each blocked model under Projects → Local access. Other projects keep their settings.</p>
  {/if}
  {#if stale}<p role="alert" class="amber">The project changed. Reopen this panel to review the new settings.</p>{/if}
  <div class="modal-actions">
    <button type="button" disabled={ws.working} onclick={()=>ws.close()}>Cancel</button>
    <button type="submit" class="primary" disabled={ws.working||!changed||stale}>Save provider permissions</button>
  </div>
</form>
<style>
  h3,p{margin:0}
</style>
