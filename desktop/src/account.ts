import {invoke} from '@tauri-apps/api/core';

// Exact millionths from text. Reject rounding, exponents, negative amounts and
// values JS cannot round-trip through the local IPC protocol.
export function micros(text:string):number|null {
  if(!/^\d{1,10}(?:\.\d{1,6})?$/.test(text))return null;
  const [whole,fraction='']=text.split('.');
  const n=Number(whole+fraction.padEnd(6,'0'));
  return Number.isSafeInteger(n)?n:null;
}
type Change =
  | {operation:'authorize';service:'claude'|'cursor';account:string;calls:number;hours:number;
      calls_per_statement:number;budget_micros:number;ceiling_micros:number;confirmed:true}
  | {operation:'settle';account:string;reservation:string;units:number;micros:number;confirmed:true};
export function reviewAccount(change:Change) {
  return invoke<boolean>('review_account',{change});
}
