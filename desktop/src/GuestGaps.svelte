<script lang="ts">
  import { SlidersHorizontal } from '@lucide/svelte';
  import type { GuestGap } from './client';
  let {gaps,edit,issue}: {gaps:GuestGap[];edit?:()=>void;issue?:string|null}=$props();
  let tools=$derived(gaps.filter(g=>g.kind==='toolchain'));
  let limits=$derived(gaps.filter(g=>g.kind==='limit'));
</script>
{#if gaps.length||issue}
  <div class="shortfalls" aria-label="Guest requirements">
    {#if issue}
      <strong>{issue}</strong>
    {:else}
      <strong>Implementation, checks and reviews need a compatible guest</strong>
    {/if}
    {#each gaps.filter(g=>g.kind==='architecture') as gap}
      <p>{gap.detail}</p>
    {/each}
    {#if limits.length}
      <ul>{#each limits as gap}<li>{gap.detail}</li>{/each}</ul>
    {/if}
    {#if edit&&(limits.length||issue)}<button type="button" onclick={edit}><SlidersHorizontal size={14}/>Review guest limits</button>{/if}
    {#if tools.length}
      <details open={tools.length<=3}>
        <summary>Guest tools to install or update · {tools.length}</summary>
        <ul>{#each tools as gap}<li>{gap.detail}</li>{/each}</ul>
      </details>
    {/if}
    {#if issue}
      <small>Synchronization and discussion can continue. This computer waits for an isolated guest before running project work.</small>
    {:else}
      <small>This computer can still plan, classify and assist. A compatible peer can handle the rest.</small>
    {/if}
  </div>
{/if}

<style>
  .shortfalls{border-left:2px solid var(--amber,#e4af56);padding:2px 0 2px 12px;display:grid;gap:9px;overflow-wrap:anywhere;font-size:13px}
  .shortfalls strong{color:var(--amber,#e4af56)}
  .shortfalls p,.shortfalls ul{margin:0}
  .shortfalls ul{padding-left:17px;display:grid;gap:5px;line-height:1.5}
  .shortfalls button{justify-self:start;white-space:normal}
  .shortfalls details{padding:0;border:0}
  .shortfalls summary{cursor:pointer}
  .shortfalls details[open] ul{margin-top:10px}
</style>
