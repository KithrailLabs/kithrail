<script lang="ts">
  import WorkSource from './WorkSource.svelte';
  import HeldCall from './HeldCall.svelte';
  import type { Desk } from './workspace.svelte';
  import { samples, focusLabel, inFocus, elapsed, ratio, label, short, type Objective } from './client';
  import Portrait from './Portrait.svelte';
  import TeamCoverage from './TeamCoverage.svelte';
  import Badge from './Badge.svelte';
  import GoalProgress from './GoalProgress.svelte';
  import { Plus, ArrowUpRight, ChevronRight, KeyRound, ShieldCheck, ArrowDownToLine, Cpu, CircleDot,
    Sparkles, Flag, UsersRound, CheckCheck, Network, ArrowRight, FolderPlus, CircleCheck, PencilLine, Radio,
    TriangleAlert, ScrollText, ListTree, Clock3, CornerDownRight, Monitor, Activity, LockKeyhole } from '@lucide/svelte';
  let {ws}:Desk=$props();
  let d=$derived(ws.data!);
  let view=$derived(ws.view);
  let stats=$derived([
    {title:'Agents',count:ws.agents.length,desc:ws.signal?'Status unavailable':ws.current?.pending?'Syncing activity':
      ws.workforce.working+' working · '+ws.workforce.claimed+' claimed',icon:UsersRound,color:'lilac',page:'Workforce' as const},
    {title:'Objectives',count:ws.objectives.length,desc:d.metrics.objectives+' achieved',icon:Flag,color:'blue',page:'Task board' as const},
    {title:'Tasks completed',count:ws.current?.done??0,desc:'of '+(ws.current?.tasks??0)+' current tasks',icon:CheckCheck,color:'mint',page:'Task board' as const},
    {title:'In review',count:ws.reviews.open.filter(c=>['review','visual'].includes(d.gates[c.id])).length,desc:ws.pending+' need attention',icon:ShieldCheck,color:'amber',page:'Reviews' as const}
  ]);
  let feed=$derived([...d.activity.filter(a=>!a.project||a.project===ws.project),
    ...(d.history??[]).map(h=>({project:ws.project,time:h.time,message:h.summary,error:h.error,signed:true}))]
    .sort((a,b)=>b.time-a.time).slice(0,8));
  function progress(o:Objective){
    const items=ws.tasks.filter(t=>t.objective===o.id && t.revision===o.revision);
    return {total:items.length,done:items.filter(t=>t.accepted).length,cancelled:items.filter(t=>t.cancelled).length};
  }
</script>
{#snippet node()}
  <section class="panel">
    <div class="panel-title"><h2>Local node</h2><button class="text-btn" onclick={()=>ws.navigate('Resources')}>Resources<ArrowUpRight size={14}/></button></div>
    <div class="row hardware">
      <span class="symbol"><Monitor size={20}/></span>
      <div class="grow"><strong>{d.health.os==='macos'?'macOS':d.health.os||'This computer'} · {d.health.arch||'Detecting'}</strong><small>{d.health.cores||'—'} cores · {Math.round(d.health.total_mib/1024)||'—'} GiB memory</small></div>
      <Badge value={d.contribution.enabled||d.volunteer?.active?'online':'paused'} text={d.volunteer?.active?'Volunteering':d.contribution.enabled?'Enabled':'Paused'}/>
    </div>
    <div class="line"><span>CPU utilization</span><b>{d.health.cpu_pct}%</b></div>
    <progress value={d.health.cpu_pct} max="100"></progress>
    <div class="line"><span>Memory in use</span><b>{ratio(d.health.total_mib-d.health.free_mib,d.health.total_mib)}%</b></div>
    <progress class="violet" value={ratio(d.health.total_mib-d.health.free_mib,d.health.total_mib)} max="100"></progress>
    <div class="foot muted"><LockKeyhole size={14}/>Encrypted local memory</div>
  </section>
{/snippet}
{#if !view}
  <section class="welcome panel">
    <div class="hero-text">
      <div class="eyebrow"><i></i> Private workspace</div>
      <h2>Build your team.</h2>
      <p>Give agents a shared objective, connect trusted computers and review the work they bring back.</p>
      <div class="row">
        <button class="primary" onclick={()=>ws.open('create')}><Plus size={17}/>Create project</button>
        <button onclick={()=>ws.open('join')}><ArrowDownToLine size={15}/>Join project</button>
        <button class="text-btn" onclick={()=>ws.open('create','example')}>Try example</button>
      </div>
    </div>
    <button class="gallery bare" onclick={()=>ws.open('portrait')} aria-label="Explore the character catalog">
      <span class="orbit"></span><span class="orbit small"></span>
      <span class="stars"><Sparkles size={22}/></span>
      {#each samples as avatar, i}
        <span class={'sample face-'+i}><Portrait {avatar} size={i===1?148:113}/></span>
      {/each}
      <span class="caption">Character catalog <ArrowUpRight size={12}/></span>
    </button>
  </section>
  {#if ws.execute&&(d.guest_issue||d.guest_gaps?.length)}
    <section class="banner">
      <span class="symbol amber"><Cpu size={21}/></span>
      <div class="grow"><strong>{d.guest_issue?'Private guest unavailable':'This project needs a different environment'}</strong>
        <p>{d.guest_issue||d.guest_gaps?.[0]?.detail}
          {#if !d.guest_issue}Planning and assistance are still available here.{/if}
        </p>
      </div>
      <button onclick={()=>ws.navigate('Projects')}>Review environment<ArrowRight size={15}/></button>
    </section>
  {/if}
  <div class="split home">
    <section class="panel">
      <div class="panel-title"><h2>Getting started</h2><button class="text-btn" onclick={()=>ws.open('guide')}>Check setup<ArrowUpRight size={14}/></button></div>
      {#each [
        {icon:FolderPlus,title:'Create or join a project',details:'Set the vision and choose which sources agents can use.',action:()=>ws.open('create')},
        {icon:Cpu,title:'Choose how to contribute',details:'Review compute limits, schedules and local model access.',action:()=>ws.open('settings')},
        {icon:Network,title:'Connect another computer',details:'Copy this device identity for a project owner to invite.',action:()=>ws.open('identity')}
      ] as step}
        {@const Icon=step.icon}
        <button class="walkthrough bare" onclick={step.action}>
          <span class="symbol"><Icon size={19}/></span>
          <div class="grow"><strong>{step.title}</strong><p>{step.details}</p></div>
          <ChevronRight size={16}/>
        </button>
      {/each}
    </section>
    {@render node()}
  </div>
  <p class="privacy"><ShieldCheck size={15}/>Background work and additional spending start disabled. Each computer controls what it shares.</p>
{:else}
  <div class="metrics">
    {#each stats as metric}
      {@const Icon=metric.icon}
      <button class="panel stat" onclick={()=>ws.navigate(metric.page)}>
        <span class="line"><b>{metric.title}</b><Icon size={17} class={metric.color}/></span>
        <strong>{metric.count}</strong><small>{metric.desc}</small>
      </button>
    {/each}
  </div>
  {#if d.project_focus}
    {@const focus=d.project_focus}
    {@const mode=focus.policy.projects}
    {@const allowed=inFocus(mode,ws.project)}
    <button class="focus-strip" onclick={()=>ws.open('allocation')} aria-label="Project focus">
      <Activity size={16} class={allowed?'mint':'amber'}/>
      <strong>Project focus</strong>
      <span class={allowed?'muted':'amber'}>{focusLabel(mode)}</span>
      <span class="clip grow">{!allowed?'No new work here on this computer':mode.mode==='full'?'Only this project':
        mode.mode==='weighted'?'Weight '+mode.shares[ws.project]:'Balancing work across agents'}</span>
      <ChevronRight size={15}/>
    </button>
  {/if}
  {#if ws.current?.coverage}<TeamCoverage {ws}/>{/if}
  {#if ws.pending}
    <button class="warning wide" onclick={()=>ws.open('attention')}><TriangleAlert size={16}/>{ws.pending} {ws.pending===1?'decision needs':'decisions need'} your attention <ChevronRight size={16}/></button>
  {/if}
  {#if d.volunteer?.active}
    <button class="banner bare wide" onclick={()=>ws.navigate('Control center')}><Clock3 size={17}/><div class="grow">Idle compute offer · {d.volunteer.blocked??'Ready for scoped work'} · View or stop</div><ChevronRight size={15}/></button>
  {:else if !ws.execute}
    <section class="banner">
      <div class="grow"><strong>Contributor access</strong><p>Propose work, join discussions and inspect results. Running agents on this computer requires an execution role.</p></div>
    </section>
  {:else if !d.enrolled || !d.bindings.some(b=>b.projects.includes(ws.project)&&!b.disabled)}
    <section class="banner">
      <span class="symbol lilac"><Cpu size={21}/></span>
      <div class="grow"><strong>Choose a worker for this computer</strong><p>Choose an approved model or invite a trusted peer to handle execution.</p></div>
      {#if ws.localAllowed&&!ws.hostedAllowed}
        <button onclick={()=>ws.open('setup',d.local_team?'team':undefined)}>{d.local_team?'Find models for my team':'Set up local model'}<ArrowRight size={15}/></button>
      {:else}
        <button onclick={()=>ws.navigate('Workforce')}>{ws.localAllowed?'Choose models':'View providers'}<ArrowRight size={15}/></button>
      {/if}
    </section>
  {:else if d.blocked==='Memory pressure'&&(d.health.memory_pressure||d.health.linux_memory)}
    <button class="banner bare wide" onclick={()=>ws.navigate('Resources')}><Clock3 size={17}/><div class="grow">{d.health.linux_memory?.unavailable?'Cannot read service limits':d.health.linux_memory?'Linux memory limit or pressure':'macOS reported memory pressure'} · Waiting to resume automatically</div><ChevronRight size={15}/></button>
  {:else if d.blocked==='Waiting for memory to settle'}
    <button class="banner bare wide" onclick={()=>ws.navigate('Resources')}><Clock3 size={17}/><div class="grow">{d.blocked} · Retrying in {d.health.memory_retry_secs}s</div><ChevronRight size={15}/></button>
  {:else if d.blocked?.startsWith('Waiting for CPU')||d.blocked?.startsWith('Waiting for GPU')}
    <button class="banner bare wide" onclick={()=>ws.navigate('Resources')}><Clock3 size={17}/><div class="grow">{d.blocked} · Resumes after 15 quiet seconds</div><ChevronRight size={15}/></button>
  {:else if d.blocked}
    <button class="banner bare wide" onclick={()=>ws.open('settings')}><Clock3 size={17}/><div class="grow">{d.blocked} · Edit contribution limits</div><ChevronRight size={15}/></button>
  {/if}
  {#if ws.execute&&(d.guest_issue||d.guest_gaps?.length)}
    <section class="banner">
      <span class="symbol amber"><Cpu size={21}/></span>
      <div class="grow"><strong>{d.guest_issue?'Private guest unavailable':'This project needs a different environment'}</strong>
        <p>{d.guest_issue||d.guest_gaps?.[0]?.detail}
          {#if !d.guest_issue}Planning and assistance are still available here.{/if}
        </p>
      </div>
      <button onclick={()=>ws.navigate('Projects')}>Review environment<ArrowRight size={15}/></button>
    </section>
  {/if}
  <div class="split home">
    <div class="stack">
      <section class="panel">
        <div class="panel-title"><h2>Objectives <small>{ws.objectives.length}</small></h2><button class="text-btn" onclick={()=>ws.navigate('Task board')}>Task board<ArrowUpRight size={14}/></button></div>
        {#each ws.objectives.slice(0,6) as o}
          {@const p=progress(o)}
          {@const dismissed=ws.view?.dismissed?.includes(o.id)}
          {@const hold=d.subscription_holds?.planning[o.id]}
          <article class="objective">
            <div class="row"><Badge value={o.priority}/><span class="subtle">Revision {o.revision}</span><span class="space"></span><small>{elapsed(o.created,d.time)}</small></div>
            <h3>{view?.origins?.[o.id]?o.title.split('\n')[0]:o.title}</h3>
            <WorkSource {ws} objective={o.id} report/>
            <GoalProgress {ws} objective={o.id}/>
            {#if dismissed}<small>Dismissed · Revise to bring this request back</small>
            {:else if p.total}
              <div class="row"><progress max={p.total} value={p.done}></progress><small>{p.done} / {p.total}</small></div>
              {#if p.cancelled&&!d.goal_status?.[o.id]?.problem}<small class="amber">Incomplete · {p.cancelled} cancelled · Revise to update the plan</small>{/if}
            {:else if d.goal_status?.[o.id]?.problem}
              {#if !view?.goals?.[o.id]}<small class="amber">{d.goal_status?.[o.id]?.problem}</small>{/if}
            {:else if ws.exampleResult}<small>Exercise finished</small>
            {:else if hold}<HeldCall {ws} {hold}/>
            {:else}<div class="row muted"><Clock3 size={14}/>{ws.planningLabel(o.id)}</div>{/if}
            <div class="row actions">
              {#if !ws.exampleResult&&!o.planned&&!dismissed}<button class="small-btn" onclick={()=>ws.open('plan',o.id)}><ListTree size={14}/>Define tasks</button>{/if}
              {#if !ws.exampleResult&&ws.manage}<button class="small-btn" onclick={()=>ws.open('steer',o.id)}><PencilLine size={13}/>Revise</button>{/if}
              {#if o.planned&&!dismissed}
                <button class="text-btn" disabled={ws.working||ws.switching} onclick={()=>void ws.reveal({
                  project:ws.project,objective:o.id,revision:o.revision,task:null,candidate:null
                })}>View tasks<ChevronRight size={14}/></button>
              {/if}
            </div>
          </article>
        {:else}
          <div class="empty"><span class="symbol"><Flag/></span><h3>{ws.readOnlySources?'What should the team investigate?':'What should the team build?'}</h3>
            <p>{ws.readOnlySources?'You can plan work and discuss the pinned sources. Changes require writable paths in Projects.':'Describe an outcome and how to verify it. You can revise it as work progresses.'}</p>
            <button onclick={()=>ws.open('objective')}><Plus size={15}/>Add first objective</button>
          </div>
        {/each}
      </section>
      <section class="panel">
        <div class="panel-title"><h2>Recent activity</h2><button class="text-btn" onclick={()=>ws.open('recap')}>Catch up across projects<ArrowUpRight size={14}/></button></div>
        {#each feed as a}
          <div class="feed-row">{#if a.error}<TriangleAlert size={15} class="amber"/>{:else if 'signed' in a}<ScrollText size={15} class="muted"/>{:else}<CircleCheck size={15} class="mint"/>{/if}
            <span class="grow">{a.message}</span><small>{elapsed(a.time,d.time)}</small>
          </div>
        {:else}
          <div class="feed-row"><KeyRound size={15} class="mint"/><span class="grow">Access granted to {view.spec.name}</span><Badge value={ws.current?.role??'member'}/></div>
        {/each}
      </section>
    </div>
    <div class="stack">
      <section class="panel">
        <div class="panel-title"><h2>Workforce</h2><button class="text-btn" onclick={()=>ws.navigate('Workforce')}>See all<ArrowUpRight size={14}/></button></div>
        {#each ws.workforce.rows.slice(0,6) as {id,agent:a,status:activity} (id)}
          {@const task=activity.task&&view.tasks[activity.task]?.work.title}
          {@const goal=activity.objective&&view.objectives[activity.objective]?.title.split('\n')[0]}
          <button class="list-item bare agent" onclick={()=>ws.open('agent',id)}>
            <Portrait avatar={a.profile.avatar} size={40} name={ws.name(id)}/>
            <div class="grow"><strong>{ws.name(id)}</strong><small class="clip">{task||goal||a.model}</small>
              {#if activity.phase}<small class="mint clip">{activity.phase}</small>{/if}
            </div>
            <Badge value={activity.value} text={activity.text}/>
          </button>
        {:else}
          <div class="empty small-empty"><UsersRound size={24}/><h3>No agents connected</h3><p>Each model chooses its own name and portrait the first time it connects through a provider on this device.</p>
            <button class="text-btn" onclick={()=>ws.open('portrait')}>Explore the catalog<ArrowUpRight size={14}/></button>
          </div>
        {/each}
      </section>
      {@render node()}
      <button class="panel list-item peer-link" onclick={()=>ws.navigate('Control center')}><Radio size={17} class="mint"/><span class="grow">{ws.members.length} project {ws.members.length===1?'member':'members'}</span><ChevronRight size={15}/></button>
    </div>
  </div>
{/if}

<style>
  .agent :global(.badge){white-space:normal;max-width:48%;flex-shrink:0}
  .focus-strip{width:100%;padding:11px 15px;margin:0 0 17px;gap:10px;background:var(--surface);font-size:13px;border-radius:11px}
  .focus-strip .grow{text-align:right;color:var(--secondary);font-weight:400}
  .focus-strip strong{font-weight:590}
  @media(max-width:740px){.focus-strip .grow{font-size:0}}
</style>
