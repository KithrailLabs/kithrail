<script lang="ts">
  import {CircleStop, RefreshCw, LoaderCircle} from '@lucide/svelte';
  import {restartPausedNode, short, type Snapshot} from './client';
  import type {Desk} from './workspace.svelte';
  import Recovery from './Recovery.svelte';
  import mark from './mark.svg';

  let {ws,change}:Desk&{change:NonNullable<Snapshot['upgrade']>}=$props();
  const data=$derived(ws.data!);
  let pending=$state(false);
  const busy=$derived(data.jobs.length>0 || !!data.installation);
  async function restart(){
    if(pending||busy||ws.saving||data.contribution.enabled||!change.older)return;
    pending=true;
    ws.issue='';
    try{
      await restartPausedNode(data.device.id,change.running,data.network);
      await ws.refresh();
    }catch(error){
      ws.issue=String(error);
    }finally{
      pending=false;
    }
  }
</script>

<main class="loading upgrading">
  <section class="switcher stack">
    <div class="row"><img src={mark} alt="" width="32" height="32"/><strong>Kithrail</strong>
      <span class="space"></span><small>Device {short(data.device.id)}</small></div>
    <h1>{change.older?'Update the running node':'Open a matching dashboard'}</h1>
    <div class="versions">
      <div class="line info"><span>Running node</span><b>{change.running}</b></div>
      <div class="line info"><span>Dashboard</span><b>{change.installed}</b></div>
      <div class="line info"><span>Local work</span><b>{data.installation?'Setting up':data.jobs.length?data.jobs.length+' active':data.contribution.enabled?'Standby':'Paused'}</b></div>
    </div>
    {#if change.older}
      <p>Closing the dashboard leaves the current node running. To use this update, pause local work and restart the node. {data.network?'The node will reconnect to the peer network.':'The node will stay offline.'} Work stays paused until you enable it.</p>
      <small>The update checks access to this device’s key before stopping the current node. If your system asks, verify the request is from kithraild. Saved introductions import automatically on restart.</small>
      {#if !pending&&!ws.connectionError}
        <details>
          <summary>Back up before updating</summary>
          <div class="stack"><Recovery {ws}/></div>
        </details>
        <small>Keep a verified backup and its recovery key in separate places. This update needs space for an encrypted database copy and rebuilds project state from signed history. Your earlier version can open the backup, but it cannot reopen the upgraded database.</small>
      {/if}
      <small>For a system service, custom relay or fixed port, restart the service with its usual launch settings.</small>
    {:else}
      <p>This dashboard cannot replace the current node with an older version. Use the dashboard that came with the running node.</p>
    {/if}
    {#if ws.issue}<div role="alert" class="warning">{ws.issue}</div>
    {:else if ws.notice}<small class="mint" role="status">{ws.notice}</small>{/if}
    <div class="actions" aria-live="polite">
      {#if pending}
        <span class="row"><LoaderCircle class="spinner" size={16}/>Checking device access and restarting…</span>
      {:else if ws.connectionError}
        <button onclick={()=>ws.start()} disabled={ws.starting}><RefreshCw size={15}/>Reconnect</button>
      {:else if data.contribution.enabled || busy}
        <button class="danger" onclick={()=>ws.stop()}><CircleStop size={16}/>Stop local work</button>
      {:else if change.older&&data.custom_network}
        <button onclick={()=>ws.start()} disabled={ws.starting}><RefreshCw size={15}/>Reconnect after manual restart</button>
      {:else if change.older}
        <button class="primary" disabled={ws.saving} onclick={restart}><RefreshCw size={15}/>Restart paused node</button>
      {/if}
    </div>
  </section>
</main>

<style>
  .upgrading {overflow-y:auto;justify-content:flex-start;padding:28px 0}
  .switcher {width:min(478px,90vw);gap:14px;margin:auto 0}
  .switcher details {border:1px solid var(--border);background:var(--surface);padding:13px 16px;border-radius:12px;text-align:left}
  .switcher summary {font-size:14px;cursor:pointer}
  .switcher details .stack {padding-top:12px;gap:10px}
  .switcher details :global(p) {text-align:left;margin:0;font-size:13px}
  .versions {padding:4px 16px;border-radius:12px;background:var(--surface);border:1px solid var(--border)}
  .switcher p {text-align:left;font-size:14px;line-height:1.55}
  .switcher h1 {font-size:25px}
  .switcher .actions {justify-content:flex-end}
</style>
