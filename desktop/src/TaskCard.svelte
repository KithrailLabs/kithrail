<script lang="ts">
  import type { Desk } from './workspace.svelte';
  import type { Task } from './client';
  import { elapsed, label, phaseDetails } from './client';
  import {taskSignal} from './workforce';
  import Portrait from './Portrait.svelte';
  import Badge from './Badge.svelte';
  import { CircleAlert, CornerDownRight, MessageCircle, CheckCheck, GitMerge, Hourglass } from '@lucide/svelte';

  let {ws,t}:Desk & {t:Task}=$props();
  const d=$derived(ws.data!);
  const v=$derived(ws.view!);
  const state=$derived(d.states[t.id]);
  const needsRevision=$derived(ws.cancelledDependencies.has(t.id) || !!d.goal_status?.[t.objective]?.problem);
  const resume=$derived(ws.retryLabels.get(t.id));
  const saved=$derived(d.resumptions?.[t.id]);
  // Use the exact claim and integration choice the daemon made. A concurrent
  // attempt and an older result may both be visible in the attempt history.
  const active=$derived(v.attempts[d.active_attempts?.[t.id]]);
  const signal=$derived(taskSignal(d,t.id,ws.workforce.byAgent));
  const proposal=$derived(v.candidates[d.preferred_candidates?.[t.id]]);
  const gate=$derived(proposal&&d.gates[proposal.id]);
  const handoff=$derived(proposal&&ws.handoff(proposal));
  const peer=$derived(proposal&&ws.peerProgress(proposal.id));
  const job=$derived(ws.workforce.jobs.find(j=>j.task===t.id&&
    (!j.operation?.candidate||j.operation.candidate===proposal?.id)&&
    (!j.operation?.attempt||j.operation.attempt===active?.id)));
  const author=$derived(proposal&&v.attempts[proposal.attempt]?.agent);
  const agentId=$derived(job?.agent||active?.agent||author||'');
  const agent=$derived(v.agents[agentId]);
  const role=$derived(active?(signal?'Last claim':active.started?job?.label??'Started on peer':'Claimed'):job?.agent?job.label:author?'Author':null);
  const queue=$derived(proposal&&d.review_queue[proposal.id]);
  const validation=$derived(proposal&&d.validation_queue?.[proposal.id]);
  const approvals=$derived(proposal?Object.values(proposal.reviews).filter(r=>r.approve).length:0);
  const checks=$derived(proposal?(d.passed_checks?.[proposal.id]??proposal.checks.filter(c=>c.passed).length):0);
  const needed=$derived(t.work.depends.filter(id=>!v.tasks[id]?.accepted));
  const waiting=$derived(d.waiting[t.id]?.[0]);
  const heading=$derived.by(()=>{
    const title=t.work.title;
    const first=title.match(/^(.{14,108}?[.!?])(?:\s+|$)/u);
    return title.length>120&&first?first[1]:title;
  });
</script>
<button class="task-card panel" onclick={()=>ws.open('task',t.id)} title={t.work.title}>
  <div class="line">
    <code class="clip">{t.work.key}</code>
    {#if t.work.risk!=='routine'}<span class="amber" title={label(t.work.risk)+' risk'}><CircleAlert size={15}/></span>
    {:else if t.priority==='critical'}<small class="amber">Critical</small>{:else}<small>{t.work.domain}</small>{/if}
  </div>
  <h3>{heading}</h3>
  <Badge value={signal?.value??(resume?'ready':state)} text={signal?.text??resume}/>
  {#if ws.cancelledDependencies.has(t.id)}
    <div class="row amber"><CornerDownRight size={14}/>Prerequisite cancelled · Revise objective</div>
  {:else if needsRevision&&state==='blocked'}
    <div class="row amber"><CircleAlert size={14}/>Objective needs revision</div>
  {:else if t.question&&state==='blocked'}
    <div class="row amber"><MessageCircle size={14}/>Needs input</div>
  {:else if needed.length}
    <div class="row muted"><CornerDownRight size={14}/><span>Waiting for {needed.length===1?v.tasks[needed[0]]?.work.key||'one task':needed.length+' tasks'}</span></div>
  {:else if proposal}
    {#if state==='validation'}
      <div class="row muted"><Hourglass size={14}/><span class:amber={!peer&&!ws.signal&&validation?.needs_another_device}>
        {ws.signal?'Live status unavailable':peer??(job?'Running checks':validation?.needs_another_device?'Another trusted device required':validation?.reason??'Awaiting validation')}
      </span></div>
    {:else if gate==='failed'||gate==='rejected'}
      <div class="row amber"><CircleAlert size={14}/>{gate==='failed'?'Check failed':'Changes requested'}</div>
      {#if saved?.correction}
        <small>Edits saved · {saved.used} of {saved.limit} attempts used</small>
      {/if}
    {:else}
      <div class="row muted evidence-line">
        <CheckCheck size={15}/>
        <span>{checks} {checks===1?'check':'checks'} · {approvals} {approvals===1?'approval':'approvals'}</span>
      </div>
    {/if}
    {#if peer&&state!=='validation'}<small class="mint">{peer}</small>{/if}
    {#if gate==='visual'||gate==='permission'}
      <small class="amber">{gate==='visual'?'Visual review needed':'Authorization needed'}</small>
    {:else if queue?.split}<small class="amber">Split vote</small>
    {:else if queue&&queue.remaining>queue.eligible}<small class="amber">More reviewers needed</small>
    {:else if handoff}
      {#if ws.signal||ws.switching}<small>Live status unavailable</small>
      {:else if v.paused}<small>Project paused</small>
      {:else if handoff==='missing'}<small class="amber">Waiting for evidence</small>
      {:else if handoff==='publisher'}<small>Awaiting publisher</small>
      {:else if handoff==='enroll'}<small>Publisher setup required</small>
      {:else if handoff==='checkout'}<small>Local checkouts required</small>
      {:else if handoff==='check'||!d.pending_evidence||ws.current?.pending||ws.current?.spec_ready===false}
        <small>Approved · Check evidence</small>
      {:else}
        <div class="row mint"><GitMerge size={14}/>Ready for handoff</div>
      {/if}
    {/if}
  {/if}
  {#if job?.progress?.phase}
    <small class="task-step">{phaseDetails(job.progress)}</small>
  {:else if job?.progress?.step}
    <small class="task-step">{job.progress.step}</small>
  {:else if waiting&&!needsRevision&&!resume&&!t.question&&(!proposal||state==='rejected')&&state!=='completed'}
    <small class="task-step" title={d.waiting[t.id].join('\n')}>Local · {waiting}</small>
  {/if}
  {#if agent}
    <div class="line task-worker">
      <Portrait avatar={agent.profile.avatar} name={ws.name(agentId)} size={30}/>
      <div class="grow"><b class="clip">{ws.name(agentId)}</b><small class="clip">{role}</small></div>
    </div>
  {:else}
    <div class="line"><small>{label(t.priority)}</small><small>{elapsed(t.created,d.time)}</small></div>
  {/if}
</button>
