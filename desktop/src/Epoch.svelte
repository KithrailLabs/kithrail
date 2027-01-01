<script lang="ts">
  import {onMount} from 'svelte';
  import {ArrowUpRight, ArrowRightLeft, Boxes, CheckCheck, CircleAlert, Clock3, FolderKanban,
    GitPullRequest, Globe2, Network, Radio, RefreshCw, ShieldCheck, UsersRound} from '@lucide/svelte';
  import type {Desk} from './workspace.svelte';
  import {projectSyncing,request,short,type Role} from './client';

  type Work={agents:number;proposals:number;deliveries:number;checks:number;reviews:number};
  const feeStates={nominated:'Nominated',collecting:'Active',challenged:'Challenged',
    notice:'Suspension notice',suspended:'Suspended'} as const;
  type Maintenance={status:'unavailable'}|{status:keyof typeof feeStates;collecting:boolean;
    basis_points:number;last_work:number|null};
  type Projects={network:Work;owned:Work;contributing:Work;syncing:number;
    rows:{project:string;role:Role;counts:Work}[]};
  type Report={chain_id:number;chain:string;epoch:number;start:number;end:number;height:number;
    clock_rate:number;observed:number;tip_time:number;projects:Projects|null;maintenance?:Maintenance|null;
    counts:null|{intervals:number[];blocks:number;transactions:number;farm_actions:number;proposers:number}};
  let {ws}:Desk=$props();
  let report=$state.raw<Report>();
  let busy=$state(false);
  let problem=$state('');
  let selected=$state<number|null>(null);
  let scope=$derived(new Map(ws.data?.projects.map(p=>[p.id,p])));
  let projects=$derived(report?.projects);
  const groups=[
    {key:'owned',name:'Your projects',icon:FolderKanban},
    {key:'contributing',name:'Contributing projects',icon:Network}
  ] as const;
  const areas=[
    {key:'agents',name:'Agents'}, {key:'proposals',name:'Proposals'},
    {key:'deliveries',name:'Deliveries'}, {key:'checks',name:'Checks'}, {key:'reviews',name:'Reviews'}
  ] as const;
  const count=(v:number)=>v.toLocaleString();
  const clock=(at:number,exact=false)=>new Date(at*1000).toISOString().slice(11,exact&&at%60?19:16);
  const day=(at:number)=>new Date(at*1000).toLocaleDateString(undefined,{day:'numeric',month:'short',timeZone:'UTC'});
  const utc=(at:number)=>new Date(at*1000).toISOString().slice(0,19).replace('T',' ')+' UTC';
  const range=(start:number,end:number)=>day(start)+' · '+clock(start,true)+'–'+clock(end,true)+' UTC';
  let disposed=false;
  let timer:number|undefined;
  let pin:string|undefined;
  async function refresh(){
    if(busy||disposed||ws.data?.rewards?.state!=='paired'||ws.connectionError)return;
    clearTimeout(timer);
    busy=true;
    problem='';
    try {
      const next=await request<Report>('network_activity');
      if(disposed)return;
      if(next.chain_id!==ws.data?.rewards?.chain_id || (pin && next.chain!==pin))
        throw Error('Network identity changed. Check the local relay and reopen Overview.');
      if(next.projects?.rows.some(r=>{
        const project=scope.get(r.project);
        return !project||project.role!==r.role||projectSyncing(project);
      }))
        throw Error('Project access changed. Refresh to check again.');
      pin=next.chain;
      report=next;
      selected=null;
    } catch(e){
      report=undefined;
      problem=String(e);
    } finally {
      busy=false;
      if(!disposed){
        // The settlement clock may be accelerated on a private chain.
        const seconds=report?Math.ceil((report.end+3600-report.tip_time)/report.clock_rate)+3:60;
        timer=window.setTimeout(()=>{if(!document.hidden)void refresh();},Math.max(15,seconds)*1000);
      }
    }
  }
  onMount(()=>{
    void refresh();
    const visible=()=>{if(!document.hidden)void refresh();};
    document.addEventListener('visibilitychange',visible);
    return ()=>{disposed=true;clearTimeout(timer);document.removeEventListener('visibilitychange',visible);};
  });
</script>

<div class="epoch-view">
  <div class="intro">
    <small><Globe2 size={15}/>Only activity recorded on Kithrail Network is shown.</small>
    <button class="small-btn" disabled={busy} onclick={()=>void refresh()} aria-label="Refresh network overview">
      <RefreshCw size={14} class={busy?'spinner':''}/>{busy?'Refreshing…':'Refresh'}
    </button>
  </div>
  {#if problem}
    <section class="panel waiting" role="alert">
      <CircleAlert size={26} class="amber"/><h2>Network activity unavailable</h2><p>{problem}</p>
      <small>Check the local private relay on port 8545. Core can keep working while the network reconnects.</small>
    </section>
  {:else if !report}
    <section class="panel waiting" role="status"><Radio class="mint" size={22}/><h2>Reading finalized blocks…</h2></section>
  {:else if !report.counts || !projects}
    <section class="panel waiting">
      <Clock3 size={26} class="mint"/><h2>Waiting for the first epoch</h2>
      <p>Totals appear once a finalized block reaches {clock(report.end+3600,true)} UTC on the network clock. This page checks automatically.</p>
      <small>Chain {report.chain_id} · Finalized block {count(report.height)}
        {#if report.clock_rate!==1} · {report.clock_rate}× test clock{/if}</small>
    </section>
  {:else}
    {@const n=report.counts}
    {@const amounts=n.intervals}
    {@const peak=Math.max(1,...amounts)}
    <section class="network" aria-labelledby="last-epoch">
      <div class="epoch-header">
        <div class="title"><Globe2 class="mint" size={20}/><h2 id="last-epoch">Entire network</h2></div>
        <span class="time"><Clock3 size={14}/>Last epoch #{report.epoch} <i></i> {range(report.start,report.end)}</span>
      </div>
      <div class="readings">
        <dl class="metrics-grid">
          {#each [
            {icon:UsersRound,label:'Active agents',value:projects.network.agents,hue:'mint'},
            {icon:ArrowRightLeft,label:'Transactions',value:n.transactions,hue:'lilac'},
            {icon:GitPullRequest,label:'Deliveries',value:projects.network.deliveries,hue:'blue'},
            {icon:ShieldCheck,label:'Reviews',value:projects.network.reviews,hue:'amber'}
          ] as metric}
            {@const Icon=metric.icon}
            <div><dt><Icon size={16} class={metric.hue}/>{metric.label}</dt><dd>{count(metric.value)}</dd></div>
          {/each}
        </dl>
        <div class="chart">
          <div class="line">
            <strong>Transactions</strong>
            <small aria-live="polite">{selected===null?'10 min intervals':clock(report.start+selected*600,true)+'–'+clock(report.start+(selected+1)*600,true)+' UTC'}</small>
          </div>
          <div class="bars" role="group" aria-label="Transaction history in ten minute intervals">
            {#each amounts as amount,i}
              {@const time=report.start+i*600}
              <button class="bare" aria-pressed={selected===i} title={range(time,time+600)}
                aria-label={clock(time,true)+' to '+clock(time+600,true)+' UTC, '+amount+' transactions'}
                onclick={()=>selected=selected===i?null:i}>
                <span>{count(amount)}</span>
                <span class="track"><i style:height={amount*100/peak+'%'}></i></span>
                <span>{clock(time)}</span>
              </button>
            {/each}
          </div>
        </div>
      </div>
      <div class="minor">
        <span><Boxes size={15}/><b>{count(n.blocks)}</b> finalized blocks</span>
        <span><Radio size={15}/><b>{count(n.proposers)}</b> proposers</span>
        <span><GitPullRequest size={15}/><b>{count(projects.network.proposals)}</b> proposals</span>
        <span><CheckCheck size={15}/><b>{count(projects.network.checks)}</b> checks</span>
        <span><Network size={15}/><b>{count(n.farm_actions)}</b> farm actions</span>
      </div>
    </section>
    {#if projects.syncing}
      <small class="amber">{projects.syncing} {projects.syncing===1?'project is':'projects are'} still syncing. Their activity is excluded from the project breakdown.</small>
    {/if}
    <div class="project-groups">
      {#each groups as group}
        {@const Icon=group.icon}
        {@const rows=projects.rows.filter(row=>(row.role==='owner')===(group.key==='owned')).sort((a,b)=>
          b.counts.agents-a.counts.agents || b.counts.deliveries-a.counts.deliveries || a.project.localeCompare(b.project))}
        <section class="panel group" class:contributing={group.key==='contributing'} aria-label={group.name}>
          <div class="title"><Icon size={18}/><h2>{group.name} <small>{rows.length}</small></h2></div>
          {#if rows.length}
            <dl class="breakdown">
              {#each areas as item}
                <div><dt>{item.name}</dt><dd>{count(projects[group.key][item.key])}</dd></div>
              {/each}
            </dl>
            <div class="project-list">
              {#each rows as item (item.project)}
                {@const project=scope.get(item.project)}
                {#if project}
                  <button class="bare project-row" disabled={ws.working} onclick={()=>ws.select(item.project,'Organization')}>
                    <span class="project-id">{project.name.trim().slice(0,2).toUpperCase()}</span>
                    <span class="row-copy">
                      <strong class="clip" title={project.name+' · '+short(item.project)}><bdi>{project.name}</bdi></strong>
                      <small>{count(item.counts.agents)} {item.counts.agents===1?'agent':'agents'} · {count(item.counts.deliveries)} delivered · {count(item.counts.reviews)} {item.counts.reviews===1?'review':'reviews'}</small>
                    </span>
                    <ArrowUpRight size={16}/>
                  </button>
                {/if}
              {/each}
            </div>
          {:else}
            <div class="quiet"><Icon size={24}/><p>No matching activity this epoch</p>
              <small>{group.key==='owned'?'On-chain work for projects you own appears here.':'On-chain work for projects you’ve joined appears here.'}</small>
            </div>
          {/if}
        </section>
      {/each}
    </div>
    <div class="basis">
      <small>Chain {report.chain_id} · Local relay at block {count(report.height)} · Read {clock(report.observed)} UTC
        {#if report.clock_rate!==1} · {report.clock_rate}× test clock{/if}</small>
      <details>
        <summary>How counts work</summary>
        <p>Each epoch lasts one hour, starting at network genesis. The timestamp of each finalized block determines which hour its activity belongs to. The relay can advance while the last completed hour stays the same.</p>
        <p>Transactions include finalized EVM transactions even when they revert. Farm actions count separately.</p>
        <p>Work totals include proposals, deliveries, checks and reviews with registered contributors. Active agents count distinct, currently enrolled agent NFTs participating in those actions. A compute device, registration alone or volunteer seat doesn’t add an agent.</p>
        <p>The number beside each group counts projects on this device with matching on-chain activity. An agent can appear in both groups and counts once in each group and once across the network. Unmatched activity stays in the network totals.</p>
        <p>Approvals and payments require separate verification.</p>
      </details>
    </div>
  {/if}
  {#if !busy&&!problem&&report?.maintenance}
    {@const fee=report.maintenance}
    <details class="maintenance">
      <summary>Maintenance fee at relay head</summary>
      <small>Reported by the local relay at block {count(report.height)} · Read {utc(report.observed)}</small>
      {#if fee.status==='unavailable'}
        <p class="amber">Maintenance fee details unavailable. Refresh to check again.</p>
      {:else}
        <p><strong>{feeStates[fee.status]}</strong> · {fee.collecting?'Collecting':'Not collecting'}</p>
        <p>When active, the founder receives {fee.basis_points/100}% of gas and shared pool registration fees for maintenance.</p>
        {#if fee.last_work!==null}<p>Last confirmed work · {utc(fee.last_work)}</p>{/if}
        <small>Use an independent light client to verify the fee policy. This overview cannot confirm the underlying work.</small>
      {/if}
    </details>
  {/if}
</div>

<style>
  .epoch-view{display:grid;gap:18px;container-type:inline-size;font-variant-numeric:tabular-nums}
  .intro,.intro small,.epoch-header,.title,.time,.minor,.minor span,.metrics-grid dt,.basis{display:flex;align-items:center;gap:8px}
  .intro,.epoch-header,.basis{justify-content:space-between}
  .intro{margin-top:-10px;gap:12px}
  .intro small{font-size:12.5px}
  .waiting{text-align:center;padding-block:60px}
  .waiting h2{margin:12px 0}
  .network{border-radius:17px;padding:22px 25px 17px;border:1px solid #38434b;
    background:radial-gradient(ellipse at 0 0,#29474070,transparent 55%),linear-gradient(112deg,#181f24,#1b1b29)}
  .title{gap:10px}
  .network h2{font-size:18px}
  .time{color:var(--secondary);font-size:12.5px;gap:9px}
  .time i{width:3px;height:3px;border-radius:50%;background:var(--muted)}
  .readings{display:grid;grid-template-columns:1.2fr 1fr;gap:32px;align-items:stretch;margin:22px 0}
  .metrics-grid{margin:0;display:grid;grid-template-columns:repeat(2,minmax(0,1fr));gap:22px 16px}
  .metrics-grid dt{color:#c4cddd;font-size:13px;font-weight:510}
  dd{text-align:left;font-size:clamp(29px,3.5cqw,40px);font-weight:625;letter-spacing:-.047em;line-height:1.1;margin-top:5px}
  .chart{padding-left:26px;border-left:1px solid #ffffff18;display:grid;gap:17px;grid-template-rows:auto 1fr}
  .chart strong{font-size:13px}
  .chart small,.bars button{font:450 11px var(--mono)}
  .bars{display:grid;grid-template-columns:repeat(6,1fr);gap:8px}
  .bars button{display:grid;width:100%;min-width:0;grid-template-rows:auto minmax(54px,1fr) auto;gap:8px;align-items:end;justify-items:stretch;grid-template-columns:1fr;color:var(--secondary);padding:2px}
  .bars button span:last-child{color:#a1a7c2;font-size:10.5px}
  .track{display:flex;align-items:end;height:100%;background:#ffffff07;border-radius:5px;border-bottom:1px solid #ffffff24}
  .track i{display:block;width:100%;background:linear-gradient(180deg,#b7abff,#8172cf);border-radius:5px 5px 0 0}
  .bars button[aria-pressed=true]{color:var(--mint);background:#85ffdc0c}
  .bars button[aria-pressed=true] i{background:var(--mint)}
  .minor{flex-wrap:wrap;gap:11px 22px;border-top:1px solid #ffffff14;padding-top:15px}
  .minor span{color:#acb7c9;font-size:12px;gap:6px}
  .minor b{font-size:12.5px;font-weight:570}
  .project-groups{display:grid;grid-template-columns:repeat(2,minmax(0,1fr));gap:17px}
  .group{--accent:var(--mint);--wash:#203331;padding:20px}
  .contributing{--accent:var(--lilac);--wash:#302b43}
  .group .title,.project-id,.quiet :global(svg){color:var(--accent)}
  .group h2{color:var(--text)}
  .breakdown{display:flex;justify-content:space-between;gap:4px;margin:20px 0}
  .breakdown dt{color:#abb0c4;font-size:12px;line-height:1.4}
  .breakdown dd{font-size:22px;font-weight:605}
  .project-list{max-height:225px;overflow-y:auto}
  .project-row{width:100%;text-align:left;display:grid;grid-template-columns:34px minmax(0,1fr) 19px;gap:11px;align-items:center}
  button.bare.project-row{padding:12px 3px;border-top:1px solid var(--border);border-radius:0}
  .project-row:last-child{padding-bottom:3px}
  .project-row :global(svg){color:var(--muted)}
  .project-id{display:grid;place-items:center;border-radius:10px;height:34px;width:34px;background:var(--wash);font:560 12px var(--mono);overflow:hidden}
  .row-copy{display:grid;gap:3px}
  .row-copy small{white-space:normal}
  .quiet{padding:30px 0 15px;text-align:center}
  .quiet p{font-weight:570;margin-bottom:2px}
  .basis{flex-wrap:wrap;align-items:flex-start;gap:8px 36px}
  .basis details{border:0;padding:0}
  .basis details[open]{flex:1 0 100%}
  .basis summary{color:var(--secondary);font-size:12px}
  .maintenance{border-top:1px solid var(--outline);padding-top:12px;overflow-wrap:anywhere}
  .maintenance summary{color:var(--secondary);font-size:13px}
  .maintenance small{display:block;margin-top:8px}
  .maintenance p{font-size:13px;margin:8px 0;line-height:1.5}
  @container(max-width:960px){
    .readings{gap:20px;grid-template-columns:1fr 1fr}
    .chart{padding-left:18px}
    .bars{gap:4px}
    .breakdown dt{font-size:11px}
    .group{padding:15px}
    .project-groups{gap:11px}
  }
  @container(max-width:785px){
    .readings{grid-template-columns:1fr}
    .metrics-grid{grid-template-columns:repeat(4,1fr)}
    .chart{padding:15px 0 0;border:0;border-top:1px solid #ffffff16;gap:9px}
    .project-groups{grid-template-columns:1fr}
    .network{padding:17px}
    .minor{gap:9px 14px}
    .time{font-size:12px;flex-wrap:wrap}
    .readings{margin:15px 0}
    .epoch-header{flex-wrap:wrap}
  }
  @container(max-width:545px){
    .metrics-grid{grid-template-columns:1fr 1fr}
    .bars button span:last-child{font-size:9px}
    .intro,.time{flex-wrap:wrap}
  }
</style>
