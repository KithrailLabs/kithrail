<script lang="ts">
  import {FileCheck2} from '@lucide/svelte';
  import {elapsed,type Candidate} from './client';
  import type {Desk} from './workspace.svelte';
  import Badge from './Badge.svelte';

  let {ws,candidate}:Desk & {candidate:Candidate}=$props();
  let d=$derived(ws.data!);
  let view=$derived(ws.view);
  let current=$derived(candidate.spec===d.spec_hash && candidate.epoch===view?.epoch && !candidate.invalidated_by && !candidate.reopened);
  let job=$derived(d.jobs.find(j=>j.key===ws.project+'/baseline'));
  let checking=$derived(!!job);
  let baseline=$derived(d.baseline?.spec===candidate.spec && d.baseline.epoch===candidate.epoch?d.baseline:null);
  let compared=$derived(candidate.checks.flatMap(check=>{
    const base=baseline?.checks.find(c=>c.name===check.check);
    return base?[{base,passed:check.passed}]:[];
  }));
  let preexisting=$derived(compared.length>0 && compared.every(pair=>pair.base.passed&&pair.passed));
  function run(){
    return ws.act('baseline',{project:ws.project},'Testing the original inputs in a private VM',()=>{});
  }
</script>

{#if current && d.enrolled && view?.spec.repos.length && view.spec.checks.length && candidate.checks.length}
  <section class="item stack" aria-label="Baseline comparison">
    <div class="line">
      <strong>Compare with the original</strong>
      {#if checking}<Badge value="running" text="Checking inputs"/>
      {:else if baseline}<small>{elapsed(baseline.finished,d.time)}</small>{/if}
    </div>
    {#if checking}
      <p role="status">{job?.progress?.step||'Preparing checks'} on the pinned commits without this proposal…</p>
    {:else}
      {#if baseline?.phase}
        <div class="hint amber">The baseline stopped during {baseline.phase}. Repeat all checks before comparing the results.</div>
      {:else if baseline?.failure}
        <div class="hint amber">{baseline.failure}</div>
      {:else if compared.length}
        {#each compared as pair}
          <details>
            <summary>{pair.base.name} · Original {pair.base.passed?'passed':'failed'} → Proposal {pair.passed?'passed':'failed'}</summary>
            <small>Original exit {pair.base.status} · {pair.base.millis} ms</small>
            {#if pair.base.problem}<p>{pair.base.problem}</p>{/if}
            <pre>{pair.base.output||'No output'}</pre>
          </details>
        {/each}
        {#if preexisting}
          <p class="amber">These checks already passed on the original. Check that a test exercises the requested behavior.</p>
        {/if}
      {:else}
        <p>Run the same checks against the pinned commits to see which results changed.</p>
      {/if}
      <small>Diagnostic only. Logs stay on this computer. This cannot grant approval.</small>
      {#if d.contribution.enabled && !view.paused && d.vm?.compatible}
        <button disabled={ws.working||d.jobs.length>0||!!d.installation} onclick={run}>
          <FileCheck2 size={15}/>{baseline?'Repeat comparison':'Check original inputs'}
        </button>
        {#if d.jobs.length||d.installation}<small>Available after current work finishes.</small>{/if}
      {/if}
    {/if}
  </section>
{/if}
