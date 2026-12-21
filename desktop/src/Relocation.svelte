<script lang="ts">
  import { untrack } from 'svelte';
  import { ShieldCheck } from '@lucide/svelte';
  import type { Desk } from './workspace.svelte';
  let {ws}:Desk=$props();
  const change=untrack(()=>ws.data?.relocation);
  const project=untrack(()=>ws.view?.project);
  const approved=untrack(()=>ws.data?.spec_hash);
  const models=untrack(()=>ws.data?.bindings.filter(b=>b.provider==='local'&&!b.disabled&&b.projects.includes(project??''))??[]);
  let matching=$state(true);
  let offer=$derived(!!project&&ws.view?.project===project&&approved===ws.data?.spec_hash&&
    !!ws.data?.enrolled&&models.length>0&&ws.view?.spec.allowed_providers.includes('local'));
  let current=$derived(change&&change.id===ws.data?.relocation?.id);
  let busy=$derived(ws.working||!!ws.data?.installation||!!ws.data?.jobs.length||ws.data?.contribution.enabled);
  let trusted=$state(false);
  async function apply(){
    if(!current||!trusted||busy||!change)return;
    trusted=false;
    const access=offer&&matching?{match_local:project,approved_spec:approved}:{};
    await ws.act('relocate',{expected:change.id,...access},'Installation updated. Local work remains paused.');
  }
</script>

<div class="stack">
  {#if !change||!current}
    <div class="hint amber" role="alert">Settings changed. Reopen this view to check the current installation.</div>
  {:else}
    <p>Kithrail paused local work because the node started from a new location. Review the app before using its VM and model workers.</p>
    <div class="item">
      <small>Previous installation</small><code>{change.from}</code>
      <small>Running installation</small><code>{change.to}</code>
    </div>
    <strong>Verify the private VM image{change.models.length?' and these models':''}</strong>
    {#each change.models as model}<div class="row"><ShieldCheck size={16}/>{model}</div>{/each}
    {#if offer}
      <label class="check"><input type="checkbox" bind:checked={matching} disabled={busy} onchange={()=>trusted=false}/>Use automatic task matching for {models.length} local {models.length===1?'model':'models'} on {ws.view?.spec.name}</label>
      <small>These models can take any eligible task here. This replaces older task restrictions. Cloud access, other projects and idle proposal permissions stay unchanged.</small>
    {/if}
    <p>No files will be downloaded. Work stays paused until you enable it.</p>
    <label class="check"><input type="checkbox" bind:checked={trusted} disabled={busy}/>I trust this installation on this computer</label>
  {/if}
  <div class="modal-actions">
    <button disabled={ws.working} onclick={()=>ws.close()}>Cancel</button>
    <button class="primary" disabled={busy||!trusted||!current} onclick={apply}>Verify and switch</button>
  </div>
</div>

<style>
  .item {display:grid;gap:6px}
  .item small:not(:first-child){margin-top:10px}
  .item code {overflow-wrap:anywhere;white-space:pre-wrap}
</style>
