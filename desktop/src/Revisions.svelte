<script lang="ts">
  import { onMount, untrack } from 'svelte';
  import { ArrowRight, ChevronLeft, ChevronRight, GitBranch, RefreshCw } from '@lucide/svelte';
  import { request, size } from './client';
  import type { Desk } from './workspace.svelte';
  let {ws}:Desk=$props();
  type Change={path:string;status:'added'|'modified'|'removed';old_bytes:number|null;new_bytes:number|null;executable_changed:boolean};
  type Preview={
    id:string;
    page:{
      heads:{name:string;branch:string;from:string;to:string}[];
      changes:Change[];added:number;removed:number;modified:number;
      offset:number;files:number;bytes:number;
    }
  };
  const project=untrack(()=>ws.project);
  const spec=untrack(()=>ws.data?.spec_hash);
  const epoch=untrack(()=>ws.view?.epoch);
  let stale=$derived(spec!==ws.data?.spec_hash || epoch!==ws.view?.epoch || project!==ws.project || !ws.data?.enrolled);
  let preview=$state.raw<Preview>();
  let page=$derived(preview?.page);
  let total=$derived(page?page.added+page.modified+page.removed:0);
  let busy=$state(false);
  let error=$state('');
  let confirmed=$state(false);
  let entries=$state<HTMLDivElement>();
  async function inspect(offset=0,expected?:string){
    if(stale||busy||ws.working)return;
    busy=true;
    error='';
    ws.issue='';
    confirmed=false;
    try{
      const next=await request<Preview>('inspect_revisions',{project,spec,offset});
      if(expected && next.id!==expected)throw Error('A branch moved during comparison. Compare again to see the latest commits.');
      preview=next;
      if(entries)entries.scrollTop=0;
    }catch(e){error=String(e);preview=undefined;}
    finally{busy=false;}
  }
  onMount(()=>{void inspect();});
  async function update(){
    if(stale||busy||!confirmed||!preview?.page.heads.length||ws.working)return;
    const applied=await ws.act('update_revisions',{project,spec,expected:preview.id},'Pinned the selected commits. Review local access in Set up environment.');
    if(!applied){confirmed=false;preview=undefined;}
  }
</script>

<div class="stack">
  <p>Compare the pinned revisions with committed changes on the same local branches. Working files and remote repositories stay untouched.</p>
  {#if stale}
    <div class="hint amber" role="alert">This project or your access changed. Reopen the comparison to see the latest settings.</div>
  {:else}
    {#if error}<div class="hint error" role="alert">{error}</div>{/if}
    {#if busy}<p role="status">Checking local commits…</p>{/if}
    {#if page}
      {#each page.heads as repo}
        <div class="item revision">
          <div class="row"><GitBranch size={16} class="lilac"/><strong>{repo.name}</strong><small>{repo.branch}</small></div>
          <div class="commit"><small>Pinned</small><code>{repo.from}</code></div>
          <div class="commit"><small>Local</small><code>{repo.to}</code></div>
        </div>
      {:else}
        <div class="hint mint">All pinned revisions match the local branches.</div>
      {/each}
      {#if page.heads.length}
        <div>
          <div class="line"><strong>Authorized inputs</strong><small>{page.files.toLocaleString()} files · {size(page.bytes)}</small></div>
          {#if total}
            <small>{page.added} added · {page.modified} modified · {page.removed} removed</small>
            <!-- The scrollable list needs a tab stop for keyboard scrolling in WebKit. -->
            <!-- svelte-ignore a11y_no_noninteractive_tabindex -->
            <div class="changed" bind:this={entries} role="region" aria-label="Changed inputs" tabindex="0">
              {#each page.changes as file}
                <div class="change">
                  <span class:mint={file.status==='added'} class:amber={file.status==='modified'} class:error={file.status==='removed'}>{file.status}</span>
                  <code>{file.path}</code>
                  <small>{file.old_bytes===null?'—':size(file.old_bytes)} <ArrowRight size={12}/> {file.new_bytes===null?'—':size(file.new_bytes)}</small>
                  {#if file.executable_changed}<small class="amber mode">Executable mode changed</small>{/if}
                </div>
              {/each}
            </div>
            {#if total>page.changes.length}
              <div class="line">
                <button class="text-btn" disabled={busy||!page.offset} onclick={()=>inspect(Math.max(0,page!.offset-64),preview?.id)}><ChevronLeft size={14}/>Previous</button>
                <small>{page.offset+1}–{page.offset+page.changes.length} of {total}</small>
                <button class="text-btn" disabled={busy||page.offset+page.changes.length>=total} onclick={()=>inspect(page!.offset+page!.changes.length,preview?.id)}>Next<ChevronRight size={14}/></button>
              </div>
            {/if}
          {:else}
            <small>The commits changed without changing files inside the approved paths.</small>
          {/if}
        </div>
        <div class="hint amber">Pinning updates the shared project. Prior reviews cannot approve these inputs. Set up the environment again and share a new snapshot if peers need it.</div>
        <small>Already applied a reviewed patch? Use Record verified commits in Reviews to complete that task. Pinning commits leaves the task open.</small>
        <label class="check"><input type="checkbox" bind:checked={confirmed} disabled={busy||ws.working}/>I reviewed the commits and want to update the project for all peers.</label>
      {/if}
    {/if}
    <div class="row"><button class="text-btn" disabled={busy||ws.working} onclick={()=>inspect()}><RefreshCw size={14}/>Compare again</button><span class="space"></span>
      <button disabled={ws.working} onclick={()=>ws.close()}>Close</button>
      {#if page?.heads.length}
        <button class="primary" disabled={!confirmed||busy||ws.working} onclick={update}>Pin local commits</button>
      {/if}
    </div>
  {/if}
</div>
<style>
  .revision{display:grid;gap:.6rem}
  .commit{display:grid;align-items:center;grid-template-columns:3.8rem minmax(0,1fr);gap:.4rem}
  .commit code,.change code{overflow-wrap:anywhere;font-size:.76rem}
  .changed{margin-top:.6rem;max-height:12rem;overflow:auto}
  .change{display:grid;grid-template-columns:4.2rem minmax(0,1fr) auto;align-items:center;gap:.5rem;padding:.55rem .15rem;border-bottom:1px solid var(--border);font-size:.78rem}
  .change small{display:flex;align-items:center;gap:.4rem;white-space:nowrap}
  .mode{grid-column:2/-1}
  @media(max-width:580px){.change{grid-template-columns:4.2rem minmax(0,1fr)}.change small{grid-column:2}}
</style>
