<script lang="ts">
  import { onMount, tick } from 'svelte';
  import { invoke } from '@tauri-apps/api/core';
  import { Pause, RefreshCw } from '@lucide/svelte';
  import Badge from './Badge.svelte';
  import { short } from './client';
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
  let reading=$state(false);
  let stopping=$state(false);
  let failure=$state('');
  let refreshButton:HTMLButtonElement;
  let generation=0;
  const id=$props.id();
  const date=(at:number)=>new Date(at*1000).toLocaleString();
  let policy=$derived(snapshot?.policy?.value);
  let expired=$derived(!!policy&&d.time>=policy.expires_at);
  let active=$derived(!!snapshot?.enabled&&!expired);
  let label=$derived(failure?'Unconfirmed':!snapshot?'Checking':!policy?'Off':
    expired?'Policy expired':snapshot.paused?'Pickup paused':active?'Policy active':'Policy inactive');
  let model=$derived(d.bindings.find(b=>b.id===policy?.rules.binding&&b.agent===policy?.worker&&b.provider==='local'));

  function stage(row:Listing) {
    if(row.status==='revoked')return stages.revoked;
    if(row.expires_at<=d.time||row.status==='expired')return stages.expired;
    return active?stages[row.status]:stages.disabled;
  }
  async function update(action:'status'|'pause') {
    if(stopping||(reading&&action==='status'))return;
    // Pause supersedes a pending read. Its stale result must never re-open
    // the displayed policy or announce successful cancellation.
    const current=++generation;
    stopping=action==='pause';
    reading=true;
    try{
      const result=await invoke<Status>('public_task_pickup',{action});
      if(current!==generation)return;
      if(result.policy&&result.policy.value.device!==d.device.id)throw Error();
      if(action==='pause'&&(result.enabled||(result.policy&&!result.paused)))throw Error();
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
      <span role="status"><Badge value={failure?'blocked':active?'enabled':'disabled'} text={label}/></span>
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
    {#if expired}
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
  {#if active||failure}
    <p id={id+'-warning'}>Pausing cancels active public jobs and stops new pickup across this computer. Other work, memberships and project history stay in place.</p>
    <button class="danger" aria-describedby={id+'-warning'} disabled={stopping} onclick={()=>void update('pause')}>
      <Pause size={15} aria-hidden="true"/>{stopping?'Pausing public work…':'Pause all public work'}
    </button>
  {/if}
  {#if snapshot?.projects.length}
    <h3>Signed listings on this computer ({snapshot.projects.length})</h3>
    {#each snapshot.projects as row (row.project)}
      {@const project=d.projects.find(p=>p.id===row.project)}
      <details class="listing">
        <summary>
          <bdi>{project?.name??row.project}</bdi> · <strong>{stage(row)}</strong>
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
