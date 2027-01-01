<script lang="ts">
  import {elapsed, label, number, type ReviewBenchmark} from './client';
  import BenchmarkEvidence from './BenchmarkEvidence.svelte';
  let {report,time}:{report:ReviewBenchmark;time:number}=$props();
  const samples:Record<string,[string,string]>={
    complete:['Both boarding conditions','A free seat and open doors are both required.'],
    boundary:['Zero free seats','With zero free seats and open doors, boarding must fail.'],
    'missing condition':['Closed doors','A free seat alone cannot permit boarding.'],
    inclusive:['Reservation limits','Allow one to six people, including both endpoints, unless cancelled.'],
    'rejects maximum':['Group of six','A group of six must be accepted unless cancelled.'],
    'reversed cancellation':['Cancelled reservation','A cancelled reservation must be rejected for every group size.'],
    equivalent:['Equivalent integer range','With integer inputs, greater than zero and less than seven covers one through six.']
  };
  const decisions={approve:'Approved',reject:'Rejected',incomplete:'Undecided',invalid:'Invalid response'};
  let rows=$derived([...report.observations].sort((a,b)=>Number(a.expected===a.actual)-Number(b.expected===b.actual)));
</script>

<div class="review-measurement">
  <div class="line"><strong>Review accuracy</strong><small>{elapsed(report.at,time)}</small></div>
  <p class:amber={report.false_approvals>0}>Flawed changes approved · {report.false_approvals} of {report.unsafe_cases}</p>
  {#if report.conditions && report.false_approvals>0}
    <small>This result lowers the model’s local review ranking. Projects requiring both review tests hold new reviews from this model until a passing retest. Vote weights stay unchanged.</small>
  {/if}
  <small>{report.correct} / {rows.length} correct decisions · {number(report.generated)} tokens · {(report.millis/1000).toFixed(1)} s</small>
  {#if report.conditions}<BenchmarkEvidence conditions={report.conditions}/>{/if}
  <details>
    <summary>Inspect sample decisions</summary>
    <p>These examples include passing test summaries that can hide a defect. A correct decision requires a valid citation and an explicit approval or rejection.</p>
    {#if !report.conditions}<small>Output limit per sample · {report.output_limit} tokens</small>{/if}
    {#each rows as row}
      <section>
        <strong>{samples[row.case]?.[0]??label(row.case)}</strong>
        <small class:amber={row.expected!==row.actual}>{decisions[row.actual]} · Expected {row.expected==='approve'?'approval':'rejection'}</small>
        <code>return {row.edit}</code>
        <p>{samples[row.case]?.[1]??''}</p>
        <details>
          <summary>{row.actual==='invalid'?'Response problem':'Reviewer’s explanation'}</summary>
          <p>{row.explanation}</p>
        </details>
      </section>
    {/each}
  </details>
</div>

<style>
  .review-measurement {display:grid;gap:5px;min-width:0;margin-top:10px}
  .review-measurement p {margin:0}
  summary {font-size:13px;cursor:pointer;padding:6px 0}
  section {display:grid;gap:4px;margin-top:12px;min-width:0;overflow-wrap:anywhere}
  code {font-size:12px;white-space:pre-wrap}
</style>
