<script lang="ts">
  import {invoke} from '@tauri-apps/api/core';
  import {untrack} from 'svelte';
  import ProviderOptions from './ProviderOptions.svelte';
  import LicenseOptions from './LicenseOptions.svelte';
  import FileAccess from './FileAccess.svelte';
  import CheckoutPicker from './CheckoutPicker.svelte';
  import type {Desk} from './workspace.svelte';
  import {type Spec,type Checkout,type LocalTemplate,type ReviewedCheckouts,short,request,size,chooseRepository,projectRevisionNotice,projectSyncing} from './client';
  import {Plus, Trash2, FolderGit2, FileText, ArrowRight, ShieldCheck} from '@lucide/svelte';
  let {ws}:Desk=$props();
  const {kind,id}=untrack(()=>ws.modal!);
  const view=untrack(()=>ws.view);
  const project=view?.project;
  const expected=untrack(()=>ws.data?.spec_hash);
  const followUp=kind==='objective'&&id!=='';
  let localHold=$state<''|'reward'|'funded'>('');
  let canHold=$derived(kind==='objective'&&ws.execute&&!!ws.current&&!projectSyncing(ws.current)
    &&!!ws.data?.farm&&!ws.data.farm.clock_hold&&ws.data.assigned&&ws.data.enrolled
    &&!!expected&&ws.data.spec_hash===expected&&ws.project===project&&!ws.connectionError);
  // Never revert a paid choice to ordinary work when a refresh changes access.
  let holdBlocked=$derived(!!localHold&&(!canHold||ws.saving||ws.switching));
  const baseline=untrack(()=>followUp?ws.data?.baseline_key:null);
  const check=followUp?view?.spec.checks.find(c=>c.name===id):null;
  const source=check?view?.spec.repos.find(r=>r.name===check.repo):null;
  const draft=check&&source?
    `Investigate the failed “${check.name}” check in ${source.name} at ${source.revision}. Reproduce the failure on the pinned inputs in a clean VM. If the environment is missing a requirement, identify it. Otherwise propose a fix with regression coverage and rerun the required checks.`:'';
  const suggestion=untrack(()=>kind==='objective'?ws.data?.suggested_objective:null);
  let usingSuggestion=$state(false);
  let outdated=$derived((followUp&&(!draft||!baseline||ws.project!==project||
    baseline!==ws.data?.baseline_key||ws.data?.jobs.some(j=>j.key===project+'/baseline')))||
    (usingSuggestion&&(expected!==ws.data?.spec_hash||ws.project!==project||suggestion!==ws.data?.suggested_objective)));
  const o=followUp?undefined:view?.objectives[id];
  const revision=o?.revision;
  const canSetGoal=untrack(()=>!!(view?.spec.repos.length && ws.manage && ws.data?.goal_status && (kind==='objective'||kind==='steer')));
  const originalGoal=kind==='steer'?view?.goals?.[id]:undefined;
  // A project edit can remove every repository while keeping signed goals.
  // Omitting the goal on a revision would preserve the unusable policy.
  const detachedGoal=view?.spec.repos.length===0?originalGoal:undefined;
  let removeGoal=$state(false);
  const textOnlyChecks=untrack(()=>ws.data?.text_only_checks??[]);
  const goalChecks=view?.spec.checks.filter(c=>!c.visual && c.expected_stdout==null && !textOnlyChecks.includes(c.name))??[];
  let persistent=$state(originalGoal?.persistent??kind==='objective');
  let goalCheck=$state(originalGoal?.target?.check??'');
  let goalComparison=$state(originalGoal?.target?.comparison??'at_most');
  let threshold=$state(originalGoal?.target?.value??'');
  let recipe=$derived(goalChecks.find(c=>c.name===goalCheck));
  let goalChanged=$derived((canSetGoal||!!detachedGoal)&&
    (ws.project!==project||!expected||expected!==ws.data?.spec_hash||!ws.manage||!ws.data?.goal_status));
  let invalidGoal=$derived(goalChanged||(detachedGoal?!removeGoal:
    !!(canSetGoal&&goalCheck&&(!recipe||!/^-?\d{1,18}(?:\.\d{1,9})?$/.test(threshold.trim())))));
  function goal(){
    if(detachedGoal){
      if(invalidGoal)throw Error('Review and confirm removal of the repository goal.');
      return {expected,persistent:false,target:null};
    }
    if(!canSetGoal)return undefined;
    if(invalidGoal)throw Error('Review the current check and its numeric target.');
    return {expected,persistent,target:goalCheck?{check:goalCheck,comparison:goalComparison,value:threshold.trim()}:null};
  }
  let changed=$derived((kind==='steer'||kind==='plan') && (revision!==ws.view?.objectives[id]?.revision || (kind==='plan'&&ws.view?.objectives[id]?.planned)));
  const editing=kind==='edit';
  let mode=$state<'documents'|'spec'|'repository'|'example'>(editing?'spec':id==='example'?'example':'documents');
  let root=$state('');
  let checkout=$state<Checkout|null>(null);
  let inputs=$state('');
  let writable=$state('');
  let excluded=$state('');
  let protectedPaths=$state('');
  let review=$state<{configuration:string;expected:string}|null>(null);
  let exceptions=$state(false);
  let test=$state('');
  let requireOutput=$state(false);
  let expectedOutput=$state('');
  let outputBytes=$derived(new TextEncoder().encode(expectedOutput).length);
  let providers=$state<string[]>([]);
  let trialProviders=$state<string[]>([]);
  const policy=untrack(()=>ws.data?.model_licenses);
  let weightLicenses=$state(policy?.defaults.filter(id=>policy.node.includes(id))??[]);
  const tools=untrack(()=>ws.data?.guest_tools??{});
  const recipes=[
    {tool:'rust',label:'Cargo test',command:'cargo test --locked --offline'},
    {tool:'python3',label:'Python unittest',command:'python3 -m unittest discover'},
    {tool:'make',label:'Make test',command:'make test'}
  ].filter(r=>tools[r.tool]);
  function addPath(entry:string){
    const path=entry.endsWith('/')?entry.slice(0,-1):entry;
    const current=lines(inputs);
    inputs=[...new Set([...current,path])].join('\n');
  }
  function clearCheckout(){
    checkout=null;
    inputs='';
    writable='';
    excluded='';
    protectedPaths='';
    review=null;
    exceptions=false;
    test='';
    requireOutput=false;
    expectedOutput='';
  }
  async function browse(){
    if(ws.working)return;
    ws.issue='';
    try{
      const selected=await chooseRepository();
      if(!selected)return;
      clearCheckout();
      root=selected;
      await inspect();
    }catch(e){ws.issue=String(e);}
  }
  async function inspect(){
    if(ws.working||!root.trim())return;
    ws.working=true;
    ws.issue='';
    try{
      const info=await request<Checkout>('inspect_repository',{root:root.trim()});
      checkout=info;
      if(!title.trim())title=info.name;
    }catch(e){ws.issue=String(e);}
    finally{ws.working=false;}
  }
  const original=editing?JSON.stringify(view?.spec,null,2):'';
  let raw=$state(original);
  let staleEdit=$derived(editing&&(ws.project!==project||ws.data?.spec_hash!==expected));
  let unchanged=$derived.by(()=>{
    if(!editing)return false;
    if(raw===original)return true;
    try{return JSON.stringify(JSON.parse(raw),null,2)===original;}
    catch{return false;}
  });
  let picker=$state<HTMLInputElement>();
  let template=$state<Spec|null>(null);
  const presets={game:'game_pilot',exports:'game_exports',read:'kithrail_checks',test:'kithrail_regression',schedule:'kithrail_scheduling',develop:'kithrail_development',runtime:'kithrail_runtime'} as const satisfies Record<string,LocalTemplate>;
  type Template=keyof typeof presets;
  let choice=$state<Template>('game');
  let showJSON=$state(false);
  let access=$state<ReviewedCheckouts|null>(null);
  let connecting=$derived(mode==='spec'&&!!template&&!showJSON);
  function toggleJSON() {
    access=null;
    showJSON=!showJSON;
    ws.issue='';
  }
  async function loadSpec(input:File|Template){
    const file=typeof input==='string'?null:input;
    if(ws.working)return;
    ws.working=true;
    ws.issue='';
    try{
      if(file&&file.size>512*1024)throw Error('Choose a ProjectSpec file under 512 KiB.');
      const spec:Spec=typeof input!=='string'?JSON.parse(await input.text()):input==='game'
        ?await request<Spec>('game_template',{})
        :input==='read'||input==='test'?await request<Spec>('kithrail_template',{proposal:input==='test'})
        :await request<Spec>('local_template',{preset:presets[input]});
      if(spec?.version!==1||typeof spec.name!=='string')throw Error('Choose a version 1 ProjectSpec with a project name.');
      raw=JSON.stringify(spec,null,2);
      if(typeof input==='string')choice=input;
      access=null;
      showJSON=false;
      template=file?null:spec;
    }catch(e){ws.issue=String(e);}
    finally{ws.working=false;}
  }
  let title=$state(kind==='steer'?o?.title??'':draft);
  let body=$state('');
  const candidate=kind==='note'?view?.candidates[id]:null;
  const relatedTask=kind==='note'?view?.tasks[candidate?.task??id]:null;
  let links=$state([relatedTask?.id,candidate?.id].filter(Boolean).join('\n'));
  let alternatives=$state('');
  let evidence=$state('');
  let priority=$state(untrack(()=>ws.manage?'directed':'improvement'));
  let counter=0;
  const newTask=()=>({key:'step'+(++counter),title:'',domain:'code',criteria:'',depends:'',risk:'routine'});
  let tasks=$state([{...newTask(),title:o?.title??''}]);
  function lines(text:string){return text.split('\n').map(t=>t.trim()).filter(Boolean);}
  function protect(path:string){
    const remaining=lines(writable).filter(p=>p!==path);
    writable=remaining.join('\n');
    protectedPaths=[...new Set([...lines(protectedPaths),path])].join('\n');
    exceptions=true;
  }
  let configuration=$derived.by(()=>{
    if(!checkout||mode!=='repository'||!title.trim()||!lines(inputs).length||!test.trim())return '';
    if(requireOutput&&(!expectedOutput.trim()||outputBytes>4096))return '';
    const {name,remote,branch,revision}=checkout;
    const recipe=recipes.find(r=>r.command===test.trim());
    const toolchains=recipe?{[recipe.tool]:tools[recipe.tool]}:{};
    const dependencies=lines(inputs).filter(p=>p==='Cargo.lock'||p.endsWith('/Cargo.lock')).map(p=>name+'/'+p);
    const spec={version:1,name:title.trim(),vision:body.trim(),allowed_providers:['local',...providers],allowed_model_licenses:policy?weightLicenses:undefined,publish:false,toolchains,dependencies,
      protected_paths:lines(protectedPaths).map(path=>name+'/'+path),
      repos:[{name,remote,branch,revision,inputs:lines(inputs),writable:lines(writable),excluded:lines(excluded)}],
      checks:[{name:'verify',repo:name,argv:['/bin/sh','-ec',test.trim()],expected_stdout:requireOutput?expectedOutput:undefined}]};
    return JSON.stringify({root:root.trim(),spec});
  });
  let outdatedAccess=$derived(mode==='repository'&&!!review&&review.configuration!==configuration);
  async function submitHeld(selection:Record<string,unknown>){
    if(!localHold||holdBlocked||ws.working)return;
    const dialog=ws.modal;
    ws.working=true;
    ws.issue='';
    try{
      const saved=await invoke<boolean>('create_held_objective',{selection});
      if(!saved)return;
      await ws.refresh();
      if(dialog===ws.modal)ws.close();
      ws.notify('Objective shared. Local provider work is on hold.');
    }catch(e){
      await ws.refresh();
      ws.issue='Check the task board and local holds before retrying. '+String(e);
    }finally{ws.working=false;}
  }
  async function submit(e:SubmitEvent){
    e.preventDefault();
    if(ws.working||changed||outdated||outdatedAccess||unchanged||staleEdit||holdBlocked)return;
    try{
      if(kind==='create'||editing){
        if(mode==='example'){
          if(trialProviders.length){
            await ws.act<{project:string}>('create_team_example',{providers:trialProviders},'Provider trial created and paused',r=>ws.select(r.project,'Projects'));
          }else{
            await ws.act<{project:string}>('create_example',{},'Private coding example created',r=>ws.select(r.project,'Projects'));
          }
          return;
        }
        if(mode==='repository'){
          if(!checkout){await inspect();return;}
          if(requireOutput&&(!expectedOutput.trim()||outputBytes>4096))throw Error('Enter the expected output using up to 4,096 bytes.');
          if(!configuration)throw Error('Add a project name, input paths and a check to run in the guest.');
          const options={...JSON.parse(configuration),expected:review?.expected};
          await ws.act<{project:string;files:number;bytes:number}>('import_repository',options,'',r=>{
            ws.select(r.project,'Projects');
            ws.notify('Pinned '+r.files+(r.files===1?' file':' files')+' · '+size(r.bytes)+'. Review local setup to start work.');
          });
          return;
        }
        if(connecting) {
          if(!access)throw Error('Preview commits and access before connecting this project.');
          await ws.act<{project:string;files:number;bytes:number}>('connect_checkouts',{...access},'',r=>{
            ws.select(r.project,'Projects');
            ws.notify('Connected '+r.files.toLocaleString()+' committed files · '+size(r.bytes)+'. Choose a team or run a baseline.');
          });
          return;
        }
        const spec:Partial<Spec>=mode==='spec'?JSON.parse(raw):{version:1,name:title.trim(),vision:body.trim(),allowed_providers:['local',...providers],allowed_model_licenses:policy?weightLicenses:undefined,publish:false};
        if(editing)await ws.act('update_project',{spec,project,expected},'Updated the shared specification');
        else await ws.act<{project:string}>('create',{spec},'Project created',r=>ws.select(r.project,spec.repos?.length?'Projects':'Organization'));
      }else if(kind==='objective'){
        const from_baseline=followUp?{check:id,expected:baseline}:undefined;
        const objective={project,title:title.trim(),priority,from_baseline,goal:goal()};
        if(localHold){
          await submitHeld({...objective,mode:localHold,expected});
          return;
        }
        const another=!followUp&&e.submitter?.getAttribute('name')==='another';
        // Only a confirmed write gets a fresh form. Reopening also resets
        // critical priority and any suggested text for the next request.
        await ws.act('objective',objective,
          'Objective submitted',another?()=>ws.open('objective'):undefined);
      }else if(kind==='steer'){
        await ws.act('steer',{project,objective:id,revision,title:title.trim(),goal:goal()},'Saved the new revision');
      }else if(kind==='plan'){
        const plan=tasks.map(t=>({...t,title:t.title.trim(),criteria:lines(t.criteria),depends:t.depends.split(',').map(x=>x.trim()).filter(Boolean)}));
        await ws.act('plan',{project,objective:id,revision,tasks:plan},'Tasks added to the board',()=>ws.navigate('Task board'));
      }else if(kind==='note'){
        await ws.act('note',{project,note:{title:title.trim(),text:body.trim(),evidence:lines(evidence),alternatives:lines(alternatives),links:lines(links)}},'Decision recorded');
      }
    }catch(e){ws.issue=String(e);}
  }
</script>
<form onsubmit={submit}>
  {#if changed}<div class="hint amber" role="alert">This objective changed while you were editing. Copy any text you need and reopen the objective to review the new version.</div>{/if}
  {#if kind==='create'||editing}
    {#if !editing}
      <div class="segmented stretch">
        <button type="button" class:selected={mode==='documents'} onclick={()=>mode='documents'}><FileText size={15}/>Documents</button>
        <button type="button" class:selected={mode==='repository'} onclick={()=>mode='repository'}><FolderGit2 size={15}/>Git checkout</button>
        <button type="button" class:selected={mode==='spec'} onclick={()=>mode='spec'}>Import ProjectSpec</button>
      </div>
    {/if}
    {#if mode==='example'}
      <div class="row"><FolderGit2 class="lilac" size={20}/><h3>Valley Express</h3></div>
      <p>Try one coding task using the bundled Python project. The boarding function currently lets passengers board when the doors are closed or every seat is taken.</p>
      <div class="stack">
        <article class="item">
          <div class="line"><code>boarding.py</code><small>Editable in a private guest</small></div>
          <p>Let the team propose a fix for the boarding rule.</p>
        </article>
        <article class="item">
          <div class="line"><code>check_boarding.py</code><small>Read only</small></div>
          <p>Exercise 64 combinations of stations, doors, train movement and seat counts. Two independent reviewers repeat the checks.</p>
        </article>
      </div>
      <ProviderOptions bind:selected={trialProviders} disabled={ws.working}/>
      {#if trialProviders.length}
        <div class="hint"><ShieldCheck size={17}/><div>Provider trial · Starts paused. Only the two built-in files and the exercise request are included. Assign models, check allowances and enable candidate validation before resuming. Hosted calls can use account allowances.</div></div>
      {:else}
        <div class="hint"><ShieldCheck size={17}/><div>Local models only. Creating the example saves the files and objective in encrypted storage. You choose when to enable the team. No checkout or external account is needed.</div></div>
      {/if}
      {#if !tools.python3}<div class="hint amber">This installation needs the Python guest tools to run this example.</div>{/if}
    {:else if mode==='repository'}
      <p>Work from the latest committed revision. Uncommitted changes stay out of the guest. Only the paths you list below can be read.</p>
      <div class="row"><label class="grow">Checkout folder<input required placeholder="Absolute path to a local Git checkout" bind:value={root} disabled={ws.working}
        oninput={clearCheckout} spellcheck="false"/></label>
        <button type="button" disabled={ws.working} style="align-self:end" onclick={browse}><FolderGit2 size={15}/>Browse…</button></div>
      {#if checkout}
        <div class="hint"><FolderGit2 size={16}/><span>{checkout.remote} · {checkout.branch} · <code title={checkout.revision}>{short(checkout.revision)}</code></span></div>
        <label>Project name<input required maxlength="120" bind:value={title}/></label>
        <label>Vision<textarea rows="2" maxlength="32768" placeholder="What should the agents know about this project?" bind:value={body}></textarea></label>
        <fieldset>
          <strong>Choose inputs</strong>
          <div class="path-list">
            {#each checkout.entries as entry}
              <button type="button" onclick={()=>addPath(entry)}><Plus size={12}/>{entry}</button>
            {/each}
          </div>
          {#if checkout.omitted}<small>Showing the first 128 entries. You can enter any tracked path below.</small>{/if}
          <label>Readable paths<textarea class="mono" rows="3" required bind:value={inputs} placeholder="One file or directory per line" spellcheck="false"></textarea></label>
          <label>Writable paths<textarea class="mono" rows="2" bind:value={writable} placeholder="Within the inputs. Leave blank for read-only." spellcheck="false"></textarea></label>
          <small>Directories include all nested files. Exclude credentials, private data and restricted assets.</small>
          <details bind:open={exceptions}>
            <summary>Excluded and read-only paths</summary>
            <label>Excluded paths<textarea class="mono" rows="2" bind:value={excluded} placeholder="Keep these files out of the guest" spellcheck="false"></textarea></label>
            <label>Read-only exceptions<textarea class="mono" rows="2" bind:value={protectedPaths} placeholder="Keep tests inside a writable folder read-only" spellcheck="false"></textarea></label>
            <small>Use one exact file or folder per line, relative to the checkout. Path rules are part of the shared project settings.</small>
          </details>
        </fieldset>
        <label>Required guest check<textarea class="mono" rows="2" required bind:value={test} placeholder="sh tests/check.sh" spellcheck="false"></textarea></label>
        {#if recipes.length}
          <div class="tags">
            {#each recipes as r}
              <button type="button" class="small-btn" class:selected={test===r.command} onclick={()=>test=r.command}>{r.label}</button>
            {/each}
          </div>
        {/if}
        <small>Runs under /bin/sh in an offline Linux VM. Include all source, tests, manifests and vendored dependencies in readable paths.</small>
        {#if test.includes('cargo ')}
          <small>Include Cargo.lock to prepare an offline registry from the Projects page. Package downloads require a separate confirmation.</small>
        {/if}
        <label class="check"><input type="checkbox" bind:checked={requireOutput}/>Require exact output</label>
        {#if requireOutput}
          <label>Expected standard output<textarea class="mono" rows="3" required bind:value={expectedOutput} placeholder="Paste the full expected result" spellcheck="false"></textarea></label>
          <small class:amber={outputBytes>4096}>{outputBytes.toLocaleString()} / 4,096 bytes · Shared with project members. Use a command with predictable output. Spaces count. Kithrail accepts LF or CRLF and ignores one final newline.</small>
        {/if}
        {#if Object.keys(tools).length}
          <small>Installed tools · {Object.entries(tools).map(([tool,version])=>tool+' '+version).join(' · ')}</small>
        {:else}<small>Choose a guest with the necessary tools before assigning development work.</small>{/if}
        <FileAccess {ws} {configuration} bind:review {protect}/>
        <div class="hint"><ShieldCheck size={17}/>Proposals only. Importing does not start any workers, share source files or change the checkout.</div>
      {/if}
    {:else if mode==='spec'}
      {#if staleEdit}
        <p role="alert" class="amber">The project changed. Copy any edits and reopen the current specification.</p>
      {:else if editing}
        <p>{projectRevisionNotice(ws.data!)}</p>
      {:else}
        <p>Choose a template or import a version 1 specification. Local checkout paths stay on your computer.</p>
      {/if}
      {#if !editing}
        <div class="row" style="flex-wrap: wrap">
          <input type="file" hidden bind:this={picker} accept=".json,application/json"
            onchange={e=>{const input=e.currentTarget;const file=input.files?.[0];if(file)void loadSpec(file);input.value='';}}/>
          <button type="button" disabled={ws.working} onclick={()=>picker?.click()}><FileText size={15}/>Choose JSON file…</button>
          <button type="button" disabled={ws.working} onclick={()=>loadSpec('game')}><FolderGit2 size={15}/>Load game pilot</button>
          <button type="button" disabled={ws.working} onclick={()=>loadSpec('read')}><FolderGit2 size={15}/>Kithrail source</button>
        </div>
        {#if template&&choice!=='game'&&choice!=='exports'}
          <div class="segmented stretch" role="group" aria-label="Kithrail project">
            <button type="button" disabled={ws.working} class:selected={choice==='read'} aria-pressed={choice==='read'} onclick={()=>loadSpec('read')}>Read-only checks</button>
            <button type="button" disabled={ws.working} class:selected={choice==='test'} aria-pressed={choice==='test'} onclick={()=>loadSpec('test')}>Propose a test</button>
            <button type="button" disabled={ws.working} class:selected={choice==='develop'} aria-pressed={choice==='develop'} onclick={()=>loadSpec('develop')}>Develop Kithrail</button>
            <button type="button" disabled={ws.working} class:selected={choice==='runtime'} aria-pressed={choice==='runtime'} onclick={()=>loadSpec('runtime')}>Develop runtime</button>
            <button type="button" disabled={ws.working} class:selected={choice==='schedule'} aria-pressed={choice==='schedule'} onclick={()=>loadSpec('schedule')}>Improve scheduling</button>
          </div>
          <div class="hint"><ShieldCheck size={17}/><div>
            <strong>{template.repos[0].remote}</strong>
            {#if choice==='read'}
              <p>Run the committed Rust tests against three protected files. No edits are allowed.</p>
            {:else if choice==='develop'}
              <p>Give the team work on scheduling, search, editing context, avatars and tests. A private Linux guest builds a workspace of six Rust crates. Prepare Rust dependencies once, then set up Continuous work in Projects.</p>
            {:else if choice==='runtime'}
              <p>Include planning, agent coordination, work allocation and workforce coverage. A private Linux guest tests the runtime together with the fleet, scheduler and other dependencies. Each guest needs at least 3 GiB of memory, 6 GiB of disk and the OpenSSL development tools. Prepare dependencies once in Projects.</p>
            {:else if choice==='schedule'}
              <p>Propose changes to priority, project focus and scheduler tests. The private guest checks the core and scheduler crates together using the pinned lockfile. Prepare offline Rust dependencies before validation.</p>
            {:else}
              <p>Propose one missing test file. The first check should report missing coverage. Open the failed check to draft the regression objective.</p>
              <p class="mono">{template.repos[0].writable[0]}</p>
            {/if}
            Local models by default. Publishing is off. The installed application stays unchanged.
          </div></div>
        {:else if template}
          <div class="segmented stretch" role="group" aria-label="Game project">
            <button type="button" disabled={ws.working} class:selected={choice==='game'} aria-pressed={choice==='game'} onclick={()=>loadSpec('game')}>Game and Studio</button>
            <button type="button" disabled={ws.working} class:selected={choice==='exports'} aria-pressed={choice==='exports'} onclick={()=>loadSpec('exports')}>Compare exports</button>
          </div>
          {#if choice==='exports'}
            <div class="hint"><ShieldCheck size={17}/><span>Check the committed export manifest, Studio plan and source differences in a private guest. Both checkouts are read only. Use a guest with the Studio registry.</span></div>
          {:else}
            <div class="hint"><ShieldCheck size={17}/><span>Local models by default · proposals only. Full game checks need a trusted Linux x86-64 worker with the game tools, at least {size(template.min_disk_mib*1048576)} of writable disk and {size((template.guest_requirements?.transfer_mib??0)*1048576)} of file transfers. Repeated reads can require more. Importing keeps your current limits.</span></div>
          {/if}
        {/if}
      {/if}
      {#if template}
        <button type="button" class="bare" aria-expanded={showJSON} disabled={ws.working} onclick={toggleJSON}><FileText size={15}/>{showJSON?'Connect local checkouts':'Review or edit JSON'}</button>
        {#if showJSON}
          <small>These zero IDs are placeholders. Select local checkouts to fill them automatically, or replace every revision and matching Studio pin before importing.</small>
        {:else}
          {#key template}<CheckoutPicker {ws} {template} preset={presets[choice]} bind:review={access}/>{/key}
        {/if}
      {/if}
      {#if !template||showJSON}
        <label>ProjectSpec JSON<textarea oninput={()=>template=null} class="mono" rows="14" bind:value={raw} disabled={ws.working} spellcheck="false" required placeholder="Paste the JSON document"></textarea></label>
      {/if}
    {:else}
      {#if !editing}<button type="button" class="list-item bare" onclick={()=>mode='example'}>
        <FolderGit2 size={18} class="lilac"/><div class="grow"><strong>Try the coding example</strong><small>Try local models or a mixed team on two built-in files</small></div><ArrowRight size={15}/>
      </button>{/if}
      <label>Project name<input required maxlength="120" placeholder="Project name" bind:value={title}/></label>
      <label>Vision<textarea rows="5" maxlength="32768" placeholder="What are you building, and what should guide decisions?" bind:value={body}></textarea></label>
      <div class="hint"><ShieldCheck size={17}/>Start in proposal mode. Add repositories and checks by editing the spec later.</div>
    {/if}
    {#if !editing && (mode==='documents' || (mode==='repository' && checkout))}
      {#if policy}
        <details>
          <summary>Model licenses · {weightLicenses.join(', ')||'None'}</summary>
          <p>Every computer on this project must use an allowed weight license. The computer owner can restrict this further.</p>
          <LicenseOptions {policy} bind:selected={weightLicenses}/>
        </details>
      {/if}
      <ProviderOptions bind:selected={providers} disabled={ws.working}/>
    {/if}
  {:else if kind==='objective'||kind==='steer'}
    {#if outdated}
      <div class="hint amber" role="alert">{followUp?'The baseline or project changed. Copy any edits you want to keep and reopen the failed check.':'The project changed. Copy your edits and reopen the objective form.'}</div>
    {:else if followUp}
      <div class="hint"><ShieldCheck size={17}/><div>Submitting shares this objective with project members. The draft leaves out local logs and commands. Review any details you add before sharing.</div></div>
    {/if}
    {#if kind==='objective'&&!followUp}
      <div class="row destination"><FolderGit2 size={16}/><span>Share with <strong>{view?.spec.name}</strong></span>
        {#if ws.view?.paused}<small class="amber">Paused</small>{/if}
      </div>
    {/if}
    {#if ws.readOnlySources}
      <p class="hint">These sources are read-only. You can plan work now. Code changes require approved writable paths in Projects.</p>
    {/if}
    {#if suggestion&&suggestion===ws.data?.suggested_objective&&!outdated&&title===draft}
      <button type="button" class="list-item bare" onclick={()=>{title=suggestion;usingSuggestion=true;}}>
        <FileText size={18} class="lilac"/><div class="grow"><strong>Use regression objective</strong><small>Fill in the Rust test template and review it before submitting.</small></div><ArrowRight size={15}/>
      </button>
    {/if}
    <label>Desired outcome<textarea readonly={ws.working} rows={usingSuggestion?12:followUp?8:5} maxlength="16384" required bind:value={title} placeholder="Describe the outcome, constraints and acceptance criteria."></textarea></label>
    {#if kind==='steer'&&ws.data?.goal_status?.[id]?.problem}
      <small class="amber">{ws.data?.goal_status?.[id]?.problem}</small>
    {/if}
    {#if detachedGoal}
      <fieldset class="goal-setup" disabled={ws.working||goalChanged}>
        <small>This project no longer has a repository. Restore the repository and its checks to keep the goal, or remove the goal to continue with documents.</small>
        {#if detachedGoal.persistent}<small>Continuation from saved drafts will stop.</small>{/if}
        {#if detachedGoal.target}
          <small>The new revision will drop the target <code>{detachedGoal.target.check} {detachedGoal.target.comparison==='at_most'?'≤':'≥'} {detachedGoal.target.value}</code>.</small>
        {/if}
        <label class="check"><input type="checkbox" required bind:checked={removeGoal}/>Remove the repository goal for this revision</label>
      </fieldset>
    {:else if canSetGoal}
      <fieldset class="goal-setup" disabled={ws.working}>
        <label class="check"><input type="checkbox" bind:checked={persistent}/>Continue from saved drafts</label>
        <small>An agent can leave new edits and a next step for another attempt. Each task has three attempts per round, including continuations. Provider limits and budgets still apply.</small>
        {#if textOnlyChecks.length}
          <small>The built-in workspace check reports text. It still runs during validation but cannot measure a numeric target.</small>
        {/if}
        {#if goalChecks.length||originalGoal?.target}
          <label>Measure the combined result
            <select bind:value={goalCheck}>
              <option value="">Use the required checks and reviews</option>
              {#if originalGoal?.target&&!goalChecks.some(c=>c.name===originalGoal?.target?.check)}
                <option disabled value={originalGoal.target.check}>{originalGoal.target.check} · unavailable</option>
              {/if}
              {#each goalChecks as c}<option value={c.name}>{c.name} · {c.repo}</option>{/each}
            </select>
          </label>
          {#if recipe}
            <div class="goal-fields">
              <label>Comparison<select bind:value={goalComparison}><option value="at_most">At most</option><option value="at_least">At least</option></select></label>
              <label>Target value<input required inputmode="decimal" placeholder="120" maxlength="32" bind:value={threshold}/></label>
            </div>
            <code>{recipe.argv.join(' ')}</code>
            <small>Choose a trusted check that prints just one number. The final change must meet this target in validation and independent reruns. Other required checks still run.</small>
            {#if invalidGoal&&threshold.trim()&&!goalChanged}<small class="amber">Use a decimal with up to 18 whole digits and 9 fractional digits.</small>{/if}
          {:else if goalCheck}
            <small class="amber">Choose an available check or remove the numeric target.</small>
          {/if}
        {/if}
      </fieldset>
    {/if}
    {#if goalChanged}<small role="alert" class="amber">Project inputs changed. Reopen this form to see current checks.</small>{/if}
    {#if kind==='objective'}
      <label>Priority<select disabled={ws.working} bind:value={priority}>
        {#if ws.manage}<option value="critical">Critical defect</option><option value="directed">Human directed</option><option value="dependency">Blocking dependency</option>{/if}
        <option value="improvement">Improvement</option><option value="evolution">New feature</option>
      </select></label>
      {#if canHold||localHold}
        <label>Provider work on this computer
          <select bind:value={localHold} disabled={ws.working}>
            <option value="">Use ordinary project permissions</option>
            <option value="reward">Wait for a KITH reward permit</option>
            <option value="funded">Wait for a project-funded permit</option>
          </select>
        </label>
      {/if}
      {#if localHold}
        <small>This objective is shared. Only this computer waits for a paid permit. Other devices and independent checks keep their permissions. The hold survives restarts and revisions. It guarantees no payment.</small>
        {#if holdBlocked}
          <small role="alert" class="amber">Check the connection and local project access. Your hold choice is still selected.</small>
        {:else}
          <small>After submitting, open Control center → Local scheduler to plan the held objective.</small>
        {/if}
      {:else}
        <p>Eligible planners can propose a task graph. You can also define tasks directly.</p>
      {/if}
    {:else}
      <div class="hint">Revision {(o?.revision??0)+1} will supersede the current tasks. Their checkpoints and results stay in history.</div>
    {/if}
  {:else if kind==='plan'}
    <p>{o?.title}</p>
    {#each tasks as task,i}
      <fieldset>
        <div class="line"><strong>Task {i+1}</strong>
          {#if tasks.length>1}<button type="button" class="icon" aria-label="Remove task" onclick={()=>tasks.splice(i,1)}><Trash2 size={15}/></button>{/if}
        </div>
        <label>Task title<input bind:value={task.title} required maxlength="4096"/></label>
        <div class="form-grid thirds">
          <label>Key<input bind:value={task.key} required maxlength="64"/></label>
          <label>Domain<input bind:value={task.domain} required maxlength="64"/></label>
          <label>Risk<select bind:value={task.risk}><option value="routine">Routine</option><option value="high">High</option><option value="reserved">Reserved</option></select></label>
        </div>
        <label>Acceptance criteria<textarea rows="2" required placeholder="One measurable criterion per line" bind:value={task.criteria}></textarea></label>
        <label>Depends on<input placeholder="Earlier task keys, separated by commas" bind:value={task.depends}/></label>
      </fieldset>
    {/each}
    <button type="button" onclick={()=>tasks.push(newTask())} disabled={tasks.length>=128}><Plus size={15}/>Add task</button>
  {:else if kind==='note'}
    <label>Decision<input required bind:value={title} maxlength="256" placeholder="What did you decide?"/></label>
    <label>Reasoning and scope<textarea rows="4" required bind:value={body} maxlength="65536"></textarea></label>
    <label>Rejected alternatives<textarea rows="2" bind:value={alternatives} placeholder="One per line"></textarea></label>
    {#if relatedTask && lines(links).includes(relatedTask.id)}
      <div class="hint"><ShieldCheck size={17}/><div>Linked to <strong>{relatedTask.work.title}</strong>{candidate&&lines(links).includes(candidate.id)?' and candidate '+short(candidate.id):''}. Remove a link below to change the scope.</div></div>
    {/if}
    <label>Affected task or candidate IDs<textarea rows="2" class="mono" bind:value={links} placeholder="One per line"></textarea></label>
    <label>Evidence hashes<textarea class="mono" rows="2" bind:value={evidence} placeholder="One artifact hash per line"></textarea></label>
  {/if}
  <div class="modal-actions" class:pinned={kind==='create'&&mode==='spec'}>
    <button type="button" onclick={()=>ws.close()} disabled={ws.working}>Cancel</button>
    {#if kind==='objective'&&!followUp&&!localHold}
      <button type="submit" name="another" disabled={ws.working||outdated||invalidGoal||!title.trim()}><Plus size={15}/>Submit and add another</button>
    {/if}
    <button class="primary" type="submit" disabled={ws.working||holdBlocked||changed||outdated||invalidGoal||outdatedAccess||unchanged||staleEdit||(connecting&&!access)||(mode==='spec'&&!!template&&showJSON)}>{kind==='create'?(connecting?'Connect project':mode==='example'?(trialProviders.length?'Create paused trial':'Create example'):mode==='repository'&&!checkout?'Inspect checkout':'Create project'):editing?'Save spec':kind==='plan'?'Add to board':kind==='objective'?(localHold?'Review and hold…':'Submit objective'):kind==='steer'?'Save revision':'Record decision'}<ArrowRight size={15}/></button>
  </div>
</form>
<style>
  .goal-setup {display:grid;gap:10px;margin:0;min-width:0;padding:14px;border:1px solid var(--border);border-radius:12px}
  .goal-setup code {white-space:pre-wrap;overflow-wrap:anywhere}
  .goal-setup small {line-height:1.45}
  .goal-fields {display:grid;gap:12px;grid-template-columns:repeat(auto-fit,minmax(min(160px,100%),1fr))}
  .destination {color:var(--muted);font-size:13px;overflow-wrap:anywhere}
  .destination strong {color:var(--text)}
  .modal-actions {flex-wrap:wrap}
  .pinned {position:sticky;bottom:-22px;background:var(--surface);z-index:1;margin:0 -24px -22px;padding:14px 24px 18px}
  :global(.modal-body:has(.pinned)){scroll-padding-bottom:88px}
  .path-list{display:flex;flex-wrap:wrap;gap:6px;max-height:126px;overflow:auto}
  .path-list button{min-height:28px;padding:5px 9px;font-size:12px;overflow-wrap:anywhere}
</style>
