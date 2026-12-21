<script lang="ts">
  import {number, type AccountUsage} from './client';
  let {usage, detailed=false}:{usage:AccountUsage;detailed?:boolean}=$props();
  let reading=$derived(usage.subscription);
  let limits=$derived(reading?.status);
  let tokens=$derived(usage.tokens);
  let windows=$derived(limits?[
    {label:'Primary',used:limits.primary,end:limits.resets_at,minutes:limits.primary_minutes},
    {label:'Secondary',used:limits.secondary,end:limits.secondary_resets_at,minutes:limits.secondary_minutes}
  ]:[]);
  const when=(v:number)=>new Date(v*1000).toLocaleString();
  const length=(m:number)=>m%1440===0?m/1440+'d':m%60===0?m/60+'h':m+'m';
</script>
<div class="usage">
  {#if reading}
    <div class="line">
      <strong>Subscription usage</strong>
      <span class:amber={!usage.routine}>
        {usage.fresh?usage.routine?'Included':usage.directed?'Human and critical only':'Unavailable':'Last reading'}
      </span>
    </div>
    {#each windows as row}
      {#if row.used!==null}
        <div class="window">
          <div class="line">
            <span>{row.label}{row.minutes?' · '+length(row.minutes):''}</span>
            <b>{number(row.used)}% used</b>
          </div>
          <progress aria-label={row.label+' quota used'} class:near={!usage.routine} max="100" value={row.used}></progress>
          <small>{row.end?'Resets '+when(row.end):'Reset time unknown'}</small>
        </div>
      {/if}
    {/each}
    <small>Reported {when(reading.at)}{usage.fresh?'':' · Awaiting a new reading'}</small>
    {#if detailed}
      <small>All models on this account share these limits. Kithrail rechecks included access before each request. Scheduled resets leave the device call limit unchanged. Kithrail never spends a reset credit.</small>
    {/if}
  {:else if detailed}
    <small>No subscription percentages reported. Call limits and token reports cover this device only.</small>
  {/if}
  {#if tokens.calls}
    <div class="line">
      <strong>Reported tokens</strong><b>{number(tokens.input+tokens.output)}</b>
    </div>
    <small>{number(tokens.input)} in · {number(tokens.output)} out · {number(tokens.calls)} {tokens.calls===1?'request':'requests'}</small>
    {#if tokens.unreported}
      <small class="amber">No token count for {number(tokens.unreported)} {tokens.unreported===1?'request':'requests'}</small>
    {/if}
    <small>All projects using this account alias on this device since {when(tokens.since)}</small>
  {:else if detailed}
    <small>No recorded requests on this device.</small>
  {/if}
</div>
<style>
  .usage{display:grid;gap:6px;margin:12px 0}
  .usage:empty{display:none}
  .window{padding-top:4px}
  .window progress{margin:6px 0}
  .usage small{display:block;font-size:11.5px;line-height:1.55}
  .usage small+.line{margin-top:8px}
  .line b{font-variant-numeric:tabular-nums;color:var(--text)}
</style>
