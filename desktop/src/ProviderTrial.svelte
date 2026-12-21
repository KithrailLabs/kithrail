<script lang="ts">
  import {ArrowUpRight,CheckCircle2} from '@lucide/svelte';
  import {services} from './ProviderOptions.svelte';
  import type {Candidate} from './client';
  import type {Desk} from './workspace.svelte';
  let {ws,candidate}:Desk&{candidate?:Candidate}=$props();
  const view=$derived(ws.view!);
  const data=$derived(ws.data!);
  const local=$derived(data.bindings.filter(b=>b.projects.includes(ws.project)&&!b.disabled));
  const allowed=$derived([['local','Local models'],...services].filter(([id])=>view.spec.allowed_providers.includes(id)));
  const routes=$derived(allowed.map(([id,label])=>{
    const assigned=local.filter(b=>b.provider===id);
    const usage=data.model_usage.filter(item=>item.provider===id);
    const success=usage.filter(item=>item.calls>item.failures+item.interruptions).map(item=>item.activity);
    const authors=candidate?.authors.filter(agent=>view.agents[agent]?.provider===id)??[];
    const approvals=Object.values(candidate?.reviews??{}).filter(vote=>vote.approve&&!vote.blocking&&view.agents[vote.reviewer]?.provider===id);
    return {id,label,assigned:assigned.length,
      funded:assigned.filter(b=>b.directed_budget??b.budget).length,registered:assigned.filter(b=>b.registered).length,
      activity:[...new Set(success)].join(', '),authors,approvals};
  }));
  const ready=$derived(local.filter(b=>b.directed_budget??b.budget));
  const trusted=$derived(!!data.policy?.grants[data.device.id]?.trusted);
  const planners=$derived(ready.filter(b=>b.skills.includes('plan')||b.skills.includes('classify')));
  const authors=$derived(ready.filter(b=>b.skills.includes('implement')));
  const reviewers=$derived(ready.filter(b=>trusted&&b.skills.includes('review')));
  const independent=$derived(Math.max(0,reviewers.length-Number(authors.some(b=>reviewers.some(r=>r.agent===b.agent)))));
  const needs=$derived([!planners.length?'a planner':'',!authors.length?'an author':'',
    independent<2?'two reviewers independent of the author':'',!data.validation?'a validator':''].filter(Boolean));
</script>
<section class="trial">
  <div class="line">
    <h3>Provider trial</h3>
    <small>{candidate?'Evidence available':view.paused?'Paused':'Project enabled'}</small>
  </div>
  {#if !candidate}
    {#if data.policy?.public_reviews}
      <p>Assign four distinct operators for the author, validator and two reviewers. More models on this computer share the same operator.</p>
    {:else}
      <p>Connect at least three models for an author and two independent reviewers. Kithrail matches each step to an available agent. One example may use only part of the team.</p>
      {#if needs.length}
        <p>Still needed on this computer or a peer · {needs.join(', ')}.</p>
      {:else}
        <p>Local assignments cover a routine proposal. Each model must connect successfully and remain eligible when work starts.</p>
      {/if}
    {/if}
  {/if}
  <div class="routes">
    {#each routes as route (route.id)}
      <article class="item">
        <div class="line">
          <strong>{route.label}</strong>
          {#if ws.execute&&!candidate}
            <button class="text-btn" disabled={ws.working} onclick={()=>route.id==='local'?ws.open('setup','team'):ws.open('provider',route.id)}>
              {route.assigned?'Review':'Assign'} {route.label}<ArrowUpRight size={13}/>
            </button>
          {/if}
        </div>
        <small>{route.assigned?route.registered+' of '+route.assigned+' introduced here · '+route.funded+' with allowance':'No local assignment'}</small>
        {#if route.activity}<small>Successful calls here · {route.activity}</small>{/if}
        {#each route.authors as agent}
          <span><CheckCircle2 size={13}/>Author · {ws.name(agent)}</span>
        {/each}
        {#each route.approvals as vote}
          <span><CheckCircle2 size={13}/>Approval · {ws.name(vote.reviewer)}
            {#if !data.compact||data.focus===candidate?.id} · Checks repeated {vote.reruns?.filter(r=>r.passed).length??0}{/if}
          </span>
        {/each}
      </article>
    {/each}
  </div>
  {#if !candidate}
    <p>Allowances and model calls shown here belong to this computer. Peers manage their own limits. Check each account before starting, including the calls needed for introductions.</p>
    <div class="actions">
      {#if ws.execute&&trusted&&!data.validation}<button onclick={()=>ws.open('setup','environment')}>Set up trial validation</button>{/if}
      <button onclick={()=>ws.navigate('Resources')}>Review allowances</button>
      <button onclick={()=>ws.open('guide')}>Check trial setup</button>
    </div>
    {#if view.paused}
      <p>{view.organization_paused?'Organization work is paused. Review the controls before resuming.':'Use Resume at the top of the project when the team is ready. This enables eligible work under existing grants.'}</p>
    {:else if data.blocked}
      <small>Local work · {data.blocked}</small>
    {/if}
  {:else}
    <p>Authors and approvals come from the reviewed change across the project. Successful calls on this device include introductions and other work on this trial. Open the review for the check results and the Git bundle.</p>
  {/if}
</section>
<style>
  .trial{margin:18px 0;border-top:1px solid var(--outline);padding-top:15px}
  .trial h3{margin:0}
  .routes{display:grid;gap:10px;grid-template-columns:repeat(auto-fit,minmax(min(220px,100%),1fr));margin:12px 0}
  .item{display:flex;flex-direction:column;gap:6px;min-width:0;overflow-wrap:anywhere}
  .line,.actions{display:flex;flex-wrap:wrap;align-items:center;gap:8px}
  .item span{display:flex;align-items:center;gap:6px;font-size:12px}
  small{line-height:1.4}
</style>
