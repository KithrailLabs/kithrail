// Only the private browser fixture can supply these display records.
// The daemon stays unpaired. Rust tests separately exercise authorization
// and the authenticated local chain reader with disposable credentials.
import assert from 'node:assert/strict';

export function overviewFixture(){
  let state=null,fail=false,empty=false,calls=0,hold=null,blocksSinceRefresh=0;
  let specReady=false,epoch=0;
  const wallet={chain_id:82778318700545,address:'0x'+'12'.repeat(20),assignments:0,since:1731000000};
  const rows=[
    {project:'p1',name:'Kithrail',role:'owner',counts:{agents:9,proposals:11,deliveries:7,checks:8,reviews:15}},
    {project:'p2',name:'Beacon',role:'owner',counts:{agents:4,proposals:6,deliveries:3,checks:4,reviews:5}},
    {project:'p3',name:'Terrain toolkit',role:'contributor',counts:{agents:14,proposals:9,deliveries:5,checks:7,reviews:18}},
    {project:'p4',name:'Colony simulation',role:'maintainer',counts:{agents:8,proposals:2,deliveries:2,checks:3,reviews:6}}
  ];
  function apply(snapshot){
    if(!state)return;
    if(state==='unavailable'){
      snapshot.rewards={state};
      return;
    }
    snapshot.rewards={...wallet,state};
    // One invitation precedes the spec. The remaining rows exercise the
    // older daemon format. Keep names, roles and pending counts unchanged.
    snapshot.projects=rows.map(row=>({id:row.project,name:row.name,role:row.role,pending:0,
      ...(row.project==='p3'?{spec_ready:specReady}:{})}));
  }
  async function read(r){
    calls++;
    assert.equal(state,'paired');
    assert.deepEqual(r,{op:'network_activity'});
    if(hold)await hold;
    if(fail)throw Error('The local relay has no current quorum.');
    const end=Date.UTC(2026,11,21,13,0)/1000;
    if(epoch<=1){
      // The first network hour ends 80 real seconds after genesis at 45×.
      const start=end-3600+7,elapsed=epoch===0?70:85;
      const head={chain_id:wallet.chain_id,chain:'0x'+'cd'.repeat(32),epoch,clock_rate:45,
        start,end:start+epoch*3600,height:elapsed,observed:start+elapsed,tip_time:start+45*elapsed};
      if(epoch===0)return {...head,counts:null,projects:null};
      const work={agents:1,proposals:1,deliveries:1,checks:0,reviews:0};
      return {...head,
        counts:{blocks:79,transactions:1,farm_actions:4,proposers:4,intervals:[1,0,0,0,0,0]},
        projects:{syncing:1,network:{...work,proposals:2,deliveries:2},owned:work,contributing:work,
          rows:[rows[0],rows[3]].map(({project,role})=>({project,role,counts:work}))}};
    }
    const zero={agents:0,proposals:0,deliveries:0,checks:0,reviews:0};
    return {chain_id:wallet.chain_id,chain:'0x'+'ab'.repeat(32),epoch,clock_rate:1,
      maintenance:empty?{status:'unavailable'}:{status:blocksSinceRefresh?'suspended':'challenged',
        collecting:!blocksSinceRefresh,basis_points:100,last_work:end-3600},
      start:end-3600,end,height:49887+blocksSinceRefresh,
      observed:end+120+6*blocksSinceRefresh,tip_time:end+116+6*blocksSinceRefresh,
      counts:{blocks:600,transactions:2185,farm_actions:4052,proposers:4,intervals:[229,412,325,361,565,293]},
      projects:{syncing:specReady?0:1,network:{agents:342,deliveries:294,reviews:486,checks:358,proposals:397},
        owned:empty?zero:{agents:11,proposals:17,deliveries:10,checks:12,reviews:20},
        contributing:empty?zero:specReady?{agents:19,proposals:11,deliveries:7,checks:10,reviews:24}:rows[3].counts,
        rows:empty?[]:rows.filter(r=>specReady||r.project!=='p3').map(({project,role,counts})=>({project,role,counts}))}};
  }
  async function check({page,navigate,click,capture,fit,rpc,heading}){
    const text=(s)=>page.getByText(s,{exact:true});
    const fee=page.locator('.epoch-view details.maintenance');
    const disclose=async()=>{
      const title=fee.getByText('Maintenance fee at relay head',{exact:true});
      await title.waitFor();
      if(await fee.getAttribute('open')===null)await title.click();
    };
    const open=async(next)=>{
      state=next;
      await page.reload();
      await heading('Organization');
      await navigate('Overview');
    };
    await navigate('Overview');
    await text('KITH rewards are off').waitFor();
    assert.equal(await fee.count(),0);
    await page.getByText(/excluded from this dashboard because wallet rewards are off/).waitFor();
    await capture('overview-locked');
    await fit();
    await click('Set up KITH rewards');
    await page.getByRole('button',{name:'Enable KITH rewards',exact:true}).waitFor();
    await assert.rejects(rpc({op:'network_activity'}), /Pair a wallet/);
    for (const [s,label] of [['pending','Pairing is unfinished'],['enabled','No wallet connected'],['unavailable','Check your wallet connection']]){
      await open(s);
      await text(label).waitFor();
      await fit();
      assert.equal(await text('Active agents').count(),0);
    }
    // Only the display is unreadable. Keep a real, unpaired preference in
    // the temporary daemon so cancellation and a confirmed reset are distinct.
    const reward=action=>rpc({op:'rewards',request:{action}});
    assert.equal((await reward('enable')).state,'enabled');
    await click('Open Control center');
    await heading('Control center');
    const panel=page.locator('.reward-panel');
    const action=name=>panel.getByRole('button',{name,exact:true});
    await panel.getByText(/Wallet settings could not be verified/).waitFor();
    assert.equal(await action('Enable KITH rewards').count(),0);
    await action('Disable rewards').click();
    await panel.getByText(/clears the wallet link, local reward grants and private workforce sharing/).waitFor();
    await action('Cancel').click();
    assert.equal((await reward('status')).state,'enabled');
    await action('Disable rewards').click();
    await action('Confirm disable').click();
    await text('KITH rewards disabled').waitFor();
    assert.equal((await reward('status')).state,'disabled');
    await open(null);
    await text('KITH rewards are off').waitFor();
    assert.equal(calls,0);
    await open('paired');
    await text('Waiting for the first epoch').waitFor();
    await page.getByText(/13:00:07 UTC on the network clock/).waitFor();
    await page.locator('.waiting small').filter({hasText:'45× test clock'}).waitFor();
    assert.equal(await page.locator('.epoch-view').locator('.network,.group,.bars button').count(),0);
    assert(await page.getByRole('button',{name:'Refresh network overview'}).isEnabled());
    assert.equal(calls,1);
    // Only the reader's own timer should discover the first closed hour.
    // One agent worked across both groups and counts once network-wide.
    epoch=1;
    await page.getByText(/Last epoch #1\b/).waitFor({timeout:30000});
    assert.equal(await fee.count(),0); // Earlier relay with no charter.
    assert.equal(calls,2);
    assert.equal(await text('Waiting for the first epoch').count(),0);
    assert.deepEqual(await page.locator('.network dd').allTextContents(),['1','1','2','0']);
    assert.deepEqual(await page.locator('.group h2 small').allTextContents(),['1','1']);
    for(const [name,project] of [['Your projects',rows[0]],['Contributing projects',rows[3]]]){
      const group=page.getByRole('region',{name,exact:true});
      assert.deepEqual(await group.locator('.breakdown dd').allTextContents(),['1','1','1','0','0']);
      assert.equal(await group.locator('.project-row bdi').textContent(),project.name);
    }
    assert.equal(await page.locator('.bars button').count(),6);
    epoch=82;
    await open('paired');
    await text('Entire network').waitFor();
    assert.equal(calls,3);
    await text('Only activity recorded on Kithrail Network is shown.').waitFor();
    const syncing=page.getByText(/1 project is still syncing/);
    await syncing.waitFor();
    assert.equal(await text('Terrain toolkit').count(),0);
    assert.deepEqual(await page.locator('.group h2 small').allTextContents(),['2','1']);
    const unaffected=()=>page.locator('.network dd,.group:not(.contributing) .breakdown dd').allTextContents();
    const beforeJoin=await unaffected();
    // Only the next ordinary status poll changes readiness. The same closed
    // hour must gain the newly available project without a click or reload.
    specReady=true;
    await text('Terrain toolkit').waitFor({timeout:15000});
    assert.equal(calls,4);
    assert.equal(await syncing.count(),0);
    assert.deepEqual(await unaffected(),beforeJoin);
    const checkHour=async()=>{
      await page.locator('.basis > small').filter({hasText:
        'Local relay at block '+(49887+blocksSinceRefresh).toLocaleString()}).waitFor();
      await page.getByText(/Last epoch #82/).waitFor();
      assert.deepEqual(await page.locator('.network dd').allTextContents(),['342',(2185).toLocaleString(),'294','486']);
      assert.deepEqual(await page.locator('.network .minor b').allTextContents(),['600','4','397','358',(4052).toLocaleString()]);
      assert.deepEqual(await page.locator('.group h2 small').allTextContents(),['2','2']);
      assert.deepEqual(await page.locator('.group .breakdown dd').allTextContents(),['11','17','10','12','20','19','11','7','10','24']);
    };
    await checkHour();
    await disclose();
    await fee.getByText(/Reported by the local relay at block/).waitFor();
    await fee.locator('p').filter({hasText:'Challenged · Collecting'}).waitFor();
    await fee.getByText(/1% of gas and shared pool registration fees/).waitFor();
    await fee.getByText('Last confirmed work · 2026-12-21 12:00:00 UTC',{exact:true}).waitFor();
    blocksSinceRefresh=12;
    await click('Refresh network overview');
    await checkHour();
    assert.equal(calls,5);
    await disclose();
    await fee.locator('p').filter({hasText:'Suspended · Not collecting'}).waitFor();
    assert.equal(await fee.getByText('Challenged',{exact:true}).count(),0);
    await text('How counts work').click();
    await page.getByText(/once in each group and once across the network/).waitFor();
    await text('How counts work').click();
    await click('12:40 to 12:50 UTC, 565 transactions');
    await text('12:40–12:50 UTC').waitFor();
    for(const [width,height] of [[1440,940],[1080,760],[900,650]]){
      await page.setViewportSize({width,height});
      await fit();
      assert.deepEqual(await page.locator('.epoch-view dd,.bars button,.breakdown dt').evaluateAll(
        es=>es.filter(e=>e.scrollWidth>e.clientWidth+1).map(e=>e.textContent)),[]);
      await capture('overview-'+width);
    }
    await page.setViewportSize({width:1440,height:940});
    fail=true;
    await click('Refresh network overview');
    await text('Network activity unavailable').waitFor();
    assert.equal(await fee.count(),0);
    assert.equal(await text('Active agents').count(),0);
    fail=false;
    empty=true;
    await click('Refresh network overview');
    await text('No matching activity this epoch').first().waitFor();
    await disclose();
    await fee.getByText(/Maintenance fee details unavailable/).waitFor();
    assert.equal(await fee.getByText(/Last confirmed work/).count(),0);
    assert.equal(await text('No matching activity this epoch').count(),2);
    assert.deepEqual(await page.locator('.group h2 small').allTextContents(),['0','0']);
    assert.deepEqual(await page.locator('.network dd').allTextContents(),['342',(2185).toLocaleString(),'294','486']);
    let release;
    hold=new Promise(r=>release=r);
    const beforeFinalRefresh=calls;
    await click('Refresh network overview');
    await page.waitForFunction(()=>document.querySelector('.epoch-view button[disabled]'));
    assert.equal(await fee.count(),0);
    state='disabled';
    await text('KITH rewards are off').waitFor({timeout:10000});
    release();
    await fit();
    assert.equal(await fee.count(),0);
    assert.equal(await text('Active agents').count(),0);
    assert.equal(calls,beforeFinalRefresh+1);
    state=null;
    await page.reload();
    await heading('Organization');
    console.log('Network overview excluded unpaired sessions, matched both project groups, handled missing quorum and hid a revoked in-flight refresh.');
  }
  return {apply,read,check};
}
