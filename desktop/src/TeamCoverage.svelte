<script lang="ts">
  import {ChevronRight, UsersRound} from '@lucide/svelte';
  import {inFocus, type WorkerRoles} from './client';
  import type {Desk} from './workspace.svelte';
  import {coverageSummary, roleNotes, roleSummary} from './team';

  let {ws}:Desk=$props();
  let d=$derived(ws.data!);
  let current=$derived(ws.current!);
  let focus=$derived(d.project_focus?.policy.projects);
  let others=$derived(d.projects.filter(p=>p.id!==current.id));
</script>

{#snippet count(r:WorkerRoles)}
  <span class="counts">
    <span class:amber={!r.planners}>{r.planners} {r.planners===1?'planner':'planners'}</span>
    <span class:amber={!r.authors}>{r.authors} {r.authors===1?'author':'authors'}</span>
    <span class:amber={r.independent<2}>{r.independent} independent {r.independent===1?'reviewer':'reviewers'}</span>
  </span>
{/snippet}

<details class="coverage">
  <summary>
    <UsersRound size={16} class="lilac"/>
    <strong>Local team coverage</strong>
    <span class="grow muted">{coverageSummary(current,focus)}</span>
    <ChevronRight size={15} class="arrow"/>
  </summary>
  <div class="inside">
    <p>This snapshot counts eligible agents on this computer, including hosted models. It reflects current access and available allowance. One agent can fill several roles. Authors cannot review their own changes.</p>
    {#each [current,...others] as project (project.id)}
      {@const c=project.coverage}
      {@const here=project.id===current.id}
      {@const excluded=focus&&!inFocus(focus,project.id)}
      <section class="entry" aria-label={project.name}>
        <div class="line">
          <strong>{project.name}</strong>
          {#if excluded}
            <button class="text-btn" onclick={()=>ws.open('allocation')}>Edit focus<ChevronRight size={14}/></button>
          {:else if here}
            <button class="text-btn" onclick={()=>ws.open('guide')}>Review setup<ChevronRight size={14}/></button>
          {:else}
            <button class="text-btn" onclick={()=>ws.select(project.id)}>Open project<ChevronRight size={14}/></button>
          {/if}
        </div>
        <small class="muted">{coverageSummary(project,focus)}</small>
        {#if c?.enrolled}
          {#if c.operator_reviews}
            <small>Independent operators required. Models and devices controlled by one operator share one seat.</small>
          {/if}
          {@render count(c.general)}
          {#if c.directed.agents!==c.general.agents}
            <small class="lilac">With reserved allowance for human requests and critical work</small>
            {@render count(c.directed)}
          {/if}
          {#if roleNotes(c)}<small class="amber">{roleNotes(c)}</small>{/if}
          {#if c.local_models}
            {@const local=c.local_models}
            <small class="local-models" class:amber={!local.covered&&c.general.covered}>
              <strong>Local models only</strong> ·
              {#if !local.agents}No eligible local models
              {:else if c.operator_reviews}Requires other operators
              {:else if local.covered}Routine model roles covered
              {:else}{roleSummary(local)}{/if}
            </small>
            {#if local.agents&&local.agents!==c.general.agents}
              {@render count(local)}
            {/if}
          {/if}
          {#if c.review_test_needed}
            <div class="line">
              <small class="amber">{c.review_test_needed} local {c.review_test_needed===1?'reviewer needs':'reviewers need'} a passing private test. Other assignments keep their existing permissions.</small>
              {#if here&&d.model_trials?.retest}
                <button class="text-btn" onclick={()=>ws.open('trials','retest')}>Review tests<ChevronRight size={14}/></button>
              {/if}
            </div>
          {/if}
          <small>{c.validation?'Candidate checks enabled':'Candidate checks off here'} · {c.general.assistants} for assistance · {c.general.discovery} for discovery</small>
          {#if c.visual_checks}
            <small>Visual checks · {c.directed.visual} with image review access. Text-only approvals need a separate signed inspection.</small>
          {/if}
        {/if}
      </section>
    {/each}
    <p>Peers may fill gaps. Their current allowances stay private. Idle limits, guest compatibility, task requirements and publication rules apply separately.</p>
  </div>
</details>
<style>
  .coverage{background:var(--surface);border:1px solid var(--outline);border-radius:11px;margin:0 0 17px;overflow-wrap:anywhere}
  summary{display:flex;align-items:center;gap:10px;cursor:pointer;padding:11px 15px;list-style:none;font-size:13px}
  summary::-webkit-details-marker{display:none}
  summary:focus-visible{outline:2px solid var(--lilac);border-radius:11px}
  summary:hover{background:var(--raised);border-radius:11px}
  .coverage[open] :global(.arrow){transform:rotate(90deg)}
  .inside{padding:0 16px 13px;display:grid;gap:11px}
  p{font-size:12px;line-height:1.5;color:var(--secondary);margin:0}
  .entry{display:grid;gap:5px;border-top:1px solid var(--outline);padding-top:8px;min-width:0}
  .line{gap:10px;flex-wrap:wrap}
  .counts{display:flex;gap:7px 14px;flex-wrap:wrap;font-size:13px;color:var(--text)}
  @media(max-width:740px){summary{flex-wrap:wrap}summary span{order:1;flex-basis:100%}summary :global(.arrow){margin-left:auto}}
</style>
