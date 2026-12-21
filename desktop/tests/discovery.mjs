// Standalone webview tests. The daemon supplies real recommendations for a
// disposable project. A fixture handles consent and reports without allowing
// any download, guest, model, contributor permission or external connection.
import assert from 'node:assert/strict';

export function discoveryFixture(rpc){
  let project,initialRevision,prepared=false,policy=null,revision=0,records=false;
  const writes=[];
  const hash='c'.repeat(64), license='Apache-2.0',model='sample-weight';
  const term={repository:'Qwen/Example-GGUF',revision:'b'.repeat(40),license,
    file:'LICENSE',text:'<script>quarantined notice</script>',sha256:'f'.repeat(64),bases:['Qwen/Example']};
  const pin={repository:term.repository,revision:term.revision,file:'sample-Q4.gguf',bytes:123*1048576,
    sha256:hash,manifest_sha256:'a'.repeat(64),license};
  const score={correct:6,unsafe_approval:false,peak_mib:888,millis:1240};
  const report='e'.repeat(64),suite='f'.repeat(64);
  let decision=null,owner;
  let heldModel;
  const expected=()=>revision?revision.toString(16).padStart(64,'0'):initialRevision;
  async function respond(request){
    if(request.op==='change_trial'){
      assert.equal(request.project,project);
      assert.deepEqual(request.change,{action:'request',object:report,evaluators:[owner],previous:null});
      decision={event:'d'.repeat(64),evaluators:[owner]};
      return {event:decision.event};
    }
    if(request.op==='set_model_trials'){
      assert.equal(request.project,project);
      assert.equal(request.expected,expected());
      assert(prepared);
      writes.push(request);
      policy=request.policy;
      revision++;
      records=true;
      return {policy};
    }
    if(request.op==='trial_terms'){
      assert.equal(request.model,model);
      return {file:pin.file,sha256:hash,bytes:pin.bytes,chain:[term,{...term,repository:'Qwen/Example',bases:[]}]};
    }
    assert(!['setup_local','setup_team','contribute','setup_provider','import_ollama'].includes(request.op));
    const data=await rpc(request);
    if(heldModel&&request.op==='status'&&data.view?.project===project){
      data.local_team.held={[heldModel]:'Unsafe approval reported. Automatic recommendations are suspended.'};
      data.local_team.picks=data.local_team.picks.filter(p=>p.model!==heldModel);
    }
    if(request.op!=='status'||!data.view||data.view.project!==project||!prepared)return data;
    const t=data.model_trials;
    t.expected=expected();
    t.problem=null;
    t.blocked=policy?'Contributions paused':null;
    t.policy=policy;
    if(records){
      const at=data.time-60;
      const node='d'.repeat(64);
      owner=data.device.id;
      const conditions={arch:'aarch64',threads:2,runtime:'mistralrs-cpu',model_arch:'qwen2',context:4096,
        tensor_kinds:[1,12],ram_mib:1800,licenses:[[term.repository,term.revision,license,term.sha256]]};
      const key={weights:hash,manifest:pin.manifest_sha256,skill:'geometry',suite};
      t.reports=[{node,at,suite,project,pin,score:{...score,cases:Array(6).fill('pass')},skill:'geometry',incumbent:3,
        conditions,object:report,panel:hash,legacy:false,order:1}];
      t.panels=[{id:hash,key,reports:[report],count:1,median_percent:100,panel:decision,
        missing:decision?[{device:owner,online:true,eligible:true}]:[],suspended:false,warnings:[],withdrawals:[],
        pending:false,reason:'The comparison needs more free memory after the local reserve.',free_mib:975,needed_mib:1800,eligible_for_comparison:false}];
      t.panel_count=1;
      if(decision){
        const id='b'.repeat(64),peer='a'.repeat(64);
        const rows=Array.from({length:4},(_,i)=>({...t.reports[0],panel:id,node:i===3?peer:String(i).repeat(64),object:String(i+4).repeat(64),
          skill:'review',score:{...score,correct:i===3?5:6,unsafe_approval:i===3,cases:[i===3?'unsafe_approval':'pass',...Array(5).fill('pass')]}}));
        t.panels.unshift({...t.panels[0],id,key:{...key,skill:'review'},panel:null,count:4,missing:[],reports:rows.map(r=>r.object),
          warnings:[{object:rows[3].object,device:peer,withdrawal:null,resolution:null}],suspended:true,reason:'Unsafe approval reported.'});
        t.panel_count=2;
        t.reports.push(...rows);
      }
      t.history={kept:[model],message:'A new model passed the local comparison.',skipped:['An example license could not be verified.'],
        next_scan:data.time+3600,next_explore:data.time+90000,reserved_bytes:pin.bytes,tested:1,
        recent:[{at,skill:'geometry',source:term.repository,file:pin.file,sha256:hash,licenses:[[term.repository,term.revision,license]],score,incumbent:3,retained:true}]};
    }
    return data;
  }

  async function check({page,click,dialog,save,button,field,navigate,capture,fit}){
    await click('Create project');
    await dialog().getByText('Try the coding example',{exact:true}).click();
    await save('Create example');
    await page.getByText('Boarding rule exercise',{exact:true}).waitFor();
    project=(await rpc({op:'status'})).projects.find(p=>p.name==='Valley Express').id;
    const state=()=>rpc({op:'status',project});
    const before=await state();
    initialRevision=before.model_trials.expected;
    assert.equal(before.model_trials.policy,null);
    assert(before.model_trials.problem);
    assert(before.local_team.picks.length>0);
    await navigate('Resources');
    await click('Local model discovery');
    await dialog().getByText(before.model_trials.problem,{exact:true}).waitFor();
    await dialog().getByRole('button',{name:'Find models for my team'}).click();
    await dialog().getByText('Recommended here').waitFor();
    assert(await button('Local team').evaluate(b=>b.classList.contains('selected')));
    assert.equal(await dialog().getByText(/memory floor · /).count(),before.local_team.picks.length);
    assert(!(await dialog().getByLabel(/Review ongoing model discovery/).isChecked()));
    await capture('local-recommendation');
    // A peer report arrives after the picker has frozen its selection.
    // Never replace the approved list silently or submit the stale team.
    heldModel=before.local_team.picks[0].model;
    await dialog().getByText(/Recommendations on hold/).waitFor();
    await dialog().getByText(/Unsafe approval reported/).waitFor();
    assert(await button('Enable local team').isDisabled());
    assert.equal(await dialog().getByText(/memory floor · /).count(),before.local_team.picks.length);
    await click('One model');
    await dialog().getByRole('combobox',{name:'Local model'}).selectOption(heldModel);
    await dialog().getByText(/before choosing these weights manually/).waitFor();
    heldModel=undefined;
    await save('Cancel');
    prepared=true;
    await page.setViewportSize({width:1040,height:710});
    await click('Local model discovery');
    await dialog().getByLabel('Public Hugging Face publishers').waitFor();
    assert(!(await dialog().getByLabel(/Share signed trial reports/).isChecked()));
    assert(!(await dialog().getByLabel(/Automatically connect better/).isChecked()));
    assert(await dialog().getByLabel(/Occasionally sample/).isChecked());
    await field('Public Hugging Face publishers','http://untrusted.invalid');
    assert(await button('Enable local trials').isDisabled());
    await field('Public Hugging Face publishers','Qwen, Example, Qwen');
    await field('Total MiB','1024');
    assert(await button('Enable local trials').isDisabled());
    await field('MiB per file','768');
    await field('New models','3');
    await dialog().getByLabel(/Share signed trial reports/).check();
    await dialog().getByLabel(/Automatically connect better/).check();
    await capture('discovery-preferences');
    await save('Enable local trials');
    assert.deepEqual(writes[0].policy,{publishers:['Qwen','Example'],budget_mib:1024,max_file_mib:768,
      keep:3,explore:true,auto_connect:true,share_reports:true,try_reports:true});
    await click('1 project report');
    await dialog().getByText('3D geometry').waitFor();
    await dialog().getByText('Model and test details').click();
    await dialog().getByText('SHA-256 '+hash,{exact:true}).waitFor();
    await dialog().getByText('mistralrs-cpu · aarch64 · 2 threads').waitFor();
    await dialog().getByText(/needs more free memory/).waitFor();
    await dialog().getByText('Model and test details').click();
    await click('Request comparisons');
    assert(await button('Sign request').isDisabled());
    await dialog().getByLabel(/This computer · /).check();
    await click('Sign request');
    await dialog().getByText('Recommendations suspended',{exact:true}).waitFor();
    await dialog().getByText('This computer · Awaiting result',{exact:true}).waitFor();
    assert.equal(await dialog().getByText('100% median',{exact:true}).count(),2);
    assert.equal(await dialog().getByText('1 unsafe approval',{exact:true}).count(),1);
    assert(await dialog().evaluate(el=>el.scrollWidth<=el.clientWidth+1));
    await dialog().getByText('Recommendations suspended',{exact:true}).scrollIntoViewIfNeeded();
    await capture('discovery-reports');
    await click('On this device · 1');
    await click('View license history');
    await dialog().getByText('Qwen/Example · '+license,{exact:true}).click();
    assert.equal(await dialog().locator('pre:visible').textContent(),term.text);
    assert.equal(await dialog().locator('pre script').count(),0);
    assert(await dialog().evaluate(el=>el.scrollWidth<=el.clientWidth+1));
    await capture('discovery-terms');
    await click('Preferences');
    assert.equal(await dialog().getByLabel('Total MiB').inputValue(),'1024');
    await save('Turn off trials');
    assert.equal(writes.length,2);
    assert.equal(writes[1].policy,null);
    await fit();
    await navigate('Intelligence');
    await click('Model reports');
    await dialog().getByText('3D geometry').waitFor();
    await save('Close');
    const after=await state();
    assert(!after.contribution.enabled && after.bindings.length===0 && !after.model_trials.policy);
    assert.equal(after.model_trials.history.reserved_bytes,0);
    console.log('Verified project-aware recommendations, consent, caps, private terms, signed report display and withdrawal');
  }
  return {check,respond};
}
