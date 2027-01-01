<script lang="ts">
  import {onMount} from 'svelte';
  import {ArrowUpRight,CheckCheck,ChevronRight,RotateCw,TriangleAlert} from '@lucide/svelte';
  import {request,label,short,type ReviewPath} from './client';
  import type {Desk} from './workspace.svelte';

  const phase={
    guidance:'Needs an answer',revise_goal:'Revise goal',attempt_limit:'Attempt limit reached',
    permission:'Owner approval needed',visual:'Visual review needed',verify_proposal:'Proposal awaiting integration',
    publisher_hold:'Publication permission needed',
    reviewer_shortage:'More independent reviewers needed',
    validator_shortage:'Validator needed',
    source_hold:'Intake on hold',source_delayed:'Check source',source_full:'Intake limit reached',source_active:'Intake enabled',
    syncing:'Waiting for synchronization',incomplete:'Cancelled work',correcting:'Correction needed',reopened:'Reopened',
    checkpoint:'Work suspended',reviewing:'In review',validating:'Validation stage',integrating:'Ready for integration',
    active:'Assigned',ready:'Ready to start',planning:'Awaiting plan',blocked:'Waiting for dependencies',paused:'Paused',
    integrated:'Integration recorded',accepted:'Document accepted',dismissed:'Dismissed'
  };
  type Update={
    project:string;name:string;source:'intake'|'github'|'follow_up'|'maintenance'|'direct';issue:number|null;
    objective:string|null;revision:number;title:string;priority:string;phase:keyof typeof phase;
    task:string|null;candidate:string|null;attention:boolean;changed:boolean;paused:boolean;pending:number;
    review:ReviewPath|null;
    counts:{tasks:number;accepted:number;integrated:number;proposals:number;active:number;reviews:number;
      failed_round_attempts:number;checkpoints:number;reopened:number};
  };
  type Report={at:number;projects:number;total:number;changed:number;attention:number;
    start:number;visible:number;next:string|null;revision:string;items:Update[]};
  let {ws}:Desk=$props();
  let report=$state.raw<Report>();
  let busy=$state(false);
  let project=$state('');
  let includeRead=$state(false);
  let after=$state<string|null>(null);
  let message=$state('');
  let scopes=$derived(ws.data?.projects??[]);
  let revoked=$derived(report?.items.some(row=>!scopes.some(p=>p.id===row.project)));
  let fresh=$derived(report?.items.filter(row=>row.changed).length??0);
  const options=(cursor:string|null)=>({project:project||null,include_read:includeRead,after:cursor});
  async function refresh(cursor:string|null=null,mark=false){
    if(busy||ws.working)return;
    busy=true;
    ws.issue='';
    message='';
    try{
      if(mark&&report&&!revoked){
        const ack=await request<{marked:number}>('recap',{...options(after),mark_seen:report.revision});
        message=ack.marked+' marked seen on this computer.';
        cursor=null;
      }
      report=await request<Report>('recap',options(cursor));
      after=cursor;
    }catch(e){
      report=undefined;
      ws.issue=String(e);
    }finally{busy=false;}
  }
  onMount(()=>{void refresh();});
</script>

<div class="recap">
  <p>See each objective’s latest status and which projects need a decision. Open the task board to check the evidence behind a result.</p>
  <div class="row">
    <label class="grow">Project<select aria-label="Project" value={project} disabled={busy||ws.working} onchange={e=>{project=e.currentTarget.value;void refresh();}}>
      <option value="">All projects</option>
      {#each scopes as p}<option value={p.id}>{p.name} · {short(p.id)}</option>{/each}
    </select></label>
    <button type="button" class="small-btn" disabled={busy||ws.working} onclick={()=>void refresh()}><RotateCw size={14}/> Refresh recap</button>
  </div>
  <label class="check"><input type="checkbox" checked={includeRead} disabled={busy||ws.working} onchange={e=>{includeRead=e.currentTarget.checked;void refresh();}}/>Include updates already seen</label>
  {#if message}<small role="status" class="mint">{message}</small>{/if}
  {#if busy}
    <p role="status">Reading authorized project history…</p>
  {:else if revoked}
    <p class="warning" role="alert">Project access changed. Refresh the recap.</p>
  {:else if report}
    <div class="summary">
      <strong>{report.changed} changed</strong>
      <strong class:amber={report.attention>0}>{report.attention} need attention</strong>
      <span>{report.projects} {report.projects===1?'project':'projects'}</span>
    </div>
    <small>Local snapshot · {new Date(report.at*1000).toLocaleString()}. Offline peers may have newer work.</small>
    {#each report.items as item}
      {@const c=item.counts}
      <article class="item" class:attention={item.attention}>
        <div class="row">
          <strong class="grow">{item.name}</strong>
          <small class:amber={item.attention} class="state">
            {#if item.attention}<TriangleAlert size={13}/>{/if}
            {phase[item.phase]}
          </small>
        </div>
        <bdi>{item.title}</bdi>
        <small>
          {item.source==='github'?'GitHub issue #'+item.issue:item.source==='follow_up'?'Review follow-up':item.source==='maintenance'?'Agent suggestion':item.source==='intake'?'Project intake':'Direct request'}
          {#if item.objective} · {label(item.priority)} · Revision {item.revision}{/if}
          {#if item.paused} · Project paused{/if}
          {#if !item.changed} · Seen{/if}
        </small>
        {#if c.tasks}
          <small>{c.accepted} of {c.tasks} tasks accepted
            {#if c.active} · {c.active} assigned{/if}
            {#if c.reviews} · {c.reviews} reviews recorded{/if}
            {#if c.proposals} · {c.proposals} awaiting integration{/if}
            {#if c.integrated} · {c.integrated} integrated{/if}
          </small>
          {#if c.failed_round_attempts||c.checkpoints||c.reopened}
            <small>{c.failed_round_attempts} failed attempts this round · {c.checkpoints} recoverable drafts · {c.reopened} reopened tasks</small>
          {/if}
          {#if item.phase==='validator_shortage'}
            <small class="amber">No eligible validator found. Open the proposal to see what’s needed to run the checks.</small>
          {/if}
          {#if item.review}
            {@const review=item.review}
            <small class:amber={item.phase==='reviewer_shortage'}>
              {review.required} further {review.required===1?'vote':'votes'} needed · {review.eligible} possible {review.groups?'operator groups':'reviewers'} registered
              {#if !review.families} · A second model family is needed{/if}
            </small>
          {/if}
        {/if}
        <div class="row">
          {#if item.task}
            <button type="button" class="small-btn" disabled={ws.working} onclick={()=>ws.reveal(item,'task')}>{item.phase==='guidance'?'Open question':'Open task'}</button>
          {/if}
          {#if item.candidate}
            <button type="button" class="small-btn" disabled={ws.working} onclick={()=>ws.reveal(item,'review')}>{item.phase==='validator_shortage'?'Open proposal':'Review evidence'}</button>
          {/if}
          <button type="button" class="text-btn" disabled={ws.working} onclick={()=>ws.reveal(item)}>{item.objective?'Open objective':'Review sources'}<ArrowUpRight size={14}/></button>
        </div>
      </article>
    {:else}
      <div class="hint"><CheckCheck size={17}/>{report.total?'No new updates on this computer.':'No objectives or active sources in this scope.'}</div>
    {/each}
    {#if report.items.length}
      <small>{report.start+1}–{report.start+report.items.length} of {report.visible}. Marking a page seen never clears a decision, approves changes or affects other computers.</small>
      <div class="row">
        {#if fresh}<button type="button" class="small-btn" disabled={ws.working} onclick={()=>void refresh(null,true)}><CheckCheck size={14}/>Mark this page seen</button>{/if}
        {#if report.next}<button type="button" class="text-btn" disabled={ws.working} onclick={()=>void refresh(report?.next)}>Next page<ChevronRight size={14}/></button>{/if}
      </div>
    {/if}
  {/if}
</div>
<style>
  .recap{display:grid;gap:12px;min-width:0}
  .row,.summary,.state{display:flex;flex-wrap:wrap;align-items:center;gap:8px}
  .row{align-items:baseline}
  .summary{justify-content:space-between;padding:12px 0;border-block:1px solid var(--border);font-size:.85rem}
  article{display:grid;gap:6px;overflow-wrap:anywhere}
  article.attention{border-inline-start:3px solid var(--amber);padding-inline-start:12px}
  .grow{min-width:0}
  bdi{font-size:.95rem;line-height:1.45}
</style>
