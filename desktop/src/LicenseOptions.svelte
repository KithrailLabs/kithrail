<script lang="ts">
  import type {LicensePolicy} from './client';
  let {policy,selected=$bindable()}: {policy:LicensePolicy;selected:string[]}=$props();
</script>

<div class="options">
  <div class="choices">
    {#each policy.supported as id}
      <label class="check" class:active={selected.includes(id)}>
        <input type="checkbox" value={id} bind:group={selected} aria-label={id}/>
        <span>{id}{#if id==='CC-BY-NC-4.0'}<small class="amber">Noncommercial</small>{/if}</span>
      </label>
    {/each}
  </div>
  <div class="row">
    <button class="small-btn" type="button" onclick={()=>selected=['MIT']}>MIT only</button>
    <button class="small-btn" type="button" onclick={()=>selected=[...policy.defaults]}>Restore defaults</button>
    <button class="small-btn" type="button" onclick={()=>selected=[]}>Clear all</button>
  </div>
  {#if selected.includes('CC-BY-NC-4.0')}
    <div class="hint amber">You selected a noncommercial license. Leave it unchecked for commercial work.</div>
  {/if}
  {#if !selected.length}<div class="hint amber">No licenses selected. Open-weight models will be blocked.</div>{/if}
  <small>Only checked license IDs qualify. Review the original model terms for your use, including any attribution or distribution requirements.</small>
</div>

<style>
  .options{display:grid;gap:12px;margin:12px 0}
  .choices{display:grid;grid-template-columns:repeat(auto-fit,minmax(min(100%,174px),1fr));gap:7px}
  .choices label{margin:0;align-items:center;gap:10px;border:1px solid var(--border);border-radius:9px;padding:11px 12px;cursor:pointer}
  .choices label.active{background:color-mix(in srgb,var(--mint) 7%,transparent);border-color:color-mix(in srgb,var(--mint) 32%,var(--border))}
  .choices span{display:grid;gap:2px;font-weight:550}
  .choices small{font-size:11px}
  .row{flex-wrap:wrap}
</style>
