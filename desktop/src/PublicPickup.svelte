<script lang="ts">
  import { onMount, tick } from 'svelte';
  import { invoke } from '@tauri-apps/api/core';
  import { Pause, RefreshCw } from '@lucide/svelte';
  import Badge from './Badge.svelte';
  import { projectSyncing, short, type Project } from './client';
  import type { Desk } from './workspace.svelte';

  const modes={volunteer:'Volunteer',reward:'Reward',funded:'Funded'};
  const stages={
    awaiting_verified_snapshot:'Waiting for a verified snapshot',
    enrolled:'Enrolled',permit_required:'Separate permit required',
    disabled:'Inactive',expired:'Expired',revoked:'Revoked'
  };
  type Mode=keyof typeof modes;
  type Policy={
    device:string;worker:string;issued_at:number;expires_at:number;
    rules:{publishers:string[];languages:string[];licenses:string[];binding:string;mode:Mode;
      scheduler:string|null;watch_permits:boolean;max_projects:number;max_tasks_per_project?:number;max_snapshot_mib:number};
  };
  type Listing={
    project:string;publisher:string;listing:string;objective:string;task:string;
    mode:Mode;status:keyof typeof stages;expires_at:number;listings_received?:number;
  };
  type Status={enabled:boolean;paused:boolean;policy:{value:Policy}|null;projects:Listing[]};
  let {ws}:Desk=$props();
  let d=$derived(ws.data!);
  let snapshot=$state.raw<Status>();
  let confirmedAt=$state(0);
  let reading=$state(false);
  let stopping=$state(false);
  let failure=$state('');
  let refreshButton:HTMLButtonElement;
  let generation=0;
  const id=$props.id();
  const date=(at:number)=>new Date(at*1000).toLocaleString();
  let policy=$derived(snapshot?.policy?.value);
  let expired=$derived(!!policy&&d.time>=policy.expires_at);
  // Pickup and dashboard status come from separate reads. Keep the last
  // receipts inspectable on disconnect, without presenting jobs as live.
  let stale=$derived(!!ws.signal||!!snapshot&&(d.time<confirmedAt||d.time-confirmedAt>=30));
  let active=$derived(!!snapshot?.enabled&&!snapshot.paused&&!expired);
  let label=$derived(failure||stale?'Unconfirmed':!snapshot?'Checking':!policy?'Off':
    expired?'Policy expired':snapshot.paused?'Pickup paused':active?'Policy active':'Policy inactive');
  let model=$derived(d.bindings.find(b=>b.id===policy?.rules.binding&&b.agent===policy?.worker&&b.provider==='local'));

  function permit(row:Listing, owner:Policy) {
    const farm=d.farm;
    if(!farm||farm.clock_hold||!owner.rules.scheduler)return;
    const grant=farm.grants.find(g=>g.project===row.project&&g.mode===row.mode&&
      g.signer===owner.rules.scheduler&&g.expires_at>d.time);
    if(!grant)return;
    // The daemon binds the permit to this one listing in the signed
    // scope. Its public projection contains only the objective and agent.
    return farm.active.find(p=>p.project===row.project&&p.objective===row.objective&&
      p.mode===row.mode&&p.agent===owner.worker&&p.kind==='implement'&&
      p.expires_at>d.time&&p.expires_at<=grant.expires_at&&p.expires_at<=row.expires_at);
  }

  function stage(row:Listing, project?:Project):{title:string;detail?:string} {
    if(row.status==='revoked')return {title:stages.revoked};
    if(row.expires_at<=d.time||row.status==='expired')return {title:stages.expired};
    if(stale)return {title:'Progress unconfirmed'};
    if(!active||!policy||row.status==='disabled')return {title:stages.disabled};
    if(row.status==='awaiting_verified_snapshot')return {title:stages[row.status]};
    if(policy.device!==d.device.id||policy.issued_at>d.time||row.expires_at>policy.expires_at||
      policy.rules.mode!==row.mode||!policy.rules.publishers.includes(row.publisher)||
      !!policy.rules.scheduler!==(row.status==='permit_required')||!project||project.role!=='executor')
      return {title:'Progress unconfirmed'};
    if(projectSyncing(project))return {title:'Synchronizing project'};
    if(project.paused||!d.contribution.enabled||!model||model.disabled||!model.projects.includes(row.project))
      return {title:stages.disabled};
    // Only the selected project has a task projection. Never look up a
    // task or attempt by a coincidentally equal ID in another project.
    const {worker,issued_at}=policy;
    const view=d.view?.project===row.project?d.view:null;
    const grant=d.policy?.grants[d.device.id];
    if(view&&(d.policy?.publisher!==row.publisher||d.policy.owner!==row.publisher||
      d.policy.allow_publish||grant?.role!=='executor'||grant.trusted||grant.expires!==row.expires_at))
      return {title:'Progress unconfirmed'};
    const task=view?.tasks[row.task];
    const revision=Number(row.task.split('/')[1]);
    if(view&&(!task||task.id!==row.task||task.objective!==row.objective||task.revision!==revision||
      view.objectives[row.objective]?.revision!==revision||task.cancelled||task.accepted||
      task.round!==0||task.question||view.dismissed?.includes(row.objective)||
      ['cancelled','superseded','completed'].includes(d.states[row.task])))
      return {title:'Listing no longer current'};
    if(view&&['validation','review','integration'].includes(d.states[row.task]))
      return {title:'Proposal under evaluation'};
    const lease=permit(row,policy);
    if(policy.rules.scheduler&&!lease)return {title:stages.permit_required};
    const job=d.jobs.find(j=>j.project===row.project&&j.task===row.task&&j.agent===worker&&
      j.provider==='local'&&j.operation?.kind==='implement'&&j.operation.attempt&&
      j.started>=issued_at&&j.started<=d.time);
    const attempt=view?.attempts[d.active_attempts[row.task]];
    const started=attempt&&attempt.id===d.active_attempts[row.task]&&d.states[row.task]==='running'&&
      attempt.started&&attempt.agent===worker&&attempt.task===row.task&&
      attempt.round===task?.round&&attempt.until>d.time&&!attempt.suspended&&!attempt.result&&!attempt.failure;
    if(job&&(!view||started&&attempt.id===job.operation?.attempt))
      return {title:'Local job active',detail:job.progress?.phase??undefined};
    if(started)return {title:'Start recorded',detail:'No matching local job confirmed.'};
    if(lease)return {title:'Permit received',detail:'Queued · Permit ends '+date(lease.expires_at)};
    return {title:stages.enrolled};
  }
  async function update(action:'status'|'pause') {
    if(stopping||(reading&&action==='status'))return;
    // Pause supersedes a pending read. Its stale result must never re-open
    // the displayed policy or announce successful cancellation.
    const current=++generation;
    const requested=performance.now();
    const device=d.device.id;
    stopping=action==='pause';
    reading=true;
    try{
      const result=await invoke<Status>('public_task_pickup',{action});
      if(current!==generation)return;
      if(action==='status'&&result.projects.length)await ws.refresh();
      if(current!==generation)return;
      if(device!==d.device.id||result.policy&&result.policy.value.device!==device||
        performance.now()-requested>=30000)throw Error();
      if(action==='pause'&&(result.enabled||(result.policy&&!result.paused)))throw Error();
      confirmedAt=d.time;
      snapshot=result;
      failure='';
    }catch{
      if(current!==generation)return;
      snapshot=undefined;
      failure=action==='pause'?'Pause could not be confirmed. Public work may still run.':
        'Could not read public pickup status. Check the local service and refresh.';
    }finally{
      if(current===generation){
        reading=false;
        stopping=false;
        if(action==='pause'){
          void ws.refresh();
          await tick();
          if(current===generation)refreshButton?.focus();
        }
      }
    }
  }
  onMount(()=>{
    const read=()=>void update('status');
    read();
    const timer=window.setInterval(read,15000);
    window.addEventListener('focus',read);
    return ()=>{
      generation++;
      window.clearInterval(timer);
      window.removeEventListener('focus',read);
    };
  });
</script>

<section class="panel pickup" aria-labelledby={id+'-heading'}>
  <div class="panel-title">
    <h2 id={id+'-heading'}>Public task pickup</h2>
    <div class="row">
      <span role="status"><Badge value={failure||stale?'blocked':active?'enabled':'disabled'} text={label}/></span>
      <button class="icon" bind:this={refreshButton} aria-label="Refresh public pickup status"
        title="Refresh public pickup status" disabled={reading} onclick={()=>void update('status')}>
        <RefreshCw size={15} aria-hidden="true"/>
      </button>
    </div>
  </div>
  {#if failure}
    <p class="amber" role="alert">{failure}</p>
  {:else if policy}
    {@const rules=policy.rules}
    <p><strong>{modes[rules.mode]}</strong> · One free local model can propose edits to one signed task per project.
      Project focus, resource limits and independent review still apply.</p>
    {#if stale}
      <p class="amber">Showing the last pickup settings. Reconnect and refresh to verify progress.</p>
    {:else if expired}
      <p>The policy has expired. A new approval is required.</p>
    {:else if snapshot?.paused}
      <p>Pickup is paused on this computer. Resuming checks the original approval and expiry again.</p>
    {:else if !active}
      <p class="amber">The local service has suspended this approval. Check the clock and policy.</p>
    {:else if !d.contribution.enabled}
      <p class="amber">Local contributions are paused. The policy alone cannot start work.</p>
    {/if}
    <dl>
      <dt>Local model</dt><dd><bdi>{model?.model??rules.binding}</bdi></dd>
      <dt>Languages</dt><dd>{rules.languages.join(', ')}</dd>
      <dt>Project licenses</dt><dd>{rules.licenses.join(', ')}</dd>
      <dt>Project limit</dt><dd>{rules.max_projects} over this policy</dd>
      <dt>Task limit</dt><dd>{(rules.max_tasks_per_project??1)===1?'One task per project':`${rules.max_tasks_per_project} per project, one at a time`}</dd>
      <dt>Snapshot limit</dt><dd>{rules.max_snapshot_mib} MiB per project</dd>
      <dt>Policy ends</dt><dd>{date(policy.expires_at)}</dd>
      {#if rules.scheduler}
        <dt>Signed permits</dt><dd>{rules.watch_permits?'Watch after enrollment':'Manual delivery'}</dd>
      {/if}
    </dl>
    {#if rules.scheduler}
      {#if rules.mode==='volunteer'}
        <small>The scheduler chooses when volunteer work can start. No wallet is needed and these assignments earn no KITH. After a pause, a new permit is required.</small>
      {:else}
        <small>A listing alone cannot start paid work. Each assignment needs a valid permit. After a pause, a new permit is required.</small>
      {/if}
      {#if rules.watch_permits}
        <small>The approved scheduler can send signed permits and stop requests through the local inbox. Watching also writes a local health report.</small>
      {/if}
    {/if}
    <details>
      <summary>Approved publishers ({rules.publishers.length}) and worker</summary>
      <ul>{#each rules.publishers as publisher}<li><code>{publisher}</code></li>{/each}</ul>
      <p>Agent · <code>{policy.worker}</code></p>
      <p>Local binding · <code>{rules.binding}</code></p>
      {#if rules.scheduler}<p>Permit signer · <code>{rules.scheduler}</code></p>{/if}
      <small>Approved {date(policy.issued_at)}. Publishers declare project licenses. The model’s weight license is checked separately.</small>
    </details>
  {:else if snapshot}
    <p>No public pickup policy is approved. Volunteering uses a free local model and needs no wallet.</p>
  {/if}
  {#if active||failure||stale}
    <p id={id+'-warning'}>Pausing cancels active public jobs and stops new pickup across this computer. Other work, memberships and project history stay in place.</p>
    <button class="danger" aria-describedby={id+'-warning'} disabled={stopping} onclick={()=>void update('pause')}>
      <Pause size={15} aria-hidden="true"/>{stopping?'Pausing public work…':'Pause all public work'}
    </button>
  {/if}
  {#if snapshot?.projects.length}
    <h3>Signed listings on this computer ({snapshot.projects.length})</h3>
    {#each snapshot.projects as row (row.project)}
      {@const project=d.projects.find(p=>p.id===row.project)}
      {@const progress=stage(row,project)}
      <details class="listing">
        <summary>
          <bdi>{project?.name??row.project}</bdi> · <strong>{progress.title}</strong>
          {#if progress.detail}<small>{progress.detail}</small>{/if}
          <small>{modes[row.mode]} · Publisher {short(row.publisher)}</small>
        </summary>
        <dl>
          <dt>Project ID</dt><dd><code>{row.project}</code></dd>
          <dt>Publisher</dt><dd><code>{row.publisher}</code></dd>
          <dt>Signed listing</dt><dd><code>{row.listing}</code></dd>
          <dt>Task ID</dt><dd><code>{row.task}</code></dd>
          <dt>Listings received</dt><dd>{row.listings_received??1}</dd>
          <dt>Listing ends</dt><dd>{date(row.expires_at)}</dd>
        </dl>
        {#if project}
          <button class="text-btn" disabled={ws.working} onclick={()=>void ws.reveal({
            project:row.project,objective:row.objective,revision:Number(row.task.split('/')[1]),task:row.task,candidate:null
          },'task')}>Inspect listed task</button>
        {/if}
      </details>
    {/each}
  {:else if policy}
    <small>No signed listings received on this computer.</small>
  {/if}
  <details>
    <summary>How pickup works</summary>
    <p>Only verified publishers you approve can invite this device. Joining shares its identity, agent profile and proposals with the project. Members can receive project history and shared snapshots.</p>
    <p>Review a policy with the local <code>kithraild public-work</code> tool. Use <code>status</code> to inspect it, <code>resume</code> to recheck a paused policy or <code>revoke</code> to withdraw approval.</p>
  </details>
</section>

<style>
  .pickup{overflow-wrap:anywhere;min-width:0}
  .panel-title{flex-wrap:wrap}
  .row{gap:6px}
  summary{cursor:pointer;font-weight:550}
  details{margin-top:12px}
  .listing{border-top:1px solid var(--border);padding-top:10px}
  summary small{display:block;margin:4px 0 0 16px}
  ul{padding-left:18px}
  code,dd{white-space:normal;overflow-wrap:anywhere;min-width:0}
  dl{display:grid;grid-template-columns:minmax(0,auto) minmax(0,1fr);gap:6px 12px}
  h3{margin-top:18px}
  button.danger{white-space:normal}
</style>
