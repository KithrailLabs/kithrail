<script lang="ts">
  import { untrack } from 'svelte';
  import { ChevronRight, Copy, FileCode2, Search } from '@lucide/svelte';
  import { request, short, size } from './client';
  import type { Desk } from './workspace.svelte';
  let {ws,initial=''}:Desk & {initial?:string}=$props();
  type Matches={
    spec:string;
    coverage:{scanned:number;skipped:number;definitions:number;bytes:number};
    items:{definition:{name:string;kind:string;line:number;path:string;oid:string};excerpt:string}[];
  };
  let query=$state(untrack(()=>initial));
  let active=$state('');
  let data=$state.raw<Matches>();
  let error=$state('');
  let busy=$state(false);
  let scope=$derived([ws.project,ws.view?.epoch,ws.data?.spec_hash,ws.view?.snapshot?.manifest,ws.data?.enrolled,ws.data?.shared_sources].join('/'));
  $effect(()=>{
    if(scope){active='';data=undefined;error='';busy=false;}
  });
  async function search(e:SubmitEvent){
    e.preventDefault();
    const key=scope;
    const text=query.trim();
    if(busy||!text)return;
    busy=true;
    active=text;
    data=undefined;
    error='';
    try{
      const result=await request<Matches>('symbols',{project:ws.project,spec:ws.data?.spec_hash,query:text});
      if(key===scope && result.spec===ws.data?.spec_hash)data=result;
    }catch(ex){if(scope===key)error=String(ex);}
    finally{if(key===scope)busy=false;}
  }
</script>
<div class="stack">
  <form class="row" onsubmit={search}>
    <div class="search-field grow"><Search size={16}/><input type="search" maxlength="256" aria-label="Find source definitions" bind:value={query} placeholder="Find a function, class or type…" /></div>
    <button class="primary" disabled={busy||!query.trim()}>{busy?'Searching…':'Find definitions'}</button>
  </form>
  {#if ws.data?.shared_sources&&!ws.data.enrolled}
    <small>Reading the shared snapshot on this computer. Search stays local and does not enable any jobs.</small>
  {:else}
    <small>Searches this computer’s approved snapshot. Results are local and use the pinned commits.</small>
  {/if}
  {#if error}<div class="hint error">{error}</div>{/if}
  {#if data}
    <div>
      <div class="line"><strong>Results for “{active}”</strong><small>{data.items.length} shown</small></div>
      <small>{data.coverage.definitions.toLocaleString()} definitions in {data.coverage.scanned.toLocaleString()} source files · {size(data.coverage.bytes)} scanned</small>
      {#if data.coverage.skipped}<small> {data.coverage.skipped.toLocaleString()} duplicates, unsupported files or files outside the indexing limits.</small>{/if}
    </div>
    {#each data.items as entry,i}
      {@const def=entry.definition}
      <details class="item" open={i===0}>
        <summary>
          <span class="row"><FileCode2 size={15} class="lilac"/><strong class="grow">{def.name}</strong><small>{def.kind}</small><ChevronRight class="symbol-fold" size={14}/></span>
          <code>{def.path}:{def.line}</code>
        </summary>
        <pre>{entry.excerpt}</pre>
        <div class="line"><small>Blob {short(def.oid)}</small><button class="text-btn" onclick={()=>ws.copy(def.path+':'+def.line)}><Copy size={14}/>Copy location</button></div>
      </details>
    {:else}
      <p>No matching definitions. Try a shorter name. This search recognizes common declarations and can miss language-specific syntax.</p>
    {/each}
  {:else if busy}<p role="status">Reading authorized source files…</p>{/if}
</div>
<style>
  form.row{display:grid;grid-template-columns:minmax(0,1fr) auto;align-items:center;gap:10px}
  .search-field{margin:0;min-width:0;width:100%}
  details[open] :global(.symbol-fold){transform:rotate(90deg)}
  summary{cursor:pointer;overflow-wrap:anywhere;list-style:none}
  summary::-webkit-details-marker{display:none}
  summary code{color:var(--muted);font-size:11px;white-space:normal}
  summary strong{overflow-wrap:anywhere}
  pre{margin:12px 0;max-height:300px;white-space:pre;overflow:auto}
  .line strong{overflow-wrap:anywhere}
</style>
