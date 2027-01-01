<script lang="ts">
  import {number, type AccountUsage, type ClaudeWindow} from './client';
  const periods={
    account:'All models',five_hour:'All models · 5h',seven_day:'All models · 7d',
    seven_day_opus:'Opus · 7d',seven_day_sonnet:'Sonnet · 7d'
  };
  function impact(row:ClaudeWindow){
    if(!row.clock_valid)return 'Paused until device time is verified';
    if(!row.active)return 'Window ended';
    if(row.state==='overage')return 'Paused due to overage';
    if(row.state==='rejected')return 'Limit reached';
    if(!row.directed)return 'Paused to protect included usage';
    if(!row.routine)return 'Human and critical only';
    return row.state==='warning'?'Usage warning':'Last reading';
  }
  let {usage, detailed=false}:{usage:AccountUsage;detailed?:boolean}=$props();
  let reading=$derived(usage.subscription);
  let limits=$derived(reading?.status);
  let tokens=$derived(usage.tokens);
  let windows=$derived(limits?[
    {label:'Primary',used:limits.primary,end:limits.resets_at,minutes:limits.primary_minutes},
    {label:'Secondary',used:limits.secondary,end:limits.secondary_resets_at,minutes:limits.secondary_minutes},
    ...(limits.additional??[]).map((w,i)=>({label:'Additional '+(i+1),used:w.used,end:w.resets_at,minutes:w.minutes}))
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
  {:else if usage.claude_windows?.length}
    <strong>Claude Code usage</strong>
    {#each usage.claude_windows as row (row.scope)}
      <div class="window">
        <div class="line">
          <span>{periods[row.scope]}</span>
          {#if row.used!==null}<b>{number(row.used)}% used</b>{/if}
        </div>
        {#if row.used!==null}
          <progress aria-label={periods[row.scope]+' usage'} class:near={row.active&&!row.routine} max="100" value={row.used}></progress>
        {/if}
        <small class:amber={row.active&&!row.routine}>{impact(row)}</small>
        <small>Reported {when(row.at)}</small>
        {#if row.active}<small>{row.resets_at?'Resets '+when(row.resets_at):'Reset time unknown'}</small>{/if}
      </div>
    {/each}
    {#if detailed}
      <small>Readings come from Claude Code on this device. Each model follows both its own limits and shared limits. A reset leaves the device call limit unchanged. An overage or rejection without a reset keeps affected models paused. Check your plan before reconnecting.</small>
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
