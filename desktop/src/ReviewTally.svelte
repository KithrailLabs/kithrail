<script lang="ts">
  import {reviewWeight} from './client';

  type Vote = {weight:number;approve:boolean;blocking:boolean};
  let {risk,votes}:{risk?:string;votes:Vote[]}=$props();

  // Explain the recorded votes only. The daemon's gate remains authoritative
  // for blockers, reviewer independence, validation and publication.
  let total=$derived(votes.reduce((sum,v)=>sum+v.weight,0));
  let approvals=$derived(votes.filter(v=>v.approve).length);
  let yes=$derived(votes.reduce((sum,v)=>sum+(v.approve?v.weight:0),0));
  let required=$derived(Math.ceil(2*total/3));
</script>

{#if votes.length && risk==='routine'}
  <div class="tally" role="group" aria-label="Routine review totals">
    <span>Approval weight {reviewWeight(yes)} of {reviewWeight(total)}</span>
    {#if approvals>=2}
      <small>Requires two approvals and at least two thirds of the weight ({reviewWeight(required)}).</small>
    {:else}
      <small>Requires two approvals and at least two thirds of the final weight.</small>
    {/if}
    {#if votes.some(v=>v.blocking)}
      <small class="amber">A blocking finding prevents approval.</small>
    {:else if approvals>=2 && yes<required}
      <small class="amber">Approval weight fell short by {reviewWeight(required-yes)}.</small>
    {/if}
  </div>
{:else if votes.length && (risk==='high'||risk==='reserved')}
  <small>Requires unanimous approval from at least three reviewers across two or more model families.</small>
{/if}

<style>
  .tally {display:grid;gap:3px;margin:9px 0;font-variant-numeric:tabular-nums;overflow-wrap:anywhere}
  .tally span {font-size:13px;font-weight:600}
</style>
