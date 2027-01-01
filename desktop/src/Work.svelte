<script lang="ts">
  import WorkSource from './WorkSource.svelte';
  import HeldCall from './HeldCall.svelte';
  import type { Desk } from './workspace.svelte';
  import { samples, elapsed, label, rate, short, number, resumeLabel, strengths, modelAccessHold, workerActivity } from './client';
  import Portrait from './Portrait.svelte';
  import Badge from './Badge.svelte';
  import GoalProgress from './GoalProgress.svelte';
  import Outcome from './Outcome.svelte';
  import TaskCard from './TaskCard.svelte';
  import { ListTree, ArrowUpRight, UsersRound, Search, ChevronRight, GitMerge, CheckCheck, ShieldCheck, CircleAlert,
    MessageCircle, Network, CornerDownRight, PanelsTopLeft, List, CircleDashed, PencilRuler, RotateCcw } from '@lucide/svelte';
  let {ws}:Desk=$props();
  let d=$derived(ws.data!);
  let view=$derived(ws.view);
  let hosted=$derived(d.bindings.filter(b=>b.account&&!b.disabled&&b.projects.includes(ws.project)));
  let registered=$derived(hosted.filter(b=>b.registered??!!view?.agents[b.agent]).length);
  const columns=[
    {label:'Queue',states:['ready','proposed','reopened'],color:'blue'},
    {label:'Working',states:['running','claimed'],color:'mint'},
    {label:'Verification',states:['review','validation','integration'],color:'lilac'},
    {label:'Blocked',states:['blocked','suspended','rejected'],color:'amber'},
    {label:'Completed',states:['completed'],color:'dim'}
  ];
  // A maintenance link can reveal an earlier objective on this same board.
  let objective=$derived(ws.selectedObjective);
  let list=$state(false);
  let audit=$state(false);
  let showAll=$state(false);
  let tasks=$derived(ws.tasks.filter(t=>(!objective||t.objective===objective)
    && (audit || !['cancelled','superseded'].includes(d.states[t.id]))
    && [t.work.title,t.work.domain,t.id,t.work.key].join(' ').toLowerCase().includes(ws.taskQuery.toLowerCase())));
  let candidates=$derived(showAll?ws.candidates:ws.reviews.open);
</script>
{#if ws.page==='Workforce'}
  {#if ws.agents.length}
    <div class="agents">
      {#each ws.agents as [id,a]}
        {@const activity=workerActivity(d,id,a,ws.live.find(c=>c.agent===id))}
        {@const stats=d.experience[id]?.personal}
        {@const best=strengths(d.fit?.[id],!view?.spec.repos.length)}
        <button class="panel profile" onclick={()=>ws.open('agent',id)}>
          <div class="line"><Badge value={activity.value} text={activity.text}/><ArrowUpRight size={16} class="muted"/></div>
          <Portrait avatar={a.profile.avatar} name={ws.name(id)} size={112}/>
          <h2>{ws.name(id)}</h2>
          <span class="muted">{label(a.provider)} · {a.model}</span>
          {#if a.node===d.device.id&&activity.value!=='retired'&&d.contribution.provider_slots?.[a.provider]===0}<small class="amber">New jobs paused</small>{/if}
          <div class="tags">{#each best.slice(0,2) as item}<Badge value="active" text={item.label} dot={false}/>{:else}<small>Learning strengths</small>{/each}</div>
          {#if activity.task}<p class="clip">{view?.tasks[activity.task]?.work.title}</p>
          {:else if activity.objective}<p class="clip">{view?.objectives[activity.objective]?.title.split('\n')[0]}</p>{/if}
          <div class="foot"><span><b>{stats?.accepted??0}</b> accepted</span><span><b>{stats?.reviews??0}</b> reviewed</span><span>{ws.device(a.node)}</span></div>
        </button>
      {/each}
    </div>
  {:else}
    <section class="panel empty lineup">
      <div class="row">{#each samples as avatar}<Portrait {avatar} size={80}/>{/each}</div>
      <h2>Character catalog</h2><p>Each model chooses a first and last name, a presentation and a portrait. Its identity and experience carry over between sessions.</p>
      <button onclick={()=>ws.open('portrait')}><PencilRuler size={15}/>Try the character creator</button>
    </section>
  {/if}
  <section class="panel">
    <div class="panel-title"><h2>Models on this computer</h2>
      <div class="row">
        {#if d.contribution.provider_slots}<button class="text-btn" onclick={()=>ws.open('settings','agents')}>Agent limits</button>{/if}
        <button class="text-btn" onclick={()=>ws.navigate('Resources')}>Allowances<ArrowUpRight size={14}/></button>
      </div>
    </div>
    {#if d.assigned&&!d.enrolled}
      <p class="warning">Review local access before work resumes. <button class="text-btn" onclick={()=>ws.navigate('Projects')}>Open Projects<ArrowUpRight size={14}/></button></p>
    {/if}
    {#if hosted.length}
      <div class="line"><strong>Hosted profiles on this project</strong><b>{registered} / {hosted.length} registered</b></div>
      <progress aria-label="Hosted profiles registered" value={registered} max={hosted.length}></progress>
      {#if registered<hosted.length&&d.enrolled}
        <small>{!d.contribution.enabled?'Contributions are paused. Enable them in Control center when ready.':
          view?.paused?'The project is paused.':'New introductions run within each account’s shared allowance.'}</small>
      {/if}
    {/if}
    {#each d.bindings as b}
      {@const assigned=b.projects.includes(ws.project)}
      {@const restriction=modelAccessHold(d,b)}
      {@const showSkills=assigned&&!b.disabled&&!restriction}
      {@const hold=d.subscription_holds?.introductions[b.id]}
      {@const ceiling=d.contribution.provider_slots?.[b.provider]}
      {@const full=ceiling&&d.jobs.filter(j=>j.provider===b.provider).length>=ceiling}
      <div class="list-item"><Network size={18}/><div class="grow">
          <strong>{label(b.provider)} · {b.model}</strong>
          <small>{b.account??'On device'}{showSkills&&b.skills.includes('discover')?' · Idle proposals allowed':''}{showSkills&&b.skills.includes('visual')?' · Screenshots allowed':''}{b.retry_threads!=null?' · Next CPU load capped at '+b.retry_threads+' thread'+(b.retry_threads===1?'':'s'):''}{b.load_ms!=null?' · Loaded in '+(b.load_ms/1000).toFixed(1)+' s':''}</small>
          {#if restriction?.detail}<small class="amber">{restriction.detail}</small>{/if}
        </div>
        {#if b.disabled}<Badge value="disabled"/>
        {:else if !assigned}<Badge value="unassigned"/>
        {:else if restriction}<Badge value="blocked" text={restriction.label}/>
        {:else if ceiling===0}
          <Badge value="blocked" text={d.jobs.some(j=>j.provider===b.provider&&j.agent===b.agent)?'Finishing active job':'New jobs paused'}/>
        {:else if hold}<Badge value="blocked" text="Check introduction"/>
        {:else if b.retry_at && b.retry_at>d.time}
          <Badge value="blocked" text={(b.provider==='local'?'Memory retry':'Retry')+' in '+(b.retry_at-d.time)+' s'}/>
        {:else if b.connect_retry_at && b.connect_retry_at>d.time}
          <Badge value="blocked" text={'CPU or GPU cooldown · retry in '+(b.connect_retry_at-d.time)+' s'}/>
        {:else if d.jobs.some(j=>j.agent===b.agent&&j.project===ws.project&&j.label==='Connecting')}<Badge value="running" text="Connecting"/>
        {:else if view?.paused}<Badge value="paused" text="Project paused"/>
        {:else if !d.contribution.enabled}<Badge value="paused" text="Contributions paused"/>
        {:else if b.provider==='local'&&d.blocked}<Badge value="blocked" text={d.blocked}/>
        {:else if b.budget&&!(b.registered??!!view?.agents[b.agent])}<Badge value="pending" text={full?'Provider at limit':'Awaiting introduction'}/>
        {:else if b.budget}<Badge value="enabled"/>
        {:else if b.directed_budget}<Badge value="reserved" text="Human and critical only"/>
        {:else}<Badge value="blocked" text="Budget unavailable"/>{/if}
      </div>
      {#if hold}<HeldCall {ws} {hold}/>{/if}
      {#if b.funding_hold&&b.projects.includes(ws.project)}<small class="amber">{label(b.provider)} · {b.funding_hold}</small>{/if}
    {:else}
      {#if !view}
        <p>Create or join a project to choose its models.</p>
      {:else if !ws.execute}
        <p>Ask an owner for execution access to run models on this computer.</p>
      {:else}
        <p>{ws.localAllowed?'Set up local models for this project. ':''}Use Connect provider to add a project-approved account on this computer.</p>
      {/if}
    {/each}
  </section>
{:else if ws.page==='Task board'}
  {#each ws.objectives.filter(o=>!o.planned&&!view?.dismissed?.includes(o.id)) as o}
    {@const planning=d.jobs.find(j=>j.project===view?.project&&j.operation?.objective===o.id)??d.peer_work?.find(j=>j.objective===o.id)}
    {@const problem=d.goal_status?.[o.id]?.problem}
    {@const hold=d.subscription_holds?.planning[o.id]}
    <div class="banner"><ListTree size={18}/><div class="grow">
      {#if problem}<small class="amber">{problem}</small>
      {:else if hold}<HeldCall {ws} {hold}/>
      {:else}<small>{planning?.agent?ws.name(planning.agent)+' is planning':'Awaiting a plan'}</small>{/if}
      <strong>{view?.origins?.[o.id]?o.title.split('\n')[0]:o.title}</strong><WorkSource {ws} objective={o.id} report/></div>
      {#if problem&&ws.manage}<button onclick={()=>ws.open('steer',o.id)}>Revise request<ChevronRight size={14}/></button>{/if}
      <button onclick={()=>ws.open('plan',o.id)}>Define tasks<ChevronRight size={14}/></button>
    </div>
  {/each}
  <div class="toolbar">
    <div class="search-field"><Search size={15}/><input aria-label="Filter tasks" placeholder="Find a task…" bind:value={ws.taskQuery}/></div>
    <select aria-label="Filter by objective" bind:value={ws.selectedObjective}>
      <option value="">All objectives</option>
      {#each ws.objectives as o}<option value={o.id}>{o.title.split('\n')[0]}</option>{/each}
    </select>
    <div class="space"></div>
    {#if list}<label class="check"><input type="checkbox" bind:checked={audit}/>Include history</label>{/if}
    <div class="segmented">
      <button class:selected={!list} title="Board" aria-label="Board" onclick={()=>{list=false;audit=false;}}><PanelsTopLeft size={16}/></button>
      <button class:selected={list} title="List" aria-label="List" onclick={()=>list=true}><List size={16}/></button>
    </div>
  </div>
  {#if ws.objectives.length}
    {@const focus=objective||ws.objectives[0].id}
    {#key ws.project+focus+(view?.objectives[focus]?.revision??0)}
      <Outcome {ws} objective={focus}/>
    {/key}
  {/if}
  {#if objective && view?.objectives[objective] && (view.goals?.[objective] || ws.manage)}
    <div class="panel row">
      <div class="grow">
        {#if view.goals?.[objective]}
          <GoalProgress {ws} {objective}/>
        {:else}
          <small>Revision {view.objectives[objective].revision}</small>
        {/if}
      </div>
      {#if ws.manage}
        <button class="small-btn" onclick={()=>ws.open('steer',objective)}>
          {view.goals?.[objective]?'Revise goal':'Revise objective'}
        </button>
      {/if}
    </div>
  {/if}
  {#if list}
    <section class="panel">
      {#each tasks as t}
        {@const resume=resumeLabel(d,t.id)}
        <button class="list-item bare" onclick={()=>ws.open('task',t.id)}>
          <Badge value={resume?'ready':d.states[t.id]} text={resume}/><div class="grow"><strong>{t.work.title}</strong><small>{t.work.domain} · {label(t.priority)} · Revision {t.revision}</small></div>
          <Badge value={t.work.risk}/><ChevronRight size={16}/>
        </button>
      {:else}<div class="empty"><ListTree/>No matching tasks</div>{/each}
    </section>
  {:else}
    <div class="board">
      {#each columns as col}
        {@const subset=tasks.filter(t=>col.states.includes(resumeLabel(d,t.id)?'ready':d.states[t.id]))}
        <section class="column">
          <div class="column-label"><i class={col.color}></i>{col.label}<small>{subset.length}</small></div>
          {#each subset as t}
            <TaskCard {ws} {t}/>
          {:else}<div class="empty-col">No tasks</div>{/each}
        </section>
      {/each}
    </div>
  {/if}
{:else}
  <div class="toolbar">
    <div class="segmented">
      <button class:selected={!showAll} onclick={()=>showAll=false}>Open</button>
      <button class:selected={showAll} onclick={()=>showAll=true}>All candidates · {ws.candidates.length}</button>
    </div>
  </div>
  <div class="split">
    <section class="panel">
      <div class="panel-title"><h2>Change candidates <small>{candidates.length}</small></h2><GitMerge size={17} class="muted"/></div>
      {#each candidates as c}
        {@const queue=d.review_queue?.[c.id]}
        {@const validation=d.validation_queue?.[c.id]}
        {@const passed=d.passed_checks?.[c.id]??c.checks.filter(f=>f.passed).length}
        {@const approvals=Object.values(c.reviews).filter(r=>r.approve).length}
        <button class="review-card bare" onclick={()=>ws.open('review',c.id)}>
          <div class="line"><code>{short(c.id)}</code><Badge value={d.gates[c.id]} text={d.gates[c.id]==='published'&&!c.changes.length?'Accepted':undefined}/></div>
          <h3>{view?.tasks[c.task]?.work.title}</h3>
          <div class="row muted"><CheckCheck size={15}/>{passed} {passed===1?'check':'checks'} passed · {approvals} {approvals===1?'approval':'approvals'}</div>
          {#if ws.reviews.inactive.has(c.id)}
            <small>{ws.reviews.inactive.get(c.id)}</small>
          {:else if validation}
            <small class:amber={validation.needs_another_device}>{validation.reason}</small>
          {:else if queue}
            {#if queue.need_family}<small class="amber">Reviewer from another model family needed</small>
            {:else if queue.eligible<queue.remaining}<small class="amber">{queue.remaining-queue.eligible} more independent {queue.remaining-queue.eligible===1?'reviewer':'reviewers'} needed</small>
            {:else if queue.split}<small class="amber">Split vote · awaiting a third assessment</small>
            {:else if queue.local.length}<small>{(queue.local.find(r=>!r.hold&&!r.review_test_needed)??queue.local[0]).reason}</small>
            {:else if !queue.remote_online}<small>Waiting for reviewer devices to reconnect</small>{/if}
          {/if}
          <div class="line"><small>{c.authors.map(id=>ws.name(id)).join(', ')} · {elapsed(c.created,d.time)}</small><ChevronRight size={16}/></div>
        </button>
      {:else}
        <div class="empty"><ShieldCheck size={28}/><h3>{showAll?'No candidates yet':'No open reviews'}</h3><p>Submitted results, validation reports and reviewer evidence appear here.</p>
          {#if !showAll && ws.candidates.length}<button onclick={()=>showAll=true}>View history</button>{/if}
        </div>
      {/each}
    </section>
    <section class="panel stack">
      <h2>Approval policy</h2><div><Badge value="routine"/><p>Two independent approvals and at least two-thirds of weighted votes. A split calls for a third reviewer.</p></div>
      <div><Badge value="high"/><p>Independent validation and unanimous approval from three reviewers across at least two model families.</p></div>
      <div><Badge value="reserved"/><p>High-risk checks plus explicit owner authorization.</p></div>
      <div class="foot"><ShieldCheck size={16}/>Failed checks and blocking findings prevent integration.</div>
    </section>
  </div>
{/if}
