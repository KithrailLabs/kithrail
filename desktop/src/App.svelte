<script lang="ts">
  import PublicationBadge from './PublicationBadge.svelte';
  import {onMount} from 'svelte';
  import {
    LayoutDashboard, FolderKanban, UsersRound, Columns3, MessagesSquare, ShieldCheck, ChartNoAxesCombined,
    Cpu, BookOpen, SlidersHorizontal, ChevronsUpDown, ChevronRight, Search, Bell, CircleStop, Radio, CloudOff,
    UserRoundPlus, Plus, Laptop, X, CheckCircle2, TriangleAlert, ArrowDownToLine, Fingerprint, Pause, Play,
    RefreshCw, LoaderCircle, PanelLeft, FilePlus2, Network, LockKeyhole, CircleHelp, Activity
  } from '@lucide/svelte';
  import mark from './mark.svg';
  import networkMark from './network.svg';
  import {Workspace} from './workspace.svelte';
  import {short, type Page} from './client';
  import Organization from './Organization.svelte';
  import Project from './Project.svelte';
  import Work from './Work.svelte';
  import Conversations from './Conversations.svelte';
  const machine = () => import('./Machine.svelte');
  import Installation from './Installation.svelte';
  const dialog=()=>import('./Modal.svelte');
  import NodeUpgrade from './NodeUpgrade.svelte';
  const rewards=()=>import('./Rewards.svelte');
  const overview=()=>import('./Overview.svelte');
  const details=()=>import('./DeviceDetails.svelte');

  const ws=new Workspace();
  const nav:[string,[Page,typeof Cpu][]][]=[
    ['Workspace',[['Overview',Activity],['Organization',LayoutDashboard],['Projects',FolderKanban],['Workforce',UsersRound],['Task board',Columns3],['Communications',MessagesSquare],['Reviews',ShieldCheck]]],
    ['Insights',[['Intelligence',ChartNoAxesCombined],['Resources',Cpu],['Memory',BookOpen]]],
    ['Manage',[['Control center',SlidersHorizontal]]]
  ];
  let collapsed=$state(false);
  let data=$derived(ws.data);
  let view=$derived(ws.switching?undefined:ws.view);
  let canUse=$derived(!!view || ['Overview','Organization','Projects','Resources','Control center','Intelligence','Workforce'].includes(ws.page));
  let reviewing=$derived(ws.reviews.open.filter(c=>ws.data?.gates[c.id]==='review').length);
  onMount(()=>ws.mount());
  function shortcut(e:KeyboardEvent){
    if((e.metaKey||e.ctrlKey) && e.key.toLowerCase()==='k' && data && !data.upgrade && !data.machine?.review_required && data.rewards?.state!=='unanswered' && !ws.working){
      e.preventDefault(); ws.open('search');
    }
  }
</script>
<svelte:window onkeydown={shortcut}/>
{#if data?.upgrade}
  <NodeUpgrade {ws} change={data.upgrade}/>
{:else if data?.machine?.review_required}
  <main class="loading">
    {#await details() then module}<module.default {ws}/>
    {:catch reason}<p role="alert">{String(reason)}</p>{/await}
  </main>
{:else if data?.rewards?.state==='unanswered'}
  {#await rewards() then module}<module.default {ws} welcome/>
  {:catch reason}<p role="alert">{String(reason)}</p>{/await}
{:else if data}
  <div class="shell" class:collapsed>
    <aside class="rail">
      <div class="brand"><img src={mark} alt="" width="31" height="31"/><span>Kithrail</span></div>
      <nav aria-label="Dashboard">
        {#each nav as [section,pages]}
          <div class="nav-heading">{section}</div>
          {#each pages as [page,Icon]}
            <button title={page} aria-label={page} aria-current={ws.page===page?'page':undefined}
              class:chosen={ws.page===page} onclick={()=>ws.navigate(page)}>
              <Icon size={17}/><span>{page}</span>
              {#if !ws.switching&&page==='Reviews'&&reviewing}<small>{reviewing}</small>{/if}
              {#if !ws.switching&&page==='Task board'&&ws.questions.length}<small>{ws.questions.length}</small>{/if}
            </button>
          {/each}
        {/each}
      </nav>
      <button class="this-node" title="View local resources" onclick={()=>ws.navigate('Resources')}>
        <span class="device-icon"><Laptop size={19}/><i class:paused={!data.contribution.enabled&&!data.volunteer?.active}></i></span>
        <span><b>This computer</b><small>{ws.signal?'Status unavailable':data.volunteer?.active?(data.jobs.length?'Volunteering':'Idle offer open'):data.contribution.enabled?(data.jobs.length?data.jobs.length+' active':'Standby'):'Work paused'}</small></span>
        <ChevronRight size={15}/>
      </button>
    </aside>
    <section class="stage">
      <header class="top">
        <button class="icon" aria-label="Toggle sidebar" onclick={()=>collapsed=!collapsed}><PanelLeft size={17}/></button>
        <div class="divider"></div>
        {#if ws.page==='Overview'}
          <div class="project-select"><img src={networkMark} alt="" width="20" height="20"/><strong>Kithrail Network</strong></div>
        {:else if data.projects.length}
          <div class="project-select">
            <FolderKanban size={16}/>
            <strong class="clip">{ws.targetName ?? 'Projects'}</strong>
            <ChevronsUpDown size={14}/>
            <select aria-label="Current project" value={ws.target} disabled={ws.working}
              onchange={e=>ws.select(e.currentTarget.value,ws.page)}>
              {#if ws.switching&&!ws.targetName}<option value={ws.target}>Opening project…</option>{/if}
              {#each data.projects as p}<option value={p.id}>{p.name}</option>{/each}
            </select>
          </div>
        {:else}
          <button class="bare muted" disabled={ws.switching} onclick={()=>ws.open('identity')}><LockKeyhole size={15}/>Private workspace</button>
        {/if}
        <div class="space"></div>
        <button class="sync-state bare" onclick={()=>ws.navigate('Resources')} title="Connected peers on this project">
          {#if ws.signal || !data.network}<CloudOff size={16}/><span>{ws.connectionError?'Disconnected':ws.signal?'Stale':ws.page==='Overview'?'Core offline':'Offline'}</span>
          {:else if data.loopback_only}<Radio size={17}/><span>Loopback only</span>
          {:else}<Radio size={17}/><span>{ws.current?.pending?'Syncing':ws.onlinePeers?ws.onlinePeers+' connected':'Local only'}</span>{/if}
        </button>
        <button class="find" aria-label="Search workspace" disabled={ws.switching} onclick={()=>ws.open('search')}><Search size={15}/><span>Search</span><kbd>⌘ K</kbd></button>
        <button class="icon" title="Setup guide and installation checks" aria-label="Setup guide" disabled={ws.switching} onclick={()=>ws.open('guide')}><CircleHelp size={18}/></button>
        <button class="icon bell" aria-label="Attention queue" disabled={ws.switching} onclick={()=>ws.open('attention')}><Bell size={18}/>{#if !ws.switching&&ws.pending}<i></i>{/if}</button>
        <div class="divider"></div>
        <button class="stop" title="Cancel jobs and disable local contributions" disabled={ws.stopping} onclick={()=>ws.stop()}><CircleStop size={16}/>Stop local</button>
      </header>
      <main>
        <div class="wrap">
          {#if ws.connectionError}<div class="warning"><TriangleAlert size={17}/>The dashboard lost its connection. Showing the last snapshot.
            <button onclick={()=>ws.start()}><RefreshCw size={14}/>Reconnect</button></div>
          {:else if ws.signal==='stale'}<div class="warning" role="status"><TriangleAlert size={17}/>Waiting for this computer. The last snapshot may be out of date.</div>{/if}
          {#if data.relocation}
            <div class="warning"><TriangleAlert size={17}/>Work paused. This profile still uses a previous installation.
              <button disabled={ws.switching} onclick={()=>ws.open('relocate')}>Review installation change</button>
            </div>
          {/if}
          {#if ws.issue&&!ws.modal}<div class="warning" role="alert"><TriangleAlert size={17}/>{ws.issue}<button class="icon" aria-label="Dismiss" onclick={()=>ws.issue=''}><X size={14}/></button></div>{/if}
          {#if view?.paused&&ws.page!=='Overview'}<div class="warning"><Pause size={16}/>{view.organization_paused?(view.project_paused?'Organization and project paused.':'Organization paused. Project work is on hold.'):'Project work paused across connected peers.'}
            {#if view.organization_paused}
              {#if ws.owner}<button onclick={()=>ws.open('pause')}>Manage organization pause</button>{/if}
            {:else if ws.manage}<button onclick={()=>ws.act('pause',{project:ws.project,paused:false},'Resumed project')}><Play size={14}/>Resume</button>{/if}</div>{/if}
          {#if data.installation && !(ws.modal?.kind==='guide'&&data.installation.kind==='guest') && ws.modal?.kind!=='setup'&&ws.modal?.kind!=='cargo'&&ws.modal?.kind!=='ollama'&&ws.modal?.kind!=='share'}<Installation {ws}/>{/if}
          <div class="heading">
            <div class="title-group"><h1>{ws.page}</h1>
              {#if ws.page==='Organization'&&view}<PublicationBadge publication={data.publication}/>{/if}
            </div>
            <div class="row">
              {#if ws.switching}
                <small class="muted">Waiting for project data</small>
              {:else if ws.page==='Overview'}
                <small>Private testnet</small>
              {:else if ws.page==='Projects'}
                <button onclick={()=>ws.open('join')}><ArrowDownToLine size={15}/>Join project</button>
                <button class="primary" onclick={()=>ws.open('create')}><Plus size={16}/>Create project</button>
              {:else if (ws.page==='Organization'||ws.page==='Task board')&&view}
                {#if ws.owner&&ws.page==='Organization'}<button onclick={()=>ws.open('invite')}><UserRoundPlus size={16}/>Invite</button>{/if}
                {#if ws.exampleResult}
                  <button class="primary" onclick={()=>ws.open('create','example')}><Plus size={16}/>Create another example</button>
                {:else}
                  <button class="primary" onclick={()=>ws.open('objective')}><Plus size={16}/>New objective</button>
                {/if}
              {:else if ws.page==='Workforce'&&view&&ws.execute}
                <button class:primary={!ws.localAllowed} onclick={()=>ws.open('provider')}>Connect provider</button>
                {#if ws.localAllowed}
                  <button class="primary" onclick={()=>ws.open('setup',ws.data?.local_team?'team':undefined)}><Cpu size={15}/>{ws.data?.local_team?'Find models for my team':'Set up local model'}</button>
                {/if}
              {:else if ws.page==='Memory'&&view}
                <button class="primary" onclick={()=>ws.open('note')}><FilePlus2 size={16}/>Record decision</button>
              {:else if ws.page==='Resources'||ws.page==='Control center'}
                <button onclick={()=>ws.open('identity')}><Fingerprint size={15}/>Device ID</button>
                <button class="primary" onclick={()=>ws.open('settings')}><SlidersHorizontal size={15}/>Edit limits</button>
              {:else if ws.page==='Organization'}
                <button onclick={()=>ws.open('identity')}><Fingerprint size={15}/>Device ID</button>
              {/if}
            </div>
          </div>
          {#if ws.switching}
            <div class="empty" role="status"><LoaderCircle class="spinner" size={26}/>Opening project…</div>
          {:else if !canUse}
            <div class="panel empty"><FolderKanban/><h2>No project selected</h2><p>Create a project or join one to see its {ws.page.toLowerCase()}.</p><button class="primary" onclick={()=>ws.navigate('Projects')}>Open projects<ChevronRight size={15}/></button></div>
          {:else if ws.page==='Overview'}
            {#await overview() then module}<module.default {ws}/>
            {:catch reason}<div class="hint amber" role="alert">{String(reason)}</div>{/await}
          {:else if ws.page==='Organization'}<Organization {ws}/>
          {:else if ws.page==='Projects'}<Project {ws}/>
          {:else if ['Workforce','Task board','Reviews'].includes(ws.page)}<Work {ws}/>
          {:else if ws.page==='Communications'||ws.page==='Memory'}<Conversations {ws}/>
          {:else}
            {#await machine()}
              <div class="row muted"><LoaderCircle class="spinner" size={16}/>Loading controls…</div>
            {:then module}
              <module.default {ws}/>
            {:catch reason}
              <div class="hint amber" role="alert">{String(reason)}</div>
            {/await}
          {/if}
        </div>
      </main>
    </section>
  </div>
  {#if ws.modal}
    {#await dialog() then module}{#key ws.modal}<module.default {ws}/>{/key}
    {:catch reason}<p role="alert">{String(reason)}</p>{/await}
  {/if}
  {#if ws.notice&&!ws.modal}<div role="status" class="toast"><CheckCircle2 size={16}/>{ws.notice}</div>{/if}
{:else}
  <main class="loading">
    <img src={mark} alt="" width="64" height="64"/>
    <h1>Kithrail</h1>
    {#if ws.connectionError}
      <p class="error" role="alert">{ws.connectionError}</p>
      <button class="primary" onclick={()=>ws.start()} disabled={ws.starting}><Network size={16}/>Reconnect to node</button>
    {:else}<span class="muted row"><LoaderCircle class="spinner" size={18}/>Connecting to your node…</span>{/if}
  </main>
{/if}
