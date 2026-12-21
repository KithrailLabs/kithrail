<script lang="ts">
  import DecisionStatus from './DecisionStatus.svelte';
  import CodeSearch from './CodeSearch.svelte';
  import { Search, BookOpen, ArrowUpRight } from '@lucide/svelte';
  import {request, type Hit, type HistoryPage, type Note} from './client';
  import type { Desk } from './workspace.svelte';
  let {ws,compact=false}:Desk & {compact?:boolean}=$props();
  type Saved=[string,Note];
  let older=$state.raw<Saved[]>([]);
  let exhausted=$state(false);
  let loading=$state(false);
  let section=$derived(ws.project+'/'+ws.view?.epoch);
  $effect(()=>{if(section){older=[];exhausted=false;loading=false;}});
  let notes=$derived.by(()=>{
    const current=ws.view?.knowledge??{};
    const order=ws.view?.note_order??Object.keys(current);
    const list:Saved[]=[...order].reverse().map(id=>[id,current[id]]);
    const result=new Map(list);
    for(const [id,note] of older)if(!result.has(id))result.set(id,note);
    return Array.from(result);
  });
  async function more(){
    if(loading)return;
    const key=section;
    loading=true;
    try{
      const response=await request<HistoryPage<Saved>>('decisions',{project:ws.project,before:notes.at(-1)?.[0]});
      if(key!==section)return;
      older=[...notes,...response.items];
      exhausted=!response.more;
    }catch(e){if(key===section)ws.issue=String(e);}
    finally{if(key===section)loading=false;}
  }
  let query=$state('');
  let code=$state(false);
  let decisionsOnly=$state(false);
  let enabled=$derived((!!ws.data?.enrolled || !!ws.data?.shared_sources) && !!ws.view?.spec.repos.length);
  let source=$derived(enabled&&code);
  let results=$state.raw<Hit[]>([]);
  let querying=$state(false);
  let field=$state<HTMLInputElement>();
  let localTasks=$derived(ws.tasks.filter(t=>!decisionsOnly&&query.trim()&&t.work.title.toLowerCase().includes(query.toLowerCase())).slice(0,5));
  $effect(()=>{
    const q=query.trim();
    const project=ws.project;
    const decisions_only=decisionsOnly;
    let stale=false;
    if(source||!q||!project){results=[];querying=false;return;}
    results=[];
    querying=true;
    const handle=setTimeout(()=>{
      request<Hit[]>('search',{project,query:q,decisions_only}).then(hits=>{if(!stale)results=hits;}).catch(e=>{if(!stale)ws.issue=String(e);}).finally(()=>{if(!stale)querying=false;});
    },180);
    return ()=>{stale=true;clearTimeout(handle);};
  });
  $effect(()=>{if(compact)field?.focus();});
</script>
{#if enabled}
  <div class="segmented" style="margin-bottom:12px">
    <button class:selected={!source} aria-pressed={!source} onclick={()=>code=false}>Project memory</button>
    <button class:selected={source} aria-pressed={source} onclick={()=>code=true}>Source code</button>
  </div>
{/if}
{#if source}
  <CodeSearch {ws} initial={query}/>
{:else}
<div class="search-field large"><Search size={17}/><input bind:this={field} type="search" aria-label="Search project memory" placeholder="Search decisions, tasks and discussions…" bind:value={query}/></div>
{#if query.trim()}
  <div class="segmented" style="margin-bottom:12px">
    <button class:selected={!decisionsOnly} aria-pressed={!decisionsOnly} onclick={()=>decisionsOnly=false}>All results</button>
    <button class:selected={decisionsOnly} aria-pressed={decisionsOnly} onclick={()=>decisionsOnly=true}>Decisions only</button>
  </div>
  {#each localTasks as task}
    <button class="list-item bare" onclick={()=>ws.open('task',task.id)}><span class="grow"><small>Task</small><strong>{task.work.title}</strong></span><ArrowUpRight size={15}/></button>
  {/each}
  {#each results as item}
    {#if item.decision}
      <button class="list-item bare" onclick={()=>ws.open('memory',item.id)}>
        <span class="grow"><strong>{item.title}</strong>
          <DecisionStatus limit={ws.data?.decision_limits?.[item.id]}/>
          <p>{item.text}</p>
        </span><ArrowUpRight size={15}/>
      </button>
    {:else}<article class="item"><strong>{item.title}</strong><p>{item.text}</p></article>{/if}
  {/each}
  {#if querying}<p>Searching…</p>{:else if !(results.length+localTasks.length)}<p>{decisionsOnly?'No decisions match this search.':'No results in this project.'}</p>{/if}
{:else if compact}
  <p>Search in {ws.view?.spec.name||'a project'} or jump to an area.</p>
  {#each ['Projects','Workforce','Task board','Reviews','Resources','Control center'] as page}
    <button class="list-item bare" onclick={()=>ws.navigate(page as typeof ws.page)}><strong class="grow">{page}</strong><ArrowUpRight size={14}/></button>
  {/each}
{:else}
  {#if ws.data?.decision_digest && ws.data.decision_count>0}
    <div class="row"><small class="grow">{notes.length} of {ws.data.decision_count} {ws.data.decision_count===1?'decision':'decisions'}</small>
      <button class="text-btn" title="Copy the digest to compare this set of signed decisions on another device" onclick={()=>ws.copy(ws.data!.decision_digest!)}>Copy digest</button>
    </div>
  {/if}
  {#each notes as [id,note] (id)}
    <button class="list-item bare" onclick={()=>ws.open('memory',id)}>
      <BookOpen size={17} class="lilac"/><div class="grow"><strong>{note.title}</strong>
        <DecisionStatus limit={ws.data?.decision_limits?.[id]}/>
        <p class="truncate">{note.text}</p>
        <small>{note.evidence.length} evidence links · {note.alternatives.length} alternatives</small></div>
      <ArrowUpRight size={15}/>
    </button>
  {:else}<div class="empty"><BookOpen size={24}/><h3>Build project memory</h3><p>Record decisions with their reasoning, alternatives and evidence. Approved results appear here automatically.</p></div>{/each}
  {#if ws.data?.earlier_notes&&!exhausted}
    <button class="wide" disabled={loading} onclick={more}>{loading?'Loading…':'Load earlier decisions'}</button>
  {/if}
{/if}
{/if}
