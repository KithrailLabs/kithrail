// A report can stay open while the daemon clock advances. A provider's
// subscription reset cannot extend either of these device-local deadlines.
export type BudgetWindow={start?:number;reset?:number|null};

export function budgetNotice(window:BudgetWindow,expires:number|null|undefined,at:number|undefined){
  if(at==null||!Number.isSafeInteger(at)||at<0||expires===undefined)
    return 'Refresh to check the device grant.';
  if(expires===null||!Number.isSafeInteger(expires)||at>=expires)return 'The device grant expired.';
  if(window.start!=null){
    if(!Number.isSafeInteger(window.start))return 'Refresh to check the allowance period.';
    if(at<window.start)return 'The device allowance has not started.';
  }
  if(window.reset!=null){
    if(!Number.isSafeInteger(window.reset))return 'Refresh to check the allowance period.';
    if(at>=window.reset)return 'The device allowance period ended.';
  }
  return null;
}
