<script lang="ts">
  import {ArrowUpRight,Search} from '@lucide/svelte';
  import type {Desk} from './workspace.svelte';
  import {categories} from './workforce';
  import {elapsed,label,strengths} from './client';
  import Badge from './Badge.svelte';
  import Portrait from './Portrait.svelte';

  let {ws}:Desk=$props();
  const d=$derived(ws.data!);
  const roster=$derived(ws.workforce);
  const devices=$derived([...roster.devices].filter(([,r])=>r.count)
    .sort(([a],[b])=>a===d.device.id?-1:b===d.device.id?1:a.localeCompare(b)));
  let node=$state('');
  let group=$state('');
  let search=$state('');
  const needle=$derived(search.trim().toLowerCase());
  const scoped=$derived(roster.rows.filter(({agent})=>!node||node===agent.node));
  const visible=$derived(scoped.filter(({id,agent,group:state})=>
    (!group||group===state)&&(!needle||[ws.name(id),agent.provider,agent.model,agent.node,id]
      .some(s=>s.toLowerCase().includes(needle)))));
</script>

<section class="roster" aria-label="Project agents">
  <div class="toolbar">
    <div class="search-field">
      <Search size={15}/><input type="search" aria-label="Find an agent" placeholder="Find an agent" bind:value={search}/>
    </div>
    <select aria-label="Filter agents by device" bind:value={node}>
      <option value="">All devices · {devices.length}</option>
      {#each devices as [id,report] (id)}
        <option value={id}>{ws.device(id)} · {report.contact==='online'||report.contact==='local'
          ?report.working+' of '+report.count+' working':label(report.contact)+' · '+report.count}</option>
      {/each}
    </select>
    <select aria-label="Filter agents by activity" bind:value={group}>
      <option value="">All activity · {scoped.length}</option>
      {#each Object.entries(categories) as [key,title]}
        {@const count=scoped.filter(row=>row.group===key).length}
        <option value={key} disabled={!count&&key!==group}>{title} · {count}</option>
      {/each}
    </select>
    {#if group||node||search}
      <button class="text-btn" onclick={()=>{search='';group='';node='';}}>Clear filters</button>
    {/if}
    <small role="status">{visible.length} of {roster.rows.length} agents</small>
  </div>
  {#if ws.signal}
    <small class="amber">Live status unavailable. Showing the last saved reports.</small>
  {:else if devices.some(([id])=>id!==d.device.id)}
    <small>Peer activity comes from this project’s last sync. A claim reserves a task. A missing report leaves the agent’s activity unknown.</small>
  {/if}
</section>
<div class="agents">
  {#each visible as {id,agent:a,status,last} (id)}
    {@const stats=d.experience[id]?.personal}
    {@const best=strengths(d.fit?.[id],!ws.view?.spec.repos.length)}
    {@const link=roster.devices.get(a.node)}
    {@const title=status.task?ws.view?.tasks[status.task]?.work.title:
      status.objective?ws.view?.objectives[status.objective]?.title.split('\n')[0]:undefined}
    {@const previous=last&&ws.view?.tasks[last.task]?.work.title}
    <button class="panel profile" onclick={()=>ws.open('agent',id)}>
      <div class="line"><Badge value={status.value} text={status.text}/><ArrowUpRight size={16} class="muted"/></div>
      <Portrait avatar={a.profile.avatar} name={ws.name(id)} size={96}/>
      <h2>{ws.name(id)}</h2>
      <span class="muted clip" title={a.model}>{label(a.provider)} · {a.model}</span>
      {#if a.node===d.device.id&&status.value!=='retired'&&d.contribution.provider_slots?.[a.provider]===0}<small class="amber">New jobs paused</small>{/if}
      <div class="tags">{#each best.slice(0,2) as item}<Badge value="active" text={item.label} dot={false}/>{:else}<small>Learning strengths</small>{/each}</div>
      {#if title}<p class="clip" {title}>{title}</p>{/if}
      {#if status.phase}
        <small class="mint clip" title={status.phase}>{status.phase}</small>
      {:else if last&&previous&&!title&&status.value!=='running'&&status.value!=='elsewhere'}
        <small class="clip" title={previous}>Last attempt · {previous}</small>
        <small>{last.text} · {elapsed(last.at,d.time)}</small>
      {/if}
      <div class="foot">
        <span title={a.node}>{ws.device(a.node)}</span>
        {#if a.node!==d.device.id&&link?.sync&&!ws.signal}
          <span>Synced {elapsed(link.sync,d.time).replace('Just now','just now')}</span>
        {/if}
      </div>
      <div class="line"><span><b>{stats?.accepted??0}</b> accepted</span><span><b>{stats?.reviews??0}</b> reviewed</span></div>
    </button>
  {:else}
    <p class="muted">No agents match these filters.</p>
  {/each}
</div>

<style>
  .roster{display:grid;gap:10px}
  .profile .clip,.profile h2{max-width:100%}
  .profile h2{overflow-wrap:anywhere}
  .profile .line :global(.badge){white-space:normal}
  .profile .foot{padding-top:10px}
  .profile .tags{justify-content:center}
</style>
