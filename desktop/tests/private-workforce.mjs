// Display only. The real isolated daemon stays wallet-free and offline.
// No approval files, signer, paths or device traffic reach this fixture.
import assert from 'node:assert/strict';

export function privateWorkforceFixture(rpc){
  const device='a'.repeat(64),peer='b'.repeat(64),old='b'.repeat(8)+'c'.repeat(56);
  const owner={device,address:'0x'+'11'.repeat(20),chain_id:82778318700545,since:44};
  const disabled={local_id:device,enabled:false,direct:false,pending:false,expires_at:null,nodes:[]};
  let state=disabled,paired=false,reads=0,exports=0,failed=false;
  const writes=[];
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
    if(action.action!=='status')writes.push(action.action);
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
          {id:old,name:'Phone bbbbbbbb',kind:'phone',at:time-120,expires_at:time,agents:[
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
  async function checkRoster(page,panel,click,fit){
    const seconds=()=>page.evaluate(()=>Math.floor(Date.now()/1000));
    const time=await seconds();
    // The third computer stopped reporting 90 seconds ago.
    const nodes=[device,'d'.repeat(64),'e'.repeat(64)].map((id,n)=>{
      const at=n===2?time-90:time;
      const agents=Array.from({length:10},(_,i)=>({
        id:(n*10+i+1).toString(16).padStart(8,'0').padEnd(64,'f'),
        // Each pair shares a name, including one idle and one active agent.
        name:'Fixture '+String.fromCharCode(65+n,65+Math.floor(i/2)),
        state:i===1?['working','reviewing','validating'][n]:'idle',
      }));
      return {id,name:'Computer '+id.slice(0,8),kind:'computer',at,expires_at:at+120,agents};
    });
    const local=nodes[0].agents[1],remote=nodes[2].agents[1];
    // The first pair also shares a short ID. Neither name nor activity
    // can be used to distinguish the two after a report changes.
    local.id='00000001'+'e'.repeat(56);
    Object.assign(remote,{project:'Project eeff1122',done:4,total:7,updated_at:nodes[2].at-5});
    state={...state,nodes};
    await click('Refresh reports');
    await panel.getByText('3 active agents · 3 of 3 devices with recent reports').waitFor();
    for(const [i,node] of nodes.entries()){
      const group=panel.locator('details').filter({hasText:i===0?'This computer':node.name});
      const summary=group.locator('summary');
      assert.match(await summary.innerText(),/10 agents · 1 active/);
      if(await group.getAttribute('open')===null)await summary.click();
    }
    const agents=nodes.flatMap(node=>node.agents);
    const label=a=>a.name+' · '+a.id.slice(0,8)+(a===local?'…eeee':a===nodes[0].agents[0]?'…ffff':'');
    const expected=agents.map(label).sort();
    const row=a=>panel.locator('.agent').filter({hasText:label(a)});
    for(const [width,height] of [[1440,940],[960,705]]){
      await page.setViewportSize({width,height});
      assert.deepEqual((await panel.locator('.agent:visible strong').allTextContents()).sort(),expected);
      await fit();
    }
    const markup=await panel.locator('.agent').evaluateAll(rows=>rows.map(r=>r.outerHTML).join(''));
    assert(!agents.some(a=>markup.includes(a.id.slice(0,9))),'Show only short workforce IDs');
    await row(local).getByText('Working',{exact:true}).waitFor();
    await row(nodes[0].agents[0]).getByText('Idle',{exact:true}).waitFor();
    nodes[0].at=await seconds();
    nodes[0].expires_at=nodes[0].at+120;
    Object.assign(local,{state:'idle',updated_at:nodes[0].at});
    await click('Refresh reports');
    await panel.getByText('2 active agents · 3 of 3 devices with recent reports').waitFor();
    await row(local).getByText('Idle',{exact:true}).waitFor();
    await row(remote).getByText('4 of 7 tasks accepted').waitFor();
    await page.clock.fastForward(31_000);
    await panel.getByText('1 active agent · 2 of 3 devices with recent reports').waitFor();
    await row(remote).getByText('Unknown',{exact:true}).waitFor();
    assert.doesNotMatch(await row(remote).innerText(),/eeff1122|4 of 7|Last activity|Validating/);
    assert.equal(await panel.locator('.agent:visible').count(),30);
    nodes[2].at=await seconds();
    nodes[2].expires_at=nodes[2].at+120;
    Object.assign(remote,{done:5,updated_at:nodes[2].at});
    await click('Refresh reports');
    await panel.getByText('2 active agents · 3 of 3 devices with recent reports').waitFor();
    await row(remote).getByText('Validating',{exact:true}).waitFor();
    await row(remote).getByText('5 of 7 tasks accepted').waitFor();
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
    await page.clock.install({time:new Date()});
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
    await panel.locator('summary').filter({hasText:'Computer bbbbbbbb…bbbb'}).click();
    await panel.getByText('Reviewing',{exact:true}).waitFor();
    await panel.getByText('Blocked',{exact:true}).waitFor();
    await panel.locator('summary').filter({hasText:'Phone bbbbbbbb…cccc'}).click();
    await panel.getByText('Unknown',{exact:true}).waitFor();
    assert.equal(await panel.getByText(/deadbeef|8 of 9|Validating/).count(),0);
    await fit();
    await page.setViewportSize({width:960,height:705});
    await fit();
    await panel.locator('details').filter({hasText:'Computer bbbbbbbb…bbbb'}).getByRole('button',{name:'Block here'}).click();
    await panel.getByText('1 active agent · 1 of 2 devices with recent reports').waitFor();
    assert(!state.nodes.some(n=>n.id===peer));
    failed=true;
    await click('Refresh reports');
    await panel.getByRole('alert').waitFor();
    assert.equal(await panel.getByText(/fixture diagnostic|Fixture AB|Project aabbccdd/).count(),0);
    const before=reads;
    failed=false;
    await page.clock.fastForward(20_000);
    await panel.getByText('1 active agent · 1 of 2 devices with recent reports').waitFor();
    assert(reads>before,'The next poll must recover automatically after a failed read');
    assert.deepEqual(writes,['prepare','prepare','enable','block']);
    state={...state,nodes:state.nodes.filter(node=>node.id===device)};
    await click('Refresh reports');
    await panel.getByText('1 active agent on this computer').waitFor();
    await panel.getByText('Waiting for reports from other devices.').waitFor();
    assert.equal(await panel.getByText(/1 of 1 device/).count(),0);
    state={...state,direct:false};
    await click('Refresh reports');
    await panel.getByText('Reports from other devices are unavailable while direct networking is off.').waitFor();
    await panel.getByText('1 active agent on this computer').waitFor();
    state={...state,direct:true};
    await checkRoster(page,panel,click,fit);
    failed=true;
    await click('Refresh reports');
    await panel.getByRole('alert').waitFor();
    await click('Turn off sharing here');
    await button('Save workforce request…').waitFor();
    assert.deepEqual(writes,['prepare','prepare','enable','block','disable']);
    assert(!state.enabled);
    assert.equal((await rpc({op:'rewards',request:{action:'status'}})).state,'disabled');
    console.log('Private workforce settings, 30 agents, owner checks, activity, expiry, read recovery and local blocks passed.');
  }
  return {respond,native,check};
}
