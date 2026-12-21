// No external requests, OS credentials, accounts or execution grants.
// Only dashboard reads and a paused concurrency change use the temporary daemon.
import assert from 'node:assert/strict';

export function providerFixture(rpc){
  const account='codex-included';
  const source={provider:'codex',account};
  const models=[1,2,3,4].map(i=>({id:'sample-'+i,context:16384,images:i!==2}));
  const offer={fingerprint:'b'.repeat(64),eligible:models.slice(0,3).map(m=>m.id),
    blocked:{'sample-4':'Disabled on this device'},additions:3,remaining:128};
  const now=Math.floor(Date.now()/1000);
  const limits={authenticated:true,included:true,primary:19,secondary:86,resets_at:now+3600,
    secondary_resets_at:now+86400,primary_minutes:300,secondary_minutes:10080};
  const tokens={calls:4,input:240,output:80,unreported:1,since:now-720,updated:now-10};
  const allowance={capacity:20,spent:4,outstanding:{},reserve_percent:20,emergency_percent:5,
    estimated:false,reset:now+7200,cap_micros:0,billed_micros:0};
  const usage={tokens,subscription:{status:limits,at:now},fresh:true,routine:false,directed:true};
  const calls=[];
  let project,approved;
  let authorized=true;
  const payment_revision='c'.repeat(64);
  const revision='d'.repeat(32);
  const paid={kind:'hard_cap',expires:now+7200,ceiling_micros:1000001,calls_per_statement:3};
  let recorded=false;
  const nativeRequests=[];
  const subscriptionRequests=[];
  const claudeGrants=[];
  let restricted=false;
  let connected=false, cancelLogin;
  function native(command,args){
    if(command==='cancel_claude_code_login'){
      assert(cancelLogin);
      cancelLogin();
      return;
    }
    if(command==='claude_code_auth'){
      assert.deepEqual(Object.keys(args),['action']);
      subscriptionRequests.push(args.action);
      switch(args.action){
        case 'status':break;
        case 'login':
          if(!cancelLogin)return new Promise((_,reject)=>{cancelLogin=()=>reject(new Error('Claude Code sign-in cancelled'));});
          connected=true;
          break;
        case 'logout':connected=false;break;
        default:throw Error('Unexpected Claude Code action');
      }
      return connected?{state:'connected',plan:'pro',expires_at:now+5000}:{state:'signed_out'};
    }
    nativeRequests.push({command,args});
    if(command==='add_provider_key'){
      // No credential value can cross this test boundary in either direction.
      assert.deepEqual(args,{service:'claude',account:'claude-test'});
      return true;
    }
    assert.equal(command,'review_account');
    if(args.change.operation==='authorize'){
      assert.deepEqual(args.change,{operation:'authorize',service:'claude',account:'claude-test',
        budget_micros:2500000,ceiling_micros:1000001,hours:24,calls:8,calls_per_statement:3,confirmed:true});
      if(nativeRequests.length===2)return false;
      authorized=true;
    }else{
      assert.deepEqual(args.change,{operation:'settle',account:'claude-test',reservation:revision,
        micros:250001,units:3,confirmed:true});
      recorded=true;
    }
    return true;
  }
  function statement(){
    return {...allowance,capacity:8,spent:recorded?3:0,cap_micros:2500000,billed_micros:recorded?250001:0,
      outstanding:recorded?{}:{[revision]:{units:3,micros:1000001}},
      batch:recorded?undefined:{completed:2,limit:{calls:3,ceiling_micros:1000001}}};
  }
  async function respond(request){
    switch(request.op){
      case 'doctor':return rpc(request);
      case 'portrait':return rpc(request);
      case 'status': {
        const data=await rpc(request);
        if(project){
          if(restricted&&data.view){
            data.policy.grants['peer']=data.policy.grants[data.device.id];
            for(const kind of ['claude','codex','local']){
              const profile={name:kind==='local'?'Single':'Shared name',presentation:'neutral',avatar:{version:1,face:0,hair:1,eyes:0,expression:0,outfit:2,accessory:0,skin:1,hair_color:2,eye_color:0,accent:0}};
              data.view.agents[kind+'-profile']={profile,node:data.device.id,model:kind+'-sample',
                provider:kind,family:kind,capabilities:[],context:16384};
            }
            // A former reviewer with no current project assignment keeps
            // its track record. A catalog hint alone is not earned credit.
            data.fit={'codex-profile':{
              review:{score:7760,observations:8,calls:10},
              implement:{score:8100,observations:0,calls:0},
              plan:{score:3000,observations:4,calls:5}
            }};
            data.experience['codex-profile']={personal:{reviews:8,accurate:7,attempts:0,accepted:0},
              family:{attempts:0},version:{attempts:0}};
          }
          data.accounts[account]=allowance;
          if(calls.length>=5)data.accounts['claude-test']=statement();
          data.account_usage={[account]:usage};
          data.bindings=models.slice(0,3).map(m=>({id:m.id,agent:m.id,provider:'codex',model:m.id,account,
            projects:[project],skills:['plan'],budget:false,directed_budget:true,disabled:false,benchmark:null}));
        }
        return data;
      }
      case 'contribute':{
        const actual=await rpc({op:'status'});
        assert(!actual.contribution.enabled&&!actual.bindings.length&&!Object.keys(actual.accounts).length);
        assert.equal(request.expected,actual.limits_hash);
        assert.equal(request.limits,null);
        assert.deepEqual(request.settings,{...actual.contribution,slots:3,
          provider_slots:{...actual.contribution.provider_slots,codex:2}});
        return rpc(request);
      }
      case 'account':
        if(request.account==='claude-test')return {allowance:statement(),
          authorization:{provider:'claude',payment:paid},model_usage:[],models:[],in_flight:[],
          remaining:{units:4},urgent:{units:5}};
        assert.equal(request.account,account);
        return {allowance,usage,authorization:{provider:'codex',payment:{kind:'included',expires:now+7200}},
          model_usage:[{model:'sample-1',provider:'codex',tokens}],models:[],in_flight:[],
          remaining:{units:12},urgent:{units:15}};
      case 'billing_history':return [];
      case 'provider_models':{
        const {provider}=request.source;
        if(request.source.account==='claude-included'){
          assert.equal(provider,'claude');
          assert(connected);
          return {catalog:{provider,models:models.map(m=>({...m,images:false})),limits:null},offer,
            introductions:[],payment_revision,allowance:{...allowance,capacity:0,spent:0},
            routine_calls:0,authorized:false,payment:null};
        }
        if(provider==='codex')assert.deepEqual(request.source,source);
        else {
          assert(['claude','cursor'].includes(provider));
          assert.equal(request.source.account,provider+'-test');
        }
        return {catalog:{provider,models,limits:provider==='codex'?limits:null},offer,introductions:['sample-1','sample-2'],
          payment_revision,allowance:authorized?allowance:{...allowance,capacity:0,spent:0},
          routine_calls:12,authorized,payment:!authorized?null:provider==='claude'?paid:{kind:'included',expires:now+7200}};
      }
      case 'setup_provider':
        assert.equal(request.project,project);
        assert.equal(request.options.approved_spec,approved);
        assert.equal(request.options.approved_payment,payment_revision);
        if(request.options.source.account==='claude-included'){
          assert.equal(request.options.source.provider,'claude');
          claudeGrants.push(request.options);
          return {};
        }
        if(request.options.source.provider==='codex')assert.deepEqual(request.options.source,source);
        calls.push(request.options);
        return {};
      default:throw Error('Unexpected command in offline provider exercise '+request.op);
    }
  }
  async function check({page,dialog,button,click,save,heading,navigate,capture,fit}){
    // Checking the installation alone never opens the account or starts OAuth.
    await click('Check setup');
    await click('Installation checks');
    await button('Check subscription').waitFor();
    assert.deepEqual(subscriptionRequests,[]);
    await click('Check subscription');
    await dialog().getByText('Signed out',{exact:true}).waitFor();
    await click('Sign in with Claude Code');
    await click('Cancel sign-in');
    await dialog().getByText(/Claude Code sign-in cancelled/).waitFor();
    await click('Sign in with Claude Code');
    await dialog().getByText('Connected · Pro',{exact:true}).waitFor();
    await dialog().getByText(/Signing in grants no project access/).waitFor();
    await dialog().getByText(/Fable requires credits/).waitFor();
    await capture('claude-subscription');
    await page.keyboard.press('Escape');
    await dialog().waitFor({state:'hidden'});
    assert.deepEqual(subscriptionRequests,['status','login','login']);
    assert.deepEqual((await rpc({op:'status'})).accounts,{});
    ({project}=await rpc({op:'create',spec:{version:1,name:'Sample',vision:'Write passenger notices.',
      allowed_providers:['local','codex','claude','cursor'],publish:false}}));
    approved=(await rpc({op:'status',project})).spec_hash;
    await page.reload();
    await heading('Organization');
    await navigate('Workforce');
    await page.getByText('0 / 3 connected',{exact:true}).waitFor();
    await click('Agent limits');
    assert.equal(await dialog().getByLabel('Enable background contributions').count(),0);
    assert.equal(await dialog().getByLabel('Codex agents',{exact:true}).inputValue(),'1');
    await dialog().getByLabel('Codex agents',{exact:true}).fill('2');
    await dialog().getByText(/Raise Concurrent jobs/).waitFor();
    await capture('provider-limits');
    await dialog().getByLabel('Concurrent jobs',{exact:true}).fill('3');
    assert.equal(await dialog().getByText(/Raise Concurrent jobs/).count(),0);
    await save('Save limits');
    const saved=await rpc({op:'status'});
    assert.equal(saved.contribution.provider_slots.codex,2);
    assert.equal(saved.contribution.slots,3);
    assert(!saved.contribution.enabled);
    limits.credit_fallback=true;
    limits.included=false;
    await click('Connect provider');
    await dialog().getByRole('button',{name:'Codex',exact:true}).click();
    await click('Check connection and list models');
    await dialog().getByText(/can fall back to credits/).waitFor();
    assert.equal(await dialog().getByLabel('Plan work').count(),0);
    await page.keyboard.press('Escape');
    await dialog().waitFor({state:'hidden'});
    limits.credit_fallback=false;
    limits.included=true;
    await click('Connect provider');
    await dialog().getByRole('button',{name:'Codex',exact:true}).click();
    await click('Check connection and list models');
    const model=dialog().getByRole('combobox',{name:'Models'});
    assert.equal(await model.inputValue(),'');
    assert.equal(await model.getByRole('option').count(),4);
    assert.equal(await model.getByRole('option',{name:'sample-4'}).count(),0);
    await dialog().getByText(/2 new agents need an introduction/).waitFor();
    await dialog().getByText(/Up to 2 active agents for this provider/).waitFor();
    await capture('all-selection');
    await dialog().getByText('Review 3 agents').click();
    await dialog().locator('details').getByText('sample-3',{exact:true}).waitFor();
    assert(await button('Assign 3 models').isDisabled());
    assert.equal(await dialog().getByLabel('Review independently').count(),0);
    await dialog().getByLabel(/Inspect screenshots/).check();
    await dialog().getByLabel(/Allow 3 models/).check();
    await capture('all-hosted');
    await page.setViewportSize({width:900,height:650});
    assert(await dialog().evaluate(el=>el.scrollWidth<=el.clientWidth&&el.querySelector('.modal-body').scrollWidth<=el.querySelector('.modal-body').clientWidth));
    await save('Assign 3 models');
    assert.equal(calls[0].approved_catalog,offer.fingerprint);
    assert.equal(calls[0].model,'');
    assert.equal(calls[0].included_limit,0);
    assert.equal(calls[0].skills,undefined);
    assert.equal(calls[0].screenshots,true);
    await click('Connect provider');
    await dialog().getByRole('button',{name:'Codex',exact:true}).click();
    await click('Check connection and list models');
    await model.selectOption('sample-2');
    assert.equal(await dialog().getByLabel('Review independently').count(),0);
    assert.equal(await dialog().getByLabel(/Inspect screenshots/).count(),0);
    await dialog().getByLabel(/Allow 1 model/).check();
    await save('Assign model');
    assert.equal(calls[1].model,'sample-2');
    assert.equal(calls[1].screenshots,false);
    assert.equal(calls[1].skills,undefined);
    assert.equal(calls[1].approved_catalog,null);
    assert.equal(calls.length,2);
    // A new included account has a single, explicit cap, independent of the model count.
    authorized=false;
    await click('Connect provider');
    await dialog().getByRole('button',{name:'Codex',exact:true}).click();
    await click('Check connection and list models');
    await dialog().getByText('Automatic task matching',{exact:true}).waitFor();
    await dialog().getByLabel(/Allow 3 models/).check();
    assert(await button('Assign 3 models').isDisabled());
    await dialog().getByLabel(/I disabled paid overages/).check();
    await dialog().getByText(/Up to 10 routine calls · 2 held/).waitFor();
    await dialog().getByText(/cannot refill these calls/).waitFor();
    await dialog().getByLabel(/Included invocations/).fill('1');
    await dialog().getByText(/Up to 1 routine call · 0 held/).waitFor();
    await dialog().getByText(/At most 1 can start/).waitFor();
    await dialog().getByLabel(/Included invocations/).fill('2');
    assert.equal(await dialog().getByText(/At most 1 can start/).count(),0);
    await save('Assign 3 models');
    assert.equal(calls[2].included_limit,2);
    assert.equal(calls[2].included_hours,24);
    assert.equal(calls[2].overages_disabled,true);
    for(const service of ['Claude','Cursor']){
      authorized=false;
      const provider=service.toLowerCase();
      const account=provider+'-test';
      await click('Connect provider');
      await dialog().getByRole('button',{name:service,exact:true}).click();
      if(service==='Claude'){
        assert.equal(await button('Add a new API key').count(),0);
        await click('Check subscription');
        await dialog().getByText('Connected · Pro',{exact:true}).waitFor();
        await click('Check connection and list models');
        await dialog().getByText(/Each selected model already has an identity/).waitFor();
        assert.equal(await dialog().getByLabel('Account alias').count(),0);
        assert.equal(await dialog().getByText(/Metered access requires/).count(),0);
        assert.equal(await button('Add a new API key').count(),0);
        await dialog().getByText('Automatic task matching',{exact:true}).waitFor();
        assert.equal(await dialog().getByLabel('Review independently').count(),0);
        assert.equal(await dialog().getByLabel(/Inspect screenshots/).count(),0);
        await dialog().getByLabel(/Allow 3 models/).check();
        assert(await button('Assign 3 models').isDisabled());
        await dialog().getByLabel(/I disabled usage credits/).check();
        await dialog().getByLabel('Included invocations').fill('4');
        await dialog().getByLabel('Authorization length').selectOption({label:'1 hour'});
        assert(await button('Assign 3 models').isDisabled());
        await dialog().getByLabel(/I disabled usage credits/).check();
        await save('Assign 3 models');
        assert.equal(claudeGrants.length,1);
        assert.deepEqual(claudeGrants[0],{source:{provider:'claude',account:'claude-included'},
          screenshots:false,model:'',approved_catalog:offer.fingerprint,approved_spec:approved,
          approved_payment:payment_revision,included_limit:4,included_hours:1,overages_disabled:true});
        assert.equal(nativeRequests.length,0);
        await click('Connect provider');
        await dialog().getByRole('button',{name:'Claude',exact:true}).click();
        await click('Check subscription');
        await dialog().getByText('Connected · Pro',{exact:true}).waitFor();
        await click('Check connection and list models');
        await dialog().getByText('Automatic task matching',{exact:true}).waitFor();
        await click('Sign out of Claude Code');
        await click('Keep signed in');
        assert(connected);
        await click('Sign out of Claude Code');
        await click('Confirm sign out');
        await dialog().getByText('Signed out',{exact:true}).waitFor();
        assert.equal(await dialog().getByLabel('Plan work').count(),0);
        assert.deepEqual(subscriptionRequests,['status','login','login','status','status','logout']);
        assert(!connected);
        assert.equal(calls.length,3);
        await click('Messages API');
      }
      const alias=dialog().getByLabel('Account alias');
      assert.equal(await alias.inputValue(),provider+'-personal');
      await alias.fill('other/key');
      assert(await button('Add a new API key').isDisabled());
      await alias.fill(account);
      if(service==='Claude'){
        await click('Add a new API key');
        await page.getByText(/Key saved on this computer/).waitFor();
        assert.equal(nativeRequests.length,1);
      }
      await click('Check connection and list models');
      await dialog().getByText(/no active authorization/).waitFor();
      assert.equal(await model.count(),0);
      if(service==='Claude'){
        assert.equal(await button('Use included Cursor calls').count(),0);
        await dialog().getByText('Review a paid allowance').click();
        const verify=dialog().getByLabel(/I verified the provider enforces/);
        const cap=dialog().getByLabel('Provider maximum in USD');
        await dialog().getByLabel('Local budget in USD').fill('2.50');
        for(const bad of ['-1','3','1e0','1.0000001']){
          await cap.fill(bad);
          assert(await verify.isDisabled());
        }
        await cap.fill('1.000001');
        await dialog().getByLabel('Total calls').fill('8');
        await dialog().getByLabel('Calls per statement').fill('3');
        await verify.check();
        await capture('owner-limit');
        await click('Review in system dialog');
        await page.waitForFunction(()=>!Array.from(document.querySelectorAll('button')).find(b=>b.textContent.includes('Refresh models'))?.disabled);
        assert(!authorized);
        assert.equal(await model.count(),0);
        await verify.check();
        await click('Review in system dialog');
        await dialog().getByText(/existing metered account/).waitFor();
        await dialog().getByText(/3 sequential calls/).waitFor();
      }else{
        await click('Use included Cursor calls');
        await dialog().getByLabel(/I disabled paid overages/).check();
        await dialog().getByLabel('Authorization length').selectOption({label:'7 days'});
        assert(!await dialog().getByLabel(/I disabled paid overages/).isChecked());
        await dialog().getByLabel(/I disabled paid overages/).check();
      }
      assert.equal(await model.inputValue(),'');
      assert.equal(await dialog().getByLabel('Review independently').count(),0);
      assert.equal(await dialog().getByLabel(/Inspect screenshots/).count(),service==='Claude'?1:0);
      await dialog().getByLabel(/Allow 3 models/).check();
      await save('Assign 3 models');
      const opts=calls.at(-1);
      assert.deepEqual(opts.source,{provider,account});
      assert.equal(opts.approved_catalog,offer.fingerprint);
      assert.equal(opts.included_limit,service==='Claude'?0:12);
      assert.equal(opts.included_hours,service==='Claude'?null:168);
      assert.equal(opts.overages_disabled,service==='Cursor');
    }
    assert.equal(calls.length,5);
    await navigate('Resources');
    await page.getByText('3 models · One shared allowance').waitFor();
    await page.getByText('86% used',{exact:true}).waitFor();
    await page.getByText('19% used',{exact:true}).waitFor();
    await page.getByText('No token count for 1 request',{exact:true}).waitFor();
    await fit();
    await click('Account history');
    await dialog().getByText(/Scheduled resets leave the device call limit unchanged/).waitFor();
    await capture('account-top');
    await dialog().getByText(/Tokens by model/).click();
    await dialog().getByText('240 in · 80 out',{exact:true}).waitFor();
    await capture('account-windows');
    await page.keyboard.press('Escape');
    await dialog().waitFor({state:'hidden'});
    await page.locator('.item').filter({has:page.getByText('claude-test',{exact:true})}).getByText('Account history').click();
    await dialog().getByText('Response unconfirmed').waitFor();
    await dialog().getByText('Confirm final usage').click();
    const final=dialog().getByLabel(/I verified these totals/);
    await dialog().getByLabel('Confirmed calls').fill('1');
    await dialog().getByLabel('Total charged in USD').fill('0.250001');
    assert(await final.isDisabled());
    await dialog().getByLabel('Confirmed calls').fill('3');
    await final.check();
    await capture('owner-statement');
    await click('Review final usage');
    await dialog().getByText('Open reservations').waitFor({state:'hidden'});
    assert(recorded);
    assert.equal(nativeRequests.length,4);
    restricted=true;
    await page.reload();
    await heading('Organization');
    await navigate('Workforce');
    const profiles=page.locator('.agents .profile');
    assert.equal(await profiles.count(),3);
    for(const kind of ['claude','codex']){
      const card=profiles.filter({hasText:kind+'-sample'});
      await card.getByText(/^Shared name · /).waitFor();
      await card.getByText('Profile only',{exact:true}).waitFor();
      if(kind==='codex'){
        await card.getByText('Review',{exact:true}).waitFor();
        assert.equal(await card.getByText('Planning',{exact:true}).count(),0);
        assert.equal(await card.getByText('Implementation',{exact:true}).count(),0);
        await card.click();
        await dialog().getByText('How task matching works').click();
        await dialog().getByText('Review · 8 outcomes').waitFor();
        await dialog().getByText('77.6 / 100').waitFor();
        await page.keyboard.press('Escape');
        await dialog().waitFor({state:'hidden'});
      }else{
        await card.getByText('Learning strengths').waitFor();
      }
    }
    const old=profiles.filter({hasText:'local-sample'});
    await old.getByText(/^Full name pending/).waitFor();
    await old.click();
    const input=dialog().getByLabel(/First and last name/);
    const saveProfile=dialog().getByRole('button',{name:'Save profile'});
    for(const value of ['Only','T P','Name A','Qwen 2.5','雲'.repeat(25)+' Lee']){
      await input.fill(value);
      assert(await saveProfile.isDisabled());
    }
    for(const value of ['Éloïse D’Arcy','New Family Name','李 雲']){
      await input.fill(value);
      assert(await saveProfile.isEnabled());
    }
    await page.keyboard.press('Escape');
    await dialog().waitFor({state:'hidden'});
    await click('Connect provider');
    await dialog().getByRole('button',{name:'Claude',exact:true}).click();
    await dialog().getByText(/only member of this project/).waitFor();
    assert.equal(await button('Check connection and list models').count(),0);
    assert.equal(await button('Add a new API key').count(),0);
    const real=await rpc({op:'status',project});
    assert(!real.bindings.length&&!Object.keys(real.accounts).length&&!real.contribution.enabled);
    console.log('Verified three provider flows, all-model consent, automatic matching without role selection, two subscription windows and shared tokens offline.');
  }
  return {respond,check,native};
}
