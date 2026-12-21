<script lang="ts">
  let {argv,expected,cue}:{argv:string[];expected?:string;cue?:string}=$props();
  // Keep shell scripts on their original lines. Other commands receive
  // distinct arguments, so quote anything with embedded spacing or escapes.
  let script=$derived(argv.length===3&&/^(?:\/(?:usr\/)?bin\/)?(?:sh|bash)$/.test(argv[0])&&/^-[a-z]*c$/.test(argv[1]));
  function visible(s:string) {
    return s.replace(/[\u0000-\u0008\u000b-\u001f\u007f-\u009f\u061c\u200b-\u200f\u202a-\u202e\u2066-\u2069\ufeff]/gu,
      c=>'\\u'+c.charCodeAt(0).toString(16).padStart(4,'0'));
  }
  let text=$derived(script?argv[0]+' '+argv[1]+'\n'+visible(argv[2]):
    argv.map(arg=>/^[a-zA-Z0-9_./:@%=,+-]+$/.test(arg)?arg:visible(JSON.stringify(arg))).join(' '));
</script>

<pre class="guest-command" dir="ltr">{text}</pre>
{#if expected!==undefined}
  <small>Required standard output</small>
  <pre class="guest-command" dir="ltr">{visible(expected)}</pre>
{/if}

{#if cue!==undefined}
  <small>Capture the guest display after this line appears on standard output</small>
  <pre class="guest-command" dir="ltr">{visible(cue)}</pre>
{/if}

<style>
  .guest-command {white-space:pre-wrap;overflow-wrap:anywhere;tab-size:4;max-height:17em;margin-top:8px;line-height:1.65}
</style>
