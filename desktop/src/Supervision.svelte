<script lang="ts">
  import {CircleStop,RefreshCw,ShieldCheck} from '@lucide/svelte';
  import {evaluationBlock,label,short} from './client';
  import {delegate,localAccess,query,revoke,type Local,type Grant,type Remote} from './supervision';
  import type {Desk} from './workspace.svelte';

  let {ws}:Desk=$props();
  let d=$derived(ws.data!);
  let local=$state.raw<Local>();
  let remote=$state.raw<Remote>();
  let selected=$state('');
  let minutes=$state(60);
  let emergency=$state(false);
  let waiting=$state(false);
  let problem=$state('');
  let message=$state('');
  let busy=$derived(waiting||ws.saving||ws.working);
  let operators=$derived(d.policy?.public_reviews?.operators);
  let group=$derived(operators?.[d.device.id]);
  let members=$derived(ws.members.filter(([id])=>id!==d.device.id&&!!group&&
    operators?.[id]===group&&!evaluationBlock(d,id)&&!evaluationBlock(d)));
  let chosen=$derived(members.some(([id])=>id===selected));
  let result=$derived(chosen&&remote?.device===selected&&remote.project===ws.project?remote:null);
  let stale=$derived(!result||d.time>=result.expires_at||d.time>result.issued_at+60);
  const pretty=(at:number)=>new Date(at*1000).toLocaleString();
  const project=(id:string)=>d.projects.find(p=>p.id===id)?.name??short(id);
  const valid=$derived(Number.isInteger(minutes)&&minutes>=1&&minutes<=10080);
  const capacity={
    disabled:'Work disabled',draining:'Stopping work',paused:'Project paused',unassigned:'Project not assigned',
    waiting:'Waiting for capacity',busy:'Busy',available:'Capacity available'
  };
  const events={
    granted:'Access granted',revoked:'Access revoked',stop_requested:'Stop requested',stopped:'Work stopped'
  };
  function reset(){
    emergency=false;
    problem='';
    message='';
    remote=undefined;
  }
  async function read(){
    const record=await localAccess();
    if(record.device!==d.device.id)throw new Error('The local device changed. Refresh the dashboard.');
    local=record;
  }
  async function run(task:()=>Promise<void>){
    if(busy)return;
    problem='';
    message='';
    waiting=true;
    try {await task();}
    catch(e){problem=String(e);}
    finally{waiting=false;}
  }
  async function grant(){
    if(!chosen||!valid||!local)return;
    await run(async()=>{
      const response=await delegate(ws.project,selected,minutes,emergency);
      emergency=false;
      if(!response){message='No access was granted.';return;}
      await read();
      message='Access updated on this computer.';
    });
  }
  async function remove(g:Grant){
    await run(async()=>{
      const response=await revoke(g);
      if(!response)return;
      await read();
      message='Supervision revoked on this computer.';
    });
  }
  async function check(stop=false){
    if(!chosen||!d.network||(stop&&(!result?.can_stop||stale)))return;
    await run(async()=>{
      const device=selected;
      const scope=ws.project;
      remote=undefined;
      const status=await query(scope,device,stop);
      if(!status){message='Stop cancelled.';return;}
      if(status.project!==scope||status.device!==device||selected!==device||ws.project!==scope)
        throw new Error('Select the device and check its status again.');
      remote=status;
      if(stop)message='The remote computer confirmed the stop. Its owner can resume locally.';
    });
  }
</script>

<details class="panel" ontoggle={e=>{
  if(e.currentTarget.open)void run(read);
  else {selected='';reset();}
}}>
  <summary>Device supervision</summary>
  <div class="stack content">
    <p>Check a computer you control, or give another device temporary access here. Both devices need trusted membership in the same operator group.</p>
    {#if members.length}
      <label>Other device in this group
        <select bind:value={selected} disabled={busy} onchange={reset}>
          <option value="">Choose a computer</option>
          {#each members as [id,g]}
            <option value={id}>{ws.device(id)} · {label(g.role)}</option>
          {/each}
        </select>
      </label>
      {#if chosen}
        <small class="key">{selected}</small>
        <fieldset>
          <legend>Check the other computer</legend>
          <small>Its owner must grant access there first. Status is checked only when requested.</small>
          <button disabled={busy||!d.network} onclick={()=>check()}><RefreshCw size={15}/>Check remote status</button>
          {#if !d.network}<small>Enable peer networking to contact this computer.</small>{/if}
          {#if result}
            <div class="result">
              <strong>{capacity[result.capacity]}</strong>
              <small>{result.project_jobs} active {result.project_jobs===1?'job':'jobs'} in {project(result.project)}</small>
              <small>Signed {pretty(result.issued_at)} · Access ends {pretty(result.expires_at)}</small>
              {#if stale}
                <small class="amber">Refresh this status before relying on it.</small>
              {:else if result.can_stop&&!['disabled','draining'].includes(result.capacity)}
                <p class="amber">Stopping interrupts all work there, including other projects. Resume requires local access.</p>
                <button class="danger" disabled={busy||!d.network} onclick={()=>check(true)}><CircleStop size={15}/>Review remote stop</button>
              {:else if !result.can_stop}
                <small>Status access only</small>
              {/if}
            </div>
          {/if}
        </fieldset>
        <fieldset>
          <legend>Give it access to this computer</legend>
          <p>Share overall availability and the active job count for {project(ws.project)}. A new grant replaces any previous grant for this device and project.</p>
          <label>Access duration in minutes
            <input type="number" min="1" max="10080" step="1" bind:value={minutes} disabled={busy}/>
          </label>
          {#if !valid}<small class="amber">Use a whole number from 1 to 10,080 minutes.</small>{/if}
          <label class="option"><input type="checkbox" bind:checked={emergency} disabled={busy}/>
            Also let this device stop all work here</label>
          {#if emergency}
            <small class="amber">This includes other projects, farming and setup. Resume requires local access.</small>
          {/if}
          <button disabled={busy||!local||!valid} onclick={grant}><ShieldCheck size={15}/>Review local grant</button>
        </fieldset>
      {/if}
    {:else}
      <small>Ask the project owner to group devices under shared control in Project permissions. Devices in one group count as one reviewer.</small>
    {/if}
    {#if waiting}<small role="status">Checking access…</small>{/if}
    {#if message}<small role="status">{message}</small>{/if}
    {#if problem}<p class="error" role="alert">{problem} Check the current state before retrying.</p>{/if}
    <div>
      <div class="line"><strong>Access to this computer</strong>
        <button class="small-btn" disabled={busy} onclick={()=>run(read)}>Refresh grants</button></div>
      {#if local}
        {#each local.grants as g (g.id)}
          <div class="list-item">
            <div class="grow"><strong>{short(g.controller)} · {project(g.project)}</strong>
              <small>{g.allow_stop?'Status and stop':'Status only'} · {g.active&&d.time<g.expires_at?'Until '+pretty(g.expires_at):'Inactive'}</small>
            </div>
            <button class="small-btn" disabled={busy} onclick={()=>remove(g)}>Revoke access</button>
          </div>
        {:else}
          <small>No device has a supervision grant here.</small>
        {/each}
        {#if local.history.length}
          <details class="history">
            <summary>Recent supervision activity</summary>
            {#each local.history as item}
              <div class="event"><strong>{events[item.event]} · {short(item.controller)}</strong>
                <small>{project(item.project)} · {pretty(item.at)}</small>
              </div>
            {/each}
          </details>
        {/if}
      {/if}
    </div>
  </div>
</details>

<style>
  summary{cursor:pointer;font-weight:600}
  .content,.history{margin-top:16px}
  small{display:block;margin-top:5px}
  .key{font:12px var(--mono);overflow-wrap:anywhere;margin-top:-10px}
  .option{display:flex;flex-direction:row;align-items:center;gap:9px}
  .result{border-top:1px solid var(--border);padding-top:12px}
  .result p{margin:10px 0}
  fieldset,.line,.list-item{min-width:0}
  .line,.list-item{flex-wrap:wrap}
  .event{padding-top:12px}
</style>
