<script lang="ts">
  import {CheckCircle2, Eye, LoaderCircle} from '@lucide/svelte';
  import {request, short, type Candidate} from './client';
  import type {Desk} from './workspace.svelte';
  import Badge from './Badge.svelte';

  let {ws,candidate}:Desk & {candidate:Candidate}=$props();
  let authorized=$derived(ws.manage&&ws.data?.policy?.grants[ws.data.device.id]?.trusted);
  let names=$derived(new Set(ws.view?.spec.checks.filter(c=>c.visual).map(c=>c.name)));
  let captures=$derived([
    ...candidate.checks.map(f=>({...f,author:'Validator'})),
    ...Object.values(candidate.reviews).flatMap(v=>(v.reruns??[]).map(f=>({...f,author:ws.name(v.reviewer)})))
  ].filter(f=>names.has(f.check)));
  let selected=$state(0);
  let active=$derived(captures[selected]);
  let image=$state('');
  let error=$state('');
  let evidence=$state('');
  let seen=$state<Record<string,boolean>>({});
  let ready=$derived(captures.length>0&&captures.every(f=>seen[f.proof])&&evidence.trim().length>=16&&!ws.working);
  let key=$derived(active?.proof);

  $effect(()=>{
    const hash=key;
    if(!hash||candidate.visual)return;
    let cancelled=false;
    image='';
    error='';
    void request<{screenshot?:string;artifact?:string;check?:string}>('evidence',{project:ws.project,object:hash})
      .then(report=>{
        if(cancelled)return;
        if(report.artifact!==candidate.artifact||report.check!==active.check||!report.screenshot?.startsWith('iVBORw0KGgo'))
          throw Error('Unavailable or mismatched capture.');
        image='data:image/png;base64,'+report.screenshot;
      })
      .catch(e=>{if(!cancelled)error=String(e);});
    return ()=>{cancelled=true;};
  });
  function decide(approve:boolean){
    if(!ready||!authorized)return;
    void ws.act('visual_assessment',{project:ws.project,candidate:candidate.id,proofs:captures.map(c=>c.proof),approve,evidence:evidence.trim()},
      approve?'Visual result confirmed':'Visual issue returned to the team');
  }
</script>
<section class="panel stack">
  <div class="line"><h3>Visual assessment</h3><Eye size={17} class="lilac"/></div>
  {#if candidate.visual}
    <div class="row"><Badge value={candidate.visual.approve?'approved':'rejected'}/><small>{ws.device(candidate.visual.author)} · {candidate.visual.proofs.length} captures</small></div>
    <p class="prose">{candidate.visual.evidence}</p>
  {:else if active}
    <p>The code reviews are complete. A trusted maintainer must inspect the captures from validation and each independent rerun.</p>
    <div class="tags">
      {#each captures as capture,i}
        <button class="small-btn" aria-pressed={selected===i} onclick={()=>selected=i}>
          {#if seen[capture.proof]}<CheckCircle2 size={13} class="mint"/>{/if}{capture.author} · {capture.check}
        </button>
      {/each}
    </div>
    <div class="line"><strong>{active.author} · {active.check}</strong><small>{selected+1} of {captures.length} · {short(active.proof)}</small></div>
    {#if error}<div class="hint error">{error}</div>
    {:else if image}
      {#key key}
        {@const hash=key}
        <img class="capture" alt="Rendered evidence for {active.check}" src={image}
          onload={()=>seen[hash]=true} onerror={()=>error='Failed to decode this capture.'}/>
      {/key}
    {:else}<div class="row"><LoaderCircle class="spinner" size={16}/>Loading capture…</div>{/if}
    {#if authorized}
      <label>What did you observe?<textarea rows="3" maxlength="8192" bind:value={evidence} placeholder="Describe the visible behavior or a specific defect."></textarea></label>
      <div class="row"><button class="danger" disabled={!ready} onclick={()=>decide(false)}>Report defect</button>
        <span class="space"></span><button class="primary" disabled={!ready} onclick={()=>decide(true)}>Confirm visuals</button></div>
    {/if}
  {/if}
</section>
