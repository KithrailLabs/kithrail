<script lang="ts">
  import {elapsed, number, size, type EditBenchmark} from './client';
  import BenchmarkEvidence from './BenchmarkEvidence.svelte';
  let {report,time}:{report:EditBenchmark;time:number}=$props();
  const cases:Record<string,string>={
    admit:'Age boundary', fare:'Flat fare', width:'Intermediate size',
    reserve:'Reservation conditions', retry:'Retry delay', fare_class:'Child ticket'
  };
  const verdicts={exact:'Exact match',unchanged:'Unchanged',different:'Different edit',invalid:'Invalid response'};
  const groups=$derived([false,true].map(correction=>{
    const rows=report.observations.filter(row=>row.correction===correction);
    return {title:correction?'Corrections':'First edits',rows,exact:rows.filter(r=>r.verdict==='exact').length};
  }));
</script>

<section aria-label="Rust edit results">
  <div class="line"><strong>Rust edits</strong><small>{elapsed(report.at,time)}</small></div>
  {#each groups as group}
    <div class="line"><span>{group.title}</span><b>{group.exact} of {group.rows.length} exact</b></div>
  {/each}
  <small>{number(report.generated)} tokens · {(report.millis/1000).toFixed(1)} s of generation{report.peak_mib?' · '+size(report.peak_mib*1048576)+' peak':''}</small>
  <details>
    <summary>Inspect six sample edits</summary>
    <p>Each exercise asks for a minimal change. A different edit can still be correct. These samples compare the resulting files byte for byte without running the code.</p>
    {#each groups as group}
      <h4>{group.title}</h4>
      {#each group.rows as row}
        <div class="line">
          <span>{cases[row.case]??row.case}</span>
          <small class:amber={row.verdict!=='exact'}>{verdicts[row.verdict]}</small>
        </div>
      {/each}
    {/each}
    <small>Matching Rust tasks use the relevant result as a small part of a bid. Demonstrated project outcomes carry more weight over time.</small>
    <BenchmarkEvidence conditions={report.conditions}/>
  </details>
</section>

<style>
  section {display:grid;gap:5px;min-width:0;margin-top:10px}
  summary {font-size:13px;cursor:pointer;padding:6px 0}
  .line {flex-wrap:wrap;gap:4px}
  details {min-width:0;overflow-wrap:anywhere}
</style>
