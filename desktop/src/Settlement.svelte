<script lang="ts">
  import {ShieldCheck} from '@lucide/svelte';
  import type {Desk} from './workspace.svelte';
  import type {Exposure} from './client';
  import {micros,reviewAccount} from './account';
  let {ws,account,reservation,cost,completed,onDone}:Desk & {
    account:string;reservation:string;cost:Exposure;completed:number;onDone:()=>Promise<void>
  }=$props();
  let units=$state<number|undefined>();
  let charged=$state('');
  let confirmed=$state(false);
  let amount=$derived(cost.micros===0?0:micros(charged));
  let valid=$derived(units!==undefined&&Number.isInteger(units)&&units>=completed&&units<=cost.units&&amount!==null&&amount<=cost.micros);
  async function review(){
    if(!valid||!confirmed||ws.working||units===undefined||amount===null)return;
    ws.working=true;
    ws.issue='';
    let done=false;
    try{
      done=await reviewAccount({operation:'settle',account,reservation,units,micros:amount,confirmed:true});
    }catch(e){ws.issue=String(e);}
    finally{ws.working=false;confirmed=false;}
    if(done){
      ws.notify('Final usage recorded');
      await onDone();
      await ws.refresh();
    }
  }
</script>
<details>
  <summary>Confirm final usage</summary>
  <p>Use the provider’s final statement for this entire reservation. Releasing the hold can resume work under the current grant.</p>
  <label>Confirmed calls<input type="number" min={completed} max={cost.units} step="1" bind:value={units} oninput={()=>confirmed=false}/></label>
  {#if cost.micros}
    <label>Total charged in USD<input inputmode="decimal" autocomplete="off" bind:value={charged} oninput={()=>confirmed=false}/></label>
    <small>Use up to six decimal places. If the statement exceeds the reservation, withdraw access and check the provider account.</small>
  {/if}
  <label class="check"><input type="checkbox" bind:checked={confirmed} disabled={!valid||ws.working}/>I verified these totals with the provider.</label>
  <button type="button" disabled={!valid||!confirmed||ws.working} onclick={review}><ShieldCheck size={14}/>Review final usage</button>
</details>
<style>
  summary{cursor:pointer}
  label,button{margin-top:10px}
</style>
