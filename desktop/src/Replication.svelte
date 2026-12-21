<script lang="ts">
  import {ShieldCheck} from '@lucide/svelte';
  import type {Desk} from './workspace.svelte';
  import {elapsed, short, size} from './client';
  let {ws}:Desk=$props();
  let d=$derived(ws.data!);
  let others=$derived(ws.members.filter(([node,g])=>node!==d.device.id&&(!g.expires||d.time<g.expires)));
  let copies=$derived(others.filter(([node])=>d.confirmations?.[node]?.checked).length+Number(!!d.integrity));
</script>
<section class="panel">
  <div class="panel-title"><h2>Delivery and recovery</h2><ShieldCheck size={17}/></div>
  <p>Signed acknowledgements identify the last pause or resume a peer received. They cannot confirm that every process has exited.</p>
  {#each others as [node,g]}
    {@const mark=d.confirmations?.[node]}
    {@const connected=Object.values(d.links).some(l=>l.project===ws.project&&l.endpoint===g.device.endpoint&&l.online&&d.time-l.last_sync<60)}
    <div class="list-item">
      <div class="grow">
        <strong>{ws.device(node)} · {connected?'Online':'Offline'}</strong>
        <small>{mark?.current_control?(ws.view?.paused?'Pause received':'Resume received'):ws.view?.paused?'Pause unconfirmed':'No current acknowledgement'}</small>
        {#if mark}
          <small>{mark.checked?'Reported a verified copy':mark.matching_inventory?'Matching file inventory':'File coverage unconfirmed'} · {elapsed(mark.received,d.time)}</small>
          <small title={mark.receipt}>Receipt {short(mark.receipt)}</small>
        {/if}
      </div>
    </div>
  {:else}<small>This project has no other active members.</small>{/each}
  {#if d.referenced_files}
    <h4>Project files and evidence</h4>
    <p>{d.referenced_files} referenced objects · {copies} {copies===1?'device has':'devices have'} reported a successful read of this set.</p>
    {#if d.integrity}
      <small>Local check passed {elapsed(d.integrity.checked,d.time)} · {size(d.integrity.bytes)} read</small>
    {:else}
      <small>Local integrity has not been verified for this set.</small>
    {/if}
    <button class="wide" disabled={ws.working} onclick={()=>ws.act('verify_holdings',{project:ws.project},'All referenced files decrypted and verified')}>Verify local files</button>
    <small>Reads encrypted files on this device. Peers receive a signed summary on sync. Keep separate backups even when every copy checks out.</small>
  {:else}<p>No project files or evidence to verify yet.</p>{/if}
</section>
