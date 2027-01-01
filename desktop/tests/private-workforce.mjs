// Display only. The real isolated daemon stays wallet-free and offline.
// No approval files, signer, paths or device traffic reach this fixture.
import assert from 'node:assert/strict';

export function privateWorkforceFixture(rpc){
  const device='a'.repeat(64),peer='b'.repeat(64),old='c'.repeat(64);
  const owner={device,address:'0x'+'11'.repeat(20),chain_id:82778318700545,since:44};
  const disabled={local_id:device,enabled:false,direct:false,pending:false,expires_at:null,nodes:[]};
  let state=disabled,paired=false,reads=0,exports=0,failed=false;
  const now=()=>Math.floor(Date.now()/1000);
  async function respond(request){
    const data=await rpc(request);
    if(paired&&request.op==='status'){
      data.rewards={state:'paired',contract_wallet:false,address:owner.address,chain_id:owner.chain_id,
        since:owner.since,assignments:0};
    }
    return data;
  }
  function native(action){
    assert(paired);
    const time=now();
    switch(action.action){
      case 'status':
        assert.deepEqual(action,{action:'status'});
        reads++;
        if(failed)throw Error('fixture diagnostic must never appear');
        break;
      case 'prepare':
        assert.deepEqual(action,{action:'prepare',owner});
        assert(!state.enabled&&!state.pending);
        if(++exports===1)return null; // cancel native save dialog
        state={...disabled,pending:true,expires_at:time+300};
        break;
      case 'enable':
        assert(state.pending);
        assert.deepEqual(action,{action:'enable',owner,expires_at:state.expires_at});
        state={...disabled,enabled:true,direct:true,expires_at:time+86400,nodes:[
          {id:device,name:'Computer aaaaaaaa',kind:'computer',at:time,expires_at:time+120,agents:[
            {id:'1'.repeat(64),name:'Fixture AA',state:'claimed'},
            {id:'2'.repeat(64),name:'Fixture AB',state:'working',project:'Project aabbccdd',updated_at:time-25,done:0,total:5}]},
          {id:peer,name:'Computer bbbbbbbb',kind:'computer',at:time-12,expires_at:time+108,agents:[
            {id:'3'.repeat(64),name:'Fixture AC',state:'reviewing',updated_at:time-30},
            {id:'4'.repeat(64),name:'Fixture AD',state:'blocked'}]},
          // The report expires in transit. The renderer must suppress these details too.
          {id:old,name:'Phone cccccccc',kind:'phone',at:time-120,expires_at:time,agents:[
            {id:'5'.repeat(64),name:'Fixture AE',state:'validating',updated_at:time-126,project:'Project deadbeef',done:8,total:9}]}
        ]};
        break;
      case 'block':
        assert.deepEqual(action,{action:'block',device,id:peer,expires_at:state.expires_at});
        state={...state,nodes:state.nodes.filter(n=>n.id!==peer)};
        break;
      case 'disable':
        assert.deepEqual(action,{action:'disable'});
        state=disabled;
        break;
      default:assert.fail('Unexpected workforce command');
    }
    return state;
  }
  async function check({page,heading,navigate,fit}){
    const toggle=page.getByText('Private workforce',{exact:true});
    const panel=page.getByRole('region',{name:'Private workforce settings'});
    const button=name=>panel.getByRole('button',{name,exact:true});
    const click=name=>button(name).click();
    await navigate('Control center');
    await page.getByRole('button',{name:'Enable KITH rewards'}).waitFor();
    assert.equal(await toggle.count(),0);
    paired=true;
    await page.reload();
    await heading('Organization');
    await navigate('Control center');
    await toggle.waitFor();
    assert.equal(reads,0,'Collapsed settings should not request reports');
    await toggle.click();
    await panel.getByText(device,{exact:true}).waitFor();
    await panel.getByText(owner.address,{exact:true}).waitFor();
    await panel.getByText(/Direct networking is off/).waitFor();
    await click('Save workforce request…');
    await click('Save workforce request…');
    const enable=button('Choose sealed approval…');
    await enable.waitFor();
    assert(await enable.isDisabled());
    await panel.getByLabel(/I checked the full device ID/).check();
    await toggle.click();
    await panel.waitFor({state:'detached'});
    await toggle.click();
    await enable.waitFor();
    assert(await enable.isDisabled(),'Closing settings must clear the independent check');
    await panel.getByLabel(/I checked the full device ID/).check();
    await enable.click();
    await panel.getByText('2 active agents · 2 of 3 devices with recent reports').waitFor();
    await panel.getByText(/Direct networking configured/).waitFor();
    await panel.locator('summary').filter({hasText:'This computer'}).click();
    await panel.getByText('Claimed',{exact:true}).waitFor();
    await panel.getByText('Working',{exact:true}).waitFor();
    await panel.getByText('0 of 5 tasks accepted').waitFor();
    await panel.locator('summary').filter({hasText:'Computer bbbbbbbb'}).click();
    await panel.getByText('Reviewing',{exact:true}).waitFor();
    await panel.getByText('Blocked',{exact:true}).waitFor();
    await panel.locator('summary').filter({hasText:'Phone cccccccc'}).click();
    await panel.getByText('Unknown',{exact:true}).waitFor();
    assert.equal(await panel.getByText(/deadbeef|8 of 9|Validating/).count(),0);
    await fit();
    await page.setViewportSize({width:960,height:705});
    await fit();
    await panel.locator('details').filter({hasText:'Computer bbbbbbbb'}).getByRole('button',{name:'Block here'}).click();
    await panel.getByText('1 active agent · 1 of 2 devices with recent reports').waitFor();
    assert(!state.nodes.some(n=>n.id===peer));
    failed=true;
    await click('Refresh reports');
    await panel.getByRole('alert').waitFor();
    assert.equal(await panel.getByText(/fixture diagnostic|Fixture AB|Project aabbccdd/).count(),0);
    await click('Turn off sharing here');
    await button('Save workforce request…').waitFor();
    assert(!state.enabled);
    assert.equal((await rpc({op:'rewards',request:{action:'status'}})).state,'disabled');
    console.log('Private workforce settings, owner checks, agent stages, stale reports and local blocks passed.');
  }
  return {respond,native,check};
}
