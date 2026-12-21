<script lang="ts">
  import {CheckCircle2, FileCheck2, FolderOpen, HardDrive, Play, ScanSearch} from '@lucide/svelte';
  import {chooseOllama, licenseProblem, number, request, short, size, type LocalModel, type OllamaEntry} from './client';
  import Installation from './Installation.svelte';
  import type {Desk} from './workspace.svelte';
  let {ws, onpick}:Desk & {onpick?:(model:LocalModel,tag:string)=>void}=$props();
  let rows=$state<OllamaEntry[]|null>(null);
  let folder=$state<string|null>(null);
  let choice=$state('');
  let confirmed=$state(false);
  let terms=$state<string[]>([]);
  let message=$state('');
  let problem=$state('');
  let result=$state('');
  let action=$state('');
  let busy=$derived(ws.working||!!ws.data?.installation);
  const mib=1048576;
  let saved=$derived((ws.data?.catalog??[]).filter(m=>m.source.startsWith('ollama:')&&!!ws.data?.ollama?.[m.name]));
  let selected=$derived(rows?.find(e=>e.reference===choice));
  let previous=$derived(!rows?saved.find(m=>m.name===choice):undefined);
  let model=$derived(selected?.candidate?.model??previous);
  let installed=$derived(!!selected?.installed||!!previous&&ws.data?.installed.includes(previous.name));
  let reason=$derived(selected?.reason||licenseProblem(ws.data?.model_licenses,model,!onpick));
  let forProject=$derived(licenseProblem(ws.data?.model_licenses,model));
  let canEnroll=$derived(!forProject&&(!!onpick||ws.execute&&!!ws.view?.spec.allowed_providers.includes('local')));

  function select(key:string){
    choice=key;
    terms=[];
    confirmed=false;
    message='';problem='';result='';
  }

  async function run(label:string,operation:()=>Promise<void>){
    if(busy)return;
    action=label;
    ws.working=true;
    problem='';message='';result='';ws.issue='';
    try{await operation();}
    catch(error){problem=String(error);}
    finally{action='';ws.working=false;}
  }

  function scan(browse=false){
    return run('Reading model metadata…',async()=>{
      const path=browse?await chooseOllama():null;
      if(browse&&!path)return;
      rows=null;
      select('');
      folder=path;
      const response=await request<{entries:OllamaEntry[]}>('inspect_ollama',{library:path});
      rows=response.entries;
      select((rows.find(row=>!row.reason&&!row.installed)??rows.find(row=>!row.reason)??rows[0])?.reference??'');
    });
  }

  function viewTerms(){
    const item=selected;
    if(!item?.expected)return;
    if(terms.length){terms=[];return;}
    return run('Verifying the license files…',async()=>{
      const reply=await request<{terms:string[]}>('ollama_terms',{library:folder,reference:item.reference,expected:item.expected});
      terms=reply.terms;
    });
  }

  function copy(){
    const item=selected;
    if(!item?.expected||!item.candidate||!confirmed||reason)return;
    const weight=item.candidate.model;
    return run('Verifying import…',async()=>{
      const reply=await request<{model:string;reused:boolean;verified:boolean}>('import_ollama',{
        library:folder,reference:item.reference,expected:item.expected,accept_license:true,quota_mib:Math.ceil(weight.bytes/mib)
      });
      if(!reply.verified||reply.model!==weight.name)throw Error('Unexpected verification result. Scan the library again.');
      if(rows)rows=rows.map(row=>row.candidate?.model.name===weight.name?{...row,installed:true}:row);
      confirmed=false;
      message=reply.reused?'Verified the existing copy.':'Copied and verified on this computer.';
      await ws.refresh();
    });
  }

  function test(){
    const current=model;
    if(!current||!installed||reason)return;
    return run('Testing a structured reply…',async()=>{
      const reply=await request<{verified:boolean;load_ms:number;generation_ms:number;tokens:number}>('test_ollama',{model:current.name});
      if(!reply.verified)throw Error('The Rust worker could not verify this model.');
      result='Structured reply verified · '+number(reply.load_ms)+' ms to load · '+number(reply.generation_ms)+' ms to generate';
      await ws.refresh();
    });
  }

  function use(model:LocalModel){
    if(onpick)onpick(model,selected?.reference??ws.data?.ollama?.[model.name]??model.name);
    else ws.open('setup',model.name);
  }
</script>

<div class="library">
  <p>Kithrail reads local GGUF weights and runs them directly in Rust. Ollama can stay closed. Only the weights are copied. Your prompts, settings and library stay where they are.</p>
  <div class="actions">
    <button type="button" disabled={busy} onclick={()=>scan()}><ScanSearch size={16}/>Scan Ollama library</button>
    <button type="button" disabled={busy} onclick={()=>scan(true)}><FolderOpen size={16}/>Choose models folder</button>
    {#if rows&&saved.length}<button type="button" class="text-btn" disabled={busy} onclick={()=>{rows=null;select(saved[0].name);}}>View imported</button>{/if}
  </div>

  {#if rows}
    {#if rows.length}
      <label>Ollama model
        <select aria-label="Ollama model" value={choice} disabled={busy} onchange={e=>select(e.currentTarget.value)}>
          {#each rows as row}
            <option value={row.reference}>{row.reference} · {row.reason?'Unavailable':row.installed?'Installed':'Ready to import'}</option>
          {/each}
        </select>
      </label>
      {#if rows.some(row=>row.reason)}<small>{rows.filter(row=>!row.reason).length} of {rows.length} passed local checks. Select an unavailable model to see why.</small>{/if}
    {:else}
      <p role="status">No tags found. Choose the Ollama models folder that contains both manifests and blobs.</p>
    {/if}
  {:else if saved.length}
    <label>Imported on this computer
      <select aria-label="Imported model" value={choice} disabled={busy} onchange={e=>select(e.currentTarget.value)}>
        <option value="">Choose an imported model</option>
        {#each saved as entry}
          <option value={entry.name}>{ws.data?.ollama?.[entry.name]} · {short(entry.sha256)}</option>
        {/each}
      </select>
    </label>
  {/if}

  {#if reason}<div role="status" class="hint amber">{reason}</div>
  {:else if forProject}<div class="hint amber">{forProject} You can still test it privately on this computer.</div>{/if}
  {#if model}
    {@const weight=model}
    <div class="info-box">
      <div class="line"><strong>{selected?.reference??ws.data?.ollama?.[weight.name]}</strong>
        <small>{weight.family} · GGUF</small>
      </div>
      <div class="numbers">
        <div><small>Weights</small><strong>{size(weight.bytes)}</strong></div>
        <div><small>Estimated RAM</small><strong>{size(weight.ram_mib*mib)}</strong></div>
        <div><small>Context</small><strong>{number(weight.context)} tokens</strong></div>
      </div>
      <div class="line">
        <small>License · {weight.license}</small>
        <small>SHA-256 · {short(weight.sha256)}</small>
      </div>
      {#if selected?.expected&&selected?.candidate?.license_sha256.length}
        <button class="text-btn" type="button" disabled={busy} aria-expanded={!!terms.length} onclick={viewTerms}>{terms.length?'Hide license text':'Read license text'}</button>
        {#each terms as text}
          <pre class="terms" aria-label="Verified license text">{text}</pre>
        {/each}
      {/if}
      <details>
        <summary>Verify model details</summary>
        <small>Kithrail model ID</small><code>{weight.name}</code>
        <small>Weight SHA-256</small><code>{weight.sha256}</code>
        {#if selected?.candidate}
          <small>Manifest SHA-256</small><code>{selected.candidate.manifest_sha256}</code>
          {#each selected.candidate.license_sha256 as sha}
            <small>License SHA-256</small><code>{sha}</code>
          {:else}
            <small>No license file in this tag. Check the original model terms before proceeding.</small>
          {/each}
        {/if}
      </details>
    </div>
    {#if !reason}
      {#if previous&&!installed}
        <p class="amber">The cached weights are missing. Scan your library to import the same version again.</p>
      {:else if installed}
        <div class="hint"><FileCheck2 size={18}/><span>{message||'This model is already on this computer.'} Test a short reply on the CPU without sharing project data.</span></div>
        {#if result}<div class="hint mint" role="status"><CheckCircle2 size={16}/><span>{result}</span></div>{/if}
        <div class="actions">
          <button type="button" disabled={busy} onclick={test}><Play size={15}/>Test in Rust</button>
          {#if canEnroll}
            <button type="button" class="primary" disabled={busy} onclick={()=>use(weight)}>{onpick?'Select this model':'Connect to project'}</button>
          {/if}
        </div>
        <small>Importing and testing grant no access. Each project has its own permissions.</small>
      {:else if selected?.expected}
        <label class="check"><input type="checkbox" disabled={busy} bind:checked={confirmed}/>I reviewed the license and have permission to use these weights.</label>
        <div class="actions">
          <button type="button" class="primary" disabled={!confirmed||busy} onclick={copy}><HardDrive size={16}/>Import {size(weight.bytes)}</button>
          <small>Private copy · No project access</small>
        </div>
      {/if}
    {/if}
  {/if}
  {#if ws.data?.installation&&!onpick}
    <Installation {ws}/>
  {:else if action}
    <small role="status">{action}</small>
  {/if}
  {#if problem}<div role="alert" class="hint amber">{problem}</div>{/if}
</div>

<style>
  .library,.info-box{display:grid;gap:13px;min-width:0;overflow-wrap:anywhere}
  .library>*{min-width:0}
  .library p{margin:0}
  .actions{display:flex;gap:10px 14px;flex-wrap:wrap;align-items:center}
  .info-box{background:var(--surface);border:1px solid var(--border);padding:16px;border-radius:12px}
  .line{flex-wrap:wrap;gap:6px}
  .line strong{min-width:0}
  .numbers{display:grid;grid-template-columns:repeat(auto-fit,minmax(min(100%,110px),1fr));gap:9px}
  .numbers div{display:grid;gap:3px}
  .numbers strong{font-size:15px}
  .terms{white-space:pre-wrap;overflow-wrap:anywhere;font-size:12px;max-height:220px;overflow:auto;border:1px solid var(--border);padding:10px;margin:0}
  .info-box details{min-width:0}
  .info-box summary{font-size:13px;cursor:pointer}
  .info-box details small{margin-top:10px;display:block}
  code{font-size:12px;white-space:normal;overflow-wrap:anywhere;display:block}
</style>
