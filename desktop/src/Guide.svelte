<script lang="ts">
  import PublicationBadge from './PublicationBadge.svelte';
  import HostLimits from './HostLimits.svelte';
  import ClaudeConnection from './ClaudeConnection.svelte';
  import {onMount} from 'svelte';
  import {ArrowUpRight, Box, Check, ChevronRight, FileCheck2, Download, Copy, LoaderCircle, MonitorCheck, ShieldCheck, TriangleAlert} from '@lucide/svelte';
  import type {Desk} from './workspace.svelte';
  import {inFocus, label, request, size, type GuestTest, type GraphicsTest, type InstallationReport, type ReleaseCheck} from './client';
  import {teamSummary, roleNotes} from './team';
  import Badge from './Badge.svelte';
  import {baselineHold, guestSetup} from './registry';

  let {ws}:Desk=$props();
  let report=$state<InstallationReport>();
  let checking=$state(false);
  let release=$state<ReleaseCheck>();
  let querying=$state(false);
  let releaseIssue=$state('');
  async function checkRelease(){
    if(querying)return;
    querying=true;release=undefined;releaseIssue='';
    try {release=await request<ReleaseCheck>('check_release');}
    catch(e){releaseIssue=String(e);}
    finally {querying=false;}
  }
  let testing=$state<'vm'|'godot'|'blender'|null>(null);
  let result=$state<GuestTest>();
  let render=$state<GraphicsTest>();
  let issue=$state('');
  let test=$derived(ws.data?.installation?.kind==='guest'?ws.data.installation:null);
  async function checkGuest(mode:'vm'|'godot'|'blender'){
    if(testing||checking||ws.data?.installation)return;
    issue=''; result=undefined; render=undefined; testing=mode;
    try{
      if(mode==='vm')result=await request<GuestTest>('check_guest');
      else{
        const scene=await request<GraphicsTest>('check_graphics',{blender:mode==='blender',preview:true});
        if(!scene.preview?.startsWith('iVBORw0KGgo')||(mode==='blender')!==(scene.changed_pixels!==null))
          throw Error('The graphics check returned incomplete evidence. Run the test again.');
        render=scene;
      }
    }
    catch(e){issue=String(e);}
    finally{testing=null;await ws.refresh();}
  }
  async function cancelTest(){
    if(!test)return;
    try{await request('cancel_install',{id:test.id});}
    catch(e){issue=String(e);}
    await ws.refresh();
  }
  let error=$state('');
  let inspection=$state(false);
  let view=$derived(ws.view);
  let d=$derived(ws.data!);
  let code=$derived(!!view?.spec.repos.length);
  let guest=$derived(guestSetup(d));
  let environmentReady=$derived(d.enrolled&&(guest==='ready'||guest==='registry'));
  let coverage=$derived(ws.current?.coverage);
  let excluded=$derived(d.project_focus&&!inFocus(d.project_focus.policy.projects,ws.project));
  let roleDetail=$derived.by(()=>{
    const c=coverage;
    const notes=c?roleNotes(c):'';
    if(c&&(c.operator_reviews||(c.enrolled&&(c.directed.agents||notes)))){
      return [teamSummary(c),notes].filter(Boolean).join(' · ');
    }
    if(remote)return 'Choose a planning model and leave implementation to an eligible peer.';
    if(!ws.localAllowed)return 'Select an authorized provider in Workforce.';
    if(ws.hostedAllowed)return 'In Workforce, connect an approved provider, set up local models or use both.';
    return trusted?'Connect models on this computer or a trusted peer. Kithrail selects an author and independent reviewers for each task.':'Connect a model. Only trusted devices can independently review results.';
  });
  let proposal=$derived(!view?.spec.publish);
  let baseline=$derived(d.jobs.some(j=>j.key===ws.project+'/baseline'));
  let baselineBlocked=$derived(!baseline&&d.enrolled?baselineHold(d):'');
  let remote=$derived(!!view?.spec.architecture&&view.spec.architecture!==d.health.arch);
  let trusted=$derived(!!d.policy?.grants[d.device.id]?.trusted);

  async function inspect(verify:boolean) {
    if(checking||testing||test)return;
    checking=true;
    error='';
    try { report=await request<InstallationReport>('doctor',{verify}); }
    catch(e){ error=String(e); }
    finally { checking=false; }
  }
  onMount(()=>{void inspect(false);});
</script>

{#snippet step(name:string,detail:string,done:boolean,action:(()=>void)|null)}
  <button class="bare guide-step" disabled={!action} onclick={action??undefined}>
    <span class="step" class:done>{#if done}<Check size={14}/>{/if}</span>
    <span class="grow"><strong>{name}</strong><small>{detail}</small></span>
    {#if action}<ChevronRight size={16}/>{/if}
  </button>
{/snippet}
<div class="guide">
  <div class="segmented stretch">
    <button class:selected={!inspection} aria-pressed={!inspection} disabled={ws.working} onclick={()=>inspection=false}><FileCheck2 size={15}/>Project setup</button>
    <button class:selected={inspection} aria-pressed={inspection} onclick={()=>inspection=true}><MonitorCheck size={15}/>Installation checks</button>
  </div>
  {#if !inspection}
    <div class="line"><h3>{view?.spec.name??'Your first project'}</h3>
      {#if view}<PublicationBadge publication={d.publication}/>{/if}
    </div>
    <div class="steps">
      {#if !view}
        {@render step('Try the coding example','Fix a boarding rule with local models, or choose services for a paused provider trial. No checkout required.',false,()=>ws.open('create','example'))}
        {@render step('Create a project','Choose a Git checkout to work on committed code. For writing and planning, choose a document project.',false,()=>ws.open('create'))}
        {@render step('Join an existing project','If a teammate already has a project, give them your device identity and use their signed invitation.',false,()=>ws.open('join'))}
      {:else}
        {@render step('Project scope',ws.readOnlySources?'Read-only source access. Review the pinned inputs and checks in Projects. Code changes require approved writable paths.':code?'Review the pinned inputs, writable paths and mandatory checks. Uncommitted files stay outside the guest.':'Review the project vision and the providers your team can use.',true,()=>ws.navigate('Projects'))}
        {#if ws.execute}
          {#if d.guest_issue}
            {@render step('Restore private guest access',d.guest_issue+' Open Projects for details.',false,()=>ws.navigate('Projects'))}
          {:else if remote}
            {@render step('Validation on a trusted peer','The project needs '+view.spec.architecture+'. This computer can still plan and assist. Open Control center to connect a compatible peer.',false,()=>ws.navigate('Control center'))}
          {:else if d.guest_gaps?.length}
            {@render step('Review guest requirements',d.guest_gaps[0].detail+' See Environment in Projects. You can still plan and assist here.',false,()=>ws.navigate('Projects'))}
          {:else if code}
            {@render step('Approve the environment',environmentReady?'The checkout and guest settings are approved for this computer.':d.enrolled&&d.vm?'Check the project architecture, tool versions and guest disk limit.':'Select a checkout or approved snapshot. Enable validation on a trusted computer.',environmentReady,()=>ws.open('setup','environment'))}
            {#if d.enrolled&&guest==='registry'}
              {@render step('Prepare Rust dependencies','Review the pinned packages and any download before running baseline checks or working on code here.',false,()=>ws.open('cargo'))}
            {:else if view.spec.checks.length&&!d.cargo_problem&&!baselineBlocked}
              {@render step('Test the pinned inputs',baseline?'A baseline is running in a fresh guest.':d.baseline?.phase?'The baseline stopped early. Check its saved results in Projects and run it again.':d.example&&!ws.tasks.some(t=>t.accepted)?'The bundled boarding test should fail before the fix. It checks 64 combinations in a private guest.':d.baseline?.passed?'The baseline passed. Every proposed change needs its own evidence.':d.baseline?'A baseline check failed. Inspect the output before submitting work.':trusted?'Run baseline checks from Projects. Prepare any required offline dependencies first.':'Use a trusted computer for baseline checks.',!!d.baseline?.passed,()=>ws.navigate('Projects'))}
            {/if}
          {/if}
          {#if code&&view.spec.checks.length&&baselineBlocked}
            {@const alternate=d.example&&ws.hostedAllowed&&view.paused?' See Projects → Required checks for a separate local example.':''}
            {@render step('Test the pinned inputs',baselineBlocked+alternate,!!d.baseline?.passed,null)}
          {/if}
          {@render step('Connect models',roleDetail,!!coverage?.general.covered,()=>ws.localAllowed&&!ws.hostedAllowed?ws.open('setup',d.local_team?'team':undefined):ws.navigate('Workforce'))}
          {#if excluded}
            {@render step('Review project focus','Focus settings exclude this project from new work on this computer. Existing jobs can finish.',false,()=>ws.open('allocation'))}
          {/if}
          {#if coverage?.unfunded||coverage&&coverage.directed.agents>coverage.general.agents}
            {@render step('Review provider allowances','Review limits, reservations and reset times in Resources. Each request needs its own available allowance.',false,()=>ws.navigate('Resources'))}
          {/if}
          {#if !ws.readOnlySources&&!remote&&d.enrolled&&!d.validation&&!coverage?.operator_reviews}
            {@render step('Arrange candidate validation',trusted?'Enable candidate checks here or use a trusted peer. Each candidate needs its own evidence.':'Ask a trusted execution peer to enable candidate checks.',false,()=>trusted?ws.open('setup','environment'):ws.navigate('Control center'))}
          {/if}
          {@render step('Check contribution limits',d.blocked?'Local inference · '+d.blocked+'. Check power, activity and resource limits.':'Local work is enabled. Use Stop local to interrupt it while keeping synchronization on.',!d.blocked,()=>ws.open('settings'))}
        {:else}
          {@render step('Collaborate as a contributor','You can discuss work and inspect evidence. Ask an owner for an execution role to run agents here.',true,()=>ws.navigate('Communications'))}
        {/if}
        {#if d.intake?.publisher&&!d.example&&view.spec.checks.length&&view.spec.repos.some(r=>r.writable.length)}
          {@render step('Choose incoming work',d.intake.hold??(d.intake.active?'Review continuous work settings and open slots in Projects.':'Send requests directly, or choose public GitHub issues and optional follow-ups in Projects.'),!!d.intake.active&&!d.intake.hold,()=>ws.navigate('Projects'))}
        {/if}
        {#if ws.readOnlySources}
          {#if ws.objectives.length}
            {@render step('Track objectives','Open the task board to check progress, dependencies and requests for guidance.',true,()=>ws.navigate('Task board'))}
          {/if}
          {@render step('Discuss findings','Open the project channel to discuss the pinned sources and any failed checks. Local logs stay on this device.',false,()=>ws.chat('project'))}
        {:else}
          {@render step('Define an outcome',ws.objectives.length?'Open the task board to check progress, dependencies and requests for guidance.':code?'Name the files involved, the change you want and the behavior that should pass.':'Describe the document and how a reader could tell it meets the objective.',!!ws.objectives.length,()=>ws.objectives.length?ws.navigate('Task board'):ws.open('objective'))}
          {@render step('Inspect reviews and results',!code?'Read the draft and save approved text in Reviews.':d.example?'Inspect the approved patch, then save both example revisions as a Git bundle.':proposal?'Open the reviewed patch, commit it with your normal authorized workflow, then verify the commits in Reviews.':d.publication?.route?.detail??'Follow repository checks and publication receipts for approved changes.',!!ws.tasks.find(t=>t.accepted),()=>ws.navigate('Reviews'))}
        {/if}
      {/if}
    </div>
    {#if !view}
      <p>Try a small, testable outcome. You can run a local team without signing in to a provider. Check the installed models and guest tools first.</p>
      <button class="wide" onclick={()=>inspection=true}>Inspect this computer<ArrowUpRight size={14}/></button>
    {:else}
      <small>These steps reflect this device. Each peer chooses its own contributions. A candidate’s evidence and approval rules determine whether it can land.</small>
    {/if}
  {:else}
    {#if report}
      {@const diskOk=report.disk_free_mib!==null&&report.disk_free_mib>=report.disk_required_mib}
      {@const guest=report.host_present&&report.vm_helper&&report.image_present}
      <div class="line"><strong>Kithrail {report.version} · {report.platform==='macos'?'macOS':'Linux'} · {report.arch}</strong><Badge value={report.verify?'ready':'draft'} text={report.verify?'Hash check':'File inventory'}/></div>
      <fieldset>
        <div class="line"><strong>{report.hypervisor}</strong><Badge value={guest?'passed':'blocked'} text={guest?(report.verify?'Image verified':'Files present'):'Needs setup'}/></div>
        {#if !report.host_present}<small class="amber">{report.platform==='linux'?'Check KVM, cgroups v2 and the Kithrail guest service socket.':'Check Apple Silicon and the Virtualization framework.'}</small>{/if}
        {#if report.host_limits}<HostLimits caps={report.host_limits} guest={d.resource_limits.guest}/>{/if}
        {#if !report.vm_helper}<small class="amber">Install the signed guest helper with this app.</small>{/if}
        {#if !report.image_present}<small class="amber">Guest image unavailable. {report.image_error}</small>{/if}
        {#if Object.keys(report.guest_tools).length}
          <small>{Object.entries(report.guest_tools).map(([k,v])=>k+' '+v).join(' · ')}</small>
        {/if}
        <div class="line"><strong>Guest disk</strong><span class:amber={!diskOk}>{report.disk_free_mib===null?'Unknown':size(report.disk_free_mib*1048576)+' free'}</span></div>
        <small>At least {size(report.disk_required_mib*1048576)} needed for a standard guest including the safety reserve.</small>
        {#if guest}
          {@const canRender=report.guest_tools.godot==='4.7.2-standard'&&report.guest_tools.display==='xvfb-software'}
          {@const mode=testing??test?.phase}
          {@const busy=checking||!!d.installation||!!d.jobs.length}
          <small>Start two private guests in sequence. Each uses up to 512 MiB of memory and 128 MiB of disk. This one-time test can run with contributions paused and uses no project data or models.</small>
          {#if test||testing}
            <div class="line"><span role="status"><LoaderCircle class="spinner" size={14}/> {mode==='blender'?'Comparing the Blender export…':mode==='godot'?'Rendering the test scene…':'Testing private VMs…'}</span>
              <button type="button" disabled={!test} onclick={cancelTest}>Cancel test</button>
            </div>
          {:else}
            <button type="button" disabled={busy||!!d.diagnostic_wait?.guest} onclick={()=>checkGuest('vm')}><MonitorCheck size={15}/>Test private VM</button>
            {#if canRender}
              <div class="graphics-check">
                <strong>3D workspace</strong>
                <small>Render Kithrail’s station shelter in Godot using software graphics. One private guest uses up to 1.5 GiB of memory and 256 MiB of disk within your limits. No project files or accounts are needed.</small>
                <div class="line">
                  <button type="button" disabled={busy||!!d.diagnostic_wait?.graphics} onclick={()=>checkGuest('godot')}><Box size={15}/>Render test scene</button>
                  {#if report.arch==='x86_64'&&report.guest_tools.blender==='5.1.2'}
                    <button type="button" disabled={busy||!!d.diagnostic_wait?.graphics} onclick={()=>checkGuest('blender')}>Compare Blender export</button>
                  {/if}
                </div>
              </div>
            {/if}
            {#if d.jobs.length||d.installation}
              <small>Wait for the current work to finish before starting a test.</small>
            {:else if d.diagnostic_wait?.guest}
              <small class="amber">Hardware tests paused · {d.diagnostic_wait.guest}</small>
            {:else if canRender&&d.diagnostic_wait?.graphics}
              <small class="amber">Graphics tests paused · {d.diagnostic_wait.graphics}</small>
            {/if}
          {/if}
          {#if result&&!testing&&!test}
            <div class="hint vm-result" role="status">
              <ShieldCheck class="mint" size={18}/>
              <div>
                <strong class="mint">Both guests passed · {(result.elapsed_millis/1000).toFixed(1)}s</strong>
                <small>{result.arch} · Ready in {result.boot_millis.map(n=>(n/1000).toFixed(1)+'s').join(' and ')}</small>
                <small>Checked guest privileges, loopback, fresh disks and workspace removal. Run a project baseline separately.</small>
              </div>
            </div>
          {/if}
          {#if render?.preview&&!testing&&!test}
            <figure class="graphics-result">
              <img src={'data:image/png;base64,'+render.preview} width="1024" height="640" alt="Station shelter rendered by Godot inside the private guest"/>
              <figcaption role="status">
                <strong class="mint">{render.changed_pixels===null?'Godot render verified':'Blender export verified'} · {(render.elapsed_millis/1000).toFixed(1)}s</strong>
                <small>{render.arch} · {render.triangles.toLocaleString()} triangles · {render.colors} colors · 1024 × 640</small>
                {#if render.changed_pixels!==null}<small>Pixels outside the color tolerance · {render.changed_pixels.toLocaleString()} of 655,360</small>{/if}
                <small>This checks the sample scene. Run your game’s own visual checks separately.</small>
              </figcaption>
            </figure>
          {/if}
          {#if issue&&!test}<div class="warning" role="alert"><TriangleAlert size={16}/>{issue}</div>{/if}
        {/if}
      </fieldset>
      {#if report.provider_files}
        {@const files=report.provider_files}
        <fieldset>
          <strong>Provider software</strong>
          <small>Local file inventory only. No account access, model calls or connections.</small>
          <div class="line"><span>Codex</span><Badge value={files.codex_cli?'ready':'draft'} text={files.codex_cli?'CLI found':'Install Codex CLI'}/></div>
          <div class="line"><span>Claude Messages</span><Badge value={files.claude_messages?'ready':'draft'} text={files.claude_messages?'Built in':'Unavailable'}/></div>
          <div class="line"><span>Cursor</span><Badge value={files.cursor_adapter&&files.node&&report.sandbox?'ready':'draft'} text={files.cursor_adapter?'Adapter files found':'Adapter missing'}/></div>
          {#if !files.cursor_adapter}<small>Run <code>python3 -B scripts/install_cursor.py</code> from the Kithrail source or packaged resources on this computer.</small>{/if}
          {#if !files.node}
            <small>Install a standalone Node.js 22.13 or newer for Cursor.</small>
            <small>Kithrail cannot use Node from your shell PATH alone. On macOS or Linux, put a verified executable at <code>adapters/cursor-node/bin/node</code> inside this profile. Use private directories (0700) and a regular executable (0500 or 0700). Check the installation again before signing in.</small>
          {/if}
          {#if !report.sandbox}<small>Cursor also needs the system sandbox.</small>{/if}
          <small>Use Workforce to sign in with Cursor, then check the available models. The official SDK creates an expiring key. Check your plan’s SDK coverage and disable paid overages first.</small>
        </fieldset>
      {/if}
      <ClaudeConnection {ws}/>
      <fieldset>
        <div class="line"><strong>Local models · {report.model_backend.toUpperCase()}</strong><Badge value={report.model_worker&&report.sandbox?'passed':'blocked'} text={report.model_worker&&report.sandbox?'Worker installed':'Needs setup'}/></div>
        {#if !report.sandbox}<small class="amber">The platform sandbox tool is unavailable. Local inference will stay off.</small>{/if}
        {#each report.models as m}
          <div class="line"><span>{m.name} <small class="model-size">{size(m.bytes)}</small></span><Badge value={m.state==='invalid'?'failed':m.state==='verified'?'passed':m.state==='missing'?'draft':'ready'} text={m.state==='missing'?'Not installed':label(m.state)}/></div>
        {/each}
        <small>Only the models you enable are used. Optional models can be installed from local setup.</small>
      </fieldset>
    {/if}
    <fieldset>
      <div class="line"><strong>Kithrail releases</strong><small>Running {d.release??report?.version??'unknown'}</small></div>
      <small>Check GitHub for the latest stable release of KithrailLabs/kithrail. This sends no project or account data. Updates require a separate installation.</small>
      <button type="button" disabled={querying} onclick={checkRelease}>
        {#if querying}<LoaderCircle size={15} class="spinner"/>Checking GitHub…{:else}Check for releases{/if}
      </button>
      {#if releaseIssue}
        <small class="amber" role="alert">{releaseIssue}</small>
      {:else if release}
        <div role="status">
          {#if release.state==='unpublished'}No stable release found.
          {:else if release.state==='available'}Version {release.latest} is available.
          {:else if release.state==='current'}This node is on the latest stable release.
          {:else}This node is newer than the latest stable release ({release.latest}).{/if}
        </div>
        <button class="copy-hash bare" title="Copy release link" onclick={()=>ws.copy(release!.page)}>
          <code>{release.page}</code><Copy size={15}/>
        </button>
      {/if}
    </fieldset>
    {#if report?.linux_worker}
      {@const kit=report.linux_worker}
      <fieldset>
        <div class="line"><strong>Linux worker · x86-64</strong><small>{size(kit.bytes)}</small></div>
        <small>Save a copy for a trusted Linux computer. It contains no memberships, project files or accounts. Verify this SHA-256 before installation. The host setup requires KVM and an administrator.</small>
        <button class="copy-hash bare" title="Copy SHA-256" onclick={()=>ws.copy(kit.sha256)}><code>{kit.sha256}</code><Copy size={15}/></button>
        <button type="button" disabled={ws.saving} onclick={()=>ws.save({kind:'linux_worker'})}><Download size={15}/>{ws.saving?'Verifying and saving…':'Save Linux worker'}</button>
      </fieldset>
    {/if}
    {#if error}<div class="warning" role="alert"><TriangleAlert size={16}/>{error}</div>{/if}
    {#if report?.verify&&!checking&&!error}
      {@const invalid=report.models.filter(m=>m.state==='invalid').length}
      <div class="row" role="status">
        {#if invalid||!report.image_present}
          <TriangleAlert class="amber" size={17}/><span class="amber">Check {invalid?invalid+' invalid model '+(invalid===1?'file':'files'):''}{invalid&&!report.image_present?' and ':''}{!report.image_present?'the guest image':''} above.</span>
        {:else}
          <ShieldCheck class="mint" size={17}/><span>Verified the guest image and {report.models.filter(m=>m.state==='verified').length} installed model files.</span>
        {/if}
      </div>
    {/if}
    <p>Verify installed model files against the signed catalog and guest disks against the image manifest. This reads files locally and may take a moment. Run a project baseline separately to test the VM.</p>
    <button class="wide" disabled={checking||!!testing||!!test} onclick={()=>inspect(true)}>{#if checking}<LoaderCircle size={16} class="spinner"/>Checking files…{:else}<ShieldCheck size={16}/>Verify installed files{/if}</button>
  {/if}
</div>
<style>
  .guide{display:flex;flex-direction:column;gap:15px;overflow-wrap:anywhere}
  .guide h3,.guide p{margin:0}
  .steps{display:flex;flex-direction:column;counter-reset:guide}
  .guide-step{counter-increment:guide;display:flex;align-items:center;text-align:left;gap:14px;white-space:normal;border-radius:10px;padding:12px 10px;height:auto;width:100%;font-size:13px}
  .guide-step strong{color:var(--text);font-weight:600}
  .guide-step:disabled{opacity:1}
  .guide-step:disabled small{color:var(--amber)}
  .guide-step small{display:block;margin-top:4px;font-weight:400;line-height:1.45;color:var(--secondary)}
  .step{display:grid;place-items:center;flex-shrink:0;background:var(--raised);color:var(--lilac);border:1px solid var(--outline);width:27px;height:27px;font-size:12px;border-radius:50%}
  .step:not(.done)::before{content:counter(guide)}
  .step.done{color:var(--mint);background:#63eac314;border-color:#63eac337}
  .guide .copy-hash{font-size:11px;white-space:normal;overflow-wrap:anywhere;text-align:left;justify-content:space-between;height:auto;padding:6px 0;gap:12px}
  .guide .copy-hash code{white-space:normal;min-width:0}
  .guide .model-size{display:inline;margin-left:5px;color:var(--muted)}
  .graphics-check,.graphics-result figcaption{display:grid;gap:7px}
  .graphics-check{border-top:1px solid var(--border);padding-top:12px}
  .graphics-result{margin:0;display:grid;gap:8px;min-width:0}
  .graphics-result img{display:block;width:100%;height:auto;max-width:100%;border-radius:9px}
  .vm-result div{display:grid;gap:4px}
  .vm-result :global(svg){flex:none}
  .guide fieldset{display:grid;gap:11px}
  .guide .line{flex-wrap:wrap;gap:8px}
</style>
