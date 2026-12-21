<script lang="ts">
  import {untrack} from 'svelte';
  import {FolderOpen, ScanSearch, ShieldCheck} from '@lucide/svelte';
  import {request, chooseRepository, short, size, type CheckoutRequest, type CheckoutPreview, type ReviewedCheckouts, type LocalTemplate, type Spec} from './client';
  import type {Desk} from './workspace.svelte';
  import ProviderOptions from './ProviderOptions.svelte';
  import LicenseOptions from './LicenseOptions.svelte';

  let {ws,template,preset,review=$bindable()}:Desk&{template:Spec;preset:LocalTemplate;review:ReviewedCheckouts|null}=$props();
  let name=$state(untrack(()=>template.name));
  let roots=$state<Record<string,string>>(untrack(()=>Object.fromEntries(template.repos.map(r=>[r.name,'']))));
  const licenses=untrack(()=>ws.data!.model_licenses);
  let providers=$state<string[]>([]);
  let selected=$state(licenses.defaults.filter(id=>licenses.node.includes(id)));
  let input=$derived<CheckoutRequest>({
    preset,name:name.trim(),roots:Object.fromEntries(template.repos.map(r=>[r.name,roots[r.name]?.trim()??''])),
    allowed_model_licenses:selected,hosted_providers:providers
  });
  let configured=$derived(!!input.name&&template.repos.every(r=>input.roots[r.name]));
  let reviewed=$state.raw<{request:string;result:CheckoutPreview}|null>(null);
  let encoded=$derived(JSON.stringify(input));
  let result=$derived(reviewed?.request===encoded?reviewed.result:null);
  let stale=$derived(!!reviewed&&!result);

  $effect(()=>{
    review=result?{input:JSON.parse(encoded),expected:result.expected}:null;
  });
  async function browse(key:string) {
    if(ws.working)return;
    ws.issue='';
    try {
      const path=await chooseRepository();
      if(path)roots[key]=path;
    } catch(e){ws.issue=String(e);}
  }
  async function preview() {
    if(ws.working||!configured)return;
    const data=encoded;
    ws.working=true;
    ws.issue='';
    reviewed=null;
    try{
      const result=await request<CheckoutPreview>('preview_checkouts',{input:JSON.parse(data)});
      reviewed={request:data,result};
    }catch(e){ws.issue=String(e);}
    finally{ws.working=false;}
  }
</script>

<div class="pick">
  <div>
    <h3>Use the current commits</h3>
    <p>Choose the folders to read. Uncommitted edits stay out. The project name, branch names, commit IDs and access rules are visible to project members. Folder paths stay on this computer.</p>
  </div>
  <label>Project name<input required maxlength="120" bind:value={name} disabled={ws.working}/></label>
  {#each template.repos as repo}
    <div class="row">
      <label class="grow">{repo.name} checkout
        <input type="text" required bind:value={roots[repo.name]} disabled={ws.working} placeholder="Absolute path to a local Git checkout" spellcheck="false"/>
      </label>
      <button class="folder" type="button" onclick={()=>browse(repo.name)} disabled={ws.working} aria-label={'Choose '+repo.name+' checkout'}><FolderOpen size={15}/>Browse…</button>
    </div>
  {/each}
  <ProviderOptions bind:selected={providers} disabled={ws.working}/>
  <details>
    <summary>Project model licenses · {selected.join(', ')||'None'}</summary>
    <LicenseOptions policy={licenses} bind:selected/>
  </details>
  <div class="row">
    <button type="button" disabled={ws.working||!configured} onclick={preview}><ScanSearch size={15}/>{result?'Refresh preview':'Preview commits and access'}</button>
    {#if stale}<small class="amber">Settings changed. Preview again.</small>{/if}
  </div>
  {#if result}
    <div class="preview">
      {#each result.spec.repos as repo,i}
        {@const counts=result.inputs[i]}
        <div class="repo">
          <div class="line"><strong>{repo.name}</strong><span>{repo.branch} · <code title={repo.revision}>{short(repo.revision)}</code></span></div>
          <small>{counts.files.toLocaleString()} files · {size(counts.bytes)} · {counts.writable.toLocaleString()} editable now</small>
          {#if repo.writable.length}<p><b>Proposal paths</b> {repo.writable.join(', ')}</p>
          {:else}<p>Read-only checkout</p>{/if}
          {#if repo.generated.length}<small>Managed outputs · {repo.generated.join(', ')}</small>{/if}
        </div>
      {/each}
    </div>
    <small>Allowed providers · {result.spec.allowed_providers.join(', ')}</small>
    <div class="hint"><ShieldCheck size={16}/><span>Only the reviewed commits and paths will be connected. Writable folders can include new files. You choose when to enable checks, agents and sharing. Publishing stays off.</span></div>
    <details>
      <summary>Review the pinned specification</summary>
      <pre>{JSON.stringify(result.spec,null,2)}</pre>
    </details>
  {/if}
</div>

<style>
  .pick,.repo{display:grid;gap:12px;min-width:0}
  .pick{padding-top:14px;border-top:1px solid var(--border);grid-template-columns:minmax(0,1fr)}
  h3,p{margin:0}
  .preview{border:1px solid var(--border);border-radius:12px}
  .repo{gap:5px;padding:14px;overflow-wrap:anywhere}
  .repo+.repo{border-top:1px solid var(--border)}
  .repo strong{font-size:14px}
  .repo span{font-size:13px;color:var(--secondary)}
  .repo p{font-size:12px}
  .repo b{color:var(--text);margin-right:5px}
  .folder{align-self:end}
  summary{cursor:pointer;color:var(--secondary);font-size:13px}
  details[open] summary{margin-bottom:10px}
  pre{max-height:280px;white-space:pre-wrap;overflow-wrap:anywhere;overflow:auto;font-size:12px}
</style>
