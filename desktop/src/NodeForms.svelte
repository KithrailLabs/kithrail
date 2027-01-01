<script lang="ts">
  import GuestCommand from './GuestCommand.svelte';
  import HostLimits from './HostLimits.svelte';
  import { onMount, untrack } from 'svelte';
  import { Copy, ShieldCheck, Pause, Play, KeyRound, Cpu, AlertTriangle } from '@lucide/svelte';
  import { agentProviders, chooseRepository, clone, idleDuration, label, short, size, request, type Device, type GuestLimits } from './client';
  import Installation from './Installation.svelte';
  import Ollama from './Ollama.svelte';
  import {evaluationBlock, licenseProblem, trialSkill, type LocalModel} from './client';
  import GuestGaps from './GuestGaps.svelte';
  import type { Desk } from './workspace.svelte';
  let {ws}:Desk=$props();
  const {kind,id}=untrack(()=>ws.modal!);
  const d=untrack(()=>ws.data!);
  const view=d.view;
  const project=view?.project;
  const inviteStatus=$derived(kind==='invite'&&project&&ws.data?.view?.project===project?ws.data:null);
  const personalClaude=$derived(project&&inviteStatus?.bindings.some(b=>b.provider==='claude'&&b.account==='claude-included'&&
    !b.disabled&&!b.personal_blocked&&b.projects.includes(project)));
  const intake=$derived(inviteStatus?.intake);
  const sources=$derived([intake?.settings?.issues&&'GitHub issue imports',intake?.settings?.follow_ups&&'review follow-ups'].filter(Boolean).join(' and '));
  const limits=$state(clone(d.contribution));
  const providerSlots=limits.provider_slots;
  const resources=$state(clone(d.resource_limits));
  const minimums:Partial<GuestLimits>={...view?.spec.guest_requirements,disk_mib:view?.spec.min_disk_mib??0};
  const fields:[keyof GuestLimits,string,string][]=[
    ['disk_mib','Writable disk',' MiB'],['transfer_mib','File transfers',' MiB'],
    ['memory_mib','Memory',' MiB'],['cores','CPU cores',''],['pids','Processes',''],['seconds','Time',' s']
  ];
  const floors=fields.filter(([key])=>(minimums[key]??0)>0);
  const host:Partial<GuestLimits>=d.host_limits??{};
  const tooSmall=floors.some(([key])=>(minimums[key]??0)>(host[key]??Infinity));
  let raw=$state('');
  let output=$state(kind==='identity'?JSON.stringify(d.device):'');
  let role=$state('contributor');
  let trusted=$state(false);
  let valid=$state(24);
  let days=$state(0);
  const initial=d.catalog??[];
  let models=$state.raw(initial);
  let imports=$state<Record<string,string>>({...d.ollama});
  let added=$state<string[]>([]);
  let browsing=$state(false);
  let picker=$state<HTMLSelectElement>();
  function selectImport(entry:LocalModel,tag:string){
    if(!models.some(m=>m.name===entry.name))models=[...models,entry];
    if(entry.source.startsWith('ollama:'))imports[entry.name]=tag;
    added.push(entry.name);
    model=entry.name;
    browsing=false;
    picker?.focus();
  }
  const names:Record<string,string>={'qwen3-0.6b-q8':'Qwen3 · 0.6B Q8','qwen2.5-coder-1.5b-q4':'Qwen2.5 Coder · 1.5B Q4','qwen3-1.7b-q8':'Qwen3 · 1.7B Q8','qwen3-4b-q4':'Qwen3 · 4B Q4'};
  const choices=initial.filter(m=>!d.local_team?.held?.[m.name]);
  let model=$state(initial.find(m=>m.name===id)?.name??choices.find(m=>!licenseProblem(d.model_licenses,m))?.name??choices[0]?.name??'');
  const gaps=d.guest_gaps??[];
  const planningOnly=gaps.length>0||!!view?.spec.architecture&&view.spec.architecture!==d.health.arch;
  const plan=d.local_team;
  let team=$state(kind==='setup'&&id==='team'&&!!view?.spec.allowed_providers.includes('local'));
  let reviewDiscovery=$state(false);
  let teamDownload=$state(false);
  let gpu=$state(false);
  // Keep the exact recommendation visible through confirmation. A new
  // dashboard sample cannot silently add another download to this dialog.
  const members=plan?.picks.map(p=>p.model)??[];
  const group=members.map(name=>initial.find(m=>m.name===name)).filter((m):m is LocalModel=>!!m);
  const missing=group.filter(m=>!d.installed.includes(m.name));
  const total=missing.reduce((bytes,m)=>bytes+m.bytes,0);
  const largest=Math.max(0,...group.map(m=>m.ram_mib));
  // A live sample can clear a warning, but never changes the models or
  // the downloads this person is about to approve.
  const teamReserve=resources.guest.memory_mib+limits.min_free_mib;
  let teamMemory=$derived.by(()=>{
    const current=ws.data;
    if(!current||current===d||current.limits_hash!==d.limits_hash){
      return {available:plan?.available_memory_mib,extra:plan?.extra_memory_mib};
    }
    const {total_mib,free_mib}=current.health;
    if(!total_mib||free_mib>total_mib)return {available:null,extra:null};
    return {available:Math.max(0,free_mib-teamReserve),extra:Math.max(0,largest+teamReserve-free_mib)};
  });
  const reviewBlock=evaluationBlock(d);
  const trustedHere=!reviewBlock;
  const localAllowed=view?.spec.allowed_providers.includes('local');
  const trialValidation=kind==='setup'&&id==='trial-validation';
  let environment=$state(trialValidation||id==='environment'||!localAllowed);
  let validation=$state(!trialValidation&&trustedHere&&!planningOnly&&(d.validation||!configuredHere()));
  function configuredHere(){return d.bindings.some(b=>b.projects.includes(project??''));}
  async function browse(name:string){
    try{
      const folder=await chooseRepository();
      if(folder)roots[name]=folder;
    }catch(e){ws.issue=String(e);}
  }
  const usable=!plan?.problem&&group.length>0&&group.length===members.length&&largest+teamReserve<=d.health.total_mib;
  const configured=!!view && d.bindings.some(b=>b.provider==='local'&&b.projects.includes(view.project));
  let selected=$derived(models.find(m=>m.name===model));
  let rules=$derived(ws.data?.model_licenses);
  let blocked=$derived(licenseProblem(rules,selected));
  let holds=$derived(ws.data?.local_team?.held??plan?.held??{});
  let groupBlocked=$derived(group.map(m=>licenseProblem(rules,m)||holds[m.name]).find(Boolean));
  let installed=$derived(d.installed?.includes(model)||added.includes(model));
  let download=$state(false);
  let discover=$state(false);
  let teamDiscover=$state(false);
  let active=$state(d.contribution.idle_seconds===0);
  // Validation and local model setup both enable the device scheduler.
  // An environment-only save with checks off leaves the scheduler alone.
  let activates=$derived(kind==='setup'&&!d.contribution.enabled&&(!environment||validation));
  let activationApproved=$state(false);
  let setupChanged=$derived(kind==='setup'&&(!d.limits_hash||ws.data?.limits_hash!==d.limits_hash||
    ws.data?.contribution.enabled!==d.contribution.enabled||ws.project!==project||ws.data?.spec_hash!==d.spec_hash));
  let setupBlocked=$derived(setupChanged||activates&&!activationApproved||
    trialValidation&&(!validation||!trustedHere||planningOnly||!environment));
  function setupMode(mode:'model'|'team'|'environment'){
    environment=mode==='environment';
    team=mode==='team';
    activationApproved=false;
  }
  $effect(()=>{
    const b=d.bindings.find(b=>b.model===model&&b.provider==='local'&&b.projects.includes(project??''));
    gpu=d.bindings.find(binding=>binding.model===model&&binding.provider==='local')?.gpu??false;
    discover=b?.skills.includes('discover')??false;
    download=false;
  });
  let replicated=$state(!!d.replicated_input);
  let roots=$state<Record<string,string>>({});
  let pause=$state(true);
  let ready=$state(false);
  let expectedOwner=$state('');
  let risk=$derived(['revoke','invite','pause'].includes(kind));
  const submitLabels:Record<string,string>={invite:'Create invitation',join:'Join project',setup:'Enable local work',settings:'Save limits',pair:'Connect',revoke:'Revoke and rotate keys',detach:id?'Withdraw model':'Withdraw this computer',pause:'Apply to owned projects'};
  onMount(()=>{
    if(kind==='ticket')void request<string>('ticket',{project}).then(t=>output=t).catch(e=>ws.issue=String(e));
  });
  async function submit(e:SubmitEvent){
    e.preventDefault();
    if(ws.working)return;
    try{
      if(kind==='join'){
        const {owner,invite,ticket}=JSON.parse(raw);
        if(!owner||owner!==expectedOwner.trim())throw Error('Owner ID does not match the one you verified.');
        await ws.act<{project:string}>('join',{owner,invite,ticket},'Invitation accepted',r=>ws.select(r.project));
      }else if(kind==='invite'){
        const device:Device=JSON.parse(raw);
        const expires=days?Math.floor(Date.now()/1000)+days*86400:0;
        await ws.act('invite',{project,grant:{device,role,trusted:role!=='contributor'&&trusted,expires},ttl:valid*3600},'Invitation signed',v=>output=JSON.stringify(v));
      }else if(kind==='setup'){
        if(setupBlocked)return;
        const access={project,approved_spec:d.spec_hash,expected_limits:d.limits_hash,validation,roots:replicated?{}:Object.fromEntries(Object.entries(roots).filter(([,v])=>v?.trim())),replicated};
        if(environment){
          const change=validation&&!d.contribution.headless&&active!==(d.contribution.idle_seconds===0);
          await ws.act('setup_environment',change?{...access,while_active:active}:access,validation?'Candidate validation enabled':'Environment saved');
          return;
        }
        const scope={...access,while_active:active};
        if(team){
          if(groupBlocked)throw Error(groupBlocked);
          if(!usable)throw Error(plan?.problem??'No suitable recommendation. Review one model instead.');
          if(total&&!teamDownload)throw Error('Confirm the model downloads before continuing.');
          const teamModels=group.map(m=>({model:m.name,discover:teamDiscover||null,quota_mib:missing.includes(m)?Math.ceil(m.bytes/1048576):0}));
          let saved=false;
          await ws.act('setup_team',{...scope,team:teamModels},'Local team enabled',()=>{saved=true;ws.navigate('Workforce');});
          if(saved&&reviewDiscovery&&!ws.modal&&project===ws.project)ws.open('trials');
          return;
        }
        if(blocked)throw Error(blocked);
        if(!selected)throw Error('Choose a model.');
        if(!installed&&imports[model])throw Error('The verified local weights are missing. Check this model in Resources.');
        if(!installed&&!download)throw Error('Confirm the one-time model download first.');
        const options={model,discover,gpu,quota_mib:download?Math.ceil(selected.bytes/1048576):0};
        await ws.act('setup_local',{...scope,options},'Local model enabled');
      }else if(kind==='settings'){
        await ws.act('contribute',{settings:limits,limits:id==='agents'?null:resources,expected:d.limits_hash},'Contribution limits saved');
      }else if(kind==='pair'){
        await ws.act('pair',{ticket:raw.trim()},'Peer synchronized');
      }else if(kind==='detach'){
        await ws.act('detach',{project,binding:id||null},id?'Model withdrawn from this project':'Local project access withdrawn');
      }else if(kind==='revoke'){
        await ws.act('revoke',{project,device:id},'Revoked future access and rotated the project key');
      }else if(kind==='pause'){
        await ws.act('pause',{project:null,paused:pause},pause?'Pause requests signed':'Resume requests signed');
      }
    }catch(e){ws.issue=String(e);}
  }
</script>
{#if kind==='setup'&&ws.data?.installation}
  <Installation {ws}/>
{:else if output||kind==='ticket'}
  <div class="stack">
    {#if kind==='identity'}
      <p>Send this public device identity to the project owner. Confirm the device ID with them separately.</p>
      <button class="text-btn mono" title={d.device.id} onclick={()=>ws.copy(d.device.id)}>Copy ID · {short(d.device.id)}<Copy size={14}/></button>
    {:else if kind==='invite'}
      <p>Share this invitation privately with the intended device. The recipient needs your owner ID from a separate trusted channel.</p>
      <button class="text-btn mono" onclick={()=>ws.copy(d.device.id)}>Copy owner ID · {short(d.device.id)}<Copy size={14}/></button>
    {:else}
      <p>This ticket lets enrolled peers find your device. It contains connection details and grants no membership.</p>
    {/if}
    <textarea readonly class="mono" aria-label="Public data" rows="7" value={output} onfocus={e=>e.currentTarget.select()}></textarea>
    <div class="modal-actions"><button onclick={()=>ws.close()}>Done</button>
      <button class="primary" disabled={!output} onclick={()=>ws.copy(output)}><Copy size={15}/>{kind==='identity'?'Copy identity':kind==='invite'?'Copy invitation':'Copy ticket'}</button>
    </div>
  </div>
{:else}
  <form onsubmit={submit}>
    {#if kind==='invite'}
      <label>Device identity<textarea required rows="4" class="mono" bind:value={raw} placeholder="Paste the device identity JSON"></textarea></label>
      <label>Project role<select bind:value={role}><option value="contributor">Contributor</option><option value="executor">Execution node</option><option value="maintainer">Maintainer</option></select></label>
      <div class="form-grid"><label>Invitation hours<input type="number" min="1" max="168" required bind:value={valid}/></label>
        <label>Access days · 0 for no expiry<input type="number" min="0" max="3650" required bind:value={days}/></label></div>
      {#if role==='contributor'}
        <small>Can access project history and shared files, propose work and collaborate. Running agents requires a separate execution role.</small>
      {:else}
        <small>{role==='maintainer'?'Can steer and pause work, manage tasks and run agents.':'Can run agents with the device owner’s local permission.'}</small>
        <label class="check"><input type="checkbox" bind:checked={trusted}/>Trust validation and review evidence from this device</label>
      {/if}
      <div class="hint amber"><KeyRound size={18}/>Signing grants access to project history and shared files. It rotates the project key and invalidates pending approvals.</div>
      {#if personalClaude}
        <div class="hint amber"><AlertTriangle size={18}/>Signing immediately makes personal Claude Code unavailable for this project, even before the device joins. Check local team coverage first.</div>
      {/if}
      {#if intake?.active&&sources}
        <div class="hint amber"><AlertTriangle size={18}/>Signing immediately pauses {sources}. {intake.publisher?'Reapprove the sources':'Ask the publisher to reapprove the sources'} in Projects → Continuous work.</div>
      {/if}
    {:else if kind==='join'}
      <p>Confirm the owner’s full device ID separately. Never paste a recovery key or a provider credential.</p>
      <label>Verified owner ID<input class="mono" required bind:value={expectedOwner} minlength="64" maxlength="64" spellcheck="false"/></label>
      <label>Signed invitation<textarea class="mono" required rows="6" bind:value={raw} spellcheck="false"></textarea></label>
    {:else if kind==='pair'}
      <p>Pair with an enrolled device using its connection ticket. Confirm the ticket came from that peer.</p>
      <label>Ticket<textarea class="mono" rows="5" required bind:value={raw}></textarea></label>
    {:else if kind==='setup'&&view}
      <GuestGaps issue={d.guest_issue} {gaps} edit={()=>ws.open('settings','guest')}/>
      {#if planningOnly&&d.validation}<p class="warning">Saving this setup turns off local validation for this project.</p>{/if}
      {#if trialValidation}
        <strong>Trial validation</strong>
        <p>Run the required checks on each proposed fix for {view.spec.name}. Existing provider assignments stay unchanged.</p>
        {#if planningOnly}<p class="warning">This trial needs a compatible guest before you can enable validation.</p>{/if}
        {#if view.paused}<small>The trial stays paused until you resume it separately.</small>{/if}
      {:else}
        <div class="segmented stretch">
          <button type="button" class:selected={!team&&!environment} disabled={!localAllowed} onclick={()=>setupMode('model')}>One model</button>
          <button type="button" class:selected={team} disabled={!localAllowed||!plan} onclick={()=>setupMode('team')}>Local team</button>
          <button type="button" class:selected={environment} onclick={()=>setupMode('environment')}>Environment</button>
        </div>
      {/if}
      {#if environment}
        {#if !trialValidation}
          <p>Approve the input paths and guest tools for this project without adding a model or downloading weights.</p>
          {#if configuredHere()}<p>Existing models keep their project access. Withdraw them in Local access if you only want to run checks here.</p>{/if}
        {/if}
      {:else if team}
        <div class="stack">
          <strong>Find models for my team</strong>
          {#if plan}
            {#if Object.keys(holds).length}
              <small class="amber" role="status">Recommendations on hold · {Object.keys(holds).length}. Check private tests and project reports in Resources.</small>
              {#if !group.length}
                {#each Object.entries(holds) as [name,reason]}
                  <small>{imports[name]??names[name]??name} · {reason}</small>
                {/each}
                <p>Kithrail skipped these weights. Other authorized providers can keep working. You can import a compatible model or wait for qualified peers.</p>
                {#if ws.data?.model_trials?.retest?.models.some(item=>item.held)}
                  <button type="button" onclick={()=>ws.open('trials','retest')}>Review private test results</button>
                {/if}
              {/if}
            {/if}
            <small>{plan.peers} trusted {plan.peers===1?'peer':'peers'} online · {plan.reviewers} peer {plan.reviewers===1?'reviewer':'reviewers'}</small>
            <small>RAM for one model after the guest and your reserve · {teamMemory.available==null?'Waiting for a reading':size(teamMemory.available*1048576)+' available'} · {size(plan.memory_mib*1048576)} maximum</small>
            {#if usable && !groupBlocked && teamMemory.extra}
              <div class="hint amber" role="status">
                <strong>The largest model may need to wait</strong>
                <p>It needs {teamMemory.extra.toLocaleString()} MiB more free RAM to run with the guest. You can save this team now or reopen the list to check for lighter models.</p>
              </div>
            {/if}
            {#if d.policy?.public_reviews}
              <p>Each independent operator counts once. Extra models here can help with other tasks, but a change written here needs three other operators for validation and review.</p>
            {:else if plan.review_gap && !planningOnly && group.length && !groupBlocked}
              {@const gap=plan.review_gap}
              <div class="hint amber" role="status">
                <strong>{gap.missing===1?'One more reviewer needed':'Two more reviewers needed'}</strong>
                <p>A routine change written here needs {gap.missing===1?'another independent reviewer':'two more independent reviewers'} to finish. Other connected providers can help.</p>
                {#if gap.extra_disk_mib}
                  <small>To fit a full team, free at least {gap.extra_disk_mib.toLocaleString()} MiB before downloading and reopen this list. Kithrail may suggest different models.</small>
                {/if}
              </div>
            {/if}
            {#if plan.peer_strengths.length}<small>Peers have a track record in {plan.peer_strengths.map(key=>trialSkill[key].toLowerCase()).join(', ')}.</small>{/if}
            <p>{planningOnly?'This computer can help with planning, classification and assistance. Compatible peers handle implementation and validation.':'Kithrail looks for coverage across the project, checks available licenses and prefers weights already here. The models can take turns using memory.'}</p>
          {:else}
            <p>Update the running node to get recommendations. You can still choose one model.</p>
          {/if}
        </div>
        {#if group.length}<fieldset>
          <legend>Recommended here</legend>
          {#each group as member,i}
            {@const pick=plan?.picks[i]}
            <div class="line"><div class="grow"><strong>{imports[member.name]??names[member.name]??member.name}</strong>
              {#if pick}<small>{pick.reason} · {trialSkill[pick.strength]}{pick.history?' · '+pick.history+' recorded outcomes':''}</small>{/if}
              <small>{size(member.ram_mib*1048576)} memory floor · {member.license}</small></div>
              <small>{d.installed.includes(member.name)?'Installed':size(member.bytes)}</small></div>
          {/each}
        </fieldset>{/if}
        {#if groupBlocked}<div class="hint amber">{groupBlocked} Choose a compatible model.</div>
        {:else if !usable}<div class="hint amber">{plan?.problem??'No group fits here. Choose one model or import compatible weights.'}</div>
        {:else}
          {#if configured}<p>These models can take any eligible task here. Their saved identities and other projects stay intact.</p>{/if}
          {#if total}<label class="check"><input type="checkbox" bind:checked={teamDownload} required/>Download {size(total)} of {[...new Set(missing.map(m=>m.license))].join(' and ')} weights from the signed catalog and verify each file</label>{/if}
          <small>Largest model needs {size(largest*1048576)} plus guest memory. A routine change needs two independent approvals. A split vote needs a third reviewer.</small>
          {#if d.model_trials}<label class="check"><input type="checkbox" bind:checked={reviewDiscovery}/>Review ongoing model discovery after setup</label>
            <small>Try new releases and learn from peer comparisons within a separate download allowance.</small>{/if}
        {/if}
      {:else}
      <label>Local model
        <select aria-label="Local model" bind:this={picker} bind:value={model}>
          {#if !model}<option value="" disabled>Review model reports and choose a model</option>{/if}
          {#each models as m}
            <option value={m.name} disabled={m.ram_mib>d.health.total_mib}>{imports[m.name]??names[m.name]??m.name} · {licenseProblem(rules,m)?'License blocked':d.installed?.includes(m.name)||added.includes(m.name)?'Installed':imports[m.name]?'Re-import':size(m.bytes)}{imports[m.name]?' · '+short(m.sha256):''}</option>
          {/each}
        </select>
      </label>
      <button class="text-btn" type="button" aria-expanded={browsing} disabled={ws.working} onclick={()=>browsing=!browsing}>{browsing?'Close Ollama library':'Import from Ollama'}</button>
      {#if browsing}<fieldset><legend>Ollama library</legend><Ollama {ws} onpick={selectImport}/></fieldset>{/if}
      {#if selected}
        {#if holds[selected.name]}
          <div class="hint amber" role="status">{holds[selected.name]} Review the evidence in Resources before choosing these weights manually.</div>
        {/if}
        <div class="row"><Cpu size={18} class="lilac"/><small>{selected.license} · {size(selected.ram_mib*1048576)} memory floor · SHA-256 {short(selected.sha256)}</small></div>
        {#if d.local_backend!=='cpu'}
          <label class="check"><input type="checkbox" bind:checked={gpu}/>Use {d.local_backend==='metal'?'Metal':'CUDA'} for this model</label>
          <small>Applies to every project using this model on this computer. Task guests have no GPU access.</small>
        {/if}
        {#if blocked}
          <div class="hint amber" role="status">{blocked}</div>
        {:else if !installed&&imports[model]}
          <div class="hint amber">The verified copy is missing. {selected.source.startsWith('hub:')?'Check the trial history in Resources.':'Re-import these weights from Ollama first.'}</div>
        {:else if !installed}
          <label class="check"><input type="checkbox" required bind:checked={download}/>Download {size(selected.bytes)} once from the signed catalog and verify its hash</label>
        {/if}
      {/if}
      {/if}
      {#if !environment}
        <fieldset><strong>Automatic task matching</strong>
          <small>Kithrail learns which agents do well on each kind of work. Agents can take any eligible task on {view.spec.name}, including work outside their specialties.</small>
          <small>{trustedHere?'Authors cannot approve their own changes.':'Reviews require a trusted peer.'}</small>
          {#if team}
            <label class="check"><input type="checkbox" bind:checked={teamDiscover}/>Allow the whole team to propose improvements when idle</label>
            <small>Leave unchecked to keep each model’s current idle permissions.</small>
          {:else}
            <label class="check"><input type="checkbox" bind:checked={discover}/>Allow this model to propose improvements when idle</label>
          {/if}
          {#if team?teamDiscover:discover}<small>Other agents may start working on a proposed improvement automatically.</small>{/if}
        </fieldset>
      {/if}
      {#if !d.enrolled && configuredHere()}
        <fieldset><strong>Renew project access</strong>
          {#each d.bindings.filter(b=>b.projects.includes(view.project)) as binding}
            <p>{binding.provider} · {binding.model}</p>
          {/each}
          <label class="check"><input type="checkbox" required/>Apply this new specification to existing connections. Models I did not change will keep their listed permissions.</label>
        </fieldset>
      {/if}
      {#if view.spec.repos.length}
        <label class="check"><input type="checkbox" bind:checked={replicated} disabled={!view.snapshot||validation&&!!view.spec.git_metadata?.length}/>Use the signed shared snapshot</label>
        {#each view.spec.repos as r}
          <div class="item">
            {#if replicated}
              <strong>{r.name} · {short(r.revision)}</strong>
            {:else}
              <div class="row"><label class="grow">{r.name} · {short(r.revision)}<input required={!d.enrolled} placeholder={d.enrolled?"Keep the enrolled checkout":"Absolute checkout directory"} bind:value={roots[r.name]} spellcheck="false"/></label>
                <button type="button" style="align-self:end" aria-label={'Browse for '+r.name} onclick={()=>browse(r.name)}>Browse…</button></div>
            {/if}
            <small>Read scope · {r.inputs.join(', ')||'No files'}</small>
            {#if r.excluded?.length}<small>Excluded · {r.excluded.join(', ')}</small>{/if}
            {#if r.writable.length}<small>Proposed edits · {r.writable.join(', ')}</small>
            {:else}<small>Read-only · No edits allowed</small>{/if}
            {#if r.generated?.length}<small>Managed outputs · {r.generated.join(', ')}</small>{/if}
            {#if view.spec.git_metadata?.includes(r.name)}<small>Local execution also grants the guest this commit’s metadata and all tracked path names. Excluded file contents stay outside the guest.</small>{/if}
          </div>
        {/each}
        {#if view.spec.protected_paths?.length}
          <details class="item"><summary>Protected inputs · {view.spec.protected_paths.length}</summary>
            {#each view.spec.protected_paths as path}<small><code>{path}</code></small>{/each}
          </details>
        {/if}
      {/if}
      {#if !!trustedHere&&!planningOnly}
        <label class="check"><input type="checkbox" required={trialValidation} bind:checked={validation}
          onchange={e=>{activationApproved=false;if(e.currentTarget.checked&&view.spec.git_metadata?.length)replicated=false;}}/>Run required candidate checks on this computer</label>
        {#if validation}
          <small>Uses a fresh VM for each candidate. Results and approved evidence are shared with authorized peers.</small>
          {#if view.spec.checks.length}<details class="item"><summary>Guest checks · {view.spec.checks.length}</summary>
            {#each view.spec.checks as c}<p>{c.repo}{c.repo!==c.name?' · '+c.name:''}</p><GuestCommand argv={c.argv} expected={c.expected_stdout} cue={c.capture_after_stdout}/>{/each}
          </details>{/if}
        {/if}
      {:else if !trustedHere}<p>{reviewBlock}</p>{/if}
      {#if !environment||validation}
        {#if d.contribution.headless}
          <div class="hint"><ShieldCheck size={17}/>Headless mode skips the idle check for this computer. You can change it in Control center.</div>
        {:else}
          <label class="check"><input type="checkbox" bind:checked={active} onchange={()=>activationApproved=false}/>Allow local generation and automatic VM work while I’m active</label>
          <div class="hint"><ShieldCheck size={17}/>
            {#if active}
              This applies to every project on this computer. Power and load limits still apply.
            {:else}
              All projects wait for {idleDuration(d.contribution.idle_seconds||600)} without input. You can still run a baseline yourself.
            {/if}
          </div>
        {/if}
      {/if}
      {#if setupChanged}
        <p class="warning" role="alert">The project or device limits changed. Reopen setup to review the current settings.</p>
      {:else if activates}
        <fieldset>
          <strong>Background contributions are off</strong>
          <p>Enabling work on this computer can also restart other authorized projects, including provider calls and publication under their existing permissions and limits.</p>
          <label class="check"><input type="checkbox" required bind:checked={activationApproved}/>Enable background contributions for all authorized projects on this computer</label>
        </fieldset>
      {/if}
    {:else if kind==='settings'}
      {#if id!=='agents'}
        <label class="check"><input type="checkbox" bind:checked={limits.enabled}/>Enable background contributions</label>
      {/if}
      <fieldset>
        <strong>Concurrency on this computer</strong>
        <label>Concurrent jobs<input type="number" required min="1" max="16" bind:value={limits.slots}/></label>
        <small>This total covers every provider and project, including validation jobs.</small>
        {#if providerSlots}
          <strong>Active agents per provider</strong>
          <div class="form-grid">
            {#each agentProviders as provider}
              <label>{label(provider)} agents<input type="number" required min={provider==='local'?1:0} max="16" step="1" bind:value={providerSlots[provider]}/></label>
            {/each}
          </div>
          {#if Number.isInteger(limits.slots)&&limits.slots>=1&&limits.slots<=16&&Object.values(providerSlots).some(n=>n>limits.slots)}
            <small class="amber">Raise Concurrent jobs to use a higher provider limit. The device currently allows {limits.slots} {limits.slots===1?'job':'jobs'} at once.</small>
          {/if}
          <small>Set a hosted provider to 0 to pause new jobs and introductions across all its accounts and projects on this computer. Agents stay enrolled. Restore a positive limit to allow new starts under existing permissions.</small>
        {/if}
        <small>Changing only concurrency lets active jobs finish. They may still use calls. Use Stop local to interrupt work across all providers on this computer.</small>
      </fieldset>
      {#if id!=='agents'}
      <div class="form-grid">
        <label>CPU threshold · %<input type="number" required min="0" max="100" bind:value={limits.max_cpu_percent}/></label>
        <label>GPU threshold · %<input type="number" required min="0" max="100" bind:value={limits.max_gpu_percent}/></label>
        <label>Free memory · MiB<input type="number" required min="0" bind:value={limits.min_free_mib}/></label>
        <label>Temperature · °C<input type="number" required min="1" max="100" bind:value={limits.max_celsius}/></label>
      </div>
      <label>Idle threshold · seconds<input type="number" required min="0" max="86400" bind:value={limits.idle_seconds}/></label>
      {#if d.contribution.idle_benchmarks!==undefined}
        <fieldset>
          <strong>Test connected local models</strong>
          <label>Automatic tests per 24 hours<input type="number" required min="0" max="24" step="1" bind:value={limits.idle_benchmarks}/></label>
          <small>Zero turns this off. With contributions enabled, spare time fills missing review, Rust edit and skill scores across your projects. Each test uses several local examples. No project files, downloads or provider accounts are used.</small>
          <small>Ready work takes priority. Interrupted tests count toward this limit. Manual tests are separate.</small>
          {#if d.idle_test_status}
            <small>{d.idle_test_status.starts} started in the last 24 hours{#if d.idle_test_status.next_slot&&limits.idle_benchmarks===d.contribution.idle_benchmarks} · Next slot {new Date(d.idle_test_status.next_slot*1000).toLocaleString()}{/if}</small>
          {/if}
        </fieldset>
      {/if}
      <label class="check"><input type="checkbox" bind:checked={limits.allow_battery}/>Allow work on battery or unknown power</label>
      {#if d.health.os==='linux'}<label class="check"><input type="checkbox" bind:checked={limits.headless}/>Headless server · ignore user inactivity</label>{/if}
      <div class="line"><strong>Available hours · UTC</strong><button type="button" class="text-btn" onclick={()=>limits.utc_hours=limits.utc_hours.length===24?[]:Array.from({length:24},(_,i)=>i)}>{limits.utc_hours.length===24?'Clear':'Select all'}</button></div>
      <div class="hours">{#each Array(24) as _,hour}
        <button type="button" class:chosen={limits.utc_hours.includes(hour)} aria-pressed={limits.utc_hours.includes(hour)}
          onclick={()=>limits.utc_hours=limits.utc_hours.includes(hour)?limits.utc_hours.filter(h=>h!==hour):[...limits.utc_hours,hour].sort((a,b)=>a-b)}>{String(hour).padStart(2,'0')}</button>
      {/each}</div>
      <details open={id==='guest'}>
        <summary data-dialog-focus={id==='guest'?'guest':undefined}>Guest and model limits</summary>
        <p>Edits apply to every project on this computer. Work that needs more resources waits for a compatible peer.</p>
        {#if floors.length}
          <fieldset><strong>Minimums for {view?.spec.name}</strong>
            {#each floors as [key,label,unit]}
              {@const need=minimums[key]??0}
              {@const fits=resources.guest[key]>=need}
              {@const aboveHost=need>(host[key]??Infinity)}
              <small class:amber={!fits||aboveHost}>{label} · {need}{unit} required · {aboveHost?'Above host maximum':fits?'Meets minimum':'Below minimum'}</small>
            {/each}
            {#if tooSmall}
              <small>Use a peer with more capacity or ask the host administrator. Editing this device’s limits alone cannot meet the project requirements.</small>
            {/if}
          </fieldset>
        {/if}
        {#if d.host_limits}<HostLimits caps={d.host_limits} guest={resources.guest}/>{/if}
        <div class="form-grid">
          <label>Virtual CPU cores<input type="number" required min="1" max="32" bind:value={resources.guest.cores}/></label>
          <label>Guest memory · MiB<input type="number" required min="256" max="131072" bind:value={resources.guest.memory_mib}/></label>
          <label>Writable disk · MiB<input type="number" required min="64" max="524288" bind:value={resources.guest.disk_mib}/></label>
          <label>Guest processes<input type="number" required min="8" max="4096" bind:value={resources.guest.pids}/></label>
          <label>Guest lifetime · seconds<input type="number" required min="5" max="21600" bind:value={resources.guest.seconds}/></label>
          <label>Guest file transfers · MiB<input type="number" required min="0" max="4294967295" bind:value={resources.guest.transfer_mib}/></label>
          <label>Keep free on disk · MiB<input type="number" required min="0" max="4294967295" bind:value={resources.guest.min_free_mib}/></label>
          <label>Output tokens per call<input type="number" required min="128" max="8192" bind:value={resources.max_tokens}/></label>
          <label>Turns per attempt or review<input type="number" required min="1" max="20" bind:value={resources.max_generations}/></label>
        </div>
        <small>Direct guest downloads are disabled. A review that cannot cover the whole change within these limits stays open.</small>
        {#if resources.guest.memory_mib+limits.min_free_mib>d.health.total_mib && d.health.total_mib}
          <p class="warning">The guest and memory reserve exceed the memory on this computer.</p>
        {/if}
      </details>
      <details>
        <summary>Storage and peer transfers</summary>
        <div class="form-grid">
          <label>Encrypted artifact cache · MiB<input type="number" required min="0" max="4294967295" bind:value={resources.max_cache_mib}/></label>
          <label>Artifacts per peer sync · MiB<input type="number" required min="0" max="512" bind:value={resources.max_sync_mib}/></label>
        </div>
        <small>The cache currently holds {size(d.artifact_bytes)}. A lower limit blocks new artifacts without deleting existing evidence. Zero transfer keeps syncing signed events and defers incoming files.</small>
        {#if resources.max_cache_mib*1048576<=d.artifact_bytes}
          <p class="warning">There is no space left to store new drafts or verification evidence at this limit.</p>
        {/if}
      </details>
      <p>The idle threshold applies to local generation and automatic VM work across projects. Zero allows both during use. Changes outside the concurrency section interrupt active work on this computer.</p>
      {/if}
    {:else if kind==='detach'}
      {#if id}
        <p>Stop <strong>{d.bindings.find(b=>b.id===id)?.model}</strong> on {view?.spec.name}. Its identity and earlier work stay in project history. Other agents and project checks can continue.</p>
      {:else}
        <p>Stop this computer’s work on <strong>{view?.spec.name}</strong> and remove its local checkout, model and publication permissions for this project.</p>
        <p>Membership and synchronization continue. Your files, downloaded models and earlier work stay intact.</p>
      {/if}
    {:else if kind==='revoke'}
      <p>Remove device <code>{id}</code> from {view?.spec.name}. The new key protects future records. Already shared data can remain on that computer.</p>
    {:else if kind==='pause'}
      <div class="segmented stretch"><button type="button" class:selected={pause} onclick={()=>pause=true}><Pause size={15}/>Pause</button><button type="button" class:selected={!pause} onclick={()=>pause=false}><Play size={15}/>Resume</button></div>
      <p>Sign a request for all projects you own. Disconnected peers apply the request when they reconnect.</p>
      <p>{pause?'New projects you create will start paused until you resume the organization.':'Projects paused individually will stay paused.'}</p>
      {#each d.projects.filter(p=>p.role==='owner') as p}<div class="item"><strong>{p.name}</strong><small>{short(p.id)}</small></div>{/each}
    {/if}
    {#if risk}<label class="check"><input type="checkbox" required bind:checked={ready}/>I confirm the scope of this change</label>{/if}
    <div class="modal-actions">
      <button type="button" onclick={()=>ws.close()} disabled={ws.working}>Cancel</button>
      <button type="submit" class={kind==='revoke'||kind==='detach'?'danger':'primary'} disabled={ws.working||setupBlocked||risk&&!ready||team&&(!usable||!!groupBlocked)||kind==='setup'&&!environment&&!team&&(!selected||!!blocked||!!imports[model]&&!installed)}>{trialValidation?'Enable trial validation':kind==='setup'&&environment?'Save environment':team?'Enable local team':submitLabels[kind]}</button>
    </div>
  </form>
{/if}
