<script lang="ts">
  import {onMount,untrack} from 'svelte';
  import {Box,LoaderCircle} from '@lucide/svelte';
  import {request,size,type RegistryPlan} from './client';
  import type {Desk} from './workspace.svelte';
  import Installation from './Installation.svelte';
  import {defaultRegistryLimit,registryRequest,runtimeSuggestion} from './registry';
  let {ws}:Desk=$props();
  const project=untrack(()=>ws.project);
  const expected=untrack(()=>ws.data?.spec_hash);
  let installed=$derived(ws.data?.cargo);
  let paths=$state<string[]>([]);
  let selected=$state<string[]>([]);
  let preview=$state.raw<RegistryPlan>();
  let stale=$derived(expected!==ws.data?.spec_hash||project!==ws.project||
    (!!preview&&preview.installed?.id!==installed?.id));
  let limit=$state<number|undefined>(defaultRegistryLimit);
  let suggestion=$derived(runtimeSuggestion(preview));
  let count=$derived(preview?.plan?.packages.length??0);
  let missing=$derived(count-(preview?.cached??0));
  let busy=$state(false);
  let message=$state('');
  let removing=$state(false);
  let confirmed=$state(false);
  let approval=$derived(registryRequest({preview,selected,limit,confirmed,stale}));
  let active=$derived(ws.data?.installation);
  let filter=$state('');
  let rows=$derived((preview?.plan?.packages??[]).filter(p=>p.name.toLowerCase().includes(filter.trim().toLowerCase())));
  async function inspect(load=false){
    message='';busy=true;preview=undefined;confirmed=false;filter='';
    try{
      const result=await request<RegistryPlan>('inspect_cargo',{project,locks:load?[]:selected});
      paths=result.choices;
      if(load){
        const known=(installed?.locks??[]).filter(p=>paths.includes(p));
        selected=known.length?known:(paths.length===1?[paths[0]]:[]);
      }else preview=result;
    }catch(e){message=String(e);}
    finally{busy=false;}
  }
  function reset(){preview=undefined;confirmed=false;message='';}
  onMount(()=>{void inspect(true);});
  async function submit(event:SubmitEvent){
    event.preventDefault();
    if(!approval||ws.working||busy||active)return;
    await ws.act('prepare_cargo',{project,...approval},'Offline dependencies ready. Run baseline checks to verify the project.');
  }
</script>

{#if active}
  <Installation {ws}/>
{:else if removing && installed}
  <div class="stack">
    <p>This removes the registry for {ws.current?.name} on this computer. Other projects keep their packages. Run baseline checks again after changing the environment.</p>
    <div class="modal-actions">
      <button disabled={ws.working} onclick={()=>removing=false}>Keep registry</button>
      <button class="danger" disabled={ws.working} onclick={()=>ws.act('remove_cargo',{project,id:installed?.id},'Offline registry removed')}>Remove registry</button>
    </div>
  </div>
{:else}
  <form onsubmit={submit}>
    <p>Review the committed Cargo.lock files on this computer. Guests unpack the verified crates on a private disk.</p>
    {#if installed}
      <div class="row"><Box size={16}/><span class="space">{installed.count} packages installed · {size(installed.bytes)}</span>
        <button type="button" class="small-btn" disabled={ws.working} onclick={()=>removing=true}>Remove…</button>
      </div>
    {/if}
    {#if stale}
      <div class="warning" role="alert">Project inputs changed. Close this window and inspect the new revision.</div>
    {:else}
      {#if paths.length}
        <div class="lockfiles">
          {#each paths as path}
            <label class="check"><input type="checkbox" value={path} bind:group={selected} disabled={busy||ws.working} onchange={reset}/><code>{path}</code></label>
          {/each}
        </div>
        {#if selected.length>32}<p>Select up to 32 lockfiles.</p>{/if}
        {#if !preview}<button type="button" disabled={busy||ws.working||!selected.length||selected.length>32} onclick={()=>inspect()}>Review packages locally</button>{/if}
      {:else if !message && !busy}
        <p class="warning">No authorized Cargo.lock files. Add one to the project inputs and review local access.</p>
      {/if}
      {#if busy}<div class="row" role="status"><LoaderCircle class="spinner" size={15}/>Inspecting committed inputs…</div>{/if}
      {#if message}<p class="warning" role="alert">{message}</p>{/if}
      {#if preview?.plan}
        {#if count}
          <div>
            <strong>{count} pinned {count===1?'package':'packages'} · {preview.cached} cached</strong>
            <small>Expand a row to inspect its SHA-256 checksum.</small>
          </div>
          {#if count>15}<input aria-label="Filter packages" placeholder="Filter packages" bind:value={filter}/>{/if}
          <div class="registry">
            {#each rows as pkg}
              <details><summary>{pkg.name} <span class="muted">{pkg.version}</span></summary><code>{pkg.checksum}</code></details>
            {:else}<small>No matching package.</small>{/each}
          </div>
          {#if missing}
            <label>Maximum registry download in MiB
              <input required type="number" min="1" max="4096" step="1" bind:value={limit} disabled={ws.working} oninput={()=>confirmed=false}/>
            </label>
            {#if suggestion}
              <small>A previous Kithrail runtime setup downloaded about 136 MiB with an empty cache. This revision may differ.</small>
              {#if limit===undefined||limit<suggestion}
                <button type="button" class="text-btn" disabled={ws.working}
                  onclick={()=>{limit=suggestion;confirmed=false;}}>Use a {suggestion} MiB limit for this download</button>
              {/if}
            {/if}
            <small>The limit covers index data and compressed archives. Kithrail sends the requested package names and versions to crates.io. Private registries and Git dependencies need a custom image.</small>
          {/if}
          <label class="check"><input type="checkbox" bind:checked={confirmed} required disabled={ws.working}/>
            {missing?'Allow this one-time download'+(limit?' up to '+limit+' MiB':'')+' and prepare the registry':'Use the verified cache without network access'}{installed?', replacing the existing layer':''}</label>
        {:else}<p>This selection has no external crates.io dependencies.</p>{/if}
      {/if}
    {/if}
    <div class="modal-actions">
      <button type="button" disabled={ws.working} onclick={()=>ws.close()}>Cancel</button>
      <button class="primary" type="submit" disabled={busy||ws.working||!approval}>Prepare registry</button>
    </div>
  </form>
{/if}
<style>
  .lockfiles,.registry{max-height:180px;overflow:auto;padding:8px 12px;border-radius:9px;border:1px solid var(--border);background:var(--bg)}
  .lockfiles label{margin:6px 0}
  details{padding:5px 0;font-size:13px}
  details+details{border-top:1px solid var(--border)}
  .registry code{font-size:11px}
  code{overflow-wrap:anywhere;white-space:normal}
</style>
