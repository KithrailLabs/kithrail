<script lang="ts">
  import type { BenchmarkConditions } from './client';
  let {conditions: sample}: {conditions: BenchmarkConditions} = $props();
  let system=$derived(sample.system==='macos' ? 'macOS' : sample.system==='linux' ? 'Linux' : sample.system);
  let architecture=$derived(sample.architecture==='aarch64' ? 'ARM64' : sample.architecture==='x86_64' ? 'x86-64' : sample.architecture);
</script>

<details class="conditions">
  <summary>Test conditions</summary>
  <small>{system} {architecture} · {sample.gpu?'GPU requested':'CPU'} · {sample.threads} {sample.threads===1?'thread':'threads'}</small>
  <small>{sample.max_tokens} output tokens per question · {sample.license}</small>
  <div>Weights SHA-256<code>{sample.weights_sha256}</code></div>
  {#each sample.license_sha256 as hash}
    <div>License SHA-256<code>{hash}</code></div>
  {/each}
  {#if sample.formatter}<div>Prompt format digest<code>{sample.formatter}</code></div>{/if}
  <div>Test suite digest<code>{sample.suite}</code></div>
</details>

<style>
  .conditions {min-width:0;overflow-wrap:anywhere}
  summary {font-size:13px;cursor:pointer;padding:6px 0}
  small {display:block}
  div {font-size:12px;margin:8px 0}
  code {display:block;max-width:32ch;font-size:11px;line-height:1.5;white-space:normal;user-select:all;overflow-wrap:anywhere}
</style>
