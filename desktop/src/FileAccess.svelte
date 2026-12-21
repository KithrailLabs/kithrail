<script lang="ts">
  import { tick } from 'svelte';
  import { FileSearch, ChevronLeft, ChevronRight, ShieldCheck, Search } from '@lucide/svelte';
  import { request, size, type AccessPage } from './client';
  import type { Desk } from './workspace.svelte';

  type Props = Desk & {
    configuration: string;
    review: {configuration:string; expected:string}|null;
    protect: (path:string)=>void;
  };
  let {ws,configuration,review=$bindable(),protect}:Props=$props();
  let page=$state.raw<AccessPage>();
  let selected=$derived(review?.configuration===configuration);
  let query=$state('');
  let writableOnly=$state(false);
  let previous=$state('');
  let search=$derived(JSON.stringify([query,writableOnly]));
  let busy=$state(false);
  let failure=$state('');
  let entries=$state<HTMLDivElement>();
  async function inspect(offset=0) {
    if(ws.working || !configuration)return;
    const key=configuration;
    const filter={query,offset,writable_only:writableOnly};
    const used=search;
    busy=true;
    ws.working=true;
    failure='';
    ws.issue='';
    try {
      const next=await request<AccessPage>('preview_repository',{
        ...JSON.parse(key), filter, expected:selected?review?.expected:undefined
      });
      if(key!==configuration)throw Error('Selection changed. Preview the updated files.');
      review={configuration:key,expected:next.expected};
      previous=used;
      page=next;
      await tick();
      if(entries)entries.scrollTop=0;
    } catch(e) {
      failure=String(e);
      page=undefined;
    } finally {ws.working=false;busy=false;}
  }
  async function makeReadOnly(path:string) {
    if(ws.working)return;
    protect(path);
    await tick();
    await inspect();
  }
</script>
<section class="access" aria-label="Pinned file access">
  <div class="row">
    <button type="button" disabled={!configuration || ws.working} onclick={()=>inspect()}>
      <FileSearch size={15}/>{busy?'Reading Git tree…':page?'Refresh file access':'Preview file access'}
    </button>
    {#if review}
      <button type="button" class="text-btn" disabled={ws.working} onclick={()=>{review=null;page=undefined;failure='';query='';writableOnly=false;}}>Clear preview</button>
    {/if}
  </div>
  {#if failure}<small class="amber" role="alert">{failure}</small>
  {:else if review&&!selected}
    <small class="amber" role="status">The selection changed. Refresh to review the new paths or clear this preview.</small>
  {:else if page&&selected}
    {@const end=page.offset+page.entries.length}
    <div class="totals" aria-live="polite">
      <strong>{page.files.toLocaleString()} readable · {size(page.bytes)}</strong>
      <span>{page.writable.toLocaleString()} writable · {size(page.writable_bytes)}</span>
    </div>
    <small>Writable folders can also receive new files. Protect required tests to keep them read-only and monitor them during validation.</small>
    <div class="row">
      <input type="search" aria-label="Find selected files" maxlength="1024" placeholder="Filter by file path" class="grow" bind:value={query} onkeydown={e=>{if(e.key==='Enter'){e.preventDefault();void inspect();}}}/>
      <button type="button" disabled={ws.working} onclick={()=>inspect()}><Search size={14}/>Find</button>
    </div>
    <label class="check"><input type="checkbox" bind:checked={writableOnly} disabled={ws.working} onchange={()=>{void tick().then(()=>inspect());}}/>Writable files only</label>
    {#if search!==previous}
      <small>{busy?'Checking paths…':'Choose Find to apply the filter.'}</small>
    {:else}
      <div class="entries" bind:this={entries}>
        {#each page.entries as item (item.path)}
          <div class="entry">
            <div><code>{item.path}</code><small>{size(item.bytes)} · {item.protected?'Protected':item.writable?'Writable':'Read only'}</small></div>
            {#if !item.protected && item.path.trim()===item.path}
              <button type="button" class="small-btn" aria-label={'Protect '+item.path} disabled={ws.working} onclick={()=>makeReadOnly(item.path)}><ShieldCheck size={13}/>Protect</button>
            {/if}
          </div>
        {:else}<small>No matching files.</small>{/each}
      </div>
      {#if page.matches>page.entries.length}
        <div class="row">
          <button type="button" aria-label="Previous files" disabled={!page.offset||ws.working} onclick={()=>inspect(Math.max(0,page!.offset-32))}><ChevronLeft size={14}/></button>
          <small class="grow">{page.offset+1}–{end} of {page.matches.toLocaleString()}</small>
          <button type="button" aria-label="Next files" disabled={end===page.matches||ws.working} onclick={()=>inspect(end)}><ChevronRight size={14}/></button>
        </div>
      {/if}
    {/if}
  {:else}<small>Check access before importing. This preview stays on this computer.</small>{/if}
</section>
<style>
  .access{display:grid;gap:10px;min-width:0;border:1px solid var(--border);padding:12px;border-radius:10px}
  .totals,.entry{display:flex;gap:8px;align-items:center;justify-content:space-between}
  .totals{flex-wrap:wrap;font-size:13px}
  .entries{max-height:206px;overflow:auto;min-width:0;scrollbar-gutter:stable}
  .entry{padding:8px 4px;border-top:1px solid var(--border)}
  .entry div{display:grid;min-width:0;gap:3px}
  .entry code{overflow-wrap:anywhere;white-space:pre-wrap;font-size:12px}
  .access input[type=search]{min-width:0}
  .access small{overflow-wrap:anywhere}
</style>
