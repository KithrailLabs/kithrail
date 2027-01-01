<script lang="ts">
  import {invoke} from '@tauri-apps/api/core';
  import type {Desk} from './workspace.svelte';
  import {label,short,idleDuration,elapsed,projectRewardGrants,projectSyncing,inFocus} from './client';

  let {ws}:Desk=$props();
  let farm=$derived(ws.data!.farm!);
  let confirm=$state('');
  let waiting=$state(false);
  let message=$state('');
  let busy=$derived(waiting||ws.saving||ws.working);
  // An assignment can survive a project revision or a change in membership.
  // Keep existing holds and stop controls separate from new authorizations.
  let connected=$derived(!ws.connectionError);
  let syncing=$derived(!!ws.current&&projectSyncing(ws.current));
  let access=$derived(ws.execute&&!!ws.data?.assigned&&ws.data.enrolled&&!!ws.data.spec_hash&&!syncing);
  let setupReady=$derived(connected&&access&&!farm.clock_hold);
  let placing=$state(false);
  let choice=$state('');
  let condition=$state<'reward'|'funded'|''>('');
  let available=$derived.by(()=>{
    if(!setupReady)return [];
    const held=new Set(farm.holds.filter(h=>h.project===ws.project).map(h=>h.objective));
    const dismissed=new Set(ws.view?.dismissed);
    const pending=new Set(ws.tasks.filter(t=>!t.cancelled&&!t.accepted).map(t=>t.objective+'/'+t.revision));
    return ws.objectives.filter(o=>!held.has(o.id)&&!dismissed.has(o.id)
      &&(!o.planned||pending.has(o.id+'/'+o.revision)));
  });
  let chosen=$derived(available.find(o=>o.id+'/'+o.revision===choice));
  async function holdObjective(){
    const goal=chosen;
    const expected=ws.data?.spec_hash;
    if(busy||!goal||!expected||!condition)return;
    const selection={project:ws.project,objective:goal.id,revision:goal.revision,mode:condition,expected};
    waiting=true;
    message='';
    try{
      const ok=await invoke<boolean>('create_farm_hold',{selection});
      message=ok?'Local hold placed. Check the objective before enabling work.':'Cancelled. No hold was placed.';
      if(ok)placing=false;
    }catch(e){
      message='Check the latest objective and local holds before continuing. '+String(e);
    }finally{
      await ws.refresh();
      waiting=false;
    }
  }
  let selecting=$state(false);
  let mode=$state<'personal'|'volunteer'|'reward'|'funded'>('personal');
  let hours=$state<number|undefined>(1);
  let watch=$state(false);
  let excluded=$derived(ws.data?.project_focus&&!inFocus(ws.data.project_focus.policy.projects,ws.project));
  let watchable=$derived(!excluded&&!!ws.data?.contribution.enabled&&!ws.view?.paused&&!ws.data?.volunteer?.active);
  let paired=$derived(ws.data?.rewards?.state==='paired');
  let grants=$derived(projectRewardGrants(ws.data));
  let paidReady=$derived(!!grants?.agents.length&&grants.scheduler&&!ws.connectionError);
  let paid=$derived(mode==='reward'||mode==='funded');
  let canSelect=$derived(setupReady&&!farm.grants.some(grant=>grant.project===ws.project));
  let valid=$derived(canSelect&&(!watch||watchable)&&(!paid||paidReady)&&hours!==undefined&&Number.isInteger(hours)&&hours>=1&&hours<=24);
  const project=(id:string)=>ws.data!.projects.find(p=>p.id===id)?.name??short(id);
  async function authorize(){
    if(!valid||busy)return;
    waiting=true;
    message='';
    try{
      const selection={project:ws.project,expected:ws.data!.spec_hash,mode,hours,watch};
      const ok=await invoke<boolean>('pin_farm_scheduler',{selection});
      message=ok?'Scheduler pinned for this session.':'No change. No scheduler was pinned.';
      if(ok){selecting=false;watch=false;}
    }catch(e){
      message=String(e);
    }finally{
      waiting=false;
      await ws.refresh();
    }
  }
  async function change(request:Record<string,unknown>,message:string){
    if(!busy)await ws.act('farm',{request},message);
    confirm='';
  }
  function needsPlan(project:string,objective:string){
    const view=ws.view;
    if(!view||view.project!==project||view.paused||view.dismissed?.includes(objective))return null;
    const goal=view.objectives[objective];
    return goal?.planned===false?goal:null;
  }
  async function plan(project:string,objective:string,expected:string){
    if(busy||!connected||!needsPlan(project,objective)||ws.data?.goal_status?.[objective]?.problem
      ||farm.active.some(p=>p.project===project&&p.objective===objective)
      ||!farm.holds.some(h=>h.project===project&&h.objective===objective&&h.expected===expected))return;
    waiting=true;
    confirm='';
    message='';
    try{
      const ok=await invoke<boolean>('plan_farm_hold',{hold:{project,objective,expected}});
      message=ok?'Plan shared. The local payment hold remains in place.':'Plan review cancelled.';
    }catch(e){
      message='Check the latest tasks and payment hold before retrying. '+String(e);
    }finally{
      await ws.refresh();
      waiting=false;
    }
  }
  async function release(project:string,objective:string,expected:string){
    if(busy||!connected)return;
    waiting=true;
    message='';
    try{
      const ok=await invoke<boolean>('release_farm_hold',{hold:{project,objective,expected}});
      message=ok?'Ordinary work authorized.':'No change. The objective stays on hold.';
    }catch(e){
      message=String(e);
    }finally{
      confirm='';
      waiting=false;
      await ws.refresh();
    }
  }
</script>

<section class="panel stack" aria-labelledby="scheduler">
  <div class="panel-title"><h2 id="scheduler">Local scheduler</h2><span class="pill">Optional</span></div>
  <p>Only local workers can receive permits. Pinning a scheduler alone leaves ordinary work eligible. Stopping a permit keeps its objective on hold until a new permit arrives or you explicitly resume ordinary work.</p>
  {#if farm.clock_hold}<small role="alert" class="amber">{farm.clock_hold}</small>{/if}
  {#if !connected}
    <small role="status" class="amber">Reconnect to this computer to verify scheduler access and payment holds.</small>
  {:else if ws.data?.assigned&&!access}
    {#if syncing}
      <small role="status" class="amber">Waiting for the current project and permissions to sync.</small>
    {:else if !ws.execute}
      <small class="amber">Ask an owner for execution access before setting up a scheduler or a new hold.</small>
    {:else}
      <small class="amber">Review local project access before setting up a scheduler or a new hold.</small>
      <button class="text-btn" disabled={busy} onclick={()=>ws.navigate('Projects')}>Review access in Projects</button>
    {/if}
  {/if}
  {#if message}<small role="status">{message}</small>{/if}
  {#if available.length}
    <div class="line">
      <strong>Before the first paid permit</strong>
      <button disabled={busy} aria-expanded={placing}
        onclick={()=>{placing=!placing;choice='';condition='';message='';selecting=false;confirm='';}}>
        {placing?'Close hold setup':'Hold an objective'}
      </button>
    </div>
    {#if placing}
      <p>Keep local work stopped during setup. This computer will wait for a matching permit before using providers on the selected objective. Other objectives, independent checks and authorized peers keep their permissions.</p>
      <label style="min-width:0">Objective to hold in {project(ws.project)}
        <select aria-label="Objective to hold" bind:value={choice} disabled={busy} style="min-width:0;width:100%">
          <option value="">Choose an objective</option>
          {#each available as o}
            <option value={o.id+'/'+o.revision}>{o.title.slice(0,80)} · Revision {o.revision} · {short(o.id)}</option>
          {/each}
        </select>
      </label>
      {#if chosen}
        <small style="overflow-wrap:anywhere">Objective {chosen.id} · Revision {chosen.revision}</small>
      {:else if choice}
        <small role="alert" class="amber">This objective changed. Choose the current revision.</small>
      {/if}
      <label>Required permit
        <select aria-label="Required permit" bind:value={condition} disabled={busy}>
          <option value="">Choose payment terms</option>
          <option value="reward">Eligible for test KITH</option>
          <option value="funded">Prior funding required</option>
        </select>
      </label>
      <small>A hold survives restarts and revisions. It needs no wallet, grants no work or spending authority and guarantees no payment. Review the hold to allow unpaid work later.</small>
      <button disabled={busy||!chosen||!condition} onclick={holdObjective}>Review local hold…</button>
    {/if}
  {/if}
  {#if canSelect}
    <div class="line">
      <strong>{project(ws.project)}</strong>
      <button aria-expanded={selecting} disabled={busy} onclick={()=>{selecting=!selecting;placing=false;message='';confirm='';}}>{selecting?'Close setup':'Set up scheduler'}</button>
    </div>
    {#if selecting}
      <p>Use a scheduler you trust to choose eligible local assignments in this project. Existing permissions and resource limits still apply. Pinning expires at the end of this session or after the duration you choose.</p>
      <div class="form-grid">
        <label>Work terms<select aria-label="Work terms" bind:value={mode} disabled={busy}>
          <option value="personal">Personal work</option>
          <option value="volunteer">Volunteer time and compute</option>
          <option value="reward" disabled={!paidReady}>Eligible for test KITH</option>
          <option value="funded" disabled={!paidReady}>Prior funding required</option>
        </select></label>
        <label>Hours of access<input type="number" min="1" max="24" step="1" bind:value={hours} disabled={busy}/></label>
      </div>
      {#if !paired}
        <small>Personal and volunteer work need no wallet. Pair a private test wallet to select rewards or prior funding.</small>
      {:else if !grants||ws.connectionError}
        <small>Waiting for this project’s local reward grants. Check your connection and project permissions.</small>
      {:else if !paidReady}
        <small>To enable paid work, authorize a local implementation or trusted review agent for this project in KITH rewards. A device grant covers checks only.</small>
        <button class="text-btn" onclick={()=>document.getElementById('reward-worker')?.focus()}>Review local grants</button>
      {:else if paid}
        <small>Register each worker first. A permit cannot guarantee payment. Verify the scheduler checks funding before accepting paid assignments.</small>
      {/if}
      <label class="choice"><input type="checkbox" bind:checked={watch} disabled={busy||(!watchable&&!watch)}/>Run a private inbox in the background</label>
      {#if excluded}
        <small class="amber">Project focus excludes this project. Include it before starting a background inbox.</small>
        <button class="text-btn" disabled={busy} onclick={()=>ws.open('allocation')}>Review project focus</button>
      {:else if !watchable}
        <small>The inbox needs an active project and local contribution. A temporary volunteer session must end first.</small>
      {:else if watch}
        <small>Each second the daemon shares hardware availability in a new private folder and checks for local permits and stop requests. It continues with this window closed. A project pause, expiry, revocation or daemon restart stops it.</small>
      {/if}
      {#if ws.data?.health.os==='linux'&&ws.data.contribution.headless}
        <small>For a dedicated server without idle readings, the scheduler policy also needs <code>allow_headless</code> set to true. Measured activity still stops automatic permits.</small>
      {/if}
      <p>Choose the public JSON exported by your scheduler. Compare its full key in the system dialog. Keep the private dispatch key with the scheduler.</p>
      <button disabled={busy||!valid} onclick={authorize}>Choose public scheduler file…</button>
      <small>Use the headless tools to prepare assignments. This control grants no spending permission.</small>
    {/if}
  {/if}
  {#each farm.grants as grant}
    <div class="line">
      <div><strong>{project(grant.project)} · {label(grant.mode)}</strong>
        <small>Signer {short(grant.signer)} · Until {new Date(grant.expires_at*1000).toLocaleString()}</small></div>
      <button disabled={busy} onclick={()=>change({action:'revoke',project:grant.project},'Scheduler revoked')}>Revoke scheduler</button>
    </div>
    {#if grant.inbox}
      {@const inbox=grant.inbox}
      <div class="stack">
        <strong>Private inbox · {idleDuration(Math.max(0,grant.expires_at-ws.data!.time))} remaining</strong>
        <small>{inbox.checked_at?'Checked '+elapsed(inbox.checked_at,ws.data!.time):'Waiting for the first check'} · {inbox.accepted} accepted · {inbox.stopped} stopped · {inbox.rejected} rejected</small>
        <small>Find this folder on the local node. Revoking stops its inbox and active permits.</small>
        <code style="overflow-wrap:anywhere">kithraild farm inbox --project {grant.project}</code>
      </div>
    {/if}
  {/each}
  {#each farm.holds as hold}
    {@const lease=farm.active.find(p=>p.project===hold.project&&p.objective===hold.objective)}
    {@const key=JSON.stringify(hold)}
    {@const goal=needsPlan(hold.project,hold.objective)}
    <div class="line">
      <div><strong>{project(hold.project)} · {label(hold.mode)}</strong>
        <small>Objective {short(hold.objective)} · {lease?label(lease.kind)+' until '+new Date(lease.expires_at*1000).toLocaleTimeString():'On hold'}</small></div>
      {#if lease}
        <button disabled={busy} onclick={()=>change({action:'stop',id:lease.id},'Permit stopped')}>Stop permit</button>
      {:else if hold.expected}
        <button disabled={busy} onclick={()=>confirm=key}>Review hold</button>
      {:else}
        <small>Waiting for the current hold revision.</small>
      {/if}
    </div>
    {#if !lease&&hold.expected&&confirm===key}
      <p>Ordinary work can resume without compensation using existing project and provider permissions. Any earlier payment agreement remains separate.</p>
      <div class="row">
        <button disabled={busy} onclick={()=>confirm=''}>Keep on hold</button>
        <button disabled={busy||!connected} onclick={()=>release(hold.project,hold.objective,hold.expected!)}>Review unpaid work…</button>
      </div>
    {:else if !lease&&goal&&hold.expected&&/^[0-9a-f]{64}$/.test(hold.expected)}
      {#if ws.data?.goal_status?.[hold.objective]?.problem}
        <small>Review the request on the Task board before creating a plan.</small>
      {:else}
        <small>Revision {goal.revision} needs a plan. Create tasks without a provider call or charge. Work stays on hold here. Other authorized peers can act on the shared tasks.</small>
        <div class="row"><button disabled={busy||!connected} onclick={()=>plan(hold.project,hold.objective,hold.expected!)}>Create task plan…</button></div>
      {/if}
    {/if}
  {/each}
</section>
