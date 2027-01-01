<script lang="ts">
  import {untrack} from 'svelte';
  import {Activity,Scale,Target,History,RotateCcw,Check} from '@lucide/svelte';
  import {request,workLabels,inFocus,short,elapsed,type WorkKind,type FocusReport,type ProjectMode,type FocusPolicy} from './client';
  import type {Desk} from './workspace.svelte';

  let {ws}:Desk=$props();
  const initial=untrack(()=>ws.data!.project_focus!);
  const ids=Object.keys(initial.projects);
  const selected=initial.policy.projects;
  const kinds=Object.keys(workLabels) as WorkKind[];
  const options=[
    {value:'dynamic',icon:Activity,label:'Dynamic',hint:'Follow demand'},
    {value:'weighted',icon:Scale,label:'Weighted',hint:'Set a split'},
    {value:'full',icon:Target,label:'Full focus',hint:'One project only'}
  ] as const;
  const pct=(fraction:number)=>fraction>0&&fraction<0.005?'<1%':Math.round(fraction*100)+'%';
  function title(id:string) {
    const text=initial.projects[id];
    return !text?short(id):ids.some(k=>k!==id&&initial.projects[k]===text)?text+' · '+short(id):text;
  }
  let current=$derived(ws.data?.project_focus??initial);
  let stale=$derived(current.expected!==initial.expected||JSON.stringify(Object.keys(current.projects))!==JSON.stringify(ids));
  let mode=$state<ProjectMode['mode']>(selected.mode);
  let full=$state(selected.mode==='full'?selected.project:untrack(()=>ws.project)||ids[0]||'');
  let weights=$state<Record<string,number>>(Object.fromEntries(ids.map(id=>[id,selected.mode==='weighted'?selected.shares[id]??0:1])));
  let mix=$state({...initial.policy.mix});
  let total=$derived(ids.reduce((sum,id)=>sum+(weights[id]||0),0));
  let projects=$derived<ProjectMode>(mode==='dynamic'?{mode}:mode==='full'?{mode,project:full}
    :{mode,shares:Object.fromEntries(ids.filter(id=>weights[id]>0).map(id=>[id,weights[id]]))});
  let policy=$derived<FocusPolicy>({projects,mix});
  let changed=$derived(mode!==selected.mode ||
    (selected.mode==='full'&&full!==selected.project)||
    (selected.mode==='weighted'&&ids.some(id=>weights[id]!== (selected.shares[id]??0)))||
    mix.first!==initial.policy.mix.first||kinds.some(k=>mix[k]!==initial.policy.mix[k]));
  let badMix=$derived(kinds.some(k=>!Number.isInteger(mix[k])||mix[k]<1||mix[k]>100));
  let badSplit=$derived(mode==='weighted'&&(!total||ids.some(id=>!Number.isInteger(weights[id])||weights[id]<0||weights[id]>100)));
  let valid=$derived(!stale&&!badMix&&!badSplit&&(mode!=='full'||ids.includes(full)));
  let pending=$state(false);
  let problem=$state('');
  let preview=$state.raw<FocusReport>();
  let report=$derived(changed&&preview?preview:current);
  let proposed=$derived(changed&&valid?JSON.stringify(policy):'');
  let sample=$derived(JSON.stringify([current.queues,current.skipped]));
  $effect(()=>{
    // The Rust scheduler calculates the estimates for a draft. A stale
    // response must never overwrite a newer preview or save a preference.
    const encoded=proposed;
    void sample;
    problem='';
    if(!encoded){preview=undefined;pending=false;return;}
    let live=true;
    pending=true;
    const timer=window.setTimeout(async()=>{
      try {
        const data=await request<FocusReport>('project_focus',{preview:JSON.parse(encoded)});
        if(live)preview=data;
      } catch(e){if(live){problem=String(e);preview=undefined;}}
      finally{if(live)pending=false;}
    },140);
    return ()=>{live=false;window.clearTimeout(timer);};
  });
  function totals(k:WorkKind) {
    let waiting=0,active=0,share=0;
    for(const id of ids) {
      const p=report.queues[id],q=p?.queues[k];
      if(!q||!inFocus(projects,id))continue;
      waiting+=q.waiting;active+=q.active;share+=p.share*q.share;
    }
    return {waiting,active,share};
  }
  function save(event:SubmitEvent) {
    event.preventDefault();
    if(valid&&changed&&!ws.working)void ws.act('set_project_focus',{expected:initial.expected,policy:$state.snapshot(policy)},'Project focus saved on this computer');
  }
</script>

<form onsubmit={save}>
  <div class="layout">
  <section class="choices">
  <div class="intro">
    <h3>Projects on this computer</h3>
    <p>Current jobs can finish. Other computers keep their settings.</p>
  </div>
  <div class="modes" role="group" aria-label="Project allocation">
    {#each options as item}
      {@const Icon=item.icon}
      <button type="button" aria-pressed={mode===item.value} disabled={ws.working||(!ids.length&&item.value!=='dynamic')} onclick={()=>mode=item.value}>
        <span><Icon size={16}/>{item.label}</span><small>{item.hint}</small>
      </button>
    {/each}
  </div>
  {#if mode==='weighted'}
    <p>Set relative shares of new starts. A 3 to 1 split means 75% and 25%. Empty queues lend their share to other selected projects. Zero excludes a project.</p>
  {:else if mode==='full'}
    <p>Only this project gets new work, including urgent fixes. If it has nothing eligible, this computer waits.</p>
  {:else}
    <p>More waiting work raises a project’s share. Each agent already assigned there lowers it. Work mix sets the value of each waiting item.</p>
  {/if}
  {#if ids.length}
    <div class="projects">
      {#each ids as id (id)}
        {@const row=report.queues[id]}
        {@const allowed=inFocus(projects,id)}
        {@const waiting=Object.values(row?.queues??{}).reduce((n,q)=>n+(q?.waiting??0),0)}
        {@const share=mode==='weighted'?(weights[id]||0)/(total||1):mode==='full'?Number(id===full):row?.share??0}
        <div class="project-row" class:focused={mode==='full'&&allowed}>
          {#if mode==='full'}
            <input type="radio" name="full" aria-label={'Focus on '+title(id)} value={id} bind:group={full} disabled={ws.working}/>
          {/if}
          <div class="name">
            <strong>{title(id)}</strong>
            <small>{waiting} waiting · {row?.active??0} assigned{#if !allowed} · Excluded{:else if report.skipped[id]} · {report.skipped[id]}{/if}</small>
          </div>
          <div class="project-share" class:excluded={!allowed}>
            <div class="track"><span style:width={Math.min(100,Math.max(0,share*100))+'%'}></span></div>
            <b>{pct(share)}</b>
          </div>
          {#if mode==='weighted'}
            <input type="number" min="0" max="100" step="1" required aria-label={'Project weight for '+title(id)} bind:value={weights[id]} disabled={ws.working}/>
          {/if}
        </div>
      {/each}
    </div>
  {:else}
    <p>No projects connected. Your work weights will apply when you add a project.</p>
  {/if}
  {#if badSplit}<small class="amber" role="alert">Choose weights from 0 to 100 with at least one positive value.</small>{/if}

  </section>
  <section class="choices">
  <div class="line work-heading">
    <h3>Work mix</h3>
    <button type="button" class="text-btn" onclick={()=>mix={...initial.defaults}} disabled={ws.working}><RotateCcw size={13}/>Restore defaults</button>
  </div>
  <label>Priority rule
    <select disabled={ws.working} bind:value={mix.first}>
      <option value="critical">Critical first, then balance the other four</option>
      <option value="directed">Critical first, then human requests, then balance the rest</option>
      <option value="mixed">Balance all five by weight</option>
    </select>
  </label>
  {#if mix.first==='mixed'}
    <small class="amber">Critical fixes now compete with other work. A lower weight can delay them.</small>
  {:else}
    <small>Available agents take eligible work from the first queue before moving on. A higher weight and fewer assigned agents increase a queue’s share.</small>
  {/if}
  <div class="mix">
    <div class="work-row headings"><small>Queue</small><small>Waiting</small><small>Assigned</small><small>Estimate</small><small>Weight</small></div>
    {#each kinds as kind}
      {@const q=totals(kind)}
      {@const fixed=kind==='critical'&&mix.first!=='mixed'||kind==='directed'&&mix.first==='directed'}
      <div class="work-row">
        <span>{workLabels[kind]}</span><span>{q.waiting}</span><span>{q.active}</span>
        <b class:mint={q.share>0}>{pct(q.share)}</b>
        {#if fixed}
          <small class="rank">{kind==='critical'?'First':'Second'}</small>
        {:else}
          <input type="number" min="1" max="100" step="1" required aria-label={workLabels[kind]+' weight'} bind:value={mix[kind]} disabled={ws.working}/>
        {/if}
      </div>
    {/each}
  </div>
  {#if badMix}<small class="amber" role="alert">Choose whole work weights from 1 to 100.</small>{/if}
  <small>Assignments include local jobs, reported work and valid claims, even if a peer disconnects. Kithrail rechecks permissions, resources and budgets before work starts. Weights divide starts, so hours and costs can differ.</small>
  </section>
  </div>
  {#if current.last}
    {@const last=current.last}
    <div class="decision">
      <div class="row"><History size={14}/><strong>Last start</strong><small>{elapsed(last.at,ws.data!.time)}</small></div>
      <span>{last.step} · {title(last.project)} · {workLabels[last.kind]}</span>
      <small>{pct(last.project_share)} project share · {pct(last.queue_share)} within that project · {last.waiting} waiting and {last.active} assigned in this queue at selection</small>
    </div>
  {/if}
  {#if stale}<p class="amber" role="alert">Projects or settings changed. Reopen Project focus to see the latest values.</p>
  {:else if problem}<small class="amber" role="alert">Preview unavailable. {problem}</small>{/if}
  <div class="modal-actions">
    {#if pending}<small role="status">Updating estimates…</small>{:else if changed&&valid}<small class="mint"><Check size={13}/> Ready to apply</small>{/if}
    <button type="button" disabled={ws.working} onclick={()=>ws.close()}>Cancel</button>
    <button type="submit" class="primary" disabled={!valid||!changed||ws.working}>Save focus</button>
  </div>
</form>

<style>
  form,.layout,.choices{gap:13px}
  .layout,.choices{display:grid;align-content:start;min-width:0}
  .project-row,.work-row{scroll-margin-bottom:84px}
  .layout{grid-template-columns:minmax(0,1fr)}
  .work-heading h3{color:var(--text)}
  h3,p{margin:0}
  .intro{display:grid;gap:3px}
  .modes{display:grid;grid-template-columns:repeat(3,minmax(0,1fr));gap:8px}
  .modes button{background:var(--chrome);border:1px solid var(--border);display:grid;justify-items:start;justify-content:stretch;padding:13px;gap:6px;border-radius:11px;white-space:normal;text-align:left}
  .modes button:hover{background:var(--hover)}
  .modes button[aria-pressed=true]{border-color:var(--mint);background:#63dfbf0a;color:var(--mint)}
  .modes span,.modal-actions small{display:flex;gap:7px;align-items:center}
  .projects,.mix,.decision{border:1px solid var(--border);border-radius:11px;overflow:hidden;font-variant-numeric:tabular-nums}
  .project-row{display:flex;align-items:center;gap:12px;padding:10px 13px}
  .project-row+.project-row,.work-row+.work-row{border-top:1px solid var(--border)}
  .name{display:grid;gap:3px;flex:1;min-width:0;overflow-wrap:anywhere}
  .name strong,.decision strong{font-size:13px;font-weight:580}
  .project-row.focused{background:#63dfbf08}
  .project-share{display:flex;align-items:center;gap:10px;min-width:105px;width:32%;color:var(--mint)}
  .project-share.excluded{color:var(--muted)}
  .project-share b{text-align:right;min-width:40px}
  .track{background:var(--outline);height:5px;flex:1;border-radius:8px}
  .track span{display:block;border-radius:8px;background:var(--mint);height:100%}
  .work-heading{margin:4px 0 -4px}
  @media(min-width:1060px){
    .layout{grid-template-columns:minmax(0,0.93fr) minmax(0,1.07fr);gap:24px}
    .modes button{padding:12px 9px}
    .modes small{font-size:11px}
    .project-row{padding-inline:10px;gap:8px}
    .work-heading{margin-top:-7px}
    .work-row{grid-template-columns:minmax(110px,1fr) 59px 53px 61px 71px;padding-inline:10px}
  }
  .work-row{display:grid;grid-template-columns:minmax(121px,1fr) 71px 63px 70px 71px;align-items:center;text-align:center;gap:7px;padding:6px 13px;font-size:13px}
  .work-row.headings{background:var(--chrome);padding-block:9px}
  .work-row>:first-child{text-align:left}
  .work-row b,.project-share b{font-size:13px;font-weight:570}
  .rank{border-radius:7px;padding:6px 0;color:var(--lilac);background:#b1a4ff0e}
  input[type=number]{width:71px;min-height:32px;padding:5px 6px 5px 10px;font-size:13px;line-height:1.25}
  input[type=radio]{width:16px;height:16px;min-height:16px;accent-color:var(--mint);cursor:pointer}
  .decision{display:grid;gap:5px;font-size:13px;padding:12px 14px;background:var(--chrome);overflow-wrap:anywhere}
  .modal-actions{position:sticky;bottom:-22px;padding:14px 0 18px;margin:0;background:var(--surface);z-index:1}
  .modal-actions small{margin-right:auto}
  @media(max-width:560px){
    .work-row{grid-template-columns:minmax(70px,1fr) 48px 40px 52px 59px;gap:4px;padding-inline:6px}
    input[type=number]{width:59px}
    .modes button{padding:9px}
    .modes small,.track{display:none}
    .project-share{min-width:40px;width:auto}
  }
</style>
