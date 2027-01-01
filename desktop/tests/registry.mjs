// Pure UI decisions with synthetic daemon responses. No daemon, downloads or VM.
import assert from 'node:assert/strict';
import test from 'node:test';
import {defaultRegistryLimit,guestSetup,registryRequest,runtimeSuggestion} from '../src/registry.ts';

const path='kithrail/Cargo.lock';
function preview(cached=0){
  return {id:'inspected',choices:[path],installed:null,cached,plan:{
    locks:{[path]:'checked'},roots:{[path]:['kithrail-runtime']},
    packages:['one','two'].map(name=>({name,version:'1',checksum:'a'.repeat(64)}))
  }};
}

test('required approval is separate from a missing guest or toolchain',()=>{
  const waiting={vm:{compatible:false},cargo_problem:'Prepare Rust dependencies'};
  assert.equal(guestSetup(waiting),'registry');
  assert.equal(guestSetup({...waiting,vm:null}),'unconfigured');
  assert.equal(guestSetup({...waiting,guest_issue:'Missing image'}),'incompatible');
  assert.equal(guestSetup({...waiting,guest_gaps:[{detail:'Disk space'}]}),'incompatible');
  assert.equal(guestSetup({vm:{compatible:false}}),'incompatible');
  assert.equal(guestSetup({vm:{compatible:true},cargo_problem:null}),'ready');
});

test('only the runtime package selection with an empty cache gets the measured suggestion',()=>{
  assert.equal(defaultRegistryLimit,128);
  assert.equal(runtimeSuggestion(preview()),256);
  assert.equal(runtimeSuggestion(preview(1)),undefined);
  assert.equal(runtimeSuggestion(preview(2)),undefined);
  const other=preview();
  other.plan.roots[path]=['kithrail-scheduler'];
  assert.equal(runtimeSuggestion(other),undefined);
  other.plan.roots[path]=['kithrail-runtime','kithrail-project'];
  assert.equal(runtimeSuggestion(other),undefined);
  delete other.plan.roots;
  assert.equal(runtimeSuggestion(other),undefined);
  const extra=preview();
  extra.plan.locks['other/Cargo.lock']='other';
  assert.equal(runtimeSuggestion(extra),undefined);
});

test('choosing a suggestion cannot approve a download or override a smaller allowance',()=>{
  const options={preview:preview(),selected:[path],limit:defaultRegistryLimit,stale:false,confirmed:false};
  assert.equal(registryRequest(options),undefined);
  options.limit=runtimeSuggestion(options.preview);
  assert.equal(registryRequest(options),undefined);
  options.confirmed=true;
  assert.deepEqual(registryRequest(options),{id:'inspected',locks:[path],quota_mib:256});
  assert.equal(registryRequest({...options,limit:64}).quota_mib,64);
  for(const limit of [undefined,0,-1,1.2,NaN,4097]){
    assert.equal(registryRequest({...options,limit}),undefined);
  }
});

test('a fully cached install still needs consent, a current project and matching lockfiles',()=>{
  const options={preview:preview(2),selected:[path],limit:256,stale:false,confirmed:true};
  assert.deepEqual(registryRequest(options),{id:'inspected',locks:[path],quota_mib:0});
  for(const change of [{confirmed:false},{stale:true},{selected:[]},{selected:['different']},
    {preview:preview(3)},{preview:undefined}]){
    assert.equal(registryRequest({...options,...change}),undefined);
  }
});
