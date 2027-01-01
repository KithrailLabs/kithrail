<script lang="ts">
  import {untrack} from 'svelte';
  import {Gauge} from '@lucide/svelte';
  import type {Desk} from './workspace.svelte';

  let {ws}:Desk=$props();
  let current=$derived(ws.data!.physical_limits!);
  const initial=untrack(()=>current.limits);
  const expected=untrack(()=>current.expected);
  let power=$state(!!initial.power);
  let bandwidth=$state(initial.peer_mib_per_minute!==null);
  let watts=$state<number|undefined>(initial.power?.watts);
  let daily=$state<number|undefined>(initial.power?.daily_wh);
  let minute=$state<number|undefined>(initial.peer_mib_per_minute??undefined);
  let busy=$derived(ws.working||ws.saving);
  function valid(n:number|undefined,max:number){return n!==undefined&&Number.isInteger(n)&&n>0&&n<=max;}
  let good=$derived((!power||(valid(watts,100000)&&valid(daily,10000000)&&daily!*3600>=watts!*15))
    &&(!bandwidth||valid(minute,1048576)));
  let changed=$derived(power!==!!initial.power || bandwidth!==(initial.peer_mib_per_minute!==null)
    ||(power&&(daily!==initial.power?.daily_wh||watts!==initial.power?.watts))
    ||(bandwidth&&minute!==initial.peer_mib_per_minute));
  const amount=(n:number)=>n.toLocaleString(undefined,{maximumFractionDigits:2});
  function save(){
    if(!busy&&good&&changed)void ws.act('physical_limits',{expected,limits:{
      power:power?{watts,daily_wh:daily}:null,peer_mib_per_minute:bandwidth?minute:null,
    }},'Device budgets updated');
  }
</script>

<section class="panel stack" aria-labelledby="physical-budgets">
  <div class="panel-title"><h2 id="physical-budgets">Device budgets</h2><Gauge size={18} class="muted"/></div>
  {#if current.power_clock_hold}
    <div class="hint amber">The clock is earlier than a recorded electricity reservation. Check the system date and time. Compute will wait until the recorded day.</div>
  {:else if !current.can_compute}
    <div class="hint amber">Compute paused until the next allowance window at {new Date(current.reset*1000).toLocaleString()}.</div>
  {/if}
  {#if current.limits.power}
    <div class="line"><span>{current.power_clock_hold?'Reserved for the recorded day':'Reserved today'}</span><strong>{amount(current.charged_ws/3600)} of {current.limits.power.daily_wh} Wh</strong></div>
  {/if}
  <label class="choice"><input type="checkbox" bind:checked={power}/>Limit daily electricity</label>
  {#if power}
    <p>Use a conservative upper bound for this whole computer. Kithrail reserves up to 15 seconds of work at a time. This estimate depends on the wattage you enter.</p>
    <div class="form-grid">
      <label>Maximum wall power (W)<input type="number" min="1" max="100000" step="1" bind:value={watts}/></label>
      <label>Daily allowance (Wh)<input type="number" min="1" max="10000000" step="1" bind:value={daily}/></label>
    </div>
    {#if valid(daily,10000000)&&valid(watts,100000)}
      <small>Up to {amount(60*daily!/watts!)} active minutes per UTC day. Concurrent work shares one reservation.</small>
    {/if}
  {/if}
  {#if current.limits.peer_mib_per_minute}
    {#if current.payload_clock_hold}
      <div class="hint amber">Peer synchronization is waiting for the clock to reach a recorded transfer. Check the system date and time.</div>
    {/if}
    <div class="line"><span>Peer payloads this minute</span><strong>{amount(current.payload_bytes/1048576)} of {current.limits.peer_mib_per_minute} MiB</strong></div>
  {/if}
  <label class="choice"><input type="checkbox" bind:checked={bandwidth}/>Limit peer synchronization</label>
  {#if bandwidth}
    <label>Peer payloads per minute (MiB)<input type="number" min="1" max="1048576" step="1" bind:value={minute}/></label>
    <small>Incoming and outgoing records and artifacts share this allowance. Large files need room for a whole transfer. Transport overhead, model downloads and provider traffic are separate.</small>
  {/if}
  {#if !good}<small class="amber">Use positive whole numbers and allow at least 15 seconds of electricity.</small>{/if}
  <div class="row"><button disabled={busy||!good||!changed} onclick={save}>Save device budgets</button></div>
</section>

<style>
  .choice{display:flex;align-items:center;flex-direction:row;gap:.5rem}
  .choice input{width:1rem}
</style>
