// Real disposable project with a fixture for native prompts and permits.
// No execution grant, wallet or scheduler key is created.
import assert from 'node:assert/strict';

export function farmingFixture(rpc){
  let project;
  const first='b'.repeat(64), second='c'.repeat(64), id='d'.repeat(64);
  const changed='e'.repeat(64);
  const worker='f'.repeat(64);
  let localGrants=null;
  let objective, goalRevision=2, planned=false, paused=false, plans=0;
  let stale=true, disconnected=false, excluded=false;
  const issued=Math.floor(Date.now()/1000);
  let stops=0, reviews=0, pins=0, revocations=0, placements=0, revision;
  let creations=0;
  const newTitle='Describe the boarding checks to a new maintainer.';
  const status={active:[],grants:[],holds:[]};
  function prepare(data){
    if(project)return;
    project=data.view.project;
    [objective]=Object.keys(data.view.objectives);
    assert(objective);
    revision=data.spec_hash;
    status.grants=[{project,mode:'funded',signer:'a'.repeat(64),expires_at:issued+3600}];
    status.holds=[{project,objective,mode:'funded',expected:null}];
    status.active=[{project,objective,mode:'funded',id,agent:'f'.repeat(64),kind:'implement',expires_at:issued+120}];
  }
  async function respond(request){
    if(disconnected&&request.op==='status')throw Error('Temporary dashboard disconnection');
    if(request.op==='farm'){
      if(request.request.action==='revoke'){
        assert.deepEqual(request.request,{action:'revoke',project});
        assert.equal(revocations++,0);
        status.grants=[];
        return status;
      }
      assert.deepEqual(request.request,{action:'stop',id});
      assert.equal(stops++,0);
      status.active=[];
      status.holds[0].expected=first;
      return status;
    }
    const data=await rpc(request);
    if(request.op==='status'&&data.view){
      prepare(data);
      data.assigned=true;
      data.enrolled=!stale;
      if(excluded)data.project_focus.policy.projects={mode:'full',project:'another-project'};
      data.contribution.enabled=!revocations;
      data.view.paused=paused;
      Object.assign(data.view.objectives[objective],{revision:goalRevision,planned});
      data.farm=status;
      if(localGrants){
        // Display-only grant changes. Never issue a pairing or native permit.
        data.view.agents[worker]={node:data.device.id,provider:'local',model:'offline-fixture',
          family:'fixture',context:8192,profile:{name:'Fixture Worker'},capabilities:['review']};
        data.rewards={state:'paired',address:'0x'+'12'.repeat(20),chain_id:82778318700545,
          since:issued,assignments:2,local_grants:localGrants};
      }
    }
    return data;
  }
  async function create({selection}){
    const {expected, ...draft}=selection;
    assert.equal(expected,revision);
    assert(!stale&&!disconnected);
    assert.equal(draft.project,project);
    assert.equal(draft.mode,creations?'funded':'reward');
    assert.equal(draft.priority,'directed');
    assert.equal(draft.title,newTitle);
    assert.deepEqual(draft.goal,{persistent:true,expected:revision,target:null});
    assert(!draft.from_baseline&&!draft.approval&&!draft.action);
    const request={action:'create_held',draft};
    const preview=await rpc({op:'farm',request});
    assert(!preview.applied&&!preview.objective);
    assert.equal(preview.project_spec,revision);
    if(++creations===1)return false;
    const saved=await rpc({op:'farm',request:{...request,approval:preview.approval}});
    assert(saved.applied&&saved.objective);
    return true;
  }
  async function hold(args){
    // No scheduler, wallet, task plan or running worker is needed to
    // restrict future local work. The native dialog owns the approval.
    assert(!stale&&!disconnected,'A stale project must not open a new hold review');
    assert.equal(revocations,1);
    assert(paused&&!planned&&!status.active.length&&!status.holds.length&&!status.grants.length);
    assert.deepEqual(args,{selection:{project,objective,revision:goalRevision,expected:revision,
      mode:placements===0?'reward':'funded'}});
    if(++placements===1)return false;
    if(placements===2){
      goalRevision++;
      throw Error('Objective changed during review');
    }
    assert.equal(placements,3);
    status.holds=[{project,objective,mode:'funded',expected:changed}];
    return true;
  }
  async function plan(args){
    // The webview can select the stopped hold, but never the proposed
    // work, approval token, action, or text in the system prompt.
    assert.deepEqual(args,{hold:{project,objective,expected:plans===2?changed:first}});
    assert.equal(stops,1);
    assert.equal(reviews,0);
    assert.equal(status.active.length,0);
    assert(!planned&&!paused);
    if(++plans===1)return false;
    if(plans===2){
      // A revision and a replacement hold arrive during native review.
      status.holds[0].expected=changed;
      goalRevision++;
      paused=true;
      throw Error('The payment hold changed');
    }
    assert.equal(plans,3);
    planned=true;
    return true;
  }
  async function native(hold){
    assert.deepEqual(hold,{project,objective,expected:second});
    assert.equal(stops,1);
    if(++reviews===1)return false;
    assert.equal(reviews,2);
    status.holds=[];
    delete status.clock_hold;
    return true;
  }
  async function pin(selection){
    assert(!stale&&!disconnected&&(!selection.watch||!excluded),'Unexpected scheduler authorization');
    assert.deepEqual(selection,{project,expected:revision,mode:'volunteer',hours:4,watch:true});
    if(++pins===1)return false;
    assert.equal(pins,2);
    status.grants=[{project,mode:'volunteer',signer:'a'.repeat(64),expires_at:issued+14400,
      inbox:{folder:'farm-inbox-'+'d'.repeat(64),checked_at:issued,accepted:3,stopped:2,rejected:1}}];
    return true;
  }
  async function check({page,dialog,button,click,save,navigate,capture,fit}){
    await click('Create project');
    await dialog().getByText('Try the coding example',{exact:true}).click();
    await save('Create example');
    await page.getByText('Boarding rule exercise',{exact:true}).waitFor();
    await navigate('Control center');
    const createPlan=button('Create task plan…');
    await button('Stop permit').waitFor();
    // A revised project can retain an assignment but lose execution access.
    // Existing holds and stop actions remain visible throughout.
    const renew=button('Review access in Projects');
    await renew.waitFor();
    assert(await button('Stop permit').isEnabled());
    assert(await button('Revoke scheduler').isEnabled());
    assert.deepEqual([stops,revocations,plans,pins,placements],[0,0,0,0,0]);
    assert.equal(await createPlan.count(),0);
    stale=false;
    await click('Stop permit');
    await createPlan.waitFor();
    await page.getByText('Revision 2 needs a plan.',{exact:false}).waitFor();
    await fit();
    await createPlan.click();
    await page.getByText('Plan review cancelled.',{exact:true}).waitFor();
    assert.equal(plans,1);
    assert(!planned);
    await createPlan.click();
    await page.getByText('Check the latest tasks and payment hold before retrying.',{exact:false}).waitFor();
    await createPlan.waitFor({state:'hidden'});
    assert.equal(plans,2);
    assert(!planned&&paused);
    paused=false;
    await page.getByText('Revision 3 needs a plan.',{exact:false}).waitFor();
    await createPlan.click();
    await page.getByText('Plan shared. The local payment hold remains in place.',{exact:true}).waitFor();
    await createPlan.waitFor({state:'hidden'});
    assert.equal(plans,3);
    assert.deepEqual(status.holds,[{project,objective,mode:'funded',expected:changed}]);
    assert.equal(reviews,0);
    assert.equal(pins,0);
    await click('Review hold');
    await click('Keep on hold');
    assert.equal(reviews,0);
    await click('Review hold');
    const confirm=button('Review unpaid work…');
    await confirm.waitFor();
    // A newly stopped lease can arrive with the same project, objective
    // and mode while this owner is still reading the prior confirmation.
    status.holds[0].expected=second;
    status.grants=[];
    status.clock_hold='Check the system clock before authorizing farming again.';
    await page.getByText(status.clock_hold,{exact:true}).waitFor();
    await confirm.waitFor({state:'hidden'});
    assert.equal(reviews,0);
    await click('Review hold');
    await click('Review unpaid work…');
    await page.getByText('No change. The objective stays on hold.',{exact:true}).waitFor();
    assert.equal(reviews,1);
    assert.equal(status.holds.length,1);
    await click('Review hold');
    await confirm.waitFor();
    await fit();
    await capture('farm-review');
    await click('Review unpaid work…');
    await button('Set up scheduler').waitFor();
    assert.equal(reviews,2);
    await click('Set up scheduler');
    const terms=page.getByLabel('Work terms',{exact:true});
    assert.equal(await terms.inputValue(),'personal');
    const choose=button('Choose public scheduler file…');
    const checkOptions=async available=>{
      for(const mode of ['reward','funded']){
        assert.equal(await terms.locator('option[value="'+mode+'"]').isEnabled(),available);
      }
      for(const mode of ['personal','volunteer']){
        assert(await terms.locator('option[value="'+mode+'"]').isEnabled());
      }
    };
    await checkOptions(false);
    localGrants={project:'another-project',device:true,agents:[worker],scheduler:true};
    await page.getByText(/Waiting for this project’s local reward grants/).waitFor({timeout:15000});
    await checkOptions(false);
    const workerSelect=page.getByLabel('Local reward worker',{exact:true});
    assert.equal(await workerSelect.count(),0);
    localGrants={project,device:true,agents:[],scheduler:false};
    const deviceOnly=page.getByText('Device checks authorized · 0 agents authorized',{exact:true});
    await deviceOnly.waitFor({timeout:15000});
    await checkOptions(false);
    await click('Review local grants');
    assert(await workerSelect.evaluate(el=>document.activeElement===el));
    await workerSelect.selectOption('device');
    await button('End grant').waitFor();
    await workerSelect.selectOption(worker);
    await button('Authorize and save…').waitFor();
    assert.equal(await button('End grant').count(),0);
    localGrants={project,device:true,agents:[worker],scheduler:true};
    await button('End grant').waitFor({timeout:15000});
    await button('Authorize and save again…').waitFor();
    await checkOptions(true);
    await terms.selectOption('funded');
    assert(await choose.isEnabled());
    // Withdrawal during setup must never silently switch payment modes.
    localGrants={project,device:true,agents:[],scheduler:false};
    await deviceOnly.waitFor({timeout:15000});
    assert.equal(await terms.inputValue(),'funded');
    assert(await choose.isDisabled());
    assert.equal(await button('End grant').count(),0);
    await checkOptions(false);
    assert.equal(pins,0);
    await terms.selectOption('volunteer');
    assert(await choose.isEnabled());
    localGrants=null;
    await page.getByText(/Personal and volunteer work need no wallet/).waitFor({timeout:15000});
    const duration=page.getByLabel('Hours of access',{exact:true});
    for(const value of ['0','25','1.5','']){
      await duration.fill(value);
      assert(await choose.isDisabled());
    }
    await duration.fill('4');
    const watch=page.getByLabel('Run a private inbox in the background');
    assert(!await watch.isChecked());
    await watch.check();
    // A focus change rules out the watched inbox only. Do not silently
    // uncheck it or substitute a personal grant when the node reconnects.
    const focus=button('Review project focus');
    excluded=true;
    await focus.waitFor({timeout:15000});
    assert(await watch.isChecked());
    assert(await choose.isDisabled());
    await watch.uncheck();
    assert(await watch.isDisabled());
    assert(await choose.isEnabled());
    excluded=false;
    await focus.waitFor({state:'hidden',timeout:15000});
    await watch.check();
    disconnected=true;
    await page.getByText(/Reconnect to this computer to verify scheduler access/).waitFor({timeout:15000});
    await page.getByText('Reconnect to this computer before offering idle compute.',{exact:true}).waitFor();
    assert.equal(await choose.count(),0);
    assert(await button('Stop local').isEnabled());
    assert.equal(pins,0);
    disconnected=false;
    await click('Reconnect');
    await choose.waitFor();
    assert.equal(await terms.inputValue(),'volunteer');
    assert.equal(await duration.inputValue(),'4');
    assert(await watch.isChecked());
    await choose.click();
    await page.getByText('No change. No scheduler was pinned.',{exact:true}).waitFor();
    assert.equal(pins,1);
    await fit();
    await capture('farm-pin');
    await choose.click();
    await button('Revoke scheduler').waitFor();
    assert.equal(pins,2);
    await page.getByText('3 accepted · 2 stopped · 1 rejected',{exact:false}).waitFor();
    await page.getByText('kithraild farm inbox --project '+project,{exact:true}).waitFor();
    await fit();
    await click('Revoke scheduler');
    await button('Set up scheduler').waitFor();
    assert.equal(revocations,1);
    planned=false;
    paused=true;
    goalRevision++;
    await click('Hold an objective');
    const chooseHold=page.getByLabel('Objective to hold',{exact:true});
    const payment=page.getByLabel('Required permit',{exact:true});
    const review=button('Review local hold…');
    assert(await review.isDisabled());
    await chooseHold.selectOption(objective+'/'+goalRevision);
    assert(await review.isDisabled());
    await payment.selectOption('reward');
    stale=true;
    await renew.waitFor({timeout:15000});
    assert.equal(await review.count(),0);
    assert.equal(await button('Set up scheduler').count(),0);
    assert.equal(placements,0);
    stale=false;
    await review.waitFor({timeout:15000});
    assert.equal(await payment.inputValue(),'reward');
    assert.equal(await chooseHold.inputValue(),objective+'/'+goalRevision);
    await review.click();
    await page.getByText('Cancelled. No hold was placed.',{exact:true}).waitFor();
    assert.equal(placements,1);
    assert.equal(status.holds.length,0);
    await payment.selectOption('funded');
    await review.click();
    await page.getByText('Check the latest objective and local holds before continuing.',{exact:false}).waitFor();
    await chooseHold.locator('option[value="'+objective+'/'+goalRevision+'"]').waitFor({state:'attached'});
    assert(await review.isDisabled());
    assert.equal(status.holds.length,0);
    await chooseHold.selectOption(objective+'/'+goalRevision);
    await fit();
    await review.click();
    await page.getByText('Local hold placed. Check the objective before enabling work.',{exact:true}).waitFor();
    await button('Review hold').waitFor();
    assert.equal(await createPlan.count(),0);
    assert.deepEqual(status.holds,[{project,objective,mode:'funded',expected:changed}]);
    assert.equal(placements,3);
    assert.equal(pins,2);
    const original=await rpc({op:'status',project});
    assert(!original.accounts.length&&!original.bindings.length&&!original.contribution.enabled);
    assert(!original.view.objectives[objective].planned&&!original.jobs.length&&!original.model_usage.length);
    assert.deepEqual(original.farm.holds,[]);
    assert.equal(original.rewards.state,'disabled');
    await navigate('Organization');
    await click('New objective');
    const destination=dialog().getByLabel('Provider work on this computer');
    assert.equal(await destination.inputValue(),'');
    await dialog().getByLabel('Desired outcome').fill(newTitle);
    await destination.selectOption('reward');
    assert.equal(await button('Submit and add another').count(),0);
    assert.equal(await button('Submit objective').count(),0);
    const createHeld=button('Review and hold…');
    await createHeld.click();
    await destination.selectOption('funded');
    assert.equal(creations,1);
    const unchanged=await rpc({op:'status',project});
    assert.deepEqual(unchanged.farm.holds,[]);
    assert.deepEqual(unchanged.view.objectives,original.view.objectives);
    stale=true;
    const staleHold=dialog().getByText(/Your hold choice is still selected/);
    await staleHold.waitFor({timeout:15000});
    assert(await createHeld.isDisabled());
    assert.equal(await destination.inputValue(),'funded');
    stale=false;
    await staleHold.waitFor({state:'hidden',timeout:15000});
    await save('Review and hold…');
    assert.equal(creations,2);
    const committed=await rpc({op:'status',project});
    assert.equal(committed.farm.holds.length,1);
    const created=committed.farm.holds[0];
    assert.equal(created.mode,'funded');
    assert.equal(committed.view.objectives[created.objective].title,newTitle);
    assert(committed.view.goals[created.objective].persistent);
    assert(!committed.contribution.enabled&&!committed.farm.active.length&&!committed.jobs.length);
    assert.equal(committed.rewards.state,'disabled');
    console.log('Verified cancel, changed local access and atomic submission with a local payment hold.');
    console.log('Project-scoped grants, device checks and withdrawal during paid scheduler setup verified.');
    console.log('Verified local permit stop, stale confirmation, native cancel, unpaid resumption and public scheduler selection');
    console.log('Verified held planning, cancelled and stale previews, project pause and retained payment terms');
    console.log('Verified a local hold before any permit, cancelled confirmation and an intervening revision');
    console.log('Verified stale enrollment, lost connection and project focus changes preserve owner choices and stop controls');
  }
  return {respond,native,plan,pin,hold,create,check};
}
