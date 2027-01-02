<script lang="ts">
  import {onMount} from 'svelte';
  import {invoke} from '@tauri-apps/api/core';
  import {RefreshCw} from '@lucide/svelte';
  import type {Desk} from './workspace.svelte';
  import {currentWorkforce,type Action,type Workforce} from './private-workforce';
  import Badge from './Badge.svelte';

  let {ws}:Desk=$props();
  const clock=()=>Math.floor(Date.now()/1000);
  const when=(seconds:number)=>new Date(seconds*1000).toLocaleString();
  let now=$state(clock());
  let view=$state.raw<Workforce>();
  let current=$derived(view&&currentWorkforce(view,now));
  let wallet=$derived(ws.data!.rewards!);
  let owner=$derived(view&&wallet.state==='paired'&&wallet.contract_wallet===false&&wallet.chain_id&&wallet.address&&wallet.since
    ?{device:view.local_id,chain_id:wallet.chain_id,address:wallet.address,since:wallet.since}:undefined);
  let busy=$state(false);
  let blocked=$derived(busy||ws.saving||ws.working||!!ws.connectionError);
  let error=$state('');
  let checked=$state('');
  let session=$derived(JSON.stringify([view?.local_id,current?.pending,current?.expires,owner]));
  let mounted=false;

  async function update(action:Action={action:'status'}){
    if(!mounted||busy||ws.connectionError||document.hidden)return;
    busy=true;
    const change=action.action!=='status';
    if(change)ws.saving=true;
    error='';
    try{
      const response=await invoke<Workforce|null>('private_workforce',{action});
      if(!mounted||document.hidden)return;
      if(response){now=clock();view=response;}
    }catch{
      if(!mounted)return;
      view=undefined;
      checked='';
      error=change?'Change unconfirmed. Refresh to check the current approval before trying again. Use a new JSON filename for export and a matching sealed approval for import.'
        :'Could not read the reports. Kithrail will retry automatically. You can also refresh or turn off sharing here.';
    }finally{
      if(change)ws.saving=false;
      busy=false;
    }
  }

  onMount(()=>{
    mounted=true;
    function visibility(){
      now=clock();
      if(document.hidden){view=undefined;checked='';}
      else void update();
    }
    visibility();
    // A clock correction must not revive an expired cached report. Only
    // a new native read can establish freshness after a backward jump.
    const timer=window.setInterval(()=>now=Math.max(now,clock()),1000);
    // A failed read clears private data. Recover with a status request only,
    // even when a preceding change could not be confirmed.
    const poll=window.setInterval(()=>{
      if(!view||view.enabled||view.pending)void update({action:'status'});
    },20000);
    document.addEventListener('visibilitychange',visibility);
    return ()=>{
      mounted=false;
      window.clearInterval(timer);
      window.clearInterval(poll);
      document.removeEventListener('visibilitychange',visibility);
    };
  });
</script>

<section class="fleet" aria-label="Private workforce settings">
  <div class="row">
    <strong>Read-only reports</strong>
    <span class="space"></span>
    <button class="small-btn" disabled={blocked} onclick={()=>update()}><RefreshCw size={13}/>Refresh reports</button>
  </div>
  {#if ws.connectionError}
    <p class="amber">Reconnect to this computer to check workforce access.</p>
  {:else if error}
    <p role="alert" class="error">{error}</p>
    <button class="danger" disabled={blocked} onclick={()=>update({action:'disable'})}>Turn off sharing here</button>
  {:else if view&&current}
    <p>Devices approved by the same disposable test wallet can share agent names, stages, activity times, task counts and project aliases for up to 30 days. Project titles and conversations stay private. This grants no spending or task control.</p>
    {#if view.direct}
      <small>Direct networking configured. Discovery requires the same private IPv4 LAN. Reports expire after two minutes.</small>
    {:else}
      <small class="amber">Direct networking is off. To exchange reports, enable it on devices on the same private IPv4 LAN.</small>
    {/if}
    <div class="identity">
      <strong>This computer’s workforce ID</strong>
      <code>{view.local_id}</code>
      {#if owner}
        <small>Disposable wallet · Chain {owner.chain_id}</small>
        <code>{owner.address}</code>
      {/if}
    </div>
    {#if current.enabled}
      <div class="row">
        <Badge value="enabled" text="Approved"/>
        <small>Until {when(current.expires)}</small>
      </div>
      <button class="danger" disabled={blocked} onclick={()=>update({action:'disable'})}>Turn off sharing here</button>
      {#if current.localOnly}
        {#if current.recent}
          <strong>{current.working} active {current.working===1?'agent':'agents'} on this computer</strong>
        {:else}
          <strong>No current report from this computer</strong>
        {/if}
        <p>{view.direct?'Waiting for reports from other devices.':'Reports from other devices are unavailable while direct networking is off.'}</p>
      {:else}
        <strong>{current.working} active {current.working===1?'agent':'agents'} · {current.recent} of {current.nodes.length} {current.nodes.length===1?'device':'devices'} with recent reports</strong>
      {/if}
      <small>Active includes working, validating and reviewing. A claim reserves work. Task counts show accepted tasks in the objective.</small>
      {#each current.nodes as node (node.id)}
        {@const local=node.id===view.local_id}
        <details>
          <summary>
            {node.displayName} · {node.agents.length} {node.agents.length===1?'agent':'agents'} · {node.fresh?node.working+' active':'Report expired'}
            <small>Last report {when(node.at)}</small>
          </summary>
          {#if !local}
            <code>{node.id}</code>
            <button class="small-btn" disabled={blocked} onclick={()=>view&&current&&update({action:'block',device:view.local_id,id:node.id,expires_at:current.expires})}>Block here</button>
          {/if}
          {#if !node.fresh}<p>Last known agents only. Work details are hidden until a fresh report arrives.</p>{/if}
          {#each node.agents as agent (agent.id)}
            <div class="agent">
              <div class="row">
                <strong>{agent.displayName}</strong>
                <Badge value={agent.state==='working'?'running':agent.state} text={agent.state[0].toUpperCase()+agent.state.slice(1)}/>
              </div>
              {#if agent.project}<small>{agent.project}</small>{/if}
              {#if agent.total!=null&&agent.done!=null}<small>{agent.done} of {agent.total} tasks accepted</small>{/if}
              {#if agent.updated_at}<small>Last activity {when(agent.updated_at)}</small>{/if}
            </div>
          {:else}
            <small>No agents reported.</small>
          {/each}
        </details>
      {/each}
    {:else}
      {#if current.expired}<p class="amber">Approval expired. Start a fresh request.</p>{/if}
      {#if !owner}
        <p>Pair a disposable private testnet wallet above to set up sharing here. Contract wallets cannot approve these reports.</p>
      {:else if current.pending}
        <strong>Approve before {when(current.expires)}</strong>
        <p>Use the separate offline signer with the disposable test wallet shown above. Save the sealed approval as a new JSON file.</p>
        <details>
          <summary>How to use the signer</summary>
          <p>In a private local folder, substitute your encrypted vault and request filenames. Check the chain independently before approving.</p>
          <code>kithrail-fleet-wallet --vault TEST_VAULT --request REQUEST.json --chain-id {owner.chain_id} --output APPROVAL.json</code>
        </details>
        <label class="check">
          <input type="checkbox" checked={checked===session} disabled={blocked} onchange={e=>checked=e.currentTarget.checked?session:''}/>
          I checked the full device ID, wallet address and chain against the signer.
        </label>
        <button class="primary" disabled={blocked||checked!==session} onclick={()=>owner&&current&&checked===session&&update({action:'enable',owner,expires_at:current.expires})}>Choose sealed approval…</button>
      {:else}
        <p>Save a five-minute device request in a private local folder. Use only the sealed approval from the separate wallet signer. Keep keys and recovery words in the wallet.</p>
        <button disabled={blocked} onclick={()=>owner&&update({action:'prepare',owner})}>Save workforce request…</button>
      {/if}
      {#if current.pending}
        <button disabled={blocked} onclick={()=>update({action:'disable'})}>Cancel workforce request</button>
      {/if}
    {/if}
  {:else}
    <small>Checking workforce access…</small>
  {/if}
</section>

<style>
  .fleet,.identity,.agent{display:grid;grid-template-columns:minmax(0,1fr);gap:10px;min-width:0}
  .fleet{margin-top:12px;overflow-wrap:anywhere}
  .identity,.agent{gap:5px;background:var(--bg);border-radius:9px;padding:11px}
  .row{flex-wrap:wrap;justify-content:space-between}
  .fleet p{margin:0;font-size:13px}
  .fleet small{line-height:1.5}
  .fleet code{display:block;overflow-wrap:anywhere;user-select:text}
  .fleet button{justify-self:start;white-space:normal}
  summary small{display:block;margin-top:4px;font-weight:450}
  details{padding-bottom:0}
  details>*+*{margin-top:8px}
</style>
