<script lang="ts">
  import {ShieldCheck} from '@lucide/svelte';
  import type {Desk} from './workspace.svelte';
  import {micros,reviewAccount} from './account';
  let {ws,service,account,onReady}:Desk & {service:'cursor'|'claude';account:string;onReady:()=>Promise<void>}=$props();
  let budget=$state('');
  let ceiling=$state('');
  let hours=$state(24);
  let calls=$state(1);
  let group=$state(1);
  let confirmed=$state(false);
  const budgetValue=$derived(micros(budget));
  const ceilingValue=$derived(micros(ceiling));
  const valid=$derived(ceilingValue!==null&&budgetValue!==null&&ceilingValue>0&&ceilingValue<=budgetValue
    &&Number.isInteger(hours)&&hours>=1&&hours<=168
    &&Number.isInteger(calls)&&calls>=1&&calls<=10000
    &&Number.isInteger(group)&&group>=1&&group<=calls);
  async function review(){
    if(ws.working||!confirmed||!valid||!budgetValue||!ceilingValue)return;
    ws.working=true;
    ws.issue='';
    let approved=false;
    try{
      approved=await reviewAccount({operation:'authorize',service,account,calls,hours,calls_per_statement:group,
        ceiling_micros:ceilingValue,budget_micros:budgetValue,confirmed:true});
    }catch(e){ws.issue=String(e);}
    finally{ws.working=false;confirmed=false;}
    if(approved){
      ws.notify('Allowance saved. Review project access before starting work.');
      await onReady();
    }
  }
</script>
<details class="item">
  <summary>Review a paid allowance</summary>
  <div class="stack">
    <p>Only use a dedicated account with an existing, enforceable provider maximum. A spending alert or an estimated token cost cannot guarantee this limit. If in doubt, leave paid usage off.</p>
    <div class="fields">
      <label>Provider maximum in USD<input type="text" inputmode="decimal" autocomplete="off" bind:value={ceiling} oninput={()=>confirmed=false}/></label>
      <label>Local budget in USD<input type="text" inputmode="decimal" autocomplete="off" bind:value={budget} oninput={()=>confirmed=false}/></label>
    </div>
    {#if ceiling&&budget&&(!budgetValue||!ceilingValue||ceilingValue>budgetValue)}
      <small class="amber">Use positive amounts with up to six decimal places. The entire provider maximum must fit the local budget.</small>
    {/if}
    <div class="fields">
      <label>Total calls<input type="number" min="1" max="10000" step="1" bind:value={calls} oninput={()=>confirmed=false}/></label>
      <label>Hours of access<input type="number" min="1" max="168" step="1" bind:value={hours} oninput={()=>confirmed=false}/></label>
    </div>
    <label>Calls per statement<input type="number" min="1" max={calls} step="1" bind:value={group} oninput={()=>confirmed=false}/></label>
    <small>Each introduction, task turn or review uses a call. Multiple calls run one at a time under one reservation. The entire remaining provider maximum stays held until final charges are confirmed. A missing reply pauses further calls.</small>
    <label class="check"><input type="checkbox" disabled={!valid||ws.working} bind:checked={confirmed}/>I verified the provider enforces this maximum without overdrafts, reloads or a reset during the grant.</label>
    <button type="button" class="wide" disabled={!confirmed||!valid||ws.working} onclick={review}><ShieldCheck size={15}/>Review in system dialog</button>
  </div>
</details>
<style>
  summary{cursor:pointer}
  .stack{margin-top:12px}
  .fields{display:grid;grid-template-columns:repeat(2,minmax(0,1fr));gap:12px}
</style>
