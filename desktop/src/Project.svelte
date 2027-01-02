<script lang="ts">
  import PublicationBadge from './PublicationBadge.svelte';
  import GuestCommand from './GuestCommand.svelte';
  import type { Desk } from './workspace.svelte';
  import { short, size, ratio, elapsed, modelAccessHold } from './client';
  import {FolderGit2, ArrowUpRight, GitBranch, FileCheck2, Box, UsersRound, PencilLine, Copy, Share2, Plus, FileText, KeyRound} from '@lucide/svelte';
  import Badge from './Badge.svelte';
  import ContinuousWork from './ContinuousWork.svelte';
  import Maintenance from './Maintenance.svelte';
  import Publication from './Publication.svelte';
  import ProviderTrial from './ProviderTrial.svelte';
  import GuestGaps from './GuestGaps.svelte';
  import {baselineHold, guestSetup} from './registry';
  let {ws}:Desk=$props();
  let d=$derived(ws.data!);
  let view=$derived(ws.view);
  let spec=$derived(view?.spec);
  let guest=$derived(guestSetup(d));
  const guestLabel={unconfigured:'Unconfigured',incompatible:'Incompatible',registry:'Rust dependencies required',ready:'Compatible'};
  const cargoLock=(path:string)=>path==='Cargo.lock'||path.endsWith('/Cargo.lock');
  // A Rust guest can run a standalone rustc test with only source files.
  // Directories may still contain a lockfile discovered during setup.
  let mayUseCargo=$derived.by(()=>{
    if(!spec||!d.enrolled)return false;
    const paths=spec.repos.flatMap(r=>r.inputs);
    return spec.dependencies?.some(cargoLock)||paths.some(cargoLock)||
      (!!spec.toolchains.rust&&paths.some(p=>!p.endsWith('.rs')));
  });
  let teamEnabled=$derived(d.bindings.some(b=>!b.disabled&&b.projects.includes(ws.project)));
  let exercise=$derived.by(()=>{
    if(!d.example||!view)return;
    if(ws.exampleResult)return view.candidates[ws.exampleResult];
    return Object.values(view.candidates).find(c=>
      d.preferred_candidates[c.task]===c.id&&d.gates[c.id]==='approved'
      &&!c.reopened&&!c.invalidated_by&&d.states[c.task]==='integration');
  });
  let baselineJob=$derived(d.jobs.find(j=>j.key===view?.project+'/baseline'));
  let testing=$derived(!!baselineJob);
  let write=$derived(ws.owner||d.policy?.publisher===d.device.id);
  let sealed=$derived(d.sealed_example||d.example);
</script>
{#if spec&&view}
  <div class="projects-grid">
    {#each d.projects as p}
      <button class="project-tile panel" class:current={ws.project===p.id} onclick={()=>ws.select(p.id,'Projects')}>
        <span class="line"><FolderGit2 size={20} class="lilac"/><Badge value={p.paused?'suspended':p.role} text={p.paused?'Paused':undefined}/></span>
        <h3>{p.name}</h3>
        <div class="line"><small>{p.done} / {p.tasks} tasks</small><small>{ratio(p.done,p.tasks)}%</small></div>
        <progress max={p.tasks||1} value={p.done}></progress>
      </button>
    {/each}
  </div>
  {#if d.example}
    <section class="panel">
      <div class="panel-title"><h2>Boarding rule exercise</h2><Badge value="enabled" text="Private example"/></div>
      {#if ws.exampleResult}
        <p>This exercise is finished. Each example accepts one fix. You can run the baseline again, save a copy of the bundle from the review or start another example.</p>
      {:else if exercise}
        <p>The proposal passed validation and independent review. Inspect the patch and save both revisions as a Git bundle to complete the exercise.</p>
      {:else}
        <p>Before the fix, the baseline fails on closed doors and full trains. The local team can propose a patch and rerun the 64 cases in private Linux guests. You can inspect the result in Reviews.</p>
      {/if}
      {#if spec.allowed_providers.some(id=>id!=='local')}
        <ProviderTrial {ws} candidate={exercise}/>
      {/if}
      <div class="foot">
        <small class="grow">The original snapshot stays unchanged.</small>
        {#if exercise}
          <button class="primary" onclick={()=>ws.open('review',exercise!.id)}>View result<ArrowUpRight size={14}/></button>
        {:else if teamEnabled}
          <button onclick={()=>ws.navigate('Task board')}>Follow the task<ArrowUpRight size={14}/></button>
        {:else if ws.execute&&spec.allowed_providers.length===1}
          <button class="primary" onclick={()=>ws.open('setup','team')}>Set up local team<ArrowUpRight size={14}/></button>
        {/if}
      </div>
    </section>
  {/if}
  <div class="split">
    <div class="stack">
      <section class="panel">
        <div class="panel-title">
          <h2>{spec.name||'Waiting for project data'}</h2>
          {#if write&&!sealed}<button class="small-btn" onclick={()=>ws.open('edit')}><PencilLine size={13}/>Edit spec</button>{/if}
        </div>
        <p class="prose">{spec.vision||'No vision recorded.'}</p>
        <button class="text-btn" onclick={()=>ws.copy(ws.project)}><Copy size={14}/>Project ID · {short(ws.project)}</button>
      </section>
      <section class="panel">
        <div class="panel-title"><h2>Repositories</h2><PublicationBadge publication={d.publication}/></div>
        {#if ws.readOnlySources}
          <div class="hint"><KeyRound size={16}/><div><strong>Read-only source access</strong>
            <p>Agents can inspect pinned inputs and run approved checks. {write&&!sealed?'To allow changes, open Edit spec and approve specific writable paths.':'Ask the project owner or publisher to approve writable paths before requesting changes.'}</p>
          </div></div>
        {/if}
        {#each spec.repos as repo}
          <article class="repo">
            <div class="row"><GitBranch size={17} class="lilac"/><strong>{repo.remote}</strong><button class="text-btn" title={repo.revision} onclick={()=>ws.copy(repo.revision)}>{repo.branch} · {short(repo.revision)}<Copy size={12}/></button></div>
            <dl>
              {#if !repo.writable.length}<dt>Access</dt><dd>Read-only</dd>{/if}
              {#each [['Inputs',repo.inputs],['Excluded',repo.excluded],['Writable',repo.writable],['Managed',repo.generated]] as [field,values]}
                {#if Array.isArray(values)&&values.length}<dt>{field}</dt><dd>{values.join(', ')}</dd>{/if}
              {/each}
            </dl>
          </article>
        {:else}
          <div class="empty small-empty"><FileText size={22}/><h3>Document workspace</h3><p>Use this project for specifications, analysis and decisions. Add pinned sources in the project spec for code tasks.</p></div>
        {/each}
        {#if spec.protected_paths?.length}
          <details class="item"><summary>Read-only exceptions · {spec.protected_paths.length}</summary>
            {#each spec.protected_paths as path}<p><code>{path}</code></p>{/each}
          </details>
        {/if}
        {#if spec.repos.length}
          {#if write && d.enrolled && !d.replicated_input && !spec.publish && !sealed && !d.publication?.local}
            <button class="text-btn" onclick={()=>ws.open('revisions')}><GitBranch size={15}/>Compare local commits</button>
          {/if}
          <div class="foot"><p class="grow">{view.snapshot?'Shared snapshot · '+size(view.snapshot.bytes):'No shared snapshot'}</p>
          {#if write&&!sealed&&d.enrolled&&!d.replicated_input}<button onclick={()=>ws.open('share')}><Share2 size={14}/>Share inputs</button>{/if}</div>
          {#if !sealed}<Publication {ws}/>{/if}
        {/if}
      </section>
      {#if !sealed && d.intake && spec.checks.length && spec.repos.some(r=>r.writable.length)}
        {#key [ws.project,d.spec_hash,d.intake.revision].join('/')}
          <ContinuousWork {ws}/>
        {/key}
      {/if}
      {#if !sealed && d.maintenance}
        {#key ws.project}<Maintenance {ws}/>{/key}
      {/if}
      <section class="panel">
        <div class="panel-title"><h2>Required checks</h2><FileCheck2 size={17} class="muted"/></div>
        {#each spec.checks as c}
          <div class="item">
            <div class="row"><strong>{c.name}</strong><Badge value={c.visual?'visual':'command'}/>{#if c.repo!==c.name}<small>{c.repo}</small>{/if}</div>
            <GuestCommand argv={c.argv} expected={c.expected_stdout} cue={c.capture_after_stdout}/>
          </div>
        {:else}<p>Kithrail verifies the proposal scope. Repository publication requires mandatory checks.</p>{/each}
        {#if d.enrolled && spec.repos.length && spec.checks.length}
          <div class="foot">
            <strong class="grow">Local baseline</strong>
            {#if testing}<Badge value="running" text="Checking inputs"/>
            {:else if d.baseline?.phase}<Badge value="suspended" text="Incomplete"/>
            {:else if d.baseline}<Badge value={d.baseline.passed?'completed':'failed'} text={d.baseline.passed?'Passed':'Failed'}/>{/if}
          </div>
          {#if baselineJob}
            <small role="status">{baselineJob.progress?.step||'Preparing checks'} · {elapsed(baselineJob.started,d.time)}</small>
          {/if}
          {#if d.baseline && (!baselineJob || d.baseline.started===baselineJob.started)}
            {@const stage=d.baseline.phase}
            {@const live=baselineJob?.progress?.transfer}
            {@const quota=live??d.baseline.transfer}
            {#if !testing}<small>{elapsed(d.baseline.finished,d.time)} · Pinned inputs only</small>{/if}
            {#if stage}
              <p class:amber={!testing}>{testing?'In progress':'Stopped during'} · {stage}</p>
              <small>{d.baseline.checks.length} of {spec.checks.length} results saved to this computer.</small>
              {#if !testing}<small>Partial results are for diagnosis only. Repeating starts from the first check in a fresh VM.</small>{/if}
            {/if}
            {#if quota}
              <div class="line"><small>VM file transfers{live?' · Live':stage?' at last checkpoint':''}</small><small>{size(quota.used)} of {size(quota.limit)}</small></div>
              {#if quota.limit}
                <progress class:near={quota.used>=quota.limit*0.95} aria-label="VM file transfers" value={quota.used} max={quota.limit}></progress>
              {/if}
              {#if stage && !testing && quota.used>=quota.limit*0.95}
                <small class="amber">{quota.limit===0?'VM file transfers are disabled.':quota.used>=quota.limit?'The VM reached its file allowance.':'The VM used nearly all its file allowance.'} Review guest limits before retrying.</small>
                <button class="text-btn" onclick={()=>ws.open('settings','guest')}>Review guest limits<ArrowUpRight size={14}/></button>
              {/if}
            {/if}
            {#if d.baseline.sources}
              {@const s=d.baseline.sources}
              {@const current=s.layered?live:null}
              <small>{s.layered?'On-demand sources':'Pinned sources'} · {(current?.source_files??s.requested).toLocaleString()} of {s.files.toLocaleString()} files · {size(current?.source_bytes??s.transferred)} transferred · {size(s.bytes)} snapshot</small>
            {/if}
            {#if d.baseline.failure}<p class="warning">{d.baseline.failure}</p>{/if}
            {#each d.baseline.checks as c}
              <details class="item"><summary>{c.name} · {c.passed?'Passed':'Failed'} · {c.millis} ms</summary>
                {#if c.transfer_bytes!=null}<small>{size(c.transfer_bytes)} transferred during this check</small>{/if}
                {#if c.problem}<p>Exit {c.status} · {c.problem}</p>{/if}
                <pre>{c.output||'No output'}</pre>
                {#if !testing && !stage && !d.baseline.failure && !c.passed && d.baseline_key}
                  {#if ws.readOnlySources||ws.exampleResult}
                    <button type="button" disabled={ws.working} onclick={()=>ws.chat('project')}>Discuss findings<ArrowUpRight size={15}/></button>
                  {:else}
                    <button type="button" disabled={ws.working} onclick={()=>ws.open('objective',c.name)}><PencilLine size={15}/>Draft objective</button>
                  {/if}
                {/if}
              </details>
            {/each}
          {/if}
          <p>Run the required checks on the pinned commits in a private VM. Logs stay on this computer.</p>
          {@const hold=baselineHold(d)}
          {#if hold}
            <small class="amber" id="baseline-hold">{hold}</small>
            {#if d.example&&ws.hostedAllowed&&view.paused}
              <p>To check the original files without resuming this trial, create a separate coding example with Provider permissions set to Local only. Leave models unassigned and run its baseline before setting up a team.</p>
            {/if}
          {/if}
          {#if guest==='registry'}
            <small>This computer needs the approved offline registry before it can run baseline checks.</small>
            <button class="wide" disabled={ws.working} onclick={()=>ws.open('cargo')}>Review required Rust packages<ArrowUpRight size={15}/></button>
          {:else if guest!=='ready'}
            <small>Resolve the guest requirements in Environment before running checks here.</small>
          {/if}
          {#if hold||guest==='ready'}
            {@const ready=!hold&&!ws.working&&!testing&&guest==='ready'}
            <button class="wide" disabled={!ready} aria-describedby={hold?'baseline-hold':undefined}
              onclick={ready?()=>ws.act('baseline',{project:ws.project},'Testing pinned inputs in a private VM'):undefined}>Run baseline checks<FileCheck2 size={15}/></button>
          {/if}
          {#if !view.paused&&!d.contribution.enabled&&guest==='ready'}
            <button class="wide" disabled={ws.working} onclick={()=>ws.open('settings')}>Review contribution limits<ArrowUpRight size={15}/></button>
          {/if}
        {/if}
      </section>
    </div>
    <div class="stack">
      <section class="panel">
        <div class="panel-title"><h2>Environment</h2><Box size={18} class="muted"/></div>
        <dl><dt>Architecture</dt><dd>{spec.architecture||'Any supported'}</dd><dt>Disk floor</dt><dd>{spec.min_disk_mib?size(spec.min_disk_mib*1048576):'Default'}</dd>
          {#if spec.guest_requirements}
            {@const req=spec.guest_requirements}
            {#if req.memory_mib}<dt>Memory</dt><dd>{req.memory_mib} MiB</dd>{/if}
            {#if req.transfer_mib}<dt>File transfers</dt><dd>{req.transfer_mib} MiB</dd>{/if}
            {#if req.cores}<dt>CPU cores</dt><dd>{req.cores}</dd>{/if}
            {#if req.pids}<dt>Processes</dt><dd>{req.pids}</dd>{/if}
            {#if req.seconds}<dt>Time</dt><dd>{req.seconds} s</dd>{/if}
          {/if}
          {#each Object.entries(spec.toolchains) as [key,v]}<dt>{key}</dt><dd>{v}</dd>{/each}
          <dt>Providers</dt><dd>{spec.allowed_providers.join(', ')||'None'}</dd>
          <dt>Weight licenses</dt><dd>{d.model_licenses?.project?.join(', ')||'None'}</dd>
          <dt>Local guest</dt><dd>{guestLabel[guest]}</dd>
        </dl>
        {#if sealed}
          <p>The example keeps its original snapshot and permissions. Choose different providers in a separate example.</p>
          <button class="text-btn" onclick={()=>ws.open('create','example')}>Create another example<ArrowUpRight size={14}/></button>
        {:else if write}
          <button class="text-btn" onclick={()=>ws.open('providers')}>Project providers<ArrowUpRight size={14}/></button>
          <button class="text-btn" onclick={()=>ws.open('licenses','project')}>Project model licenses<ArrowUpRight size={14}/></button>
        {/if}
        <GuestGaps issue={d.guest_issue} gaps={d.guest_gaps??[]} edit={()=>ws.open('settings','guest')}/>
        {#if spec.tools.length}<h4>Project tools</h4><p>{spec.tools.join(', ')}</p>{/if}
        {#if spec.skills.length}<h4>Skills</h4><p>{spec.skills.join(', ')}</p>{/if}
        {#if spec.dependencies.length}<h4>Dependencies</h4><p>{spec.dependencies.join(', ')}</p>{/if}
        {#if d.cargo || mayUseCargo || (d.enrolled&&d.cargo_problem)}
          <h4>Offline Rust dependencies</h4>
          {#if d.cargo_problem}<small>{d.cargo_problem}</small>
          {:else if d.cargo}<small>{d.cargo.count} packages · {size(d.cargo.bytes)} · Prepared {elapsed(d.cargo.created,d.time)}</small>
          {:else}<small>Private guests have no network. Prepare a registry from approved Cargo.lock files or use the tool image’s dependencies.</small>{/if}
          <button class="wide" onclick={()=>ws.open('cargo')}>{d.cargo?'Manage dependencies':'Prepare Rust dependencies'}<ArrowUpRight size={15}/></button>
        {/if}
        {#if ws.execute}
        <button class="wide" onclick={()=>ws.open('setup','environment')}>Set up environment<ArrowUpRight size={15}/></button>
        {#if ws.hostedAllowed}
          <button class="wide" onclick={()=>ws.navigate('Workforce')}>{ws.localAllowed?'Choose models':'View providers'}<ArrowUpRight size={15}/></button>
        {:else if ws.localAllowed}
          <button class="wide" onclick={()=>ws.open('setup')}>{d.enrolled?'Review local setup':'Set up local model'}<ArrowUpRight size={15}/></button>
        {/if}
        {:else}<p>Contributor access includes shared files, proposals and conversations. An owner can grant the execution node role to run agents here.</p>{/if}
      </section>
      <section class="panel">
        <div class="panel-title"><h2>Local access</h2><KeyRound size={17} class="muted"/></div>
        {#if d.assigned}
          {#if !d.enrolled}<p class="warning">The project changed. Review access before work resumes.</p>{:else}<p>Candidate validation · {d.validation?'Allowed on this node':'Off'}</p>{/if}
          {#each d.bindings.filter(b=>b.projects.includes(view!.project)) as b}
            {@const restriction=modelAccessHold(d,b)}
            <div class="item">
              <div class="line"><strong>{b.model}</strong><button class="text-btn" aria-label={'Withdraw '+b.model} onclick={()=>ws.open('detach',b.id)}>Withdraw</button></div>
              <small>{b.provider}{b.skills.includes('discover')?' · Idle proposals':''}{b.skills.includes('visual')?' · Screenshots':''}</small>
              {#if restriction?.detail}<p class="warning">{restriction.detail}</p>{/if}
            </div>
          {:else}<p>No models assigned to this project.</p>{/each}
          <button class="small-btn danger" onclick={()=>ws.open('detach')}>Withdraw this computer</button>
        {:else}<p>Sync only. This computer has no local execution or checkout access for this project.</p>{/if}
      </section>
      <section class="panel">
        <div class="panel-title"><h2>Membership</h2><UsersRound size={17} class="muted"/></div>
        {#each ws.members as [id,g]}<div class="line info"><span>{ws.device(id)}</span><Badge value={g.role}/></div>{/each}
        <div class="foot"><button class="text-btn" onclick={()=>ws.navigate('Control center')}><KeyRound size={14}/>Permissions<ArrowUpRight size={14}/></button></div>
      </section>
    </div>
  </div>
{:else}
  <section class="panel empty"><FolderGit2 size={30}/><h2>Your first project</h2>
    <p>Start with a vision or import a versioned ProjectSpec to pin repositories, tools and checks.</p>
    <button class="primary" onclick={()=>ws.open('create')}><Plus size={16}/>Create a project</button>
  </section>
{/if}
