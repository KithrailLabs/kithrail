<script lang="ts">
  import Installation from './Installation.svelte';
  import { onMount, untrack } from 'svelte';
  import { ChevronLeft, ChevronRight, FileText, LoaderCircle, Search, Share2 } from '@lucide/svelte';
  import { request, label, number, short, size } from './client';
  import type { Desk } from './workspace.svelte';

  type Preview = {
    id:string; epoch:number; spec:string; total:number; bytes:number; cache_limit:number; cache_remaining:number; matches:number; offset:number; page_size:number;
    recipients:{device:string;role:string;expires:number}[];
    repositories:{name:string;revision:string;files:number;bytes:number}[];
    files:{path:string;size:number;executable:boolean}[];
  };
  let {ws}:Desk=$props();
  const project=untrack(()=>ws.project);
  const spec=untrack(()=>ws.data?.spec_hash);
  const epoch=untrack(()=>ws.view?.epoch);
  let stale=$derived(spec!==ws.data?.spec_hash || epoch!==ws.view?.epoch || project!==ws.project ||
    !ws.data?.enrolled || ws.data.replicated_input);
  let preview=$state.raw<Preview>();
  let query=$state('');
  let search=$state('');
  let ready=$state(false);
  let busy=$state(false);
  let error=$state('');
  let entries=$state<HTMLDivElement>();
  let exceeds=$derived(!!preview && preview.bytes>preview.cache_limit);
  let canShare=$derived(!!preview?.total && !exceeds && !ws.data?.installation && ready && !busy && !ws.working && !stale && query.trim()===search);

  async function inspect(offset=0, filter=query.trim()){
    if(stale||busy||ws.working)return;
    ready=false;
    busy=true;
    error='';
    ws.issue='';
    try{
      const next=await request<Preview>('preview_share',{project,expected:preview?.id,query:filter,offset});
      if(next.epoch!==epoch||next.spec!==spec)throw Error('Access changed. Reopen this dialog to review the current project.');
      preview=next;
      search=filter;
      if(entries)entries.scrollTop=0;
    }catch(e){
      error=String(e);
      preview=undefined;
    }finally{busy=false;}
  }
  onMount(()=>{void inspect();});

  async function share(){
    if(!canShare||!preview)return;
    ready=false;
    const saved=await ws.act('share',{project,expected:preview.id},'Signed snapshot available to authorized peers');
    if(!saved)preview=undefined;
  }
</script>

<div class="stack">
  {#if ws.data?.installation}
    <Installation {ws}/>
  {:else if stale}
    <p class="hint amber" role="alert">Your project or its access changed. Close and reopen the preview.</p>
  {:else}
    {#if error}<div class="hint error" role="alert">{error}</div>{/if}
    {#if preview}
      <section class="stack">
        <div class="line"><strong>Committed inputs</strong><small>{number(preview.total)} files · {size(preview.bytes)}</small></div>
        {#each preview.repositories as r}
          <div class="line"><span>{r.name} <code title={r.revision}>{short(r.revision)}</code></span>
            <small>{number(r.files)} files · {size(r.bytes)}</small></div>
        {/each}
        <form class="row" onsubmit={e=>{e.preventDefault();void inspect();}}>
          <input type="search" aria-label="Filter file list" placeholder="Find a file by path" maxlength="256"
            bind:value={query} oninput={()=>ready=false} disabled={busy||ws.working}/>
          <button type="submit" disabled={busy||ws.working}><Search size={15}/>Find</button>
          {#if search}<button type="button" disabled={busy||ws.working} onclick={()=>{query='';void inspect(0,'');}}>Clear</button>{/if}
        </form>
        <!-- The overflow region needs keyboard focus so readers can scroll through long lists. -->
        <!-- svelte-ignore a11y_no_noninteractive_tabindex -->
        <div class="list" bind:this={entries} role="region" aria-label="Snapshot files" tabindex="0" aria-busy={busy}>
          {#each preview.files as f}
            <div class="file">
              <FileText size={14}/><code>{f.path}</code>
              <small>{f.executable?'Executable · ':''}{size(f.size)}</small>
            </div>
          {:else}<p>No matching files.</p>{/each}
        </div>
        <div class="line">
          <small aria-live="polite">{preview.matches?number(preview.offset+1)+'–'+number(preview.offset+preview.files.length)+' of ':''}{number(preview.matches)} {search?(preview.matches===1?'matching file':'matching files'):(preview.matches===1?'file':'files')}</small>
          {#if preview.matches>preview.page_size}
            <div class="row">
              <button class="icon" aria-label="Previous files" disabled={busy||ws.working||!preview.offset} onclick={()=>inspect(preview!.offset-preview!.page_size,search)}><ChevronLeft size={16}/></button>
              <button class="icon" aria-label="Next files" disabled={busy||ws.working||preview.offset+preview.page_size>=preview.matches} onclick={()=>inspect(preview!.offset+preview!.page_size,search)}><ChevronRight size={16}/></button>
            </div>
          {/if}
        </div>
        {#if search||query}<small class="amber">Searching only filters this list. Sharing includes {preview.total===1?'the committed file':'all '+number(preview.total)+' files'}.</small>{/if}
      </section>

      {#if exceeds}
        <div class="hint amber" role="alert">These files exceed the {size(preview.cache_limit)} cache limit. Narrow the project inputs or use separate local checkouts.</div>
      {:else if preview.bytes>=preview.cache_remaining}
        <small class="amber">Only {size(preview.cache_remaining)} remains in the encrypted cache. The snapshot may fit if it reuses existing files. An incomplete transfer will be discarded.</small>
      {:else}
        <small>{size(preview.cache_remaining)} available in the encrypted cache. The index and encryption use additional space.</small>
      {/if}
      <section class="stack">
        <strong>Other devices with access · {preview.recipients.length}</strong>
        {#if preview.recipients.length}
          <div class="list">
            {#each preview.recipients as r}
              <div class="recipient">
                <small>{label(r.role)}{r.expires?' · until '+new Date(r.expires*1000).toLocaleString():''}</small>
                <code>{r.device}</code>
              </div>
            {/each}
          </div>
        {:else}
          <small>This computer is the only current member.</small>
        {/if}
      </section>
      <p>Check the files for secrets and license restrictions. Future members can read shared project history. Revoking access cannot erase copies already received.</p>
      <label class="check"><input type="checkbox" bind:checked={ready} disabled={exceeds||busy||ws.working||query.trim()!==search}/>{preview.total===1?'Share 1 committed file':'Share all '+number(preview.total)+' committed files'} with this project</label>
    {/if}
    {#if busy}<span role="status" class="row"><LoaderCircle class="spinner" size={16}/>Checking pinned files…</span>{/if}
  {/if}
  <div class="modal-actions">
    <button onclick={()=>ws.close()} disabled={ws.working}>Cancel</button>
    {#if !preview&&!busy&&!stale&&!ws.data?.installation}
      <button onclick={()=>inspect()} disabled={ws.working}>Inspect again</button>
    {:else}
      <button class="primary" disabled={!canShare} onclick={share}><Share2 size={15}/>Share snapshot</button>
    {/if}
  </div>
</div>

<style>
  section.stack {gap:8px}
  .list {overflow:auto;max-height:180px;border:1px solid var(--border);border-radius:10px;background:var(--surface)}
  .file {display:grid;grid-template-columns:16px minmax(0,1fr) auto;align-items:center;gap:8px}
  .file,.recipient,.list p {padding:9px 12px}
  .file + .file,.recipient + .recipient {border-top:1px solid var(--border)}
  .file code,.recipient code {font-size:12px;overflow-wrap:anywhere;white-space:pre-wrap}
  .recipient code {display:block;margin-top:4px}
  form.row {flex-direction:row;gap:7px}
  form input {min-width:0;flex:1}
</style>
