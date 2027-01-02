<script lang="ts">
  import {ArrowUpRight, Copy, FileCheck2, RotateCw} from '@lucide/svelte';
  import {elapsed,label,gateText,number,request,reviewWeight,short,type ExternalCommit} from './client';
  import ReviewTally from './ReviewTally.svelte';
  import {budgetNotice,type BudgetWindow} from './allowance';
  import type {Desk} from './workspace.svelte';
  import Badge from './Badge.svelte';

  type Finding = {id:string;check:string;finder:string;finder_device:string;witness:string;original:string;
    rerun:string;result:string;duplicate_of:string|null;credited:boolean;
    challenge:{objection:{event:string;device:string;reason:string};resolution:{decision:{reason:string};uphold:boolean}|null}|null};
  type Result = {candidate:string;authors:string[];status:string;gate:string;current:boolean;
    verified:boolean;problem:string|null;missing:number;target:string|null;total_checks:number;
    validator:string|null;policy_epoch?:number;review_basis?:'operators'|'agents';risk?:string;
    reviews:{reviewer:string;family?:string;weight:number;approve:boolean;blocking:boolean;reason:string}[];
    receipts:{repo:string;pr:number;head:string;base:string;merge:string}[];adopted:ExternalCommit[];
    checks:{name:string;proof:string;reviewer:string|null;here:boolean;passed:boolean;reading:string|null}[];
    findings:Finding[];witness_needed:boolean;witness_problem:string|null};
  type Summary = {title:string;status:string;checked_at:number;total_tasks:number;next:string|null;after:string|null;
    planning_hold?:string|null;
    maintenance?:{agent:string;note:string}|null;
    snapshot:string;offset:number;
    revision:number;paused:boolean;problem:string|null;publication:{label:string;detail:string};
    cancellation?:{cancelled:number;blocked:number;independent_remaining:number;next:string}|null;
    local_baseline:{check:string;value:string}|null;
    page_counts:{attempts:number;suspensions:number;additional_proposals:number;implementation_tokens:number};
    tasks:{task:string;title:string;state:string;next:string;resumable:string|null;question:string|null;total_results:number;
      attempts:{attempt:string;model:string|null;agent:string;provider:string|null;failure:string|null;checkpoint:string|null}[];
      results:Result[]}[];
    local_allowances:(BudgetWindow & {provider:string;remaining:number;directed:number;estimated:boolean;
      expires?:number|null;authorized?:boolean;cap_micros:number;billed_micros:number;held_micros:number;open:number})[];
    decisions:{id:string;title:string;current:boolean;text:string}[]};
  function approvalCount({reviews}:Result){
    if(!reviews.length)return 'No reviews yet';
    if(reviews.length===1)return reviews[0].approve?'One approval':'One review without approval';
    return `${reviews.filter(v=>v.approve).length} of ${reviews.length} reviewers approved`;
  }
  let {ws,objective}:Desk & {objective:string}=$props();
  let d=$derived(ws.data!);
  let data=$state<Summary>();
  let busy=$state(false);
  let failure=$state('');
  let reason=$state<Record<string,string>>({});
  let comparison=$state<{id:string;excerpts:string[];error?:string}>();
  async function compare(f:Finding){
    if(comparison?.id===f.id){comparison=undefined;return;}
    comparison={id:f.id,excerpts:[]};
    try{
      const excerpts=await Promise.all([f.original,f.rerun].map(async object=>{
        const {report,validation}=await request<{report:{stdout:string;stderr:string};validation:{problem:string|null}}>('evidence',{project:ws.project,object,inspect:true});
        return [validation?.problem,report.stderr,report.stdout].filter(Boolean).join('\n').slice(0,1200)||'No output';
      }));
      if(comparison?.id===f.id)comparison={id:f.id,excerpts};
    }catch(e){if(comparison?.id===f.id)comparison.error=String(e);}
  }
  async function read(after:string|null=null) {
    if(busy)return;
    busy=true;
    comparison=undefined;
    failure='';
    try {
      const page=await request<Summary>('outcome',{project:ws.project,objective,after});
      if(after&&page.snapshot!==data?.snapshot){
        data=undefined;
        failure='The project changed between pages. Check the outcome again to start with the latest evidence.';
        return;
      }
      data=page;
    }
    catch(e){failure=String(e);data=undefined;}
    finally{busy=false;}
  }
  async function decide(f:Finding,uphold?:boolean) {
    const action=uphold===undefined?'challenge_finding':'resolve_finding';
    const key=ws.project;
    const response=await ws.act(action,{project:key,record:f.id,reason:reason[f.id].trim(),
      ...(f.challenge?{challenge:f.challenge.objection.event,uphold}:{})},
      f.challenge?'Decision recorded':'Finding challenged',()=>{});
    if(response&&ws.project===key){reason[f.id]='';await read(data?.after);}
  }
  function canResolve(f:Finding){
    const who=d.device.id;
    return ws.manage&&f.challenge&&!f.challenge.resolution&&
      ![f.challenge.objection.device,f.finder_device,f.witness].includes(who);
  }
</script>

{#snippet revision(repo:string,kind:string,hash:string)}
  <button class="text-btn revision" title={hash} aria-label={`Copy ${repo} ${kind} ${hash}`}
    onclick={()=>ws.copy(hash)}>{kind} <code>{hash.slice(0,12)}</code> <Copy size={12}/></button>
{/snippet}

<section class="panel outcome" aria-label="Objective outcome">
  <div class="line">
    <div class="grow">
      <h2><FileCheck2 size={17}/> Objective outcome</h2>
      <small class="clip">{ws.view?.objectives[objective]?.title.split('\n')[0]}</small>
    </div>
    <button class="small-btn" disabled={busy} onclick={()=>read(data?.after)}>
      <RotateCw size={13}/>{busy?'Checking…':data?'Refresh evidence':'Check outcome'}
    </button>
  </div>
  {#if failure}<p class="amber" role="alert">{failure}</p>{/if}
  {#if data}
    <div class="report">
      <div class="line">
        <strong>{data.planning_hold?'Planning on hold here':data.status==='paged'?'Task evidence':label(data.status)}</strong>
        <small>Revision {data.revision} · checked {elapsed(data.checked_at,d.time)}</small>
      </div>
      {#if data.problem}<p class="amber">{data.problem}</p>{/if}
      {#if data.cancellation}
        {@const c=data.cancellation}
        <p class="amber">Entire revision · {c.cancelled} cancelled · {c.blocked} blocked by cancellation{data.problem?'':` · ${c.independent_remaining} other unfinished`}</p>
        {#if !data.problem}<p>{c.next}</p>{/if}
      {/if}
      {#if data.planning_hold}<p class="amber">{data.planning_hold}</p>{/if}
      {#if data.maintenance}
        {@const source=data.maintenance}
        <button class="text-btn" onclick={()=>ws.open('memory',source.note)}>
          Why {ws.name(source.agent)} proposed this work<ArrowUpRight size={14}/>
        </button>
      {/if}
      {#if data.status==='separate_proposals'}
        <p class="amber">The proposals passed separately. Combine the changes and run the checks again before treating the objective as verified.</p>
      {/if}
      {#if data.paused}<small class="amber">This project is paused.</small>{/if}
      {#if data.local_baseline}<p>Local baseline · {data.local_baseline.check} <b>{data.local_baseline.value}</b></p>{/if}
      <div class="figures">
        {#each [[data.page_counts.attempts,'Attempts'],[data.page_counts.suspensions,'Interruptions'],
          [data.page_counts.additional_proposals,'Additional proposals'],[data.page_counts.implementation_tokens,'Implementation tokens']] as [n,title]}
          <div><b>{number(Number(n))}</b><small>{title}</small></div>
        {/each}
      </div>
      {#if data.next||data.after}
        <small>{data.tasks.length===1?`Task ${data.offset+1}`:`Tasks ${data.offset+1}–${data.offset+data.tasks.length}`} of {data.total_tasks}. Checks and the four figures above cover this page only.</small>
      {/if}
      {#each data.tasks as task (task.task)}
        <details open={data.tasks.length===1}>
          <summary>{label(task.state)} · {task.title}</summary>
          <p>{task.question??task.next}</p>
          {#if task.resumable}<small>Saved draft · {short(task.resumable)}</small>{/if}
          {#each task.results as r (r.candidate)}
            <div class="result">
              <div class="line">
                <button class="text-btn" onclick={()=>ws.open('review',r.candidate)}>
                  {label(r.status)} · {short(r.candidate)} <ArrowUpRight size={13}/>
                </button>
                <Badge value={r.gate} text={gateText(r.gate,r.status==='accepted_document')}/>
              </div>
              <small>By {r.authors.map(id=>ws.name(id)).join(', ')} · {approvalCount(r)}</small>
              {#if r.status==='verified_proposal'}
                <small>Checks and reviews passed. No integration has been recorded for this proposal.</small>
              {/if}
              {#if r.reviews.length || r.validator || r.receipts?.length || r.adopted?.length}
                <details class="delivery">
                  <summary>Review and delivery</summary>
                  {#if r.review_basis}
                    <p>{r.review_basis==='operators'?'Separate operators required':'Agent-level review'} · Policy {r.policy_epoch} · {label(r.risk??'')} risk</p>
                  {/if}
                  {#if r.validator}
                    <small title={r.validator}>Validation device · {ws.device(r.validator)}</small>
                  {/if}
                  <ReviewTally risk={r.risk} votes={r.reviews}/>
                  {#each r.reviews as vote}
                    <div class="vote">
                      <div class="line">
                        <b>{ws.name(vote.reviewer)}</b>
                        <span class:amber={!vote.approve||vote.blocking}>{vote.blocking?'Blocking finding':vote.approve?'Approved':'Disagreed'}</span>
                      </div>
                      <small>{vote.family?`${vote.family} · `:''}Review weight {reviewWeight(vote.weight)}×</small>
                      <p>{vote.reason}</p>
                    </div>
                  {/each}
                  {#each r.receipts??[] as receipt}
                    <div class="vote">
                      <b>{receipt.repo} · Merged PR #{receipt.pr}</b>
                      <div class="runs">
                        {@render revision(receipt.repo,'Base',receipt.base)}
                        {@render revision(receipt.repo,'Reviewed',receipt.head)}
                        {@render revision(receipt.repo,'Merge',receipt.merge)}
                      </div>
                    </div>
                  {/each}
                  {#each r.adopted??[] as adopted}
                    <div class="vote">
                      <b>{adopted.repo} · Accepted local commit</b>
                      <div class="runs">
                        {@render revision(adopted.repo,'Base',adopted.base)}
                        {@render revision(adopted.repo,'Commit',adopted.commit)}
                      </div>
                    </div>
                  {/each}
                </details>
              {/if}
              {#if r.target}<p>Target · {r.target}</p>{/if}
              {#if r.verified}<small>Patch and check reports verified on this computer</small>{/if}
              {#if r.problem}<p class="amber">{r.problem}</p>{/if}
              {#if r.missing}<p class="amber">{r.missing} files still needed on this computer</p>{/if}
              <div class="runs">
                {#each r.checks as test}
                  <button class="text-btn" class:amber={!test.passed} disabled={!test.here} onclick={()=>ws.open('evidence',test.proof)}>
                    {test.reviewer?ws.name(test.reviewer):'Validation'} · {test.name}
                    {test.reading??''} · {!test.here?'Waiting for file':test.passed?'Passed':'Failed'}
                  </button>
                {/each}
              </div>
              {#if r.total_checks>r.checks.length}<small>Open the review for all {r.total_checks} checks.</small>{/if}
              {#if r.witness_needed}<p>Waiting for a trusted peer to reproduce the failure.</p>{/if}
              {#if r.witness_problem}<p class="amber">{r.witness_problem}</p>{/if}
              {#each r.findings as f (f.id)}
                <div class="finding">
                  <strong>{f.check} · {f.credited?'Confirmed finding':f.duplicate_of?'Duplicate finding':f.challenge&&!f.challenge.resolution?'Under review':'No credit'}</strong>
                  <div class="runs">
                    <button class="text-btn" onclick={()=>ws.open('evidence',f.original)}>Found by {f.finder===f.finder_device?ws.device(f.finder):ws.name(f.finder)}</button>
                    <button class="text-btn" onclick={()=>ws.open('evidence',f.rerun)}>Rerun on {ws.device(f.witness)} · {label(f.result)}</button>
                    <button class="text-btn" onclick={()=>compare(f)}>{comparison?.id===f.id?'Hide comparison':'Compare reports'}</button>
                  </div>
                  {#if comparison?.id===f.id}
                    {#if comparison.error}<small class="amber">{comparison.error}</small>
                    {:else}
                      <div class="comparison">
                        {#each comparison.excerpts as excerpt,i}
                          <div><small>{i===0?'Original output':'Rerun output'} · excerpt</small><pre>{excerpt}</pre></div>
                        {:else}<small>Reading evidence…</small>{/each}
                      </div>
                    {/if}
                  {/if}
                  {#if f.challenge}
                    <p>Challenge · {f.challenge.objection.reason}</p>
                    {#if f.challenge.resolution}
                      <p>{f.challenge.resolution.uphold?'Upheld':'Withdrawn'} · {f.challenge.resolution.decision.reason}</p>
                    {:else}<small>Credit is suspended pending a decision from a different maintainer.</small>{/if}
                  {/if}
                  {#if !f.challenge||canResolve(f)}
                    <details>
                      <summary>{f.challenge?'Resolve challenge':'Challenge this finding'}</summary>
                      <p>Only recognition changes. Mandatory failures continue to block this proposal.</p>
                      <label>Evidence and reason<textarea maxlength="1000" bind:value={reason[f.id]}></textarea></label>
                      <div class="runs">
                        {#if f.challenge}
                          <button disabled={ws.working||!reason[f.id]?.trim()} onclick={()=>decide(f,true)}>Uphold finding</button>
                          <button disabled={ws.working||!reason[f.id]?.trim()} onclick={()=>decide(f,false)}>Withdraw credit</button>
                        {:else}
                          <button disabled={ws.working||!reason[f.id]?.trim()} onclick={()=>decide(f)}>Record challenge</button>
                        {/if}
                      </div>
                    </details>
                  {/if}
                </div>
              {/each}
            </div>
          {/each}
          {#if task.total_results>task.results.length}<small>Showing {task.results.length} of {task.total_results} proposals.</small>{/if}
          {#each task.attempts as a}
            <small>{ws.name(a.agent)} · {a.provider??'Unknown provider'} · {a.model??'Unknown model'}{a.failure?' · '+a.failure:a.checkpoint?' · '+a.checkpoint:''}</small>
          {/each}
          <button class="text-btn" onclick={()=>ws.open('task',task.task)}>Full task history <ArrowUpRight size={13}/></button>
        </details>
      {/each}
      {#if data.decisions.length}
        <details><summary>Decisions and evidence</summary>
          {#each data.decisions as n}
            <button class="text-btn" onclick={()=>ws.open('memory',n.id)}>{n.current?'':'Historical · '}{n.title}</button>
            <p>{n.text}</p>
          {/each}
        </details>
      {/if}
      <details>
        <summary>Allowances on this computer</summary>
        <small>Current account windows include other work using the same account.</small>
        {#each data.local_allowances as a}
          {@const notice=a.authorized===false?'The device grant is inactive.':budgetNotice(a,a.expires,ws.data?.time)}
          <p>{label(a.provider)} · {#if notice}{notice}{:else}{a.estimated?'estimated ':''}{number(a.remaining)} regular units in the local budget · {number(a.directed)} for directed work{/if}</p>
          <small>{a.cap_micros?(a.billed_micros/1e6).toFixed(6)+' USD recorded · '+(a.held_micros/1e6).toFixed(6)+' USD reserved':'Additional spending disabled'} · {a.open} reservations</small>
        {:else}<p>No hosted account is assigned here.</p>{/each}
      </details>
      {#if data.status!=='accepted_document'}
        <small>Current publication settings · {data.publication.label} · {data.publication.detail}</small>
        <small>Deployment is unobserved.</small>
      {/if}
      <div class="runs">
        {#if data.after}<button disabled={busy} onclick={()=>read()}>First page</button>{/if}
        {#if data.next}<button disabled={busy} onclick={()=>read(data?.next)}>Next tasks</button>{/if}
        <button class="text-btn" disabled={busy} onclick={()=>{data=undefined;reason={}}}>Close report</button>
      </div>
    </div>
  {/if}
</section>

<style>
  .outcome {overflow-wrap:anywhere;min-width:0}
  .report,.result,.finding {display:grid;gap:9px;margin-top:14px;min-width:0}
  .report>*,.result>* {min-width:0}
  summary {cursor:pointer;line-height:1.5}
  .line,.runs,h2 {display:flex;align-items:center;gap:9px;flex-wrap:wrap}
  .line .grow {min-width:0;flex:1 1 160px}
  h2 {margin:0 0 4px}
  p {font-size:13px;margin:5px 0;color:var(--secondary);white-space:pre-wrap}
  .figures {display:grid;gap:12px;grid-template-columns:repeat(auto-fit,minmax(110px,1fr));margin:6px 0}
  .figures b {font-size:18px}
  .figures small {display:block}
  .text-btn {min-width:0;white-space:normal;text-align:left}
  .result {border-left:2px solid var(--blue);padding-left:13px;margin:12px 0}
  .delivery {font-size:13px}
  .delivery small {display:block;margin:5px 0}
  .vote {padding-top:9px;margin-top:9px;border-top:1px solid var(--border);min-width:0}
  .revision {display:inline-flex;align-items:center;gap:4px;flex-wrap:wrap}
  .finding {border-left:2px solid var(--lilac);padding-left:12px}
  .runs {row-gap:4px}
  .comparison {display:grid;grid-template-columns:repeat(auto-fit,minmax(min(210px,100%),1fr));gap:12px}
  .comparison pre {white-space:pre-wrap;overflow-wrap:anywhere}
  textarea {width:100%;min-height:72px}
</style>
