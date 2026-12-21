<script lang="ts">
  import {untrack} from 'svelte';
  import {short} from './client';
  import type {Desk} from './workspace.svelte';
  let {ws}:Desk=$props();
  const current=untrack(()=>ws.data!.policy?.public_reviews);
  const old=Object.values(current?.operators??{});
  const names=[...new Set(old)];
  let seats=$state<Record<string,string>>(Object.fromEntries(Object.entries(current?.operators??{}).map(
    ([id,group])=>[id,String(names.indexOf(group)+1)])));
  let excluded=$state<string[]>((current?.excluded??[]).map(g=>String(names.indexOf(g)+1)));
  let independent=$state(!!current);
  let members=$derived(ws.members.filter(([,g])=>!g.expires||g.expires>ws.data!.time));
  let groups=$derived([...new Set(members.map(([id])=>seats[id]).filter(Boolean))].sort((a,b)=>Number(a)-Number(b)));
  let assigned=$derived(groups.map(k=>members.map(([id])=>id).filter(id=>seats[id]===k)));
  let proposal=$derived(independent?{mode:'independent',groups:assigned,
    exclude:assigned.filter((_,i)=>excluded.includes(groups[i])).map(row=>row[0])}:{mode:'ordinary'});
  type Preview={approval:string;eligible_operators:number|null;ready:boolean;effect:string};
  let preview=$state<Preview>();
  let approved=$state('');
  let key=$derived(JSON.stringify([ws.project,ws.view?.epoch,ws.view?.paused,proposal]));
  function inspect(){
    const pinned=key;
    void ws.act<Preview>('review_groups',{project:ws.project,proposal},'',v=>{preview=v;approved=pinned});
  }
</script>
<details>
  <summary>Review independence · {current?'One seat per operator':'Agent level'}</summary>
  <p>For public projects, group devices controlled by the same person or organization. An author, validator or reviewer cannot take a second seat. Exclude any operator with a separate financial interest in this outcome.</p>
  {#if ws.owner}
    <label class="check"><input type="checkbox" bind:checked={independent}/> Require independent operators</label>
    {#if independent}
      <small>Unknown devices cannot validate or vote. Assign a group only after verifying who controls the device.</small>
      {#each members as [id,g]}
        <label class="member"><span title={id}>{ws.device(id)} · {g.role}</span>
          <select aria-label={'Operator for '+short(id)} bind:value={seats[id]}>
            <option value="">Unknown</option>
            {#each members as _,i}<option value={String(i+1)}>Operator {i+1}</option>{/each}
          </select>
        </label>
      {/each}
      {#each groups as n}
        <label class="check"><input type="checkbox" bind:group={excluded} value={n}/> Exclude operator {n} from voting and validation</label>
      {/each}
    {/if}
    {#if !ws.view?.paused || ws.data?.policy?.allow_publish}
      <p>Pause the project and disable publisher authority before changing this policy.</p>
    {:else if preview&&key===approved}
      {#if preview.eligible_operators!==null}
        <p>{preview.eligible_operators} trusted {preview.eligible_operators===1?'operator group':'operator groups'} before author exclusions. A routine public change needs an author, a separate validator and two independent reviewers.</p>
        {#if preview.eligible_operators<4}
          <p class="amber">This roster cannot complete routine work yet. Verify more independent operators before resuming.</p>
        {/if}
      {/if}
      <p class="amber">{preview.effect}</p>
      {#if preview.ready}
        <button disabled={ws.working} onclick={()=>ws.act('review_groups',{project:ws.project,proposal,confirm:preview?.approval},'Review policy signed')}>Sign policy and rotate keys</button>
      {:else}<small>Wait for synchronization and reconcile outstanding publication first.</small>{/if}
      <button onclick={()=>preview=undefined}>Cancel</button>
    {:else}
      <button disabled={ws.working||independent&&!groups.length||!independent&&!current} onclick={inspect}>Preview policy change</button>
    {/if}
  {:else if current}
    {#each members as [id]}
      <small>{ws.device(id)} · {seats[id]?'Operator '+seats[id]+(excluded.includes(seats[id])?' · Excluded':''):'Unknown'}</small>
    {/each}
  {/if}
</details>
<style>
  details{margin-top:12px}
  summary{cursor:pointer}
  .member{display:flex;align-items:center;justify-content:space-between;gap:8px;margin:8px 0}
  select{width:auto;max-width:55%}
  small{display:block;margin:8px 0}
</style>
