// No external requests, OS credentials, accounts or execution grants.
// Dashboard reads, a paused concurrency change and Stop local use the temporary daemon.
import assert from 'node:assert/strict';

export function providerFixture(rpc){
  const account='codex-included';
  const source={provider:'codex',account};
  const models=[1,2,3,4].map(i=>({id:'sample-'+i,context:16384,images:i!==2}));
  const offer={fingerprint:'b'.repeat(64),eligible:models.slice(0,3).map(m=>m.id),
    blocked:{'sample-4':'Disabled on this device'},additions:3,remaining:128};
  const now=Math.floor(Date.now()/1000);
  const limits={authenticated:true,included:true,primary:19,secondary:86,resets_at:now+3600,
    secondary_resets_at:now+86400,primary_minutes:300,secondary_minutes:10080,
    additional:[{used:17,resets_at:now+3600,minutes:60}]};
  const tokens={calls:4,input:240,output:80,unreported:1,since:now-720,updated:now-10};
  const allowance={capacity:20,spent:4,outstanding:{},reserve_percent:20,emergency_percent:5,
    estimated:false,reset:now+7200,cap_micros:0,billed_micros:0};
  const usage={tokens,subscription:{status:limits,at:now},fresh:true,routine:false,directed:true};
  // Both unconfirmed calls stay reserved even when a different planner can work.
  let holdPhase=null, accessPhase=null, exhausted=false;
  const licenseMessage='The current project excludes this weight license.';
  const acceleratorMessage='Waiting for GPU load to settle';
  function accessStatus(data){
    data.enrolled=accessPhase!=='stale';
    data.contribution.enabled=true;
    data.blocked=null;
    data.view.paused=false;
    const hosted=data.bindings[0];
    data.accounts['claude-included']=allowance;
    Object.assign(hosted,{provider:'claude',account:'claude-included',budget:true,registered:true,skills:['plan','discover','visual']});
    const local={...hosted,id:'local-a',agent:'local-a',model:'local-a',provider:'local',account:null,gpu:true,skills:['plan']};
    data.bindings.push(local);
    if(accessPhase==='restricted'){
      data.view.spec.allowed_providers=['local'];
      data.model_licenses.blocked[local.model]=licenseMessage;
    }else if(accessPhase==='limited'){
      hosted.personal_blocked=true;
      local.accelerator_hold=acceleratorMessage;
    }else if(accessPhase==='other'){
      hosted.projects=['other-project'];
      hosted.personal_blocked=true;
    }
  }
  const planId='a'.repeat(32),introId='b'.repeat(32),suggestionId='e'.repeat(32);
  const suggesting=()=>holdPhase==='suggestion'||holdPhase==='inspecting';
  const heldAllowance=()=>({...allowance,outstanding:{
    [suggesting()?suggestionId:planId]:{units:1,micros:0},[introId]:{units:1,micros:0}}});
  const suggestionReason='An idle suggestion has an unconfirmed subscription call on this computer. Models on the same account cannot repeat it. Check provider usage before reconciling in Account history.';
  const objective={id:'route',title:'Plan the updated route notices',revision:1,priority:'directed',created:now,planned:false};
  const planReason='Planning is waiting on an unconfirmed subscription call on this computer. Check the provider’s usage before reconciling it in Account history. Another authorized planner can take over.';
  const introReason='This model’s introduction is on hold across projects on this computer. Check the provider’s usage before reconciling the call in Account history.';
  function heldStatus(data){
    assert.equal(data.view.project,project);
    data.contribution.enabled=true;
    data.blocked=null;
    data.view.paused=false;
    data.accounts[account]=heldAllowance();
    data.bindings[0].registered=true;
    if(suggesting()){
      data.bindings[0].skills=['discover','assist'];
      Object.assign(data.maintenance,{local_enabled:true,attempted:false,alternate:false,
        subscription_hold:{reason:suggestionReason,reservations:{[account]:suggestionId}}});
      if(holdPhase==='inspecting')data.jobs.push({key:project+'/discover',project,task:null,agent:null,
        operation:{kind:'discover'},label:'Inspecting project',started:now});
      return;
    }
    data.view.objectives[objective.id]=objective;
    if(holdPhase==='legacy'){
      delete data.subscription_holds;
      return;
    }
    const planning={};
    if(holdPhase==='fallback'){
      data.bindings.push({...data.bindings[0],id:'local-plan',agent:'local-plan',model:'local-plan',
        provider:'local',account:null,budget:true});
    }else{
      planning[objective.id]={reason:planReason,reservations:{[account]:planId}};
    }
    data.subscription_holds={planning,introductions:{'sample-2':{reason:introReason,reservations:{[account]:introId}}}};
  }
  const calls=[];
  let project,approved;
  let authorized=true;
  let renewal=null;
  let planningOnly=false;
  const payment_revision='c'.repeat(64);
  const revision='d'.repeat(32);
  const paid={kind:'hard_cap',expires:now+7200,ceiling_micros:1000001,calls_per_statement:3};
  let recorded=false;
  const nativeRequests=[];
  const subscriptionRequests=[];
  const observed={at:now,active:true,clock_valid:true,resets_at:null,used:null,routine:false,directed:false};
  const claudeUsage={subscription:null,tokens:{...tokens,calls:0},claude_windows:[
    {...observed,scope:'five_hour',state:'warning',used:84,resets_at:now+3000,directed:true},
    {...observed,scope:'seven_day_opus',state:'rejected'},
    {...observed,scope:'seven_day_sonnet',state:'allowed',active:false,used:27,resets_at:now-15,at:now-60}
  ]};
  const claudeGrants=[];
  let restricted=false, workingElsewhere=false;
  let agentState='connected';
  let connected=false, cancelLogin;
  let cursorLogin={state:'missing'}, cursorCancel;
  let catalogWait,stopRequests=0;
  const cursorRequests=[];
  function native(command,args){
    assert(!holdPhase&&!accessPhase,'Inspecting a model restriction must never request account changes');
    if(command==='cursor_login'){
      assert.deepEqual(Object.keys(args),['action']);
      const {action}=args;
      const account='cursor-test';
      cursorRequests.push(action.action);
      switch(action.action){
        case 'status':
          assert.deepEqual(action,{action:'status',account});
          if(cursorRequests.length===6)return {login:cursorLogin,editable:false,renewable:true};
          break;
        case 'login':{
          const days=cursorRequests.length===5?30:365;
          assert.deepEqual(action,{action:'login',account,days});
          assert.equal(cursorLogin.state,'missing');
          if(!cursorCancel)return new Promise(resolve=>{cursorCancel=()=>resolve(null);});
          cursorLogin={state:'browser',expires_at:now+(days===30?30*86400:7000),expired:false};
          break;
        }
        case 'forget':
          assert.deepEqual(action,{action:'forget',account,expires_at:now+7000});
          cursorLogin={state:'missing'};
          break;
        case 'renew':
          assert.deepEqual(action,{action:'renew',account,expires_at:now+30*86400,days:90});
          cursorLogin={state:'browser',expires_at:now+90*86400,expired:false};
          return {login:cursorLogin,editable:false,renewable:true};
        default:throw Error('Unexpected Cursor action');
      }
      return {login:cursorLogin,editable:true};
    }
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
    if(accessPhase)assert(['status','portrait'].includes(request.op),'Unexpected action while inspecting model access');
    if(holdPhase)assert(['status','portrait','account','billing_history','outcome'].includes(request.op),
      'Unexpected action while inspecting a subscription hold');
    switch(request.op){
      case 'stop_local':
        assert(catalogWait);
        assert.deepEqual(request,{op:'stop_local'});
        if(++stopRequests===1)throw new Error('Stop receipt unavailable');
        return rpc(request);
      case 'cancel_login':assert(cursorCancel);cursorCancel();return {};
      case 'doctor':return rpc(request);
      case 'portrait':return rpc(request);
      case 'agent': {
        assert.equal(request.project,project);
        assert.equal(request.agent,'codex-profile');
        assert.equal(request.expected,agentState+'-revision');
        if(request.action==='pause'){assert.equal(agentState,'connected');agentState='paused';}
        else if(request.action==='resume'){assert.equal(agentState,'paused');agentState='connected';}
        else {assert.equal(request.action,'retire');agentState='retired';}
        return {state:agentState};
      }
      case 'status': {
        const data=await rpc(request);
        if(project){
          if(planningOnly&&data.view)data.guest_gaps=[{kind:'limit',detail:'Guest memory below project minimum'}];
          if(restricted&&data.view){
            data.lifecycle={'codex-profile':{id:'codex-profile',expected:agentState+'-revision',
              state:agentState,since:now,projects:2}};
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
          if(claudeGrants.length) {
            data.accounts['claude-included']=allowance;
            data.account_usage['claude-included']=claudeUsage;
          }
          data.bindings=models.slice(0,3).map(m=>({id:m.id,agent:m.id,provider:'codex',model:m.id,account,
            projects:[project],skills:['plan'],budget:false,directed_budget:true,disabled:false,benchmark:null}));
          if(workingElsewhere){
            const other='another-project';
            data.projects.push({...data.projects.find(p=>p.id===project),id:other,name:'Second project'});
            data.contribution.enabled=true;
            data.view.agents['codex-profile'].capabilities=['plan'];
            Object.assign(data.bindings[0],{agent:'codex-profile',model:'codex-sample',projects:[project,other]});
            // An objective ID can occur in both projects. A job elsewhere
            // must never pick up this project's title or disclose its label.
            data.view.objectives[objective.id]=objective;
            data.jobs.push({key:'other-plan',agent:'codex-profile',provider:'codex',project:other,
              operation:{kind:'plan',objective:objective.id},label:'Private second project work',task:null,started:now});
          }
          data.assigned=true;
          data.enrolled=true;
          if(accessPhase)accessStatus(data);
          if(holdPhase)heldStatus(data);
        }
        return data;
      }
      case 'contribute':{
        const actual=await rpc({op:'status'});
        assert(!actual.contribution.enabled&&!actual.bindings.length&&!Object.keys(actual.accounts).length);
        assert.equal(request.expected,actual.limits_hash);
        assert.equal(request.limits,null);
        const pausing=actual.contribution.provider_slots.codex===1;
        assert.deepEqual(request.settings,{...actual.contribution,slots:pausing?1:3,
          provider_slots:{...actual.contribution.provider_slots,codex:pausing?0:2}});
        return rpc(request);
      }
      case 'account':
        if(request.account==='claude-test')return {allowance:statement(),
          authorization:{provider:'claude',payment:paid},model_usage:[],models:[],in_flight:[],
          remaining:{units:4},urgent:{units:5}};
        assert.equal(request.account,account);
        return {allowance:holdPhase?heldAllowance():exhausted?{...allowance,spent:20}:allowance,usage,authorization:{provider:'codex',payment:{kind:'included',expires:now+7200}},
          model_usage:[{model:'sample-1',provider:'codex',tokens}],models:[],in_flight:[],
          remaining:{units:exhausted?0:12},urgent:{units:exhausted?0:15}};
      case 'billing_history':
        if(holdPhase)assert.equal(request.account,account);
        return [];
      case 'outcome':
        assert(holdPhase);
        assert.deepEqual(request,{op:'outcome',project,objective:objective.id,after:null});
        return {project,objective:objective.id,title:objective.title,revision:1,status:'planning',checked_at:now,
          planning_hold:holdPhase==='held'?planReason:null,problem:null,paused:false,publication:{label:'Private',detail:'Local only'},
          page_counts:{attempts:0,suspensions:0,additional_proposals:0,implementation_tokens:0},
          tasks:[],decisions:[],local_allowances:[
            {provider:'codex',remaining:12,directed:15,estimated:false,start:now-60,reset:now+7200,
              authorized:true,expires:now+7200,cap_micros:0,billed_micros:0,held_micros:0,open:2},
            {provider:'claude',remaining:99,directed:100,estimated:false,start:now-60,reset:now,
              authorized:true,expires:now+7200,cap_micros:1000,billed_micros:100,held_micros:250,open:1}]};
      case 'provider_models':{
        const {provider}=request.source;
        if(catalogWait)await catalogWait;
        if(request.source.account==='claude-included'){
          assert.equal(provider,'claude');
          assert(connected);
          return {catalog:{provider,models:models.map(m=>({...m,images:false})),limits:null},offer,
            introductions:[],payment_revision,allowance:{...allowance,capacity:0,spent:0},
            routine_calls:0,authorized:false,payment:null,renewal:null};
        }
        if(provider==='codex')assert.deepEqual(request.source,source);
        else {
          assert(['claude','cursor'].includes(provider));
          assert.equal(request.source.account,provider+'-test');
        }
        const expired=provider==='codex'&&!authorized&&renewal!==null;
        return {catalog:{provider,models,limits:provider==='codex'?limits:null,
          cursor:provider==='cursor'?{personal:true,expires_at:cursorLogin.expires_at}:null},offer,introductions:['sample-1','sample-2'],
          payment_revision,renewal:provider==='codex'?renewal:null,
          allowance:expired?{...allowance,outstanding:{[revision]:{units:1,micros:0}}}:authorized?allowance:{...allowance,capacity:0,spent:0},
          routine_calls:12,authorized,payment:expired?{kind:'included',expires:now-30}:!authorized?null:provider==='claude'?paid:{kind:'included',expires:now+7200}};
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
    async function checkModelAccess(){
      // A registered model can have plenty of budget and still lose access.
      // Only dashboard projections change. The temporary daemon has no grants.
      accessPhase='stale';
      await page.reload();
      await heading('Organization');
      await navigate('Workforce');
      const hosted=page.locator('.list-item').filter({hasText:'sample-1'});
      const local=page.locator('.list-item').filter({hasText:'local-a'});
      const badge=(row,text)=>row.getByText(text,{exact:true}).waitFor({timeout:15000});
      const registered=page.getByText('1 / 3 registered',{exact:true});
      await registered.waitFor();
      await badge(hosted,'Review project access');
      await badge(local,'Review project access');
      assert.equal(await hosted.getByText(/Idle proposals|Screenshots allowed/).count(),0);
      await click('Open Projects');
      await heading('Projects');
      await page.getByText('The project changed. Review access before work resumes.',{exact:true}).waitFor();
      accessPhase='restricted';
      await page.getByText(licenseMessage,{exact:true}).waitFor({timeout:15000});
      await navigate('Workforce');
      await badge(hosted,'Provider not allowed');
      await badge(local,'License blocked');
      await local.getByText(licenseMessage,{exact:true}).waitFor();
      accessPhase='limited';
      await badge(hosted,'Personal projects only');
      await badge(local,'Accelerator on hold');
      await local.getByText(acceleratorMessage,{exact:true}).waitFor();
      await registered.waitFor();
      accessPhase='other';
      await badge(hosted,'Unassigned');
      assert.equal(await hosted.getByText(/Idle proposals|Screenshots allowed|Personal projects only/).count(),0);
      await badge(local,'Enabled');
      accessPhase='restored';
      await badge(hosted,'Enabled');
      await hosted.getByText(/Idle proposals allowed · Screenshots allowed/).waitFor();
      await registered.waitFor();
      const actual=await rpc({op:'status',project});
      assert(!actual.bindings.length&&!Object.keys(actual.accounts).length&&!actual.contribution.enabled);
      assert.equal(calls.length,0);
      assert.equal(nativeRequests.length,0);
      accessPhase=null;
    }
    async function checkHolds(){
      const link=id=>button('Account history · '+account+' · reservation '+id.slice(0,8));
      const waiting=page.getByText('Awaiting a plan',{exact:true});
      const introduction=page.getByText('Check introduction',{exact:true});
      async function history(id){
        assert.equal(await link(id).getAttribute('title'),id);
        await link(id).click();
        await dialog().getByRole('heading',{name:account,exact:true}).waitFor();
        await dialog().getByText(/Included usage only/).waitFor();
        const item=dialog().locator('.item').filter({has:page.getByRole('button',
          {name:'Copy reservation '+id.slice(0,8),exact:true})});
        await item.getByText('Awaiting reconciliation',{exact:true}).waitFor();
        await item.getByText('1 call · $0.00 held',{exact:true}).waitFor();
        await item.getByText('Confirm final usage',{exact:true}).click();
        assert(await item.getByRole('button',{name:'Review final usage'}).isDisabled());
        assert.equal(await dialog().getByText('Awaiting reconciliation',{exact:true}).count(),2);
        await page.keyboard.press('Escape');
        await dialog().waitFor({state:'hidden'});
      }
      // Old snapshots can contain outstanding reservations with no projection
      // linking them to a specific request. Never guess which work is blocked.
      holdPhase='legacy';
      await page.reload();
      await heading('Organization');
      await waiting.waitFor();
      assert.equal(await link(planId).count(),0);
      await navigate('Task board');
      await waiting.waitFor();
      await navigate('Workforce');
      const second=page.locator('.list-item').filter({hasText:'sample-2'});
      await second.getByText('Human and critical only',{exact:true}).waitFor();
      assert.equal(await introduction.count(),0);
      holdPhase='held';
      await page.reload();
      await heading('Organization');
      await page.locator('article.objective').getByText(planReason,{exact:true}).waitFor();
      assert.equal(await waiting.count(),0);
      await history(planId);
      await navigate('Task board');
      await page.locator('.banner').getByText(planReason,{exact:true}).waitFor();
      assert.equal(await link(introId).count(),0);
      await history(planId);
      const report=page.getByRole('region',{name:'Objective outcome'});
      await click('Check outcome');
      await report.getByText('Planning on hold here',{exact:true}).waitFor();
      await report.getByText(planReason,{exact:true}).waitFor();
      await report.getByText('Allowances on this computer').click();
      await report.getByText(/12 regular units in the local budget/).waitFor();
      await report.getByText(/The device allowance period ended/).waitFor();
      await report.getByText(/0.000250 USD reserved/).waitFor();
      assert.equal(await report.getByText(/99 regular units/).count(),0);
      const reportText=await report.textContent();
      assert(![account,planId,introId].some(value=>reportText.includes(value)));
      assert.equal(await report.getByRole('button',{name:/Account history/}).count(),0);
      // An ordinary status update can lift the planning warning without
      // releasing a reservation or clearing a different worker's warning.
      holdPhase='fallback';
      await waiting.waitFor({timeout:15000});
      assert.equal(await link(planId).count(),0);
      await click('Refresh evidence');
      await report.getByText('Planning',{exact:true}).waitFor();
      assert.equal(await report.getByText(planReason,{exact:true}).count(),0);
      await navigate('Organization');
      await waiting.waitFor();
      assert.equal(await link(planId).count(),0);
      await navigate('Workforce');
      await second.getByText('Check introduction',{exact:true}).waitFor();
      await page.getByText(introReason,{exact:true}).waitFor();
      await page.locator('.list-item').filter({hasText:'local-plan'}).getByText('Enabled',{exact:true}).waitFor();
      assert.equal(await link(planId).count(),0);
      await history(introId);
      holdPhase='suggestion';
      await navigate('Projects');
      const idle=page.getByRole('region',{name:'Idle maintenance'});
      await idle.getByText('Check subscription call',{exact:true}).waitFor({timeout:15000});
      await idle.getByText(suggestionReason,{exact:true}).waitFor();
      assert.equal(await idle.getByText(/Standard limit|Eligible when idle|First suggestion pending/).count(),0);
      assert.equal(await idle.getByRole('button',{name:/Account history/}).count(),1);
      await history(suggestionId);
      // Even a stale warning must give way to an actual worker taking over.
      holdPhase='inspecting';
      await idle.getByText('Inspecting project',{exact:true}).waitFor({timeout:15000});
      assert.equal(await link(suggestionId).count(),0);
      assert.equal(await idle.getByText(suggestionReason,{exact:true}).count(),0);
      assert.equal(nativeRequests.length,0);
      assert.equal(calls.length,0);
      const actual=await rpc({op:'status',project});
      assert(!actual.bindings.length&&!Object.keys(actual.accounts).length&&!actual.contribution.enabled);
      assert(!Object.keys(actual.view.objectives).length);
      holdPhase=null;
    }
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
    await checkHolds();
    await checkModelAccess();
    await page.reload();
    await heading('Organization');
    await navigate('Workforce');
    await page.getByText('0 / 3 registered',{exact:true}).waitFor();
    await click('Agent limits');
    assert.equal(await dialog().getByLabel('Enable background contributions').count(),0);
    assert.equal(await dialog().getByLabel('Codex agents',{exact:true}).inputValue(),'1');
    for(const label of ['Codex agents','Claude agents','Cursor agents','Local agents','Concurrent jobs']){
      assert.equal(await dialog().getByLabel(label,{exact:true}).getAttribute('min'),
        label==='Local agents'||label==='Concurrent jobs'?'1':'0');
    }
    await dialog().getByText(/active jobs finish/).waitFor();
    await dialog().getByLabel('Codex agents',{exact:true}).fill('0');
    await save('Save limits');
    const paused=await rpc({op:'status'});
    assert.equal(paused.contribution.provider_slots.codex,0);
    assert(!paused.contribution.enabled);
    await page.locator('.list-item').filter({hasText:'sample-1'}).getByText('New jobs paused',{exact:true}).waitFor();
    await click('Agent limits');
    assert.equal(await dialog().getByLabel('Codex agents',{exact:true}).inputValue(),'0');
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
    const discovery=dialog().getByLabel(/Allow selected models to propose improvements/);
    const consent=dialog().getByLabel(/Renew the shared allowance/);
    assert(!await discovery.isChecked());
    assert.equal(await consent.count(),0);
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
    assert(!('approved_renewal' in calls[0])&&!('discover' in calls[0]));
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
    assert(!('approved_renewal' in calls[2])&&!('discover' in calls[2]));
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
          approved_access:['assist','classify','plan','implement','review'],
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
      }else{
        assert.deepEqual(cursorRequests,[]);
        await click('Check saved Cursor login');
        await dialog().getByLabel('Browser key lifetime').selectOption({label:'365 days'});
        await click('Sign in with Cursor');
        await click('Cancel Cursor sign-in');
        await dialog().getByText('No changes made.',{exact:true}).waitFor();
        await click('Sign in with Cursor');
        await dialog().getByText(/Browser key expires/).waitFor();
        await click('Check connection and list models');
        await dialog().getByText(/Browser keys can only use included calls/).waitFor();
        assert.equal(await dialog().getByText('Review a paid allowance').count(),0);
        await click('Use included Cursor calls');
        await dialog().getByText(/outlast the Cursor key/).waitFor();
        await dialog().getByLabel(/I disabled paid overages/).check();
        await dialog().getByLabel(/Allow 3 models/).check();
        assert(await button('Assign 3 models').isDisabled());
        await dialog().getByLabel('Authorization length').selectOption({label:'1 hour'});
        await dialog().getByLabel(/I disabled paid overages/).check();
        assert(await button('Assign 3 models').isEnabled());
        await click('Remove local Cursor login');
        await dialog().getByText(/Removed locally/).waitFor();
        assert.equal(await model.count(),0);
        await dialog().getByLabel('Browser key lifetime').selectOption({label:'30 days'});
        await click('Sign in with Cursor');
        await dialog().getByText(/Browser key expires/).waitFor();
        await click('Check saved Cursor login');
        await dialog().getByLabel('Renewed key lifetime').selectOption({label:'90 days'});
        await click('Renew Cursor login');
        await dialog().getByText(/Renewed. Revoke the old key/).waitFor();
        assert.equal(await button('Remove local Cursor login').count(),0);
        assert.deepEqual(cursorRequests,['status','login','login','forget','login','status','renew']);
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
      if(service==='Claude'){
        assert.equal(await discovery.count(),0);
        await dialog().getByText('Metered accounts cannot propose idle improvements.').waitFor();
      }else assert(!await discovery.isChecked());
      await dialog().getByLabel(/Allow 3 models/).check();
      await save('Assign 3 models');
      const opts=calls.at(-1);
      assert.deepEqual(opts.source,{provider,account});
      assert.equal(opts.approved_catalog,offer.fingerprint);
      assert.equal(opts.included_limit,service==='Claude'?0:12);
      assert.equal(opts.included_hours,service==='Claude'?null:168);
      assert.equal(opts.overages_disabled,service==='Cursor');
      assert(!('discover' in opts)&&!('approved_renewal' in opts));
    }
    assert.equal(calls.length,5);
    // A narrow selection must not conceal the rest of an expired account.
    // The other project shares the displayed name and most of the current ID.
    const other=project.slice(0,-1)+(project.endsWith('a')?'b':'a');
    const assignments=[
      {project,name:'Sample',binding:'codex-second',model:'sample-2',permissions:['plan'],disabled:false},
      {project:other,name:'Sample',binding:'codex-first',model:'sample-1',permissions:['review','visual'],disabled:false},
      {project:other,name:'Sample',binding:'codex-fourth',model:'sample-4',permissions:['assist'],disabled:true}
    ];
    authorized=false;
    renewal=undefined; // A legacy node cannot explain which assignments would resume.
    await click('Connect provider');
    await dialog().getByRole('button',{name:'Codex',exact:true}).click();
    // An in-flight request traps focus in the modal. Stop local must still
    // reach the daemon and a lost receipt cannot be shown as a success.
    let release;
    catalogWait=new Promise(resolve=>{release=resolve;});
    try{
      await click('Check connection and list models');
      await dialog().getByText('Applying changes…').waitFor();
      const stop=dialog().getByRole('button',{name:'Stop local',exact:true});
      const close=dialog().getByRole('button',{name:'Close',exact:true});
      assert(await close.isDisabled());
      await page.keyboard.press('Escape');
      await stop.click();
      await dialog().getByRole('alert').filter({hasText:'Could not confirm the local stop'}).waitFor();
      assert(await stop.isEnabled());
      await stop.click();
      await dialog().getByRole('status').filter({hasText:'Local work stopped'}).waitFor();
      assert.equal(stopRequests,2);
      assert(await close.isDisabled());
      assert.equal((await rpc({op:'status'})).contribution.enabled,false);
    } finally {
      release();
      catalogWait=null;
    }
    await dialog().getByText(/Update Kithrail and refresh the model list/).waitFor();
    assert.equal(await dialog().getByText(/Could not confirm the local stop/).count(),0);
    assert.equal(await model.count(),0);
    renewal={revision:'e'.repeat(64),assignments};
    await click('Refresh models');
    const existing=dialog().getByRole('group',{name:'Existing assignments'});
    await existing.getByText('4 previous calls · 1 pending.',{exact:false}).waitFor();
    for(const a of assignments){
      const row=existing.locator('.item').filter({hasText:a.binding});
      await row.getByText(a.name,{exact:true}).waitFor();
      await row.getByText(a.model,{exact:true}).waitFor();
      await row.getByText(a.project,{exact:true}).waitFor();
      await row.getByText((a.disabled?'Disabled':'Enabled')+' · Current permissions · '+a.permissions.join(', ')).waitFor();
    }
    assert(await existing.evaluate(el=>el.scrollWidth<=el.clientWidth));
    // Access, call limit and duration changes each invalidate renewal separately.
    await consent.check();
    await dialog().getByLabel(/Inspect screenshots/).check();
    assert(!await consent.isChecked());
    await consent.check();
    await discovery.check();
    assert(!await consent.isChecked());
    await consent.check();
    await model.selectOption('sample-2');
    assert(!await consent.isChecked()&&!await discovery.isChecked());
    await consent.check();
    await dialog().getByLabel('Included invocations').fill('6');
    assert(!await consent.isChecked());
    await consent.check();
    await dialog().getByLabel('Authorization length').selectOption({label:'4 hours'});
    assert(!await consent.isChecked());
    await consent.check();
    renewal={...renewal,revision:'f'.repeat(64)};
    await click('Refresh models');
    assert(!await consent.isChecked());
    await model.selectOption('sample-2');
    assert.equal(await existing.locator('.item').count(),3);
    await dialog().getByLabel(/Allow 1 model/).check();
    await discovery.check();
    assert(!await dialog().getByLabel(/Allow 1 model/).isChecked());
    await dialog().getByLabel(/Allow 1 model/).check();
    await dialog().getByLabel(/I disabled paid overages/).check();
    assert(await button('Assign model').isDisabled());
    // Dispatch directly to exercise the submit guard without HTML form validation.
    await consent.evaluate(input=>input.form.dispatchEvent(new Event('submit',{cancelable:true,bubbles:true})));
    assert.equal(calls.length,5);
    await consent.check();
    await save('Assign model');
    assert.equal(calls.length,6);
    assert.deepEqual(calls.at(-1),{source,model:'sample-2',screenshots:false,approved_catalog:null,
      approved_access:['assist','classify','plan','implement','review'],
      approved_spec:approved,approved_payment:payment_revision,approved_renewal:renewal.revision,
      included_limit:12,included_hours:24,overages_disabled:true,discover:true});
    authorized=true;
    planningOnly=true;
    await page.reload();
    await heading('Organization');
    await navigate('Workforce');
    await click('Connect provider');
    await dialog().getByRole('button',{name:'Codex',exact:true}).click();
    await click('Check connection and list models');
    await dialog().getByText(/planning, classification and assistance only.*assign these models again/).waitFor();
    assert.equal(await dialog().getByLabel(/Inspect screenshots/).count(),0);
    assert.equal(await consent.count(),0);
    assert(!await discovery.isChecked());
    await dialog().getByLabel(/Allow 3 models/).check();
    await save('Assign 3 models');
    assert(!('approved_renewal' in calls.at(-1))&&!('discover' in calls.at(-1)));
    assert.deepEqual(calls.at(-1).approved_access,['assist','classify','plan']);
    planningOnly=false;
    renewal=null;
    await navigate('Resources');
    await page.getByText('3 models · One shared allowance').waitFor();
    await page.getByText('86% used',{exact:true}).waitFor();
    if(claudeGrants.length){
      const box=page.locator('.usage').filter({hasText:'Claude Code usage'});
      await box.getByText('84% used',{exact:true}).waitFor();
      await box.getByText('Human and critical only',{exact:true}).waitFor();
      const opus=box.locator('.window').filter({hasText:'Opus · 7d'});
      await opus.getByText('Limit reached',{exact:true}).waitFor();
      await opus.getByText('Reset time unknown',{exact:true}).waitFor();
      assert.equal(await opus.locator('progress').count(),0);
      await box.locator('.window').filter({hasText:'Sonnet · 7d'}).getByText('Window ended').waitFor();
    }
    await page.getByText('19% used',{exact:true}).waitFor();
    await page.getByText('17% used',{exact:true}).waitFor();
    await page.getByText('No token count for 1 request',{exact:true}).waitFor();
    await fit();
    exhausted=true;
    await click('Account history');
    await dialog().getByText(/Scheduled resets leave the device call limit unchanged/).waitFor();
    await dialog().getByText(/No calls are available in this device allowance/).waitFor();
    await dialog().getByText(/A subscription reset cannot refill the device allowance/).waitFor();
    await capture('account-top');
    await dialog().getByText(/Tokens by model/).click();
    await dialog().getByText('240 in · 80 out',{exact:true}).waitFor();
    await capture('account-windows');
    await click('Withdraw account access');
    await dialog().getByText(/permanently retires all agents/).waitFor();
    await dialog().getByText(/pause new jobs without retiring agents/).waitFor();
    exhausted=false;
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
    workingElsewhere=true;
    await page.reload();
    await heading('Organization');
    const summary=page.locator('button.list-item').filter({hasText:'codex-sample'});
    async function checkOtherJob(card){
      await card.getByText('Working on another project',{exact:true}).waitFor();
      assert.equal(await card.getByText('Private second project work').count(),0);
      assert.equal(await card.getByText(objective.title).count(),0);
    }
    await checkOtherJob(summary);
    await click('See all');
    await heading('Workforce');
    await checkOtherJob(page.locator('.agents .profile').filter({hasText:'codex-sample'}));
    workingElsewhere=false;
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
    const worker=profiles.filter({hasText:'codex-sample'});
    await worker.click();
    await click('Pause agent');
    await worker.getByText('Paused',{exact:true}).waitFor();
    await navigate('Organization');
    await summary.getByText('Paused',{exact:true}).waitFor();
    await navigate('Workforce');
    await worker.click();
    await click('Resume agent');
    await worker.getByText('Profile only',{exact:true}).waitFor();
    await worker.click();
    await click('Retire agent');
    await click('Keep agent');
    assert.equal(agentState,'connected');
    await click('Retire agent');
    await click('Permanently retire');
    await worker.getByText('Retired',{exact:true}).waitFor();
    await navigate('Organization');
    await summary.getByText('Retired',{exact:true}).waitFor();
    await navigate('Workforce');
    await worker.click();
    await dialog().getByText(/contributions and history are preserved/).waitFor();
    assert.equal(await button('Save profile').count(),0);
    await page.keyboard.press('Escape');
    await dialog().waitFor({state:'hidden'});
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
