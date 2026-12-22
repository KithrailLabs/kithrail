<script lang="ts">
  import {CloudDownload, ShieldCheck} from '@lucide/svelte';
  import {request,size,short} from './client';
  import type {Desk} from './workspace.svelte';
  let {ws}:Desk=$props();
  let setup=$derived(ws.data?.installation);
  let cancelling=$state('');
  let issue=$state('');
  const phase={godot:'Rendering the test scene',blender:'Comparing the Blender export',copying:'Copying local weights',testing:'Testing the Rust worker',preparing:'Preparing local models',downloading:'Downloading weights',verifying:'Verifying model integrity',finalizing:'Checking the environment'};
  async function cancel(){
    if(!setup)return;
    cancelling=setup.id;issue='';
    try{await request('cancel_install',{id:setup.id});}
    catch(e){issue=String(e);cancelling='';}
    await ws.refresh();
  }
</script>
{#if setup?.kind==='guest'}
  <section class="install" aria-label="Private VM test">
    <div class="row">
      <ShieldCheck size={18}/>
      <div class="space"><strong role="status">{setup.phase==='godot'||setup.phase==='blender'?phase[setup.phase]:'Testing private VMs'}</strong>
        <small>Checking fresh workspaces and cleanup on this computer</small>
      </div>
      <button type="button" disabled={cancelling===setup.id} onclick={cancel}>{cancelling===setup.id?'Cancelling…':'Cancel test'}</button>
    </div>
    {#if issue}<small role="alert">{issue}</small>{/if}
  </section>
{:else if setup?.kind==='snapshot'}
  <section class="install" aria-label="Snapshot preparation">
    <div class="row">
      <ShieldCheck size={18}/>
      <div class="space">
        <strong role="status">{setup.phase==='finalizing'?'Signing snapshot':setup.total?'Encrypting project inputs':'Checking pinned files'}</strong>
        <small>{ws.data?.projects.find(p=>p.id===setup?.project)?.name??short(setup.project)}</small>
      </div>
      <button type="button" disabled={cancelling===setup.id||setup.phase==='finalizing'} onclick={cancel}>{cancelling===setup.id?'Cancelling…':'Cancel share'}</button>
    </div>
    {#if setup.total}
      <progress aria-label="Committed file data" max={setup.total} value={setup.received}></progress>
      <small>{size(setup.received)} of {size(setup.total)}</small>
    {/if}
    <small>Peers can receive the new files once the signed snapshot is complete.</small>
    {#if issue}<small role="alert">{issue}</small>{/if}
  </section>
{:else if setup}
  {@const cargo=setup.kind==='cargo'}
  {@const trial=setup.kind==='trial'}
  {@const transferring=setup.phase==='downloading'||setup.phase==='copying'}
  {@const local=setup.kind==='ollama'||setup.kind==='model_test'}
  {@const project=ws.data?.projects.find(p=>p.id===setup?.project)}
  <section class="install" aria-label={cargo?'Offline Cargo setup':trial?'Local model trial':'Local model setup'}>
    <div class="row">
      {#if cargo||transferring&&!local}<CloudDownload size={18}/>{:else}<ShieldCheck size={18}/>{/if}
      <div class="space"><strong role="status">{trial?setup.phase==='testing'?'Running synthetic checks':setup.phase==='finalizing'?'Verifying the trial result':phase[setup.phase]:cargo?'Preparing Rust dependencies':local&&setup.phase==='finalizing'?'Saving verification':phase[setup.phase]}</strong>
        <small>{local?'This computer':project?.name??short(setup.project)} · {setup.model||'Local team'}{setup.index?' · '+setup.index+' of '+setup.count:''}</small>
      </div>
      <button class="small-btn" type="button" disabled={cancelling===setup.id} onclick={cancel}>{cancelling===setup.id?'Cancelling…':trial?'Cancel trial':setup.kind==='model_test'?'Cancel test':local?'Cancel import':'Cancel setup'}</button>
    </div>
    {#if cargo}
      <progress aria-label="Packages" max={setup.count||1} value={Math.max(setup.index-1,0)}></progress>
      <small>{size(setup.received)} downloaded · {size(setup.total)} limit</small>
    {:else if transferring}
      <progress aria-label={local?'Model import':'Model download'} max={setup.total} value={setup.received}></progress>
      <small>{size(setup.received)} of {size(setup.total)} · {Math.floor(setup.received*100/setup.total)}%</small>
    {/if}
    {#if cargo}<small>The existing registry stays available if you cancel.</small>
    {:else if trial}<small>Private CPU trial. Any reserved download still counts if you cancel.</small>
    {:else if local}<small>Your Ollama library and project permissions stay unchanged.</small>
    {:else}<small>Previously verified models stay on this device. New permissions take effect together when setup finishes.</small>{/if}
    {#if issue}<small role="alert">{issue}</small>{/if}
  </section>
{/if}
<style>
  .install{padding:16px 18px;border:1px solid var(--border);border-radius:12px;background:var(--surface);margin-bottom:16px;display:grid;gap:10px}
  .install .space{min-width:0;overflow-wrap:anywhere}
  .install .row> :global(svg){color:var(--mint)}
</style>
