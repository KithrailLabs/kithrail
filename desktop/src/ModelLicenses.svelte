<script lang="ts">
  import {untrack} from 'svelte';
  import {ShieldCheck} from '@lucide/svelte';
  import LicenseOptions from './LicenseOptions.svelte';
  import type {Desk} from './workspace.svelte';
  import {projectRevisionNotice} from './client';
  let {ws}:Desk=$props();
  const data=untrack(()=>ws.data!);
  const policy=data.model_licenses;
  const project=untrack(()=>ws.modal?.id==='project'?ws.project:null);
  const current=project?policy.project??[]:policy.node;
  const other=project?policy.node:policy.project;
  const expected=project?policy.expected:policy.node_revision;
  let selected=$state([...current]);
  let stale=$derived(expected!==(project?ws.data?.model_licenses?.expected:ws.data?.model_licenses?.node_revision)
    ||!!project&&project!==ws.project);
  let effective=$derived(selected.filter(id=>!other||other.includes(id)));
  let installed=$derived(data.catalog.filter(m=>data.installed.includes(m.name)));
  let eligible=$derived(installed.filter(m=>effective.includes(m.license)));
  let changed=$derived(!!project&&!policy.explicit||selected.length!==current.length||selected.some(id=>!current.includes(id)));
  let affected=$derived(data.bindings.filter(b=>b.provider==='local'&&!b.disabled&&(!project||b.projects.includes(project))&&
    data.catalog.some(m=>m.name===b.model&&current.includes(m.license)&&!selected.includes(m.license))));
  const show=(ids:string[])=>ids.join(' · ')||'None';
  async function save(e:SubmitEvent){
    e.preventDefault();
    if(ws.working||stale||!changed)return;
    await ws.act('set_model_licenses',{project,expected,allowed:selected},
      project?'Project weight licenses updated':'Model licenses saved on this computer');
  }
</script>

<form onsubmit={save}>
  <h3>{project?data.view?.spec.name:'This computer'}</h3>
  {#if project}
    <p>This policy travels with the signed project specification. Every peer must follow it. Each computer can be more restrictive.</p>
  {:else}
    <p>Choose which model weights this computer can import, test and run across all projects. Changes also apply to models already in the cache.</p>
  {/if}
  {#if installed.length}
    <small class:amber={!eligible.length} role="status">{eligible.length} of {installed.length} installed models meet {other?'both license policies':'this policy'}.</small>
  {/if}
  <LicenseOptions {policy} bind:selected/>
  {#if other}
    <div class="scope">
      <small>{project?'Allowed on this computer':'Allowed by '+data.view?.spec.name}</small>
      <strong>{show(other)}</strong>
      <small>Usable here for this project</small>
      <strong class:amber={!effective.length}>{show(effective)}</strong>
    </div>
  {/if}
  <div class="hint"><ShieldCheck size={17}/><span>Unknown or conflicting terms block import. Hosted provider permissions and repository licenses are managed separately.</span></div>
  {#if affected.length}
    <p class="amber">This blocks {affected.length} connected {affected.length===1?'model':'models'} and interrupts affected work. Files stay on this computer.</p>
  {/if}
  {#if project}
    {#if !policy.explicit}<p>Saving the default list makes it an explicit project rule and creates a revision.</p>{/if}
    <p>{projectRevisionNotice(ws.data!)}</p>
  {/if}
  {#if stale}<p role="alert" class="amber">The policy changed. Reopen this panel to review the latest version.</p>{/if}
  <div class="modal-actions">
    <button type="button" disabled={ws.working} onclick={()=>ws.close()}>Cancel</button>
    <button type="submit" class="primary" disabled={!changed||stale||ws.working}>{project?'Save project licenses':'Save computer licenses'}</button>
  </div>
</form>

<style>
  h3,form p{margin:0}
  form{gap:12px}
  .modal-actions{position:sticky;bottom:-22px;padding:13px 0 18px;margin:0;background:var(--surface);z-index:1}
  .scope{border:1px solid var(--border);border-radius:12px;display:grid;gap:4px;padding:14px 16px;margin:0}
  .scope strong{font-size:13px}
  .scope strong+small{margin-top:8px}
</style>
