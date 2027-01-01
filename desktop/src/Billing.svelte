<script lang="ts">
  import {onMount,untrack} from 'svelte';
  import {budgetNotice,type BudgetWindow} from './allowance';
  import {Copy,LockKeyhole,RefreshCw,ShieldOff} from '@lucide/svelte';
  import type {Desk} from './workspace.svelte';
  import {request,short,number,type AccountUsage,type TokenTotals,type MeteredBatch} from './client';
  import Usage from './AccountUsage.svelte';
  import Settlement from './Settlement.svelte';
  let {ws}:Desk=$props();
  const account=untrack(()=>ws.modal!.id);
  type Cost={micros:number;units:number};
  type Payment={expires:number;kind:string;ceiling_micros?:number;calls_per_statement?:number};
  type Status={
    usage:AccountUsage;
    model_usage:{model:string;provider:string;tokens:TokenTotals}[];
    authorization:{provider:string;payment:Payment}|null;
    allowance:BudgetWindow & {capacity:number;spent:number;billed_micros:number;cap_micros:number;outstanding:Record<string,Cost>;batch?:MeteredBatch};
    in_flight:string[];remaining:Cost;urgent:Cost;
    models:{id:string;provider:string;model:string;payment:Payment}[]
  };
  type Receipt={id:number;at:number;action:string;details:null|{
    maximum?:Cost;actual?:Cost;held?:Cost;reservation?:string;continued_from?:string|null;urgent?:boolean;provider?:string;
    capacity?:number;cap_micros?:number;payment?:Payment
  }};
  const titles:Record<string,string>={allowance:'Limits recorded',authorize:'Access authorized',withdraw:'Access withdrawn',reserve:'Reserved',settle:'Settled',response:'Provider replied',unsent:'Call not sent'};
  function money(micros:number){
    return (micros/1000000).toLocaleString('en-US',{style:'currency',currency:'USD',minimumFractionDigits:2,maximumFractionDigits:6});
  }
  const when=(time:number)=>new Date(time*1000).toLocaleString();
  let data=$state.raw<Status|null>(null);
  let history=$state.raw<Receipt[]>([]);
  let loading=$state(false);
  let more=$state(false);
  let confirm=$state(false);
  let active=true;
  let grant=$derived(data?.authorization);
  let authorized=$derived(grant&&grant.payment.expires>(ws.data?.time??0));
  let notice=$derived(data&&grant?budgetNotice(data.allowance,grant.payment.expires,ws.data?.time):null);
  let open=$derived(authorized&&!notice);
  async function read(append=false){
    if(loading)return;
    loading=true;
    confirm=false;
    try{
      const before=append?history.at(-1)?.id:undefined;
      const [status,rows]=await Promise.all([
        request<Status>('account',{account}),
        request<Receipt[]>('billing_history',{account,before})
      ]);
      if(!active)return;
      data=status;
      more=rows.length===100;
      history=append?[...history,...rows]:rows;
    }catch(e){if(active)ws.issue=String(e);}
    finally{loading=false;}
  }
  onMount(()=>{void read();return ()=>active=false;});
</script>
<div class="stack">
  <div class="line">
    <div class="grow"><h3>{account}</h3><small>Local records · {grant?.provider??'No account grant'}</small></div>
    <button disabled={loading||ws.working} onclick={()=>read()}><RefreshCw size={14}/>Refresh</button>
  </div>
  {#if data}
    {#if grant}
      <div class="hint"><LockKeyhole size={16}/>
        {grant.payment.kind==='included'?'Included usage only':'Metered · hard ceiling '+money(grant.payment.ceiling_micros??0)}
        · {authorized?'Expires':'Expired'} {when(grant.payment.expires)}</div>
    {:else}<p>Authorization is inactive. Usage and open reservations remain on this computer.</p>{/if}
    {#if grant?.payment.kind==='hard_cap'}
      {@const limit=grant.payment.calls_per_statement??1}
      <small>All models on this account share up to {limit} {limit===1?'call':'sequential calls'} per statement. A lost reply pauses the account until final charges are confirmed.</small>
    {/if}
    {#if data.usage}<Usage usage={data.usage} detailed/>{/if}
    {#if data.model_usage?.length}
      <details>
        <summary>Tokens by model · {data.model_usage.length}</summary>
        {#each data.model_usage as row}
          <div class="item">
            <strong>{row.model}</strong>
            <div class="line"><span>{row.provider} · {number(row.tokens.calls)} calls</span>
              <b>{number(row.tokens.input)} in · {number(row.tokens.output)} out</b></div>
            {#if row.tokens.unreported}<small class="amber">{number(row.tokens.unreported)} without token reports</small>{/if}
          </div>
        {/each}
      </details>
    {/if}
    <dl>
      <dt>Settled invocations</dt><dd>{data.allowance.spent} / {data.allowance.capacity}</dd>
      <dt>Routine calls in local budget</dt><dd>{open?data.remaining.units:0}</dd>
      <dt>Directed calls in local budget</dt><dd>{open?data.urgent.units:0}</dd>
      <dt>Settled charges</dt><dd>{money(data.allowance.billed_micros)}</dd>
      <dt>Local spending limit</dt><dd>{money(data.allowance.cap_micros)}</dd>
    </dl>
    {#if grant?.payment.kind==='hard_cap'&&notice}
      <p class="warning" role="status">{notice} Existing charges and reservations stay on record.</p>
    {/if}
    {#if grant?.payment.kind==='included'&&(notice||data.remaining.units===0)}
      <p class="warning" role="status">
        {#if notice}{notice}
        {:else if data.urgent.units>0}Only human requests and critical work can use the remaining calls.
        {:else}No calls are available in this device allowance.{/if}
        A subscription reset cannot refill the device allowance or extend the grant.
        {#if Object.keys(data.allowance.outstanding).length}Check open reservations against provider records first.{/if}
        {#if !authorized}Review existing assignments in Workforce → Connect provider before renewing.
        {:else}Check the device grant’s expiration above. Eligible models on other accounts can continue.{/if}
      </p>
    {/if}
    {#if data.models.length}
      <h4>Assigned models</h4>
      {#each data.models as m}<div class="line"><span>{m.model}</span><small>{m.provider}</small></div>{/each}
    {/if}
    {#if Object.keys(data.allowance.outstanding).length}
      <section><h4>Open reservations</h4>
        {#each Object.entries(data.allowance.outstanding) as [id,cost] (id)}
          {@const batch=data.allowance.batch}
          {@const active=data.in_flight.includes(id)}
          {@const uncertain=batch&&!active&&cost.units>batch.completed}
          {@const continuing=open&&batch&&batch.completed===cost.units&&batch.completed<batch.limit.calls}
          <div class="item">
            <div class="line"><b>{active?'In progress':uncertain?'Response unconfirmed':continuing?'Open statement':'Awaiting reconciliation'}</b><span>{cost.units} {cost.units===1?'call':'calls'} · {money(cost.micros)} held</span></div>
            {#if batch}
              <small>{batch.completed} of {batch.limit.calls} responses recorded. {uncertain?'Further calls are blocked. Confirm the total with the provider.':continuing?'Eligible work can continue under the same reserved limit.':''}</small>
            {/if}
            <button class="text-btn mono" title={id} onclick={()=>ws.copy(id)}><Copy size={13}/>Copy reservation {short(id)}</button>
            {#if !active}<Settlement {ws} {account} {cost} reservation={id} completed={batch?.completed??0} onDone={()=>read()}/>{/if}
          </div>
        {/each}
        <p>Use the latest reservation ID when reconciling through the CLI. Pending charges stay reserved across restarts.</p>
      </section>
    {/if}
    {#if grant||data.models.length}
      {#if confirm}
        <p class="warning">Withdrawing access permanently retires all agents tied to {account} on this computer, including unassigned agents. It cancels active work on the account and removes its models from all local projects. Credentials, history and unresolved charges stay on this device. To pause new jobs without retiring agents, set this provider to 0 in Workforce → Agent limits.</p>
        <div class="row">
          <button disabled={ws.working} onclick={()=>confirm=false}>Cancel</button>
          <button class="danger" disabled={ws.working} onclick={()=>ws.act('withdraw',{account},'Local account access withdrawn')}>Confirm withdrawal</button>
        </div>
      {:else}
        <button disabled={loading||ws.working} onclick={()=>confirm=true}><ShieldOff size={14}/>Withdraw account access</button>
      {/if}
    {/if}
    <section><h4>Activity</h4>
      {#each history as item (item.id)}
        {@const info=item.details}
        {@const cost=info?.actual??info?.maximum??info?.held}
        <div class="item">
          <div class="line"><strong>{info?.continued_from?'Reservation continued':titles[item.action]??item.action}</strong><small>{when(item.at)}</small></div>
          {#if info?.continued_from}<small>Includes the preceding hold {short(info.continued_from)}</small>{/if}
          {#if cost&&info?.reservation}
            <div class="line"><code title={info.reservation}>{short(info.reservation)}</code>
              <small>{cost.units} {cost.units===1?'call':'calls'} · {money(cost.micros)}{info.urgent?' · Directed':''}</small></div>
          {:else if info?.capacity!==undefined}<p>{info.capacity} calls · {money(info.cap_micros??0)} limit</p>
          {:else if info?.payment}<p>{info.provider} · until {when(info.payment.expires)}</p>{/if}
        </div>
      {:else}<p>No usage has been recorded.</p>{/each}
      {#if more}<button class="wide" disabled={loading} onclick={()=>read(true)}>Earlier activity</button>{/if}
    </section>
  {:else if loading}<p>Opening local history…</p>{/if}
</div>
