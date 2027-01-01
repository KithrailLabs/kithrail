// Sign policy changes only in the disposable offline daemon. Simulate
// native consent, key storage and GitHub reads without any real key or grant.
import assert from 'node:assert/strict';

export function publicationFixture(rpc){
  let project;
  let cancelled=false;
  let lastAction;
  let installations=0;
  const approval='e'.repeat(64);
  const native=async({change})=>{
    const {action,state}=change;
    assert.equal(change.project,project);
    const current=await rpc({op:'publisher',project});
    assert.equal(state,current.state);
    assert(current.designated_here&&!current.local);
    lastAction=action;
    if(cancelled){cancelled=false;return null;}
    if(action.operation==='mode'||action.operation==='policy'){
      await rpc(action.operation==='mode'?
        {op:'publication_mode',project,state,enabled:action.enabled}:
        {op:'authority',project,state,enabled:action.enabled,publisher:current.node});
      return {changed:true};
    }
    if(action.operation==='enable'){
      assert.deepEqual(action,{operation:'enable',approval});
      assert(current.policy_enabled&&current.project_enabled&&current.enrolled);
      installations++;
      return {installed:true};
    }
    assert.equal(action.app_id,1234);
    assert.equal(action.installation_id,5678);
    if(action.operation==='key'){
      assert.deepEqual(Object.keys(action).sort(),['app_id','installation_id','operation']);
      return {created:true};
    }
    assert.equal(action.operation,'inspect');
    assert.equal(action.hours,24);
    const eligible=current.policy_enabled&&current.project_enabled&&current.enrolled;
    const repo=current.branches[0];
    const revisions={[repo.name]:repo.revision};
    return {verified:true,eligible,approval:eligible?approval:null,revisions,remote_revisions:revisions,
      scope:{app_id:1234,installation_id:5678,project,node:current.node,expires:Math.floor(Date.now()/1000)+86400,
        repositories:{[repo.name]:{remote:repo.remote,branch:repo.branch,visibility:'public',
          checks:{'Rust / required tests':321},repository_id:109}}}};
  };
  const check=async(id,{page,button,click,fit,capture})=>{
    project=id;
    const status=()=>rpc({op:'status',project});
    const initial=await status();
    assert(initial.publication.enrolled&&!initial.publication.local&&!initial.publication.project_enabled);
    await page.getByText('Publication settings',{exact:true}).click();
    await page.getByLabel('GitHub App ID').fill('1234');
    const install=page.getByLabel('Installation ID',{exact:true});
    await install.fill('9007199254740993');
    assert(await button('Inspect GitHub read-only').isDisabled());
    await install.fill('5678');
    await click('Add GitHub App key');
    await page.getByText('Key stored on this computer.').waitFor();
    await click('Inspect GitHub read-only');
    await page.getByText('Rust / required tests',{exact:true}).waitFor();
    assert.equal(await button('Review automatic merges').count(),0);
    await page.getByText(/Inspection completed without enabling publication/).waitFor();
    cancelled=true;
    await click('Prepare project for publication');
    await page.getByText('Verified GitHub targets',{exact:true}).waitFor({state:'hidden'});
    assert(!(await status()).view.spec.publish);
    await click('Prepare project for publication');
    await button('Review project access').waitFor();
    assert.deepEqual(lastAction,{operation:'mode',enabled:true});
    const changed=await status();
    assert.deepEqual(changed.view.spec,{...initial.view.spec,publish:true});
    assert(!changed.enrolled&&!changed.policy.allow_publish&&!changed.publication.local);
    await assert.rejects(rpc({op:'authority',project,publisher:changed.device.id,
      state:initial.publication.state,enabled:true}),/inspect.*again/i);
    // Re-approve just the same pinned paths under the new spec. The test
    // daemon has no VM or model, and stays paused for this whole scenario.
    const settings=await rpc({op:'settings'});
    settings.projects[project].spec=changed.view.spec;
    await rpc({op:'configure',settings});
    await click('Review publisher policy');
    await button('Disable publisher policy').waitFor();
    assert((await status()).policy.allow_publish);
    await click('Inspect GitHub read-only');
    await button('Review automatic merges').waitFor();
    await fit();
    await capture('publisher');
    await page.getByLabel('Proposed grant in hours').fill('1');
    assert.equal(await button('Review automatic merges').count(),0);
    await page.getByLabel('Proposed grant in hours').fill('24');
    await click('Inspect GitHub read-only');
    await click('Review automatic merges');
    // Opening the native prompt hides the inspection before consent arrives.
    await page.getByRole('status').filter({hasText:'Local publication grant saved'}).waitFor();
    await button('Review automatic merges').waitFor({state:'hidden'});
    assert.equal(installations,1);
    assert.deepEqual(lastAction,{operation:'enable',approval});
    await click('Disable publisher policy');
    await button('Return to proposals only').waitFor();
    await click('Return to proposals only');
    await button('Prepare project for publication').waitFor();
    const end=await status();
    assert.deepEqual(end.view.spec,initial.view.spec);
    assert(!end.policy.allow_publish&&!end.publication.local&&!end.contribution.enabled&&!end.jobs.length);
    console.log('Revised publication mode, rejected stale authority, reviewed exact targets and restored proposals. GitHub and native dialogs simulated.');
  };
  return {native,check};
}
