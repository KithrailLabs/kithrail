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
  const report='e'.repeat(64),suite='f'.repeat(64),geometryHash='9'.repeat(64);
  let comparison='memory';
  let decision=null,owner;
  let heldModel,graphicsHold=false,limitedTeam=false,freeMore=96;
  let study=null,exports=0;
  let lastTest=null,testRevision=0,requirePass=false,requireCode=false;
  const testExpected=()=>String(100+testRevision).padStart(64,'0');
  async function studyAction(args){
    assert.equal(args.project,project);
    const challenge='e'.repeat(64);
    switch(args.action){
      case 'status':return study??{state:'none'};
      case 'authorize':
        assert.deepEqual(Object.keys(args).sort(),['action','mode','objective','project']);
        assert.equal(args.mode,'volunteer');
        assert(args.objective);
        study={state:'waiting',project,mode:args.mode,objective:args.objective,
          challenge,max_download:0,expires_at:Math.floor(Date.now()/1000)+600,
          key:{weights:hash,manifest:pin.manifest_sha256,suite,skill:'review'},
          reason:'Waiting for inactivity'};
        return {approved:true};
      case 'export':
        assert.deepEqual(args,{action:'export',project,challenge,acknowledge_private:true});
        assert.equal(study.state,'ready');
        exports++;
        return {saved:true};
      case 'cancel':
        assert.deepEqual(args,{action:'cancel',project,challenge});
        study=null;
        return {cancelled:true};
      default:throw Error('Unrecognized study action');
    }
  }
  const expected=()=>revision?revision.toString(16).padStart(64,'0'):initialRevision;
  async function respond(request){
    if(request.op==='retest_local'){
      assert.equal(request.project,project);
      assert.equal(request.expected,testExpected());
      if(request.test.action==='require_both_review_tests'){
        assert.deepEqual(request.test,{action:'require_both_review_tests'});
        assert(!requireCode);
        requirePass=true;
        requireCode=true;
      }else if(request.test.action==='require_review_test'){
        assert.deepEqual(request.test,{action:'require_review_test',required:requireCode||!requirePass});
        requirePass=request.test.required;
        requireCode=false;
      }else if(request.test.action==='queue'){
        assert.deepEqual(request.test,{action:'queue',binding:'cached',skill:'review'});
        assert.equal(lastTest,null);
        const requested=Math.floor(Date.now()/1000);
        lastTest={binding:'cached',model,weights:hash,skill:'review',stage:'pending',
          message:'Queued for one idle test',requested,updated:requested,expires:requested+86400,score:null};
      }else{
        assert.deepEqual(request.test,{action:'cancel'});
        assert.equal(lastTest.stage,'pending');
        lastTest.stage='stopped';
        lastTest.message='Cancelled by the owner';
      }
      testRevision++;
      return {last:lastTest};
    }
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
    if(limitedTeam&&request.op==='status'&&data.view?.project===project){
      const team=data.local_team;
      team.picks=team.picks.slice(0,1);
      team.download_bytes=team.picks[0].bytes;
      team.reviewers=1;
      team.peers=1;
      team.review_gap={missing:1,extra_disk_mib:87};
      const need=team.picks[0].ram_mib;
      const reserved=data.resource_limits.guest.memory_mib+data.contribution.min_free_mib;
      team.available_memory_mib=need-freeMore;
      team.extra_memory_mib=freeMore||null;
      data.health.free_mib=reserved+team.available_memory_mib;
      data.guest_gaps=[];
      data.view.spec.architecture=data.health.arch;
      data.model_trials.problem='Check available storage before the next download.';
    }
    if(heldModel&&request.op==='status'&&data.view?.project===project){
      data.local_team.held={[heldModel]:'Unsafe approval reported. Automatic recommendations are suspended.'};
      data.local_team.picks=data.local_team.picks.filter(p=>p.model!==heldModel);
    }
    if(request.op!=='status'||!data.view||data.view.project!==project||!prepared)return data;
    if(graphicsHold){
      data.bindings.push({id:'local-probe',agent:'local-probe',registered:true,provider:'local',
        model,projects:[project],skills:[],gpu:true,benchmark:null,disabled:false,account:null,
        accelerator_hold:'Waiting for GPU readings from all adapters'});
      data.health.gpu_incomplete=true;
    }
    const t=data.model_trials;
    if(requirePass){
      const coverage=data.projects.find(p=>p.id===project).coverage;
      coverage.enrolled=true;
      coverage.review_test_needed=1;
    }
    t.retest={expected:testExpected(),mode:'manual',idle_seconds:600,blocked:null,waiting_for:'Waiting for ten idle minutes',
      require_review_test:requirePass,require_code_review:requireCode,
      busy:false,last:lastTest,models:[{binding:'cached',model,weights:hash,threads:2,license,held:true,
        review_granted:true,implementation_granted:true,review_permitted:!requirePass,
        review:{qualified:false,reason:'A private test found an unsafe approval.',
          next:'Queue a private review test on this computer.',checked_at:null},
        scores:{review:{...score,correct:5,unsafe_approval:true,cases:['unsafe_approval','pass','pass','pass','pass','pass']}}}]};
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
      const key={weights:geometryHash,manifest:pin.manifest_sha256,skill:'geometry',suite};
      t.reports=[{node,at,suite,project,pin:{...pin,sha256:geometryHash},score:{...score,cases:Array(6).fill('pass')},skill:'geometry',incumbent:3,
        conditions,object:report,panel:hash,legacy:false,order:1}];
      t.panels=[{id:hash,key,reports:[report],count:1,median_percent:100,panel:decision,
        missing:decision?[{device:owner,online:true,eligible:true}]:[],suspended:false,warnings:[],withdrawals:[],
        pending:false,reason:comparison==='memory'?'The comparison needs more free memory after the local reserve.':
          comparison==='known'?'Automatic discovery skips weights already in this computer’s catalog or imports. Eligible connected models can be tested privately.':null,
        free_mib:comparison==='memory'?975:4096,needed_mib:1800,eligible_for_comparison:comparison==='ready'}];
      t.panel_count=1;
      if(decision){
        const id='b'.repeat(64),peer='a'.repeat(64);
        const rows=Array.from({length:4},(_,i)=>({...t.reports[0],pin,panel:id,node:i===3?peer:String(i).repeat(64),object:String(i+4).repeat(64),
          skill:'review',score:{...score,correct:i===3?5:6,unsafe_approval:i===3,cases:[i===3?'unsafe_approval':'pass',...Array(5).fill('pass')]}}));
        t.panels.unshift({...t.panels[0],id,key:{...key,weights:hash,skill:'review'},panel:null,count:4,missing:[],reports:rows.map(r=>r.object),
          warnings:[{object:rows[3].object,device:peer,withdrawal:null,resolution:null}],suspended:true,eligible_for_comparison:false,reason:'Unsafe approval reported.'});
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
    await save('Cancel');
    // Older dashboards could retain an optimistic catalog card after a
    // private warning removed its model from the automatic team.
    await navigate('Intelligence');
    const gaps=page.getByRole('region',{name:'Capability gaps'});
    await gaps.getByText(/1 model is on hold for automatic selection/).waitFor();
    assert.equal(await gaps.getByText(heldModel,{exact:true}).count(),0);
    heldModel=undefined;
    // A partial team may still help. Identify the review gap before consent,
    // explain the additional space and leave the download unchecked.
    limitedTeam=true;
    await navigate('Resources');
    await click('Local model discovery');
    await dialog().getByText('Check available storage before the next download.',{exact:true}).waitFor();
    await dialog().getByRole('button',{name:'Find models for my team'}).click();
    await dialog().getByText('One more reviewer needed',{exact:true}).waitFor();
    await dialog().getByText(/free at least 87 MiB before downloading/).waitFor();
    await dialog().getByText(/96 MiB more free RAM/).waitFor();
    assert.equal(await dialog().getByText(/memory floor · /).count(),1);
    const download=dialog().getByRole('checkbox',{name:/Download .*weights/});
    if(await download.count())assert(!(await download.isChecked()));
    freeMore=0;
    await dialog().getByText('The largest model may need to wait',{exact:true}).waitFor({state:'hidden'});
    await dialog().getByText('One more reviewer needed',{exact:true}).waitFor();
    assert.equal(await dialog().getByText(/memory floor · /).count(),1);
    if(await download.count())assert(!(await download.isChecked()));
    await save('Cancel');
    limitedTeam=false;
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
    await dialog().getByText('SHA-256 '+geometryHash,{exact:true}).waitFor();
    await dialog().getByText('mistralrs-cpu · aarch64 · 2 threads').waitFor();
    await dialog().getByText(/needs more free memory/).waitFor();
    await dialog().getByText('Model and test details').click();
    // Allow two five-second status polls. Memory recovers, then another
    // project imports the same bytes while the panel remains open.
    comparison='ready';
    await dialog().getByText(/Eligible for automatic discovery/).waitFor({timeout:12000});
    comparison='known';
    await dialog().getByText(/Automatic discovery skips weights/).waitFor({timeout:12000});
    assert.equal(await dialog().getByText(/Eligible for automatic discovery/).count(),0);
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
    await click('Private test');
    await dialog().getByText(/idle for 600 seconds/).waitFor();
    await dialog().getByText('Latest on this computer · 5/6').waitFor();
    await dialog().getByText(/A fresh review test needs five/).waitFor();
    await dialog().getByText('Implementation granted · Review grant permitted').waitFor();
    await click('Require a passing review test');
    await click('Cancel change');
    assert.equal(testRevision,0);
    await click('Require a passing review test');
    await click('Apply review rule');
    await dialog().getByText('Implementation granted · Review held').waitFor();
    await dialog().getByText(/No local reviewer passes/).waitFor();
    assert(requirePass);
    await click('Require both review tests');
    await dialog().getByText(/including a clear rejection of all four defects/).waitFor();
    await click('Cancel change');
    assert(!requireCode);
    await click('Require both review tests');
    await click('Apply review rule');
    await dialog().getByText('Both tests required',{exact:true}).waitFor();
    await dialog().getByText('Implementation granted · Review held').waitFor();
    assert(requireCode&&requirePass);
    assert.equal(lastTest,null);
    assert(await dialog().evaluate(el=>el.scrollWidth<=el.clientWidth+1));
    await click('Require the private test only');
    await dialog().getByText(/exercise will only affect ranking/).waitFor();
    await click('Apply review rule');
    await dialog().getByText('Passing test required',{exact:true}).waitFor();
    assert(!requireCode&&requirePass);
    await save('Close');
    await navigate('Organization');
    await page.getByText('Local team coverage',{exact:true}).click();
    await page.getByText(/1 local reviewer needs a passing private test/).waitFor();
    await click('Review tests');
    await dialog().getByText('Implementation granted · Review held').waitFor();
    await click('Use existing review grants');
    await dialog().getByText(/Existing review grants can run/).waitFor();
    await click('Apply review rule');
    await dialog().getByText('Implementation granted · Review grant permitted').waitFor();
    assert(!requirePass);
    await click('Review private test');
    await dialog().getByText(/separate from automatic tests/).waitFor();
    await click('Queue private test');
    await dialog().getByText('Queued for one idle test').waitFor();
    await dialog().getByText('Waiting for ten idle minutes',{exact:true}).waitFor();
    assert(await dialog().evaluate(el=>el.scrollWidth<=el.clientWidth+1));
    await capture('private-local-test');
    await click('Cancel private test');
    await dialog().getByText('Cancelled by the owner').waitFor();
    assert.equal(testRevision,6);
    await click('Study');
    await dialog().getByLabel('Study objective').selectOption({index:1});
    assert(await button('Review study files…').isDisabled());
    assert(await dialog().getByLabel('Use my registered test device').isDisabled());
    await dialog().getByLabel('Volunteer without KITH').check();
    await click('Review study files…');
    await dialog().getByText('Waiting for inactivity',{exact:true}).waitFor();
    assert.equal(await button('Save private measurement…').count(),0);
    study.state='ready';
    study.reason=null;
    study.object='7'.repeat(64);
    await click('Refresh study');
    await dialog().getByText('Ready to export',{exact:true}).waitFor();
    await dialog().getByText(/The trial approved an unsafe change/).waitFor();
    assert(await button('Save private measurement…').isDisabled());
    await dialog().getByLabel(/I approve saving the private operator roster/).check();
    await capture('study-confirmation');
    await click('Save private measurement…');
    await dialog().getByText('Signed measurement saved privately.').waitFor();
    assert.equal(exports,1);
    assert(await button('Save private measurement…').isDisabled());
    await click('Close study');
    await click('Keep study');
    assert(study);
    await click('Close study');
    await click('Confirm closure');
    await dialog().getByLabel('Study objective').waitFor();
    assert.equal(study,null);
    assert(await dialog().evaluate(el=>el.scrollWidth<=el.clientWidth+1));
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
    graphicsHold=true;
    await navigate('Intelligence');
    await page.getByText(/Waiting for GPU readings from all adapters/).waitFor();
    assert(await button('Run benchmark').isDisabled());
    await navigate('Resources');
    await page.getByText('Incomplete reading',{exact:true}).waitFor();
    graphicsHold=false;
    await navigate('Intelligence');
    await click('Model reports');
    await dialog().getByText('3D geometry').waitFor();
    await save('Close');
    const after=await state();
    assert(!after.contribution.enabled && after.bindings.length===0 && !after.model_trials.policy);
    assert.equal(after.model_trials.history.reserved_bytes,0);
    console.log('Verified project-aware recommendations, consent, caps, private terms, signed report display and withdrawal');
  }
  return {check,respond,studyAction};
}
