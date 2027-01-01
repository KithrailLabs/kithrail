<script lang="ts">
  import Recovery from './Recovery.svelte';
  import Rewards from './Rewards.svelte';
  import DeviceDetails from './DeviceDetails.svelte';
  import PhysicalLimits from './PhysicalLimits.svelte';
  import FarmControls from './FarmControls.svelte';
  import Supervision from './Supervision.svelte';
  import PublicPickup from './PublicPickup.svelte';
  import Volunteer from './Volunteer.svelte';
  import Replication from './Replication.svelte';
  import ReviewGroups from './ReviewGroups.svelte';
  import AccountUsage from './AccountUsage.svelte';
  import ReviewMeasurement from './ReviewMeasurement.svelte';
  import EditMeasurement from './EditMeasurement.svelte';
  import BenchmarkEvidence from './BenchmarkEvidence.svelte';
  import { Laptop, CircleStop, Pause, Play, UserRoundPlus, KeyRound, Network, Cpu, Activity, HardDrive,
    Radio, ShieldCheck, RefreshCw, Gauge, ArrowRight, Fingerprint, Link2, Clock3, LockKeyhole, CircleAlert } from '@lucide/svelte';
  import {agentProviders, elapsed, idleDuration, short, label, number, size, ratio, rate, phaseDetails} from './client';
  import type {Desk} from './workspace.svelte';
  import {projectContact} from './workforce';
  import Badge from './Badge.svelte';
  let {ws}:Desk=$props();
  let d=$derived(ws.data!);
  let h=$derived(d.health);
  let policy=$derived(d.policy);
  let view=$derived(ws.view);
  let m=$derived(d.metrics);
  let limits=$derived(d.contribution);
  const mib=1048576;
  let linux=$derived(h.linux_memory);
  let localModels=$derived(d.bindings.filter(b=>b.provider==='local'&&b.projects.includes(ws.project)));
  let calls=$derived([...(d.model_usage??[])].sort((a,b)=>b.updated-a.updated));
  let tokens=$derived(calls.reduce((n,c)=>n+c.input+c.output,0));
  let unknown=$derived(calls.reduce((n,c)=>n+c.unreported,0));
  let reports=$derived(d.model_trials?.reports.length??0);
  let local=$derived(ws.execute&&view?.spec.allowed_providers.includes('local'));
  let held=$derived(Object.keys(d.local_team?.held??{}).length);
  let gapModels=$derived(d.recommendations.filter(model=>
    !d.local_team?.held?.[model.name]&&d.local_team?.picks.some(p=>p.model===model.name)));
</script>
{#if ws.page==='Intelligence'}
  <div class="metrics">
    {#each [['First-pass acceptance',rate(m.first_pass,m.accepted)],['Escaped defects',number(m.regressions)],['Reviewer accuracy',rate(m.accurate_reviews,m.review_count)],['Author tokens per acceptance',m.accepted?number(Math.round(m.tokens/m.accepted)):'—']] as [title,value]}
      <div class="stat panel"><b>{title}</b><strong>{value}</strong></div>
    {/each}
  </div>
  <div class="split">
    <div class="stack">
      <section class="panel">
        <div class="panel-title"><h2>Agent performance</h2><Gauge size={18} class="muted"/></div>
        {#each ws.agents as [id,a]}
          {@const stats=d.experience[id]?.personal}
          <button class="list-item bare" onclick={()=>ws.open('agent',id)}>
            <div class="grow"><strong>{ws.name(id)}</strong><small>{a.family} · {a.model}</small>
              {#if stats?.confirmed_rejections}<small>Confirmed by independent rerun · {number(stats.confirmed_rejections)}</small>{/if}
              {#if stats?.defect_reviews}<small class:amber={stats.false_approvals>0}>Defective changes approved · {number(stats.false_approvals)} of {number(stats.defect_reviews)}</small>{/if}
            </div>
            <span>{stats.accepted} / {stats.attempts} accepted</span><Badge value="score" text={rate(stats.accepted,stats.attempts)} dot={false}/>
          </button>
        {:else}<p>Recorded attempts, reviews and later defects inform future assignments.</p>{/each}
      </section>
      <section class="panel">
        <div class="panel-title"><h2>Eligible local bids</h2><Activity size={17} class="muted"/></div>
        {#each d.bids as bid}
          <button class="list-item bare" onclick={()=>ws.open('task',bid.task)}>
            <div class="grow"><strong>{view?.tasks[bid.task]?.work.title}</strong>
              <small>{ws.name(bid.agent)} · {Math.round(bid.probability/100)}% estimated success · {number(bid.estimated_tokens)} tokens · {bid.estimated_seconds}s</small>
              <small>{Math.round(bid.first_pass/100)}% estimated first pass · {bid.review_effort<2500?'Low':bid.review_effort<5000?'Moderate':'High'} review effort · {bid.funding.route==='local'?'Local model':bid.funding.route==='metered'?'Capped metered use':'Included allowance'}{bid.funding.scarcity>=6000?' · Conserving calls':''}{bid.continuing?' · Returning author':''}</small>
              {#if bid.edit_evidence}
                <small>Rust {bid.edit_evidence.correction?'corrections':'first edits'} · {bid.edit_evidence.exact} of 3 exact matches in local tests</small>
              {/if}
              {#if bid.review_path}
                {@const path=bid.review_path}
                <small class:amber={path.eligible<path.required||!path.validator||!path.families}>
                  Estimated review pool after assignment · {path.eligible} {path.groups?'operator groups':'registered reviewers'} · {path.required} needed
                  {#if !path.validator} · No eligible validator{/if}
                  {#if !path.families} · A second model family is needed{/if}
                  {#if path.adjusted} · Lower priority to keep enough reviewers{/if}
                </small>
              {/if}
            </div>
            <Badge value={bid.exploring?'exploring':'score'} text={bid.exploring?'Exploration':(bid.score/10000).toFixed(1)+' pts'}/>
          </button>
        {:else}<p>{d.blocked||'No eligible unclaimed tasks for this node.'}</p>{/each}
        {#if Object.keys(d.waiting).length}
          <h4>Why work is waiting here</h4>
          {#each Object.entries(d.waiting).slice(0,6) as [task,reasons]}
            <button class="list-item bare" onclick={()=>ws.open('task',task)}>
              <div class="grow"><strong>{view?.tasks[task]?.work.title}</strong>
                {#each reasons as reason}<small>{reason}</small>{/each}
              </div>
            </button>
          {/each}
        {/if}
        <div class="foot">Bids weigh past results, time, review effort, resources and remaining allowance. Up to 10% of routine assignments can explore less familiar workers.</div>
      </section>
    </div>
    <div class="stack">
      <section class="panel">
        <div class="panel-title"><h2>Model usage on this node</h2><Cpu size={17} class="muted"/></div>
        <p>{number(tokens)} reported tokens across {number(calls.reduce((s,c)=>s+c.calls,0))} calls for this project.</p>
        {#if unknown}<small>{number(unknown)} {unknown===1?'call has':'calls have'} no token count. Billing is tracked separately.</small>{/if}
        {#if calls.some(c=>c.outcomes)}
          <small>Rates include failed and interrupted calls in each activity. They compare this project’s history on this device. Subscription limits apply separately.</small>
        {/if}
        {#each calls as call}
          {@const outcome=call.outcomes}
          {@const writing=outcome?.kind==='implementation'}
          <details class="call">
            <summary><strong>{call.activity} · {ws.name(call.agent)}</strong><small>{number(call.calls)} {call.calls===1?'call':'calls'} · {number(call.input+call.output)} tokens</small>
              {#if outcome && outcome.per_100_calls!==null}
                <small class="mint">{outcome.per_100_calls.toLocaleString(undefined,{maximumFractionDigits:1})} {writing?'acceptances':'correct reviews'} per 100 calls</small>
              {/if}
            </summary>
            <p>{call.provider} · {call.model}</p>
            {#if outcome}
              <dl>
                <dt>{writing?'Accepted / assessed attempts':'Correct / assessed reviews'}</dt>
                <dd>{number(outcome.successful)} / {number(outcome.assessed)}</dd>
                {#if outcome.tokens_per_success!==null}
                  <dt>{writing?'Tokens per acceptance':'Tokens per correct review'}</dt>
                  <dd>{number(Math.round(outcome.tokens_per_success))}</dd>
                {/if}
              </dl>
              {#if !outcome.assessed}<small>Waiting for an assessed result.</small>
              {:else if outcome.per_100_calls===null}<small>The local call history is incomplete. Rates are unavailable.</small>
              {:else if call.unreported}<small>Some calls lack token counts. Tokens per result are unavailable.</small>{/if}
              <small>{writing?'Reopening a change removes its acceptance.':'Only assessed model judgments count here. Failed checks that stopped a review before inference earn separate credit.'}</small>
            {/if}
            <dl><dt>Input / output</dt><dd>{number(call.input)} / {number(call.output)}</dd>
              <dt>Failed / interrupted</dt><dd>{number(call.failures)} / {number(call.interruptions)}</dd>
              <dt>Time in calls</dt><dd>{(call.millis/1000).toFixed(1)}s</dd>
              {#if call.peak_mib}<dt>Peak reported memory</dt><dd>{size(call.peak_mib*mib)}</dd>{/if}
              <dt>Last call</dt><dd>{elapsed(call.updated,d.time)}</dd></dl>
          </details>
        {/each}
      </section>
      {#if localModels.length}
        <section class="panel">
          <div class="panel-title"><h2>Local benchmarks</h2><Gauge size={17} class="muted"/></div>
          <p>Four fixed questions check classification, reasoning, code and tool selection without project data. Results stay on this computer.</p>
          {#each localModels as model}
            {@const report=model.benchmark}
            {@const reviewer=model.skills.includes('review')&&policy?.grants[d.device.id]?.trusted}
            {@const editJob=d.jobs.find(job=>job.agent===model.agent&&job.operation?.kind==='benchmark_edits')}
            {@const trial=d.jobs.find(job=>job.agent===model.agent&&job.operation?.kind==='benchmark'&&job.operation.review)}
            {@const unavailable=ws.working||d.jobs.length>0||!!d.blocked||!!model.accelerator_hold||model.disabled||view?.paused||!d.enrolled}
            {@const busy=d.jobs.some(job=>job.agent===model.agent&&job.label==='Benchmarking local model')}
            <div class="item">
              <div class="line"><strong>{d.ollama?.[model.model]??model.model}</strong><small>{model.gpu?d.local_backend.toUpperCase():'CPU'}</small></div>
              {#if d.model_licenses?.blocked[model.model]}<p class="amber">{d.model_licenses.blocked[model.model]}</p>{/if}
              {#if model.accelerator_hold}<p class="amber">{model.accelerator_hold}. CPU models remain eligible.</p>{/if}
              {#if report}
                <small>{elapsed(report.at,d.time)} · {report.passed.length} / {report.passed.length+report.failed.length} responses correct</small>
                <dl>
                  <dt>Model load</dt><dd>{(report.load_ms/1000).toFixed(1)} s</dd>
                  <dt>Generation</dt><dd>{report.millis?(report.generated*1000/report.millis).toFixed(1)+' tokens/s':'—'}</dd>
                  <dt>Peak process memory</dt><dd>{size(report.peak_mib*mib)}</dd>
                </dl>
                {#if report.failed.length}<p class="amber">Missed · {report.failed.map(label).join(' · ')}</p>{/if}
                {#if report.conditions}<BenchmarkEvidence conditions={report.conditions}/>{/if}
              {/if}
              <button class="text-btn" disabled={unavailable||!!d.model_licenses?.blocked[model.model]}
                onclick={()=>ws.act('benchmark_model',{project:ws.project,binding:model.id},'Started local benchmark')}>
                <Play size={13}/>{busy?'Running benchmark…':report?'Run again':'Run benchmark'}
              </button>
              {#if model.edit_benchmark}
                <EditMeasurement report={model.edit_benchmark} time={d.time}/>
              {/if}
              {#if model.skills.includes('implement')}
                <small>Try three Rust edits and three corrections using synthetic examples. Takes several minutes. No project files are used.</small>
                <button class="text-btn" disabled={unavailable||!!d.model_licenses?.blocked[model.model]}
                  onclick={()=>ws.act('benchmark_edits',{project:ws.project,binding:model.id},'Started local Rust edit test')}>
                  <Play size={13}/>{editJob?(editJob.progress?.step||'Testing Rust edits…'):model.edit_benchmark?'Retest Rust edits':'Test Rust edits'}
                </button>
              {/if}
              {#if model.review_benchmark}
                <ReviewMeasurement report={model.review_benchmark} time={d.time}/>
              {/if}
              {#if reviewer}
                <small>Seven sample changes test the reviewer for missed defects. Takes several minutes. No project votes are cast.</small>
                <button class="text-btn" disabled={unavailable}
                  onclick={()=>ws.act('benchmark_model',{project:ws.project,binding:model.id,review:true},'Started review accuracy test')}>
                  <Play size={13}/>{trial?(trial.progress?.step||'Testing reviewer…'):model.review_benchmark?'Retest reviewer':'Test review accuracy'}
                </button>
              {/if}
            </div>
          {/each}
          {#if d.blocked}<small>{d.blocked}</small>
          {:else if d.jobs.length}<small>Benchmarks use an idle node and follow contribution limits.</small>{/if}
        </section>
      {/if}
      <section class="panel" aria-label="Capability gaps">
        <h2>Capability gaps</h2>
        {#if d.model_trials}
          <div class="line"><small>{reports} signed project {reports===1?'comparison':'comparisons'}</small>
            <button class="text-btn" onclick={()=>ws.open('trials','reports')}>Model reports <ArrowRight size={15}/></button></div>
          {#if local}<button class="wide" onclick={()=>ws.open('setup','team')}>Find models for my team <ArrowRight size={15}/></button>{/if}
        {/if}
        {#if view}
          <small>Includes authorized local roles with available budget and eligible roles on recently synced trusted peers. Changes still need independent reviewers.</small>
          <div class="tags">{#each d.missing as skill}<Badge value={skill}/>{:else}<Badge value="enabled" text="All listed roles represented"/>{/each}</div>
          {#if held}
            <small class="amber">{held} {held===1?'model is':'models are'} on hold for automatic selection. Check model reports and private review tests.</small>
          {/if}
          {#if d.missing.length && !gapModels.length && d.local_team?.problem}
            <small>{d.local_team.problem}</small>
          {/if}
        {:else}
          <small>Choose a project to see eligible capabilities and models.</small>
        {/if}
        {#each gapModels as item}
          <div class="item"><strong>{d.ollama?.[item.name]??item.name}</strong><p>{item.license} · {size(item.ram_mib*mib)} RAM floor</p>
            {#if view&&ws.execute}<button class="text-btn" onclick={()=>ws.open('setup',item.name)}>Review model setup<ArrowRight size={15}/></button>{/if}
          </div>
        {/each}
      </section>
      <section class="panel">
        <h2>Project outcomes</h2>
        <dl><dt>Objectives achieved</dt><dd>{m.objectives}</dd><dt>Duplicate efforts</dt><dd>{m.duplicate_attempts}</dd>
          <dt>Confirmed test rejections</dt><dd>{number(m.confirmed_rejections??0)}</dd>
          <dt>Recovered tasks</dt><dd>{m.recovered}</dd><dt>Work time</dt><dd>{number(Math.round(m.duration_ms/1000))}s</dd>
          <dt>Materialized inputs</dt><dd>{size(m.disk_mib*mib)}</dd><dt>Task tokens</dt><dd>{number(m.tokens)}</dd></dl>
        <div class="foot">Task tokens cover author attempts across the project, including corrections. Planning and review calls appear separately in each device’s usage.</div>
      </section>
    </div>
  </div>
{:else if ws.page==='Resources'}
  <div class="metrics">
    {#each [['CPU',h.cpu_pct+'%',h.cores+' cores'],['Memory',size(h.free_mib*mib),h.memory_pressure?'System pressure warning':'available of '+size(h.total_mib*mib)],['Local storage',size(d.disk_bytes),'profile database and logs'],['Active jobs',d.jobs.length+' / '+limits.slots,'local concurrency']] as [title,value,info]}
      <div class="panel stat"><b>{title}</b><strong>{value}</strong><small>{info}</small></div>
    {/each}
  </div>
  <div class="split">
    <div class="stack">
      <section class="panel">
        <div class="panel-title"><h2>Local models</h2><Cpu class="lilac" size={18}/></div>
        {#if d.model_trials&&view}
          <p>Match this computer to the work on {view.spec.name}. Compare new weights against the models already here.</p>
          <div class="row" style="flex-wrap:wrap">
            {#if local}<button class="primary" onclick={()=>ws.open('setup','team')}>Find models for my team<ArrowRight size={15}/></button>{/if}
            <button onclick={()=>ws.open('trials',local?'':'reports')}>{local?'Local model discovery':'Model reports'}</button>
            {#if d.model_trials.retest?.models.length || d.model_trials.retest?.last}
              <button onclick={()=>ws.open('trials','retest')}>Test an installed model</button>
            {/if}
          </div>
          {#if d.model_trials.retest?.last}
            {@const localTest=d.model_trials.retest.last}
            <div class="item">
              <div class="line"><strong>Private test · {localTest.stage}</strong>
                <button class="text-btn" onclick={()=>ws.open('trials','retest')}>Details <ArrowRight size={14}/></button>
              </div>
              <small>{localTest.model} · {localTest.stage==='pending' ? d.model_trials.retest.blocked??d.model_trials.retest.waiting_for??'Waiting for the next idle scan' : localTest.message}</small>
            </div>
          {/if}
          <div class="item">
            <div class="line"><strong>Automatic trials</strong>
              <Badge value={!d.model_trials.policy?'off':d.model_trials.blocked?'paused':'enabled'} text={!d.model_trials.policy?'Off':d.model_trials.blocked?'On hold':'Enabled'}/>
            </div>
            <small>{d.model_trials.blocked??(d.model_trials.policy?d.model_trials.history.message||'Waiting for idle capacity':'Choose download limits and approved publishers to begin.')}</small>
            <div class="line">
              <button class="text-btn" onclick={()=>ws.open('trials','history')}>{d.model_trials.history.kept.length} kept · {size(d.model_trials.history.reserved_bytes)} reserved</button>
              <button class="text-btn" onclick={()=>ws.open('trials','reports')}>{reports} project {reports===1?'report':'reports'} <ArrowRight size={14}/></button>
            </div>
          </div>
        {:else}
          <p>Connect a project to get a local team recommendation or import models from your Ollama library.</p>
        {/if}
        <div class="row" style="flex-wrap:wrap"><button onclick={()=>ws.open('ollama')}>Import from Ollama<ArrowRight size={15}/></button>
          <button class="text-btn" onclick={()=>ws.open('licenses')}>Model licenses</button>
          {#if Object.keys(d.ollama??{}).length}<small>{Object.keys(d.ollama??{}).length} imported here</small>{/if}
        </div>
      </section>
      <section class="panel">
        <div class="panel-title"><h2>Local activity</h2><Badge value={d.blocked||d.guest_issue?'paused':'enabled'} text={d.blocked||(d.guest_issue?'Guest unavailable':'Ready')}/></div>
        {#if d.guest_issue}
          <p class="amber">{d.guest_issue}</p>
          <button class="wide" onclick={()=>ws.open('settings','guest')}>Review guest limits</button>
        {:else if d.guest_gaps?.length&&view}
          <p class="amber">{view.spec.name} · {d.guest_gaps[0].detail}</p>
          <button class="wide" onclick={()=>ws.navigate('Projects')}>Review environment</button>
        {/if}
        {#if d.automatic_guest_blocked==='Waiting for inactivity'}
          <div class="hint"><Clock3 size={17}/>
            <span>{#if h.idle_secs===null}
              No idle reading. Local generation and automatic VM work will wait. {#if h.os==='linux'}On a dedicated server, review headless mode in Control center.{/if}
            {:else}
              Local generation and automatic VM work can resume after {idleDuration(Math.max(0,limits.idle_seconds-h.idle_secs))} more without input.
            {/if}</span>
          </div>
        {/if}
        {#if h.memory_pressure}
          <div class="hint amber">
            {#if linux?.unavailable}Linux could not read the service memory limits. Check access to the cgroup hierarchy.
            {:else if linux?.remaining_mib===0}The Linux service has used its available memory. Other processes may share the same limit.
            {:else if linux}Linux reports that tasks are stalled waiting for memory.
            {:else}macOS reported memory pressure. The available estimate includes memory the system may need to reclaim.{/if}
            Kithrail waits for at least 15 quiet seconds before resuming.
          </div>
        {:else if d.blocked==='Memory pressure'&&linux?.remaining_mib!=null&&linux.remaining_mib<linux.host_free_mib}
          <div class="hint amber">The service has {size(linux.remaining_mib*mib)} available. Your reserve is {size(limits.min_free_mib*mib)}. Work resumes after the service has enough memory.</div>
        {:else if d.blocked==='Waiting for memory to settle'}
          <div class="hint amber">Memory is back within your limits. Retrying in {h.memory_retry_secs}s if it stays there. Repeated warnings extend this wait to protect other apps.</div>
        {/if}
        {#each d.jobs as job}
          <div class="list-item"><Activity size={17} class="mint"/><span class="grow"><strong>{job.label}</strong>
            <small>{d.projects.find(p=>p.id===job.project)?.name} · {job.agent?ws.name(job.agent):'Node runtime'}</small>
            {#if job.reserved}
              <small>Reserved for this job · {size(job.reserved.memory_mib*mib)} memory{job.reserved.disk_mib?' · '+size(job.reserved.disk_mib*mib)+' disk':''}</small>
            {/if}
            {#if job.progress}
              {#if job.progress.step}<small class="lilac">{job.progress.step}</small>{/if}
              {#if job.progress.transfer}
                {@const vm=job.progress.transfer}
                <small class:amber={vm.limit>0&&vm.used>=vm.limit*0.95}>VM transfers · {size(vm.used)} of {size(vm.limit)}{vm.source_files?' · '+number(vm.source_files)+' source files':''}</small>
              {/if}
              {#if job.progress.phase}<small class="mint">{phaseDetails(job.progress)}</small>{/if}
              <small>{#if job.progress.turns}Call {job.progress.turns} · {/if}{number(job.progress.usage.input+job.progress.usage.output)} tokens reported{job.progress.usage.tools?' · '+job.progress.usage.tools+' tool calls':''}</small>
            {/if}</span><small>{elapsed(job.started,d.time)}</small>
          </div>
        {:else}<p>No jobs are running on this computer.</p>{/each}
        <dl><dt>Encrypted cache</dt><dd>{size(d.artifact_bytes)} / {size(d.cache_mib*mib)}</dd>
          {#if d.package_bytes}<dt>Of which Rust dependencies</dt><dd>{size(d.package_bytes)}</dd>{/if}
          <dt>Artifact transfer per sync</dt><dd>{size(d.sync_mib*mib)}</dd></dl>
        {#if d.vm}
          <dl><dt>Guest compatibility</dt><dd>{d.vm.compatible?'Compatible':'Unavailable'}</dd><dt>Guest limit</dt><dd>{d.vm.limits.cores} cores · {size(d.vm.limits.memory_mib*mib)}</dd>
            <dt>Writable disk</dt><dd>{size(d.vm.limits.disk_mib*mib)}</dd><dt>Disk available</dt><dd>{d.vm.free_mib===null?'—':size(d.vm.free_mib*mib)}</dd>
            <dt>Time limit</dt><dd>{d.vm.limits.seconds}s</dd>
          </dl>
        {:else}<div class="foot"><LockKeyhole size={15}/>No guest configured. Agent work requires an isolated environment.</div>{/if}
      </section>
      <section class="panel">
        <div class="panel-title"><h2>Account allowances</h2><ShieldCheck size={17} class="muted"/></div>
        {#each Object.entries(d.accounts) as [name,a]}
          {@const models=d.bindings.filter(b=>b.account===name&&!b.disabled).length}
          {@const usage=d.account_usage?.[name]}
          {@const pending=Object.values(a.outstanding)}
          {@const held=pending.reduce((n,item)=>n+item.units,0)}
          <div class="item"><div class="line"><strong>{name}</strong><Badge value={a.estimated?'estimate':'confirmed'}/></div>
            <small>{models===1?'1 model':number(models)+' models'} · One shared allowance</small>
            {#if usage}<AccountUsage {usage}/>{/if}
            <div class="line"><span>Device call limit</span><b>{number(a.spent+held)} / {number(a.capacity)}</b></div>
            <progress aria-label="Device calls used or held" max={a.capacity||1} value={a.spent+held}></progress>
            {#if held}<small>{number(a.spent)} settled · {number(held)} held</small>{/if}
            {#if a.batch}<small>Metered statement · {a.batch.completed} of {a.batch.limit.calls} replies</small>{/if}
            <dl><dt>Reserved target</dt><dd>{a.reserve_percent}%</dd><dt>Emergency</dt><dd>{a.emergency_percent}%</dd>
              <dt>Open reservations</dt><dd>{pending.length}</dd>
              <dt>Local window ends</dt><dd>{a.reset?new Date(a.reset*1000).toLocaleString():'Unknown'}</dd>
              <dt>Cost / limit</dt><dd>${(a.billed_micros/1e6).toFixed(2)} / ${(a.cap_micros/1e6).toFixed(2)}</dd></dl>
            <button class="text-btn" onclick={()=>ws.open('account',name)}>Account history<ArrowRight size={15}/></button>
          </div>
        {:else}<p>No account allowances configured. Additional spending is disabled by default.</p>{/each}
        {#each Object.entries(d.account_usage??{}).filter(([name])=>!(name in d.accounts)) as [name,usage]}
          <div class="item">
            <div class="line"><strong>{name}</strong><Badge value="disabled" text="No allowance"/></div>
            <small>Saved introductions · No project work authorized</small>
            <AccountUsage {usage}/>
            <button class="text-btn" onclick={()=>ws.open('account',name)}>Account history<ArrowRight size={15}/></button>
          </div>
        {/each}
      </section>
    </div>
    <div class="stack">
      <section class="panel">
        <div class="panel-title"><h2>Hardware</h2><Cpu size={18} class="muted"/></div>
        {#if d.machine}<DeviceDetails {ws}/>{/if}
        <dl><dt>System</dt><dd>{h.os||'Detecting'} · {h.arch}</dd><dt>Graphics</dt><dd>{h.gpu.join(', ')||'Not reported'}</dd>
          {#if linux}
            <dt>Host memory free</dt><dd>{size(linux.host_free_mib*mib)} of {size(linux.host_total_mib*mib)}</dd>
            {#if linux.unavailable}
              <dt>Service limits</dt><dd class="amber">Unavailable</dd>
            {:else if linux.limit_mib!=null&&linux.remaining_mib!=null}
              <dt>Linux service limit</dt><dd>{size(linux.limit_mib*mib)}</dd>
              <dt>Service memory free</dt><dd>{size(linux.remaining_mib*mib)}</dd>
            {/if}
            {#if linux.some_bp!=null||linux.full_bp!=null}
              <dt>Memory stalls · 10s</dt><dd>
                {#if linux.some_bp!=null}<span>Some tasks {(linux.some_bp/100).toFixed(2)}%</span>{/if}
                {#if linux.full_bp!=null}<span>All tasks {(linux.full_bp/100).toFixed(2)}%</span>{/if}
              </dd>
            {/if}
          {/if}
          <dt>GPU use</dt><dd>{h.gpu_incomplete?'Incomplete reading':h.gpu_pct===null?'—':h.gpu_pct+'%'}</dd>
          <dt>Weight licenses</dt><dd>{d.model_licenses?.node.join(', ')||'None'}</dd>
          <dt>Power</dt><dd>{h.on_ac===null?'Unknown':h.on_ac?'AC':'Battery'}</dd>
          <dt>Thermal state</dt><dd>{h.hot?'Pressure':h.thermal_pending||!h.total_mib?'Waiting for a reading':h.temperature!==null?h.temperature+' °C':'No sensor reported'}</dd>
          <dt>Idle time</dt><dd>{h.idle_secs===null?'Unknown':h.idle_secs+'s'}</dd></dl>
      </section>
      <section class="panel">
        <div class="panel-title"><h2>Peer status</h2><Radio size={17} class="mint"/></div>
        {#if !d.network && !d.machine?.review_required}
          <p>Peer sync is off. You can keep working locally. Older and restored profiles can open offline.</p>
          <details>
            <summary>How to reconnect peers</summary>
            <p>When this node is idle, restart its service with the original network settings.
              For direct peer connections, run <code>kithraild shutdown</code> and then <code>kithraild serve</code> in the same profile.
              The dashboard remembers that choice. Provider access and downloads have separate controls.</p>
          </details>
        {/if}
        {#if view}<small>Selected project · {view.spec.name}</small>{/if}
        {#each ws.members as [id,grant]}
          {@const status=projectContact(d,id,ws.signal)}
          {@const link=d.links[ws.project+'/'+grant.device.endpoint]}
          {@const seconds=!ws.signal&&d.network&&link?.pulling_since?Math.max(0,d.time-link.pulling_since):0}
          {@const recoveries=link?.reconnects??0}
          <div class="list-item">
            <div class="grow"><strong>{ws.device(id)}</strong>
              <small>{id===d.device.id?'Local':ws.signal?'Status unavailable':status.sync?'Synced '+elapsed(status.sync,d.time):'No sync recorded for this project'}</small>
              {#if seconds>=2}
                <small>Checking this project for {idleDuration(seconds)}</small>
              {:else if link?.last_pull_ms!=null&&link.last_pull_ms>=2000}
                <small>Last project sync {link.error?'failed':'finished'} in {(link.last_pull_ms/1000).toFixed(1)}s</small>
              {/if}
              {#if recoveries}
                <small>Recovered {recoveries} interrupted {recoveries===1?'sync':'syncs'} for this project since startup</small>
              {/if}
            </div>
            <Badge value={seconds>=2?'syncing':status.contact}/>
          </div>
        {:else}<p>No paired devices.</p>{/each}
        {#each Object.values(d.links).filter(l=>l.deferred && l.project===ws.project) as l}
          {@const largest=l.largest_deferred??0}
          {@const minute=d.physical_limits?.limits.peer_mib_per_minute}
          {@const room=d.physical_limits?.payload_remaining}
          <p class="amber">{short(l.endpoint)} · {l.deferred} pending {l.deferred===1?'artifact':'artifacts'} ({size(l.deferred_bytes)}).
            {#if !d.sync_mib}
              Artifact transfers are paused on this computer.
            {:else if largest>d.sync_mib*mib}
              The largest needs at least {Math.ceil(largest/mib)} MiB per sync. Your limit is {d.sync_mib} MiB.
            {:else if largest>Math.max(0,d.cache_mib*mib-d.artifact_bytes)}
              The encrypted cache needs at least {Math.ceil((d.artifact_bytes+largest)/mib)} MiB of total capacity to receive the largest file.
            {:else if d.cache_disk_allowance!==undefined&&largest>d.cache_disk_allowance}
              Free space on the disk containing this profile. Transfers resume automatically when the disk reserve is safe.
            {:else if minute!=null&&largest>=minute*mib}
              The largest artifact and its request need at least {Math.floor(largest/mib)+1} MiB in a single minute.
              Sync records and other transfers can raise that minimum. This computer allows {minute} MiB across all peers.
              Review Device budgets in Control center.
            {:else if d.physical_limits?.payload_clock_hold}
              A recorded transfer is ahead of this computer’s clock. Check the system date and time.
            {:else if minute!=null&&room!=null&&largest>room}
              Waiting for space in this computer’s rolling peer allowance. {size(room)} remains for all peers.
              Kithrail retries automatically as earlier transfers leave the 60-second window.
            {:else}
              Kithrail will retry on the next sync. Check the sending peer’s limits if this continues.
            {/if}
          </p>
        {/each}
        {#each Object.values(d.links).filter(l=>l.project===ws.project&&l.error) as l}<p class="amber">{short(l.endpoint)} · {l.error}</p>{/each}
        {#if d.network&&view}<div class="foot"><button onclick={()=>ws.open('pair')}><Link2 size={15}/>Pair</button><button class="text-btn" onclick={()=>ws.open('ticket')}>Connection ticket</button></div>{/if}
      </section>
    </div>
  </div>
{:else}
  <div class="split">
    <div class="stack">
      <section class="panel">
        <div class="panel-title"><h2>Local contributions</h2><Badge value={d.volunteer?.active?'volunteering':limits.enabled?'enabled':'paused'}/></div>
        <p>{d.volunteer?.active?'Only the temporary offer below is enabled.':d.blocked||d.guest_issue||'Accepting eligible work.'} Closing the dashboard leaves permitted background jobs running.</p>
        <dl><dt>Active jobs · device</dt><dd>{d.jobs.length} / {limits.slots}</dd>
          {#if limits.provider_slots}
            {#each agentProviders as provider}
              {@const count=d.jobs.filter(j=>j.provider===provider).length}
              <dt>{label(provider)} agents</dt>
              <dd>{#if limits.provider_slots[provider]===0}New jobs paused{count?' · '+count+' finishing':''}{:else}{count} / {limits.provider_slots[provider]}{/if}</dd>
            {/each}
          {/if}
          <dt>Idle threshold</dt><dd>{limits.headless?'Headless':idleDuration(limits.idle_seconds)}</dd>
          <dt>Weight licenses</dt><dd>{d.model_licenses?.node.join(', ')||'None'}</dd>
          <dt>Power</dt><dd>{limits.allow_battery?'Battery allowed':'AC only'}</dd><dt>CPU / GPU threshold</dt><dd>{limits.max_cpu_percent}% / {limits.max_gpu_percent}%</dd>
          <dt>Free memory floor</dt><dd>{size(limits.min_free_mib*mib)}</dd><dt>Temperature threshold</dt><dd>{limits.max_celsius} °C</dd>
          <dt>Per attempt or review</dt><dd>{d.resource_limits.max_generations} turns</dd>
          <dt>Output per call</dt><dd>{d.resource_limits.max_tokens.toLocaleString()} tokens</dd>
          <dt>Artifacts per peer sync</dt><dd>{size(d.sync_mib*mib)}</dd>
        </dl>
        <div class="row" style="flex-wrap:wrap">
          {#if d.project_focus}<button onclick={()=>ws.open('allocation')}><Gauge size={15}/>Project focus</button>{/if}
          <button onclick={()=>ws.open('licenses')}><ShieldCheck size={15}/>Model licenses</button>
          <button class="danger" onclick={()=>ws.stop()}><CircleStop size={15}/>Stop local work</button>
          {#if !limits.enabled&&!d.volunteer?.active}<button onclick={()=>ws.open('settings')}><Play size={15}/>Review and enable</button>{/if}
        </div>
      </section>
      {#key ws.project}<Volunteer {ws}/>{/key}
      {#key d.device.id}<PublicPickup {ws}/>{/key}
      {#if d.rewards}<Rewards {ws}/>{/if}
      {#if d.physical_limits}{#key d.physical_limits.expected}<PhysicalLimits {ws}/>{/key}{/if}
      {#if d.farm&&(d.assigned||d.farm.grants.length||d.farm.holds.length||d.farm.clock_hold)}
        {#key ws.project+':'+d.spec_hash}<FarmControls {ws}/>{/key}
      {/if}
      {#key d.device.id+':'+ws.project+':'+(view?.epoch??0)}<Supervision {ws}/>{/key}
      {#if view&&policy}
        <section class="panel">
          <div class="panel-title"><h2>Project permissions</h2>{#if ws.owner}<button onclick={()=>ws.open('invite')}><UserRoundPlus size={15}/>Invite</button>{/if}</div>
          {#each ws.members as [id,g]}
            <div class="list-item"><KeyRound size={16}/><div class="grow"><strong>{ws.device(id)}</strong>
              <small>{g.trusted?'Trusted':'Untrusted'} · {id===policy.publisher?'Publisher':g.expires?'Until '+new Date(g.expires*1000).toLocaleDateString():'No expiry'}</small>
            </div><Badge value={g.role}/>
              {#if ws.owner&&id!==policy.owner&&id!==policy.publisher}<button class="small-btn" onclick={()=>ws.open('revoke',id)}>Revoke</button>{/if}
            </div>
          {/each}
          <div class="foot"><ShieldCheck size={16}/>Policy epoch {view.epoch} · {policy.allow_publish?'Publisher authorized':'Publication disabled'}</div>
          {#key ws.project+':'+view.epoch}<ReviewGroups {ws}/>{/key}
        </section>
      {/if}
    </div>
    <div class="stack">
      <section class="panel">
        <h2>Steering</h2>
        <p>Each peer applies the pause on sync. Until it receives the request it may continue working.</p>
        {#if view && ws.manage}
          {@const held=view.organization_paused?view.project_paused:view.paused}
          {#if view.organization_paused}<p>The owner has paused the whole organization. Your project setting will apply when it resumes.</p>{/if}
          <button class="wide" onclick={()=>ws.act('pause',{project:ws.project,paused:!held},held?view?.organization_paused?'Project pause cleared. Organization pause still applies.':'Project resumed':'Project paused')}>
            {#if held}<Play size={15}/>{view.organization_paused?'Clear project pause':'Resume project'}{:else}<Pause size={15}/>Pause project{/if}
          </button>
        {/if}
        {#if d.projects.some(p=>p.role==='owner')}
          <button class="wide" onclick={()=>ws.open('pause')}><Network size={15}/>All owned projects</button>
        {/if}
        {#if view}<button class="wide" onclick={()=>ws.act('refresh',{project:ws.project},'Cleared temporary retry delays')}><RefreshCw size={15}/>Retry deferred work</button>{/if}
      </section>
      {#if view && d.confirmations}<Replication {ws}/>{/if}
      <section class="panel"><h2>Attention queue</h2><p>{ws.questions.length} questions · {ws.permits.length} authorization requests</p>
        <button class="text-btn" onclick={()=>ws.open('attention')}>Open queue<ArrowRight size={15}/></button>
      </section>
      <section class="panel">
        <div class="panel-title"><h2>Backup and recovery</h2><LockKeyhole size={16}/></div>
        {#if d.restored_at}
          <p class="amber">Restored {new Date(d.restored_at*1000).toLocaleString()}. Recovery cleared local grants. Review account reservations and reauthorize the computers and providers you want to use here.</p>
        {/if}
        <Recovery {ws}/>
      </section>
      <section class="panel"><h2>Provider access</h2><p>Credentials stay in this device’s operating system credential store. Paid accounts and publication authority require separate local authorization.</p>
        {#if view&&ws.execute}<button class="wide" onclick={()=>ws.open('provider')}>Connect provider<Link2 size={15}/></button>{/if}
      </section>
    </div>
  </div>
{/if}

<style>
  .call {border-top:1px solid var(--border);padding:12px 0}
  .call summary {cursor:pointer;font-size:13px}
  .call summary small {display:block;margin:5px 0 0 14px}
</style>
