// Only the native dialog and the second computer are emulated. The
// encrypted local project and wallet-free onboarding run in kithraild.
// The signed transport has a separate two-daemon headless exercise.
import assert from 'node:assert/strict';

export function supervisionFixture(rpc){
  const other='1'.repeat(64),unrelated='2'.repeat(64),unknown='3'.repeat(64);
  const scope='4'.repeat(64),permit='5'.repeat(64);
  let local,project,inspect=0,stopped=0,round=0,grants=[],history=[];
  const now=()=>Math.floor(Date.now()/1000);
  async function respond(request){
    assert.notEqual(request.op,'supervise','No generic webview supervision control');
    const data=await rpc(request);
    if(request.op==='status'&&data.policy){
      local=data.device.id;
      project=data.view.project;
      data.network=true;
      for(const id of [other,unrelated,unknown]){
        data.policy.grants[id]={device:{id,encryption:id,endpoint:id},role:'executor',expires:0,trusted:id!==unknown};
      }
      data.policy.public_reviews={operators:{[local]:scope,[other]:scope,[unrelated]:unrelated,[unknown]:scope},excluded:[]};
    }
    return data;
  }
  async function native(action){
    assert(!('approve'in action));
    if(action.action==='list'){
      assert.deepEqual(action,{action:'list'});
      return {device:local,grants,history};
    }
    assert.equal(action.project,project);
    if(action.action==='grant'){
      assert.deepEqual(action,{action:'grant',controller:other,project,minutes:20,allow_stop:round===2});
      if(round++===0)return null;
      grants=[{id:permit,project,controller:other,expires_at:now()+1200,active:true,allow_stop:action.allow_stop}];
      history.unshift({project,controller:other,event:'granted',at:now()});
      return {granted:true};
    }
    if(action.action==='revoke'){
      assert.deepEqual(action,{action:'revoke',project,controller:other,expected:permit});
      history.unshift({project,controller:other,event:'revoked',at:now()});
      grants=[];
      return {revoked:true};
    }
    assert.deepEqual(Object.keys(action).sort(),['action','device','project']);
    assert.equal(action.device,other);
    const signed={device:other,project,capacity:'busy',project_jobs:2,
      issued_at:now(),expires_at:now()+600,can_stop:true};
    if(action.action==='inspect'){
      if(++inspect===1)return {...signed,can_stop:false};
      if(inspect===2)return {...signed,issued_at:now()-90};
      return signed;
    }
    assert.equal(action.action,'stop');
    if(stopped++===0)return null;
    return {...signed,capacity:'disabled',project_jobs:0};
  }
  async function check({page,click,button,dialog,save,navigate,fit,capture}){
    await click('Create project');
    await dialog().getByText('Try the coding example',{exact:true}).click();
    await save('Create example');
    await page.getByText('Boarding rule exercise',{exact:true}).waitFor();
    await navigate('Control center');
    await page.getByText('Device supervision',{exact:true}).click();
    await page.getByText('No device has a supervision grant here.').waitFor();
    const choose=page.getByRole('combobox',{name:'Other device in this group'});
    assert.equal(await choose.locator('option').count(),2);
    await choose.selectOption(other);
    assert.equal(inspect,0);
    const minutes=page.getByLabel('Access duration in minutes');
    const emergency=page.getByLabel(/Also let this device stop/);
    assert.equal(await emergency.isChecked(),false);
    for(const n of ['0','10081','2.5']){
      await minutes.fill(n);
      assert(await button('Review local grant').isDisabled());
    }
    await minutes.fill('20');
    await click('Review local grant');
    await page.getByText('No access was granted.').waitFor();
    assert.equal(grants.length,0);
    await click('Review local grant');
    await page.getByText(/Status only · Until/).waitFor();
    await emergency.check();
    await click('Review local grant');
    await page.getByText(/Status and stop · Until/).waitFor();
    assert.equal(await emergency.isChecked(),false);
    assert.equal(inspect,0);
    await click('Check remote status');
    await page.getByText('Status access only',{exact:true}).waitFor();
    assert.equal(await button('Review remote stop').count(),0);
    await click('Check remote status');
    await page.getByText('Refresh this status before relying on it.').waitFor();
    assert.equal(await button('Review remote stop').count(),0);
    await click('Check remote status');
    await button('Review remote stop').waitFor();
    await page.getByText(/2 active jobs in Valley Express/).waitFor();
    await page.setViewportSize({width:980,height:705});
    await fit();
    await capture('remote-supervision');
    await click('Review remote stop');
    await page.getByText('Stop cancelled.').waitFor();
    assert.equal(await button('Review remote stop').count(),0);
    await click('Check remote status');
    await click('Review remote stop');
    await page.getByText('Work disabled',{exact:true}).waitFor();
    assert.equal(await button('Review remote stop').count(),0);
    await click('Revoke access');
    await page.getByText('No device has a supervision grant here.').waitFor();
    await page.getByText('Recent supervision activity',{exact:true}).click();
    await page.getByText(/Access revoked ·/).waitFor();
    assert.equal(grants.length,0);
    assert.equal(inspect,4);
    assert.equal(stopped,2);
    await fit();
    await choose.selectOption('');
    assert.equal(await button('Check remote status').count(),0);
    assert.equal((await rpc({op:'rewards',request:{action:'status'}})).state,'disabled');
  }
  return {native,respond,check};
}
