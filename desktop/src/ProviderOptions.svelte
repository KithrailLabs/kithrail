<script module lang="ts">
  export const services=[['codex','Codex'],['claude','Claude API'],['cursor','Cursor']];
  export const hosted=(id:string)=>services.some(([value])=>value===id);
</script>

<script lang="ts">
  import {untrack} from 'svelte';
  let {selected=$bindable(),disabled=false,expanded=false,local=true}:{
    selected:string[];disabled?:boolean;expanded?:boolean;local?:boolean
  }=$props();
  let open=$state(untrack(()=>expanded));
</script>

<details bind:open>
  <summary>Provider permissions · {selected.length?selected.length+' external':local?'Local only':'None'}</summary>
  <p>Allow project members to send selected code, prompts and check results to these services. Each device still needs a connection, project access and a usage limit.</p>
  <div class="options">
    {#each services as [value,label]}
      <label class="check"><input type="checkbox" {value} bind:group={selected} {disabled}/>{label}</label>
    {/each}
  </div>
  <small>Checking a box does not connect an account, send data or authorize spending.</small>
</details>
<style>
  summary{cursor:pointer;color:var(--secondary);font-size:13px}
  p{margin:10px 0 8px}
  .options{display:flex;gap:6px 20px;flex-wrap:wrap;margin-bottom:8px}
</style>
