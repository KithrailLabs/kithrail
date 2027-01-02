<script lang="ts">
  import WorkSource from './WorkSource.svelte';
  import { untrack, onMount } from 'svelte';
  import { request, short, number, elapsed, gateText, reviewWeight, type Note } from './client';
  import {attemptStatus,taskSignal} from './workforce';
  import ReviewTally from './ReviewTally.svelte';
  import { Download, FileText, ChevronRight, Copy, MessageCircle, LifeBuoy, ShieldCheck, CheckCircle2, CircleAlert, LoaderCircle } from '@lucide/svelte';
  import type {Desk} from './workspace.svelte';
  import DecisionStatus from './DecisionStatus.svelte';
  import Badge from './Badge.svelte';
  import GoalProgress from './GoalProgress.svelte';
  import VisualReview from './VisualReview.svelte';
  import ReviewMeasurement from './ReviewMeasurement.svelte';
  import BaselineComparison from './BaselineComparison.svelte';
  let {ws}:Desk=$props();
  const {id,kind}=untrack(()=>ws.modal!);
  const project=untrack(()=>ws.project);
  let d=$derived(ws.data!);
  let view=$derived(ws.view);
  let task=$derived(view?.tasks[id]);
  let signal=$derived(taskSignal(d,id,ws.workforce.byAgent));
  let revisionProblem=$derived(task&&d.states[id]!=='superseded'?d.goal_status?.[task.objective]?.problem:undefined);
  let resume=$derived(d.resumptions?.[id]);
  let retry=$derived(ws.retryLabels.get(id));
  let affected=$derived.by(()=>{
    if(!task)return [];
    const found=new Set([id]);
    const revision=ws.tasks.filter(t=>t.objective===task?.objective&&t.revision===task?.revision);
    for(const key of found){
      for(const t of revision)if(t.work.depends.includes(key))found.add(t.id);
    }
    return revision.filter(t=>t.id!==id&&!t.cancelled&&found.has(t.id));
  });
  let inactive=$derived(ws.reviews.inactive.get(id));
  let reviewQueue=$derived(inactive?undefined:d.review_queue?.[id]);
  let retryHold=$state('');
  const initial=untrack(()=>ws.view?.tasks[id]);
  const round=initial?.round;
  let changed=$derived(task?.round!==round || task?.question!==initial?.question || task?.accepted!==initial?.accepted || task?.cancelled!==initial?.cancelled);
  let candidate=$derived(view?.candidates[id]);
  let handoff=$derived(candidate&&ws.handoff(candidate));
  let pendingEvidence=$derived(d.pending_evidence?.[id]??[]);
  let reviewObject=$derived(kind==='review'&&candidate&&!pendingEvidence.includes(candidate.artifact)?candidate.artifact:null);
  let previousNote=$state.raw<Note|null>(null);
  let note=$derived(view?.knowledge[id]??previousNote);
  let fetchingNote=$state(false);
  let text=$state('');
  let confirm=$state(false);
  type Change={repo:string;path:string;data:string|null;before:string|null};
  type Evidence={version?:number;truncated?:boolean;summary?:string;changes?:Change[];screenshot?:string;stdout?:string;stderr?:string;status?:number;check?:string;accepted?:boolean;reason?:string;artifact?:string};
  type Validation={problem:string|null;goal?:string|null;expected_stdout?:string|null;capture_after_stdout?:string|null;monitored?:boolean;historical?:boolean;witness?:string;original?:string};
  let report=$state.raw<Evidence|null>(null);
  let validation=$state.raw<Validation|null>(null);
  let failure=$state('');
  let preview=$state.raw<{repo:string;patch:string;revision:string;candidate:string;historical?:boolean}|null>(null);
  let previewError=$state('');
  let pendingPatch=$state(false);
  type Commit = import('./client').ExternalCommit;
  let observed=$state.raw<Commit[]|null>(null);
  async function compareCommits(){
    observed=null;
    await ws.act<{commits:Commit[]}>('adoption',{project,candidate:id},'',r=>observed=r.commits);
  }
  async function patch(repo:string){
    if(pendingPatch)return;
    if(preview?.repo===repo){preview=null;return;}
    pendingPatch=true;
    previewError='';
    preview=null;
    try{
      preview=await request<NonNullable<typeof preview>>('patch',{project,candidate:id,repo});
    }catch(e){previewError=String(e);}
    finally{pendingPatch=false;}
  }
  async function load(object:string){
    failure='';
    try{
      const {report:value,validation:result}=await request<{report:Evidence;validation:Validation|null}>('evidence',{project,object,inspect:true});
      if(!value||typeof value!=='object')throw Error('Invalid evidence format');
      report=value;
      validation=result;
    }catch(e){failure=String(e);}
  }
  function contents(change:Change){
    if(change.data===null)return 'Deleted';
    try{
      const bytes=Uint8Array.from(atob(change.data),c=>c.charCodeAt(0));
      return new TextDecoder('utf-8',{fatal:true}).decode(bytes);
    }catch{return 'Binary or unavailable content';}
  }
  $effect(()=>{
    if(reviewObject)void load(reviewObject);
  });
  onMount(()=>{
    let active=true;
    if(kind==='evidence')void load(id);
    else if(kind==='memory'&&!note){
      fetchingNote=true;
      request<Note>('decision',{project,id}).then(value=>{if(active)previousNote=value;})
        .catch(e=>{if(active)ws.issue=String(e);}).finally(()=>fetchingNote=false);
    }
    return ()=>active=false;
  });
</script>
{#snippet artifact(id:string)}
  <button class="text-btn mono" disabled={pendingEvidence.includes(id)} title={pendingEvidence.includes(id)?'Waiting for encrypted evidence':id} onclick={()=>ws.open('evidence',id)}><FileText size={14}/>{short(id)}<ChevronRight size={14}/></button>
{/snippet}
{#snippet validationStatus(key:string)}
  {@const status=d.validation_queue?.[key]}
  {@const peer=ws.peerProgress(key)}
  {@const risk=view?.candidates[key]?.risk}
  {@const grouped=!!d.policy?.public_reviews}
  {#if ws.signal}
    <small>Live status unavailable</small>
  {:else if peer}
    <div class="item">
      <strong class="mint">{peer}</strong>
      {#if status}<small>This computer · {status.reason}</small>{/if}
    </div>
  {:else if status}
    <div class="item">
      <strong class:amber={status.needs_another_device}>{status.reason}</strong>
      {#if status.needs_another_device && !status.remote}
        <p>Enroll a trusted execution device {grouped?'from an eligible operator group separate from all authors':'that did not contribute to this change'}. Enable candidate checks in its project setup.</p>
      {:else if status.remote}
        <small>
          {#if status.remote===1}
            {status.remote_online?'The other trusted device synced in the last minute.':'The other trusted device has not synced in the last minute.'}
          {:else}
            {status.remote_online} of {status.remote} other trusted devices synced in the last minute.
          {/if}
          Each device must allow checks and have the required guest environment.
        </small>
      {/if}
      {#if status.needs_another_device && (risk==='high'||risk==='reserved')}
        <small>Approval also requires unanimous votes from three independent reviewers across at least two model families.</small>
      {:else if status.needs_another_device && grouped && risk==='routine'}
        <small>Routine changes start with two independent reviewers. Each reviewer needs a separate operator group from the authors, validator and other reviewers.</small>
      {/if}
    </div>
  {/if}
{/snippet}
{#snippet showReport()}
  {#if failure}<div class="hint error">{failure}</div>
  {:else if report}
    {#if typeof report.summary==='string'}
      <p class="prose">{report.summary}</p>
      {#if Array.isArray(report.changes)}
        {#each report.changes as change}
          {#if change&&typeof change.path==='string'}
            <details><summary>{change.repo}/{change.path} · {change.data===null?'Deleted':change.before?'Modified':'Added'}</summary>
              <pre>{contents(change)}</pre>
            </details>
          {/if}
        {/each}
      {/if}
    {:else if report.check==='scope'&&typeof report.accepted==='boolean'}
      <div class="line"><h3>Scope check</h3><Badge value={report.accepted?'passed':'failed'}/></div>
      {#if report.reason}<div class="hint amber">{report.reason}</div>
      {:else}<p>The submitted result matched the authorized scope. Independent reviewers assess its content.</p>{/if}
      {#if report.artifact}<small>Artifact · {short(report.artifact)}</small>{/if}
    {:else if typeof report.status==='number'}
      {@const passed=validation?.problem===null}
      <div class="line"><h3>{report.check}</h3><Badge value={passed?'passed':'failed'} text={(passed?'Passed':report.truncated?'Incomplete':'Failed')+' · exit '+report.status}/></div>
      {#if validation?.historical}<small>Checked against the project settings for the original proposal.</small>{/if}
      {#if validation?.witness&&validation.original}
        <small>Independent reproduction · {short(validation.witness)}</small>
        <button class="text-btn" onclick={()=>ws.open('evidence',validation!.original!)}>Original failure · {short(validation.original)}</button>
      {/if}
      {#if validation?.goal}<strong>{validation.goal}</strong>{/if}
      {#if validation?.problem}<p class="amber">{validation.problem}</p>{/if}
      {#if validation?.expected_stdout}<h4>Required standard output</h4><pre>{validation.expected_stdout}</pre>{/if}
      {#if validation?.capture_after_stdout}<h4>Required line before display capture</h4><pre>{validation.capture_after_stdout}</pre>{/if}
      {#if report.version===2||(report.version===3&&validation?.monitored)}<small>Protected input monitoring enabled</small>{/if}
      {#if report.stdout}<h4>Standard output</h4><pre>{report.stdout}</pre>{/if}
      {#if report.stderr}<h4>Standard error</h4><pre>{report.stderr}</pre>{/if}
      {#if typeof report.screenshot==='string'&&report.screenshot.startsWith('iVBORw0KGgo')}<img class="capture" src={'data:image/png;base64,'+report.screenshot} alt="Guest validation capture"/>{/if}
    {:else}<pre>{JSON.stringify(report,null,2)}</pre>{/if}
  {:else}<div class="row muted"><LoaderCircle size={16} class="spinner"/>Loading artifact…</div>{/if}
{/snippet}
{#if d.compact&&d.focus!==id&&((kind==='task'&&task)||((kind==='review'||kind==='permit')&&candidate))}
  <p class="muted" role="status">Loading full work details…</p>
{:else if kind==='task'&&task}
  <div class="stack">
    <div class="row"><Badge value={signal?.value??(retry?'ready':d.states[id])} text={signal?.text??retry}/><Badge value={task.work.risk}/><span class="space"></span><button class="text-btn" onclick={()=>ws.copy(id)}>Copy task ID<Copy size={13}/></button></div>
    <h3>{task.work.title}</h3>
    {#if d.focus===task.id&&d.task_guidance?.task===task.id&&d.task_guidance.round===task.round}
      <div class="item">
        <h4>Maintainer guidance for this round</h4>
        <p class="user-text">{d.task_guidance.text}</p>
        <small>Agents use this alongside the original request. A model with limited context may receive an excerpt.</small>
      </div>
    {/if}
    {#if task.revision===view?.objectives[task.objective]?.revision}
      <WorkSource {ws} objective={task.objective} report/>
      <GoalProgress {ws} objective={task.objective}/>
    {/if}
    {#if resume}
      <div class="hint"><FileText size={16}/>
        <div><strong>{resume.correction?'Source edits saved for correction':'Draft saved'}</strong>
          <small>{resume.used} of {resume.limit} attempts used this round</small>
          {#if resume.next_step}<p class="criterion">Next step from the previous agent</p><p class="user-text">{resume.next_step}</p>{/if}
        </div>
      </div>
    {/if}
    {#if task.accepted&&d.states[id]==='completed'}
      <button class="list-item" onclick={()=>ws.open('review',task!.accepted!)}>
        <CheckCircle2 class="mint" size={17}/><span class="grow">{view?.spec.repos.length?'View integrated change':'View approved document'}</span><ChevronRight size={15}/>
      </button>
    {/if}
    <div class="tags"><code>{task.work.domain}</code><code>Difficulty {task.work.needs.difficulty}/5</code><code>{task.work.needs.seconds}s</code><code>{number(task.work.needs.tokens)} tokens</code></div>
    {#each ws.workforce.reports.filter(step=>step.task===id&&!(d.states[id]==='validation'&&step.candidate&&step.candidate===d.preferred_candidates?.[id])) as step}
      <small>{step.agent?ws.name(step.agent)+' · ':''}{step.label} on {ws.device(step.node)} · reported by peer</small>
    {/each}
    {#if d.states[id]==='validation'&&d.preferred_candidates?.[id]}
      {@render validationStatus(d.preferred_candidates[id])}
    {:else if d.waiting[id]}
      <div class="hint amber"><CircleAlert size={16}/><div><strong>Waiting on this node</strong>
        {#each d.waiting[id] as reason}<small>{reason}</small>{/each}
        {#if ws.execute&&task.work.needs.seconds>d.resource_limits.guest.seconds}
          <small>This task needs {task.work.needs.seconds} seconds. This computer allows {d.resource_limits.guest.seconds} seconds per guest. An eligible peer can pick it up.</small>
          <button class="small-btn" onclick={()=>ws.open('settings','guest')}>Review guest limits</button>
        {:else if ws.execute&&task.work.needs.tokens>d.resource_limits.max_tokens}
          <button class="small-btn" onclick={()=>ws.open('settings')}>Review token limits</button>
        {/if}
      </div></div>
    {/if}
    <div><h4>Acceptance criteria</h4>{#each task.work.criteria as item}<p class="criterion"><CheckCircle2 size={14}/>{item}</p>{/each}</div>
    {#if task.work.depends.length}
      <div><h4>Dependencies</h4>
        {#each task.work.depends as key}
          {@const status=taskSignal(d,key,ws.workforce.byAgent)}
          <button class="list-item bare" onclick={()=>ws.open('task',key)}><span class="grow">{view?.tasks[key]?.work.title}</span><Badge value={status?.value??d.states[key]} text={status?.text}/></button>
        {/each}
      </div>
    {/if}
    {#if ws.attempts.some(a=>a.task===id)}
      <div><h4>Attempts & checkpoints</h4>
        {#each ws.attempts.filter(a=>a.task===id) as a}
          <article class="item">
            <div class="line"><strong>{ws.name(a.agent)}</strong><code>{short(a.id)}</code></div>
            <small>{attemptStatus(d,a,ws.workforce.byAgent.get(a.agent))} · Round {a.round+1}</small>
            {#if view?.continuations?.includes(a.id)}<small class="lilac">Saved for the next attempt</small>{/if}
            {#if a.failure}<p class="error">{a.failure}</p>{:else if a.checkpoint}<p>{a.checkpoint}</p>{/if}
            {#if a.result}<button class="text-btn" onclick={()=>ws.open('review',a.result!)}>Candidate · {short(a.result)}<ChevronRight size={14}/></button>{/if}
          </article>
        {/each}
      </div>
    {/if}
    <div class="row"><button onclick={()=>ws.chat({task:id})}><MessageCircle size={15}/>Discussion</button><button onclick={()=>ws.chat({assistance:id})}><LifeBuoy size={15}/>Request help</button></div>
    {#if changed&&ws.manage}<div role="alert" class="hint amber">This task changed. Reopen its details before sending guidance or changing its status.</div>{/if}
    {#if ws.exampleResult}
      <p>This exercise is finished. Create another example to run new work.</p>
    {:else if ws.cancelledDependencies.has(id)||revisionProblem||d.states[id]==='cancelled'}
      <div class="hint amber">{revisionProblem??(task.cancelled?'This task was cancelled. Revise the objective to replace it.':'A prerequisite was cancelled. Revise the objective to update the plan.')}</div>
      {#if ws.manage}<button onclick={()=>ws.open('steer',task!.objective)}>Revise objective</button>{/if}
    {:else if task.question&&d.states[id]==='blocked'}
      <div class="hint amber">{task.question}</div>
      {#if ws.manage}
        <small>Sending an answer starts a fresh round. Writers and reviewers receive your answer without this question. Give a short, specific instruction. Use Revise if the objective itself has changed.</small>
        <label>Answer<textarea rows="3" bind:value={text}></textarea></label>
        <button class="primary" disabled={changed||!text.trim()||ws.working} onclick={()=>ws.act('answer',{project,task:id,round,question:initial?.question,text},'Answered the question')}>Send answer</button>
      {/if}
    {:else if ws.manage && ['completed','suspended','rejected'].includes(d.states[id])}
      {#if affected.length}
        <div class="hint amber">Reopening this task will invalidate prior approvals for {affected.length} dependent {affected.length===1?'task':'tasks'} and pause them until their prerequisites are accepted again. Published commits will remain in place.</div>
        {#each affected.slice(0,4) as dependent}<small>{dependent.work.title}</small>{/each}
        {#if affected.length>4}<small>And {affected.length-4} others</small>{/if}
      {/if}
      <label>Reason to reopen<textarea rows="2" bind:value={text}></textarea></label>
      <button disabled={changed||!text.trim()||ws.working} onclick={()=>ws.act('reopen',{project,task:id,round,accepted:initial?.accepted,reason:text},'Task reopened')}>Reopen task</button>
    {/if}
    {#if ws.manage&&!revisionProblem&&!task.cancelled&&!task.accepted&&d.states[id]!=='superseded'}
      {#if confirm}
        <div class="hint amber">
          This closes the task and interrupts its active work.
          {#if view?.goals?.[task.objective]?.target}
            The whole objective will pause until you revise it.
          {:else if affected.length}
            {affected.length} dependent {affected.length===1?'task will be blocked':'tasks will be blocked'} until you revise the objective.
          {/if}
        </div>
      {/if}
      <button class="danger" disabled={changed||ws.working} onclick={()=>{if(confirm)void ws.act('cancel',{project,task:id,round},'Task cancelled');else confirm=true;}}>{confirm?'Confirm cancellation':'Cancel task'}</button>
    {/if}
  </div>
{:else if kind==='attention'}
  {#each ws.questions as t}<button class="list-item bare" onclick={()=>ws.open('task',t.id)}><CircleAlert size={16} class="amber"/><div class="grow"><strong>{t.work.title}</strong><p>{t.question}</p></div><ChevronRight size={15}/></button>{/each}
  {#each ws.permits as c}<button class="list-item bare" onclick={()=>ws.open('review',c.id)}><ShieldCheck size={16}/><div class="grow"><strong>{view?.tasks[c.task]?.work.title}</strong><p>{d.gates[c.id]==='visual'?'Inspect rendered captures':'Needs owner authorization'}</p></div><ChevronRight size={15}/></button>{/each}
  {#if !ws.pending}<div class="empty"><CheckCircle2 size={25} class="mint"/><h3>No outstanding decisions</h3><p>Questions and reserved operations for this project will appear here.</p></div>{/if}
{:else if kind==='review'&&candidate}
  <div class="stack">
    <div class="row"><Badge value={d.gates[id]} text={gateText(d.gates[id],!candidate.changes.length)}/><Badge value={candidate.risk}/><span class="space"></span><small>{elapsed(candidate.created,d.time)}</small></div>
    <h3>{view?.tasks[candidate.task]?.work.title}</h3>
    {#if inactive}
      <div class="hint amber">{inactive} The recorded checks and votes are available for comparison.</div>
    {:else if candidate.invalidated_by}
      <div class="hint amber">This result belongs to an earlier round. {candidate.invalidated_by===candidate.task?'The task was reopened.':'A prerequisite was reopened.'} Its evidence is retained for comparison.</div>
      <button class="text-btn" onclick={()=>ws.open('task',candidate!.invalidated_by!)}>View reopened work<ChevronRight size={14}/></button>
    {:else if candidate.reopened}
      <div class="hint amber">The team reopened this accepted change. Previous approvals no longer apply.</div>
    {/if}
    {#if candidate.rebased_from}
      <div class="hint">Another change landed first. The edited files were unchanged on the new base.{#if !inactive} This candidate needs its own checks and independent reviews.{/if}</div>
      <button class="text-btn" onclick={()=>ws.open('review',candidate!.rebased_from!)}>Previous candidate · {short(candidate.rebased_from)}<ChevronRight size={14}/></button>
    {:else if d.gates[id]==='stale'&&!candidate.invalidated_by&&!candidate.reopened}
      <div class="hint amber">The project inputs or policy changed. This candidate remains available for comparison. Its reviews cannot authorize a new revision.</div>
    {/if}
    <div class="line"><span>{candidate.authors.map(a=>ws.name(a)).join(', ')}</span>{@render artifact(candidate.artifact)}</div>
    {#if pendingEvidence.length}
      <div class="hint amber">Waiting for encrypted evidence from peers. This review updates when the files arrive. Check peer status and storage limits in Resources if the wait continues.</div>
    {/if}
    {#if !pendingEvidence.includes(candidate.artifact)}{@render showReport()}{/if}
    {#if candidate.adopted?.length}
      <h4>{d.example?'Saved exercise revision':'Recorded external commits'}</h4>
      {#if d.example&&d.policy?.publisher===d.device.id&&view?.tasks[candidate.task]?.accepted===id&&d.states[candidate.task]==='completed'}
        <button disabled={ws.saving} onclick={()=>ws.save({kind:'example',project,candidate:id})}><Download size={14}/>Save another Git bundle…</button>
      {/if}
      {#each candidate.adopted as commit}
        <button class="text-btn" onclick={()=>ws.copy(commit.commit)}>{commit.repo} · {short(commit.commit)}<Copy size={13}/></button>
      {/each}
    {/if}
    {#if candidate.changes.length}
      {@const historic=!!(candidate.adopted?.length||candidate.published||preview?.historical)}
      {#if historic}
        <h4>Original patch</h4>
        <small>Compare the proposal with the files the author started from. The project has since moved to a different revision.</small>
      {/if}
      <div class="tags">
        {#each candidate.changes as repo}
          <button disabled={pendingPatch} aria-pressed={preview?.repo===repo} onclick={()=>patch(repo)}>{preview?.repo===repo?'Hide':historic?'View original':'Preview'} {repo} patch</button>
        {/each}
        <button class="text-btn" onclick={()=>ws.copy(id)}>Copy candidate ID<Copy size={13}/></button>
      </div>
      {#if pendingPatch}<div class="row muted"><LoaderCircle class="spinner" size={15}/>Comparing against pinned files…</div>
      {:else if previewError}<div class="hint error">{previewError}</div>
      {:else if preview}
        <div class="line"><small>Base · {short(preview.revision)}</small>
          <div class="row"><button class="text-btn" onclick={()=>ws.copy(preview!.patch)}><Copy size={14}/>Copy patch</button>
            <button disabled={ws.saving} onclick={()=>ws.save({kind:'patch',project,candidate:id,repo:preview!.repo})}><Download size={14}/>Save patch…</button>
          </div></div>
        <pre class="diff">{#each preview.patch.slice(0,120000).split('\n').slice(0,1200) as line}<span class:added={line.startsWith('+')} class:deleted={line.startsWith('-')}>{line+'\n'}</span>{/each}</pre>
        {#if preview.patch.length>120000||preview.patch.split('\n',1201).length>1200}<small>Preview shortened. Copy patch includes the complete change.</small>{/if}
        {#if historic}
          <small>This patch is for comparison. Its original base may differ from your checkout.</small>
        {:else}
          <small>Review the patch before use. Copying leaves the repository and review status unchanged.</small>
        {/if}
      {/if}
    {:else if report?.summary&&!candidate.changes.length}
      <div class="row">
        <button class="text-btn" onclick={()=>ws.copy(report!.summary!)}><Copy size={14}/>Copy document</button>
        {#if d.gates[id]==='published'&&d.states[candidate.task]==='completed'&&view?.tasks[candidate.task]?.accepted===id}
          <button disabled={ws.saving} onclick={()=>ws.save({kind:'document',project,candidate:id})}><Download size={14}/>Save document</button>
        {/if}
      </div>
    {/if}
    <div><h4>Validation</h4>
      {#each candidate.checks as c}
        <div class="line info"><span>{c.check}</span><Badge value={c.passed?'passed':'failed'}/>{@render artifact(c.proof)}</div>
      {:else}
        {#if !inactive&&(d.validation_queue?.[id]||(d.gates[id]==='tests'&&ws.peerProgress(id)))}
          {@render validationStatus(id)}
        {:else if !inactive&&d.gates[id]==='tests'}
          <p>Waiting for required checks and a trusted validation device.</p>
        {:else}
          <p>No checks recorded for this candidate.</p>
        {/if}
      {/each}
    </div>
    <BaselineComparison {ws} {candidate}/>
    <div><h4>Independent reviewers</h4>
      {#if !inactive&&d.gates[id]!=='tests'}
        {#each ws.workforce.byCandidate.get(id)??[] as step}
          <small class="mint">{step.agent?ws.name(step.agent)+' · ':''}{step.label} on {ws.device(step.node)} · reported by peer</small>
        {/each}
      {/if}
      {#if reviewQueue}
        <div class="item">
          <strong>{reviewQueue.split?'Split vote · a third reviewer is required':reviewQueue.remaining+' more '+(reviewQueue.remaining===1?'assessment':'assessments')+' needed'}</strong>
          {#if reviewQueue.need_family}
            <p class="amber">This change requires a reviewer from another model family.</p>
          {/if}
          {#if reviewQueue.eligible<reviewQueue.remaining}
            <p class="amber">Only {reviewQueue.eligible} eligible {reviewQueue.eligible===1?'reviewer is':'reviewers are'} registered for the remaining votes. Connect additional independent models with review access on trusted devices.</p>
            <button class="text-btn" onclick={()=>ws.navigate('Workforce')}>Open Workforce<ChevronRight size={14}/></button>
          {/if}
          {#each reviewQueue.local as reviewer}
            <div class="line info"><span>{ws.name(reviewer.agent)}</span>
              <small>{reviewer.reason}{reviewer.retry_at&&reviewer.retry_at>d.time?' · retry in '+(reviewer.retry_at-d.time)+'s':''}</small>
            </div>
            {#if reviewer.review_test_needed}
              {#if d.model_trials?.retest}
                <button class="text-btn" onclick={()=>ws.open('trials','retest')}>Open private review tests<ChevronRight size={14}/></button>
              {:else}
                <small>Try another independent reviewer or check this computer’s model setup.</small>
              {/if}
            {:else if reviewer.hold}
              {#if retryHold===reviewer.hold}
                <p>This model may use more of its authorized allowance. All checks and spending limits still apply.</p>
                <div class="row">
                  <button disabled={ws.working} onclick={()=>retryHold=''}>Keep waiting</button>
                  <button disabled={ws.working} onclick={()=>ws.act('retry_review',{project,candidate:id,agent:reviewer.agent,expected:reviewer.hold},'Allowed another attempt')}>Allow another attempt</button>
                </div>
              {:else}
                <button class="text-btn" disabled={ws.working} onclick={()=>retryHold=reviewer.hold!}>Retry with {ws.name(reviewer.agent)}</button>
              {/if}
            {/if}
          {/each}
          {#if reviewQueue.remote}
            <small>{reviewQueue.remote} registered on other devices · {reviewQueue.remote_online} on recently connected devices. Availability is decided on each device.</small>
          {/if}
        </div>
      {/if}
      <ReviewTally risk={candidate.risk} votes={Object.values(candidate.reviews)}/>
      {#each Object.values(candidate.reviews) as vote}
        {@const voter=view?.agents[vote.reviewer]}
        {@const sample=d.bindings.find(b=>b.agent===vote.reviewer&&b.provider==='local')?.review_benchmark}
        <div class="item"><div class="row"><strong>{ws.name(vote.reviewer)}</strong><small>{vote.family} · {reviewWeight(vote.weight)}×</small>
          <Badge value={vote.approve?'approved':vote.blocking?'rejected':'suspended'}
            text={vote.blocking?'Blocking':vote.approve?undefined:'No approval'}/></div>
          {#if voter}<small class="muted" title={vote.reviewer}>{voter.model} · {ws.device(voter.node)}</small>{/if}
          <p class="prose">{vote.evidence}</p>
          {#if vote.suggestion}
            {@const linked=Object.entries(view?.origins??{}).find(([,s])=>s.kind==='review'&&s.candidate===candidate?.id&&s.reviewer===vote.reviewer)}
            <div class="hint">
              <strong>{linked?'Queued follow-up':'Optional suggestion'}</strong>
              <p>{vote.suggestion.title}</p>
              <small>{vote.suggestion.verification}</small>
              {#if linked}<button class="text-btn" onclick={()=>ws.navigate('Task board')}>View task board<ChevronRight size={14}/></button>{/if}
            </div>
          {/if}
          {#if sample}
            <details>
              <summary class:amber={sample.false_approvals>0}>Latest local test · {sample.false_approvals} false {sample.false_approvals===1?'approval':'approvals'} in {sample.unsafe_cases} flawed samples</summary>
              <p>This separate diagnostic on this computer does not affect the recorded vote.</p>
              <ReviewMeasurement report={sample} time={d.time}/>
            </details>
          {/if}
          {#if vote.visual}<small>Inspected rendered evidence</small>{/if}
          {#each vote.reruns??[] as run}
            <div class="line info"><span>Rerun · {run.check}</span><Badge value={run.passed?'passed':'failed'}/>{@render artifact(run.proof)}</div>
          {/each}
        </div>
      {:else}<p>No votes yet. Contributors are excluded from approval.</p>{/each}
    </div>
    {#if (!inactive&&d.gates[id]==='visual')||candidate.visual}<VisualReview {ws} {candidate}/>{/if}
    {#if handoff==='local'||handoff==='checkout'}
      {#if d.example}
        <section class="panel stack">
          <h3>Complete the exercise</h3>
          <p>Save the original and reviewed code together in an unencrypted Git bundle. This records the new revision in Valley Express and marks the task complete. Your checkouts and remote repositories stay unchanged.</p>
          <button class="primary" disabled={ws.saving||view?.paused} onclick={()=>ws.save({kind:'example',project,candidate:id})}><Download size={14}/>Save bundle and finish…</button>
        </section>
      {:else if handoff==='checkout'}
        <p>To reconcile committed changes, set up the publisher with local checkouts of the pinned repositories.</p>
      {:else}
      <section class="panel stack">
        <h3>Already applied this proposal?</h3>
        <p>Compare every approved change with the current local branch commits. This reads Git metadata and leaves your files and remotes alone.</p>
        {#if observed}
          {#each observed as commit}
            <div class="item">
              <strong>{commit.repo} · {short(commit.base)} → {short(commit.commit)}</strong>
              <p class="mono">{commit.commit}</p>
            </div>
          {/each}
          <p>Recording these commits marks the task complete and advances the project revisions for peers. Peers can reconstruct the result from an existing approved snapshot.</p>
          <button class="primary" disabled={ws.working} onclick={()=>ws.act('adoption',{project,candidate:id,expected:observed},'Recorded verified commits')}>Record verified commits</button>
        {/if}
        <button disabled={ws.working} onclick={compareCommits}>Check local commits</button>
      </section>
      {/if}
    {/if}
    {#each Object.values(candidate.staged) as stage}
      <div class="line"><strong>{stage.repo} · #{stage.pr}</strong><code>{stage.merge?'Merged '+short(stage.merge):'Staged '+short(stage.head)}</code></div>
    {/each}
    <div class="row"><button onclick={()=>ws.chat({review:id})}>Discussion</button><button onclick={()=>ws.open('task',candidate!.task)}>View task</button>
      {#if !inactive&&ws.owner&&d.gates[id]==='permission'&&!pendingEvidence.length}<button class="primary" disabled={!report} onclick={()=>ws.open('permit',id)}>Authorize…</button>{/if}
    </div>
  </div>
{:else if kind==='permit'&&candidate&&ws.owner&&d.gates[id]==='permission'&&!inactive&&!pendingEvidence.length}
  <p>Authorize this specific reserved candidate for integration under the current policy.</p><code>{id}</code>
  <div class="modal-actions"><button onclick={()=>ws.close()}>Cancel</button><button class="primary" disabled={ws.working} onclick={()=>ws.act('permit',{project,candidate:id},'Authorization recorded')}>Authorize candidate</button></div>
{:else if kind==='permit'}
  <p class="hint amber">{inactive??'Authorization is no longer available. Review the current task and evidence.'}</p>
{:else if kind==='evidence'}
  <div class="stack"><div class="line"><button class="text-btn mono" onclick={()=>ws.copy(id)}><Copy size={14}/>{short(id)} · Copy hash</button>
    <button disabled={ws.saving} onclick={()=>ws.save({kind:'artifact',project,object:id})}><Download size={14}/>Save artifact…</button>
  </div><small>Saved artifacts are unencrypted and may contain private project data.</small>{@render showReport()}</div>
{:else if kind==='memory'&&fetchingNote}<p>Opening decision…</p>
{:else if kind==='memory'&&note}
  <h3>{note.title}</h3>
  <DecisionStatus limit={d.decision_limits?.[id]} expanded/>
  <p class="prose">{note.text}</p>
  {#if note.alternatives.length}<h4>Rejected alternatives</h4>{#each note.alternatives as alt}<p>{alt}</p>{/each}{/if}
  {#if note.evidence.length}<h4>Evidence</h4><div class="tags">{#each note.evidence as key}{@render artifact(key)}{/each}</div>{/if}
  {#each note.links as link}
    {#if view?.tasks[link]}<button class="list-item bare" onclick={()=>ws.open('task',link)}>{view.tasks[link].work.title}<ChevronRight size={14}/></button>
    {:else if view?.candidates[link]}<button class="list-item bare" onclick={()=>ws.open('review',link)}>Candidate {short(link)}<ChevronRight size={14}/></button>
    {:else if view?.objectives[link]}<button class="list-item bare" onclick={()=>ws.navigate('Organization')}>{view.objectives[link].title}<ChevronRight size={14}/></button>
    {:else if view?.agents[link]}<button class="list-item bare" onclick={()=>ws.open('agent',link)}>{ws.name(link)}<ChevronRight size={14}/></button>
    {:else if /^[0-9a-f]{64}$/.test(link)}
      <button class="text-btn mono" title={link} onclick={()=>ws.copy(link)}><Copy size={14}/>Copy linked hash · {short(link)}</button>
    {:else}<code>{link}</code>{/if}
  {/each}
{:else}<p>The selected record is no longer available.</p>{/if}
<style>
  .diff{max-height:340px;overflow:auto;white-space:pre}
  .added{color:#7ddfbb}
  .deleted{color:#ff9d9b}
</style>
