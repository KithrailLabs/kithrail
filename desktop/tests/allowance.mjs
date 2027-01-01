import assert from 'node:assert/strict';
import test from 'node:test';
import {budgetNotice} from '../src/allowance.ts';

test('a report already on screen stops advertising calls at either deadline',()=>{
  const period={start:100,reset:300};
  assert.match(budgetNotice(period,200,99),/not started/);
  assert.equal(budgetNotice(period,200,100),null);
  assert.equal(budgetNotice(period,200,199),null);
  assert.match(budgetNotice(period,200,200),/grant expired/);
  assert.equal(budgetNotice(period,400,299),null);
  assert.match(budgetNotice(period,400,300),/period ended/);
  assert.match(budgetNotice(period,400,399),/period ended/);
  assert.deepEqual(period,{start:100,reset:300});
});

test('an unknown reset cannot extend the grant and missing data does not imply permission',()=>{
  const indefinite={start:50,reset:null};
  assert.equal(budgetNotice(indefinite,1000,999),null);
  assert.match(budgetNotice(indefinite,1000,1000),/grant expired/);
  assert.ok(budgetNotice(indefinite,null,500));
  assert.ok(budgetNotice(indefinite,undefined,500));
  assert.ok(budgetNotice(indefinite,1000,undefined));
  assert.ok(budgetNotice(indefinite,Number.NaN,500));
  assert.ok(budgetNotice({start:50,reset:Infinity},1000,500));
  assert.ok(budgetNotice({start:0,reset:0},1000,0));
});
